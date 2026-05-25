use std::{env, path::Path};

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use serde::Deserialize;

use crate::core::{AudioFile, KoePipeError, ProviderConfig, Result, Transcriber, Transcript};

pub struct OpenAiCompatibleTranscriber {
    client: reqwest::Client,
    base_url: String,
    model: String,
    api_key_env: String,
}

impl OpenAiCompatibleTranscriber {
    pub fn from_config(config: &ProviderConfig) -> Result<Self> {
        if config.name != "openai-compatible" {
            return Err(KoePipeError::Config(format!(
                "unsupported provider `{}`; expected `openai-compatible`",
                config.name
            )));
        }

        Ok(Self {
            client: reqwest::Client::new(),
            base_url: config.base_url.trim_end_matches('/').to_string(),
            model: config.model.clone(),
            api_key_env: config.api_key_env.clone(),
        })
    }

    fn endpoint(&self) -> String {
        format!("{}/audio/transcriptions", self.base_url)
    }
}

#[async_trait]
impl Transcriber for OpenAiCompatibleTranscriber {
    async fn transcribe(&self, audio: &AudioFile) -> Result<Transcript> {
        let api_key = env::var(&self.api_key_env).map_err(|_| {
            KoePipeError::Config(format!(
                "environment variable `{}` is not set",
                self.api_key_env
            ))
        })?;

        let bytes = tokio::fs::read(&audio.path)
            .await
            .map_err(|source| KoePipeError::io(&audio.path, source))?;
        let file_name = audio
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("recording.wav")
            .to_string();
        let part = Part::bytes(bytes)
            .file_name(file_name)
            .mime_str(&audio.mime_type)
            .map_err(|err| KoePipeError::Transcription(err.to_string()))?;
        let form = Form::new()
            .text("model", self.model.clone())
            .text("response_format", "json")
            .part("file", part);

        let response = self
            .client
            .post(self.endpoint())
            .bearer_auth(api_key)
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

#[derive(Debug, Deserialize)]
struct OpenAiTranscriptionResponse {
    text: String,
    #[serde(default)]
    language: Option<String>,
    #[serde(default)]
    duration_ms: Option<u64>,
}

#[allow(dead_code)]
fn extension(path: &Path) -> Option<&str> {
    path.extension().and_then(|ext| ext.to_str())
}
