use std::path::Path;

use async_trait::async_trait;
use futures_util::StreamExt;
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use tokio_util::io::ReaderStream;

use crate::core::{
    AudioFile, Config, KoePipeError, Result, StreamingTranscriber, Transcriber, Transcript,
};

pub struct OpenAiCompatibleTranscriber {
    client: reqwest::Client,
    base_url: String,
    model: String,
    api_key: String,
    language: String,
}

impl OpenAiCompatibleTranscriber {
    pub fn from_config(config: &Config) -> Result<Self> {
        if config.provider.name != "openai-compatible" {
            return Err(KoePipeError::Config(format!(
                "unsupported provider `{}`; expected `openai-compatible`",
                config.provider.name
            )));
        }

        let api_key = config
            .provider
            .api_key
            .as_ref()
            .map(|key| key.trim())
            .filter(|key| !key.is_empty())
            .ok_or_else(|| {
                KoePipeError::Config(
                    "OpenAI API key is not configured; save it in Settings".to_string(),
                )
            })?;

        Ok(Self {
            client: reqwest::Client::new(),
            base_url: config.provider.base_url.trim_end_matches('/').to_string(),
            model: config.provider.model.clone(),
            api_key: api_key.to_string(),
            language: config.general.language.trim().to_string(),
        })
    }

    fn endpoint(&self) -> String {
        format!("{}/audio/transcriptions", self.base_url)
    }

    fn base_form(&self) -> Form {
        let form = Form::new();
        if self.language.is_empty() || self.language == "auto" {
            form
        } else {
            form.text("language", self.language.clone())
        }
    }
}

#[async_trait]
impl Transcriber for OpenAiCompatibleTranscriber {
    async fn transcribe(&self, audio: &AudioFile) -> Result<Transcript> {
        let part = audio_part(audio).await?;
        let form = self
            .base_form()
            .text("model", self.model.clone())
            .text("response_format", "json")
            .part("file", part);

        let response = self
            .client
            .post(self.endpoint())
            .bearer_auth(&self.api_key)
            .multipart(form)
            .send()
            .await
            .map_err(|err| KoePipeError::Transcription(err.to_string()))?;

        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|err| KoePipeError::Transcription(err.to_string()))?;
        if !status.is_success() {
            return Err(KoePipeError::Transcription(format!(
                "provider returned HTTP {status}: {body}"
            )));
        }

        let payload: OpenAiTranscriptionResponse = serde_json::from_str(&body)
            .map_err(|err| KoePipeError::Transcription(err.to_string()))?;
        Ok(Transcript {
            text: payload.text,
            language: payload.language,
            duration_ms: payload.duration_ms,
            provider: "openai-compatible".to_string(),
        })
    }
}

#[async_trait]
impl StreamingTranscriber for OpenAiCompatibleTranscriber {
    async fn transcribe_streaming(
        &self,
        audio: &AudioFile,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript> {
        let part = audio_part(audio).await?;
        let form = self
            .base_form()
            .text("model", self.model.clone())
            .text("response_format", "json")
            .text("stream", "true")
            .part("file", part);

        let response = self
            .client
            .post(self.endpoint())
            .bearer_auth(&self.api_key)
            .multipart(form)
            .send()
            .await
            .map_err(|err| KoePipeError::Transcription(err.to_string()))?;

        let status = response.status();
        if !status.is_success() {
            let body = response
                .text()
                .await
                .map_err(|err| KoePipeError::Transcription(err.to_string()))?;
            return Err(KoePipeError::Transcription(format!(
                "provider returned HTTP {status}: {body}"
            )));
        }

        let mut pending = String::new();
        let mut text = String::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|err| KoePipeError::Transcription(err.to_string()))?;
            let chunk = String::from_utf8_lossy(&chunk).replace("\r\n", "\n");
            pending.push_str(&chunk);

            while let Some(index) = pending.find("\n\n") {
                let block = pending[..index].to_string();
                pending.drain(..index + 2);
                handle_transcription_stream_block(&block, &mut text, on_delta)?;
            }
        }

        if !pending.trim().is_empty() {
            handle_transcription_stream_block(&pending, &mut text, on_delta)?;
        }

        Ok(Transcript {
            text,
            language: None,
            duration_ms: None,
            provider: "openai-compatible".to_string(),
        })
    }
}

#[derive(Debug, Deserialize)]
struct OpenAiTranscriptionResponse {
    text: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    duration_ms: Option<u64>,
}

async fn audio_part(audio: &AudioFile) -> Result<Part> {
    let file = tokio::fs::File::open(&audio.path)
        .await
        .map_err(|source| KoePipeError::io(&audio.path, source))?;
    let file_name = audio
        .path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("recording.wav")
        .to_string();
    let stream = ReaderStream::new(file);
    Part::stream(reqwest::Body::wrap_stream(stream))
        .file_name(file_name)
        .mime_str(&audio.mime_type)
        .map_err(|err| KoePipeError::Transcription(err.to_string()))
}

#[derive(Debug, Deserialize)]
struct OpenAiTranscriptionStreamEvent {
    #[serde(rename = "type")]
    event_type: String,
    #[serde(default)]
    delta: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    transcript: Option<String>,
}

fn handle_transcription_stream_block(
    block: &str,
    text: &mut String,
    on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
) -> Result<()> {
    let Some(data) = sse_data(block) else {
        return Ok(());
    };
    if data == "[DONE]" {
        return Ok(());
    }

    let event: OpenAiTranscriptionStreamEvent = serde_json::from_str(&data)
        .map_err(|err| KoePipeError::Transcription(format!("invalid stream event: {err}")))?;
    match event.event_type.as_str() {
        "transcript.text.delta" => {
            if let Some(delta) = event.delta {
                text.push_str(&delta);
                on_delta(&delta);
            }
        }
        "transcript.text.done" => {
            if let Some(done) = event.text.or(event.transcript) {
                *text = done;
            }
        }
        _ => {}
    }

    Ok(())
}

fn sse_data(block: &str) -> Option<String> {
    let mut data = String::new();
    for line in block.lines() {
        let Some(value) = line.strip_prefix("data:") else {
            continue;
        };
        if !data.is_empty() {
            data.push('\n');
        }
        data.push_str(value.trim_start());
    }

    if data.is_empty() { None } else { Some(data) }
}

#[allow(dead_code)]
fn extension(path: &Path) -> Option<&str> {
    path.extension().and_then(|ext| ext.to_str())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Config;

    #[test]
    fn requires_api_key_from_config() {
        let config = Config::default();
        let Err(err) = OpenAiCompatibleTranscriber::from_config(&config) else {
            panic!("missing api key should fail");
        };
        assert!(err.to_string().contains("save it in Settings"));
    }

    #[test]
    fn accepts_api_key_from_config() {
        let config = Config::default().with_provider_api_key("sk-test");
        OpenAiCompatibleTranscriber::from_config(&config).expect("api key from settings");
    }

    #[test]
    fn parses_transcription_stream_delta_and_done_events() {
        let mut text = String::new();
        let mut deltas = Vec::new();
        let mut on_delta = |delta: &str| deltas.push(delta.to_string());

        handle_transcription_stream_block(
            r#"event: transcript.text.delta
data: {"type":"transcript.text.delta","delta":"hello "}
"#,
            &mut text,
            &mut on_delta,
        )
        .expect("delta should parse");
        handle_transcription_stream_block(
            r#"data: {"type":"transcript.text.done","text":"hello world"}"#,
            &mut text,
            &mut on_delta,
        )
        .expect("done should parse");

        assert_eq!(deltas, ["hello "]);
        assert_eq!(text, "hello world");
    }
}
