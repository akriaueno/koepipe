use std::path::Path;

use async_trait::async_trait;
use base64::{Engine, engine::general_purpose::STANDARD as BASE64};
use futures_util::{
    SinkExt, StreamExt,
    stream::{SplitSink, SplitStream},
};
use reqwest::multipart::{Form, Part};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::net::{TcpStream, lookup_host};
use tokio::time::{Duration, Instant, timeout};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, client_async_tls,
    tungstenite::{Message, client::IntoClientRequest},
};
use tokio_util::io::ReaderStream;

use crate::core::{
    AudioFile, Config, KoePipeError, Result, StreamingTranscriber, Transcriber, Transcript,
};

pub const REALTIME_WHISPER_MODEL: &str = "gpt-realtime-whisper";

type RealtimeSocket = WebSocketStream<MaybeTlsStream<TcpStream>>;
type RealtimeSocketWriter = SplitSink<RealtimeSocket, Message>;
type RealtimeSocketReader = SplitStream<RealtimeSocket>;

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

    fn uses_realtime_transcription(&self) -> bool {
        self.model == REALTIME_WHISPER_MODEL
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
        if self.uses_realtime_transcription() {
            return Err(realtime_file_transcription_error());
        }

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
        if self.uses_realtime_transcription() {
            let _ = (audio, on_delta);
            return Err(realtime_file_transcription_error());
        }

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

fn realtime_file_transcription_error() -> KoePipeError {
    KoePipeError::Transcription(
        "gpt-realtime-whisper requires a live realtime session; use `koepipe record` or the GUI"
            .to_string(),
    )
}

pub struct RealtimeWhisperClient {
    endpoint: String,
    api_key: String,
    language: String,
}

impl RealtimeWhisperClient {
    pub fn from_config(config: &Config) -> Result<Self> {
        if config.provider.name != "openai-compatible" {
            return Err(KoePipeError::Config(format!(
                "unsupported provider `{}`; expected `openai-compatible`",
                config.provider.name
            )));
        }

        if config.provider.model != REALTIME_WHISPER_MODEL {
            return Err(KoePipeError::Config(format!(
                "Realtime Whisper session requires model `{REALTIME_WHISPER_MODEL}`, got `{}`",
                config.provider.model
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
            endpoint: realtime_endpoint(config.provider.base_url.trim_end_matches('/'))?,
            api_key: api_key.to_string(),
            language: config.general.language.trim().to_string(),
        })
    }

    pub async fn connect(&self) -> Result<(RealtimeWhisperWriter, RealtimeWhisperReader)> {
        let mut request = self
            .endpoint
            .as_str()
            .into_client_request()
            .map_err(|err| KoePipeError::Transcription(err.to_string()))?;
        request.headers_mut().insert(
            "Authorization",
            format!("Bearer {}", self.api_key).parse().map_err(|err| {
                KoePipeError::Transcription(format!("invalid auth header: {err}"))
            })?,
        );
        let (mut socket, _) = connect_realtime_socket(request).await?;

        socket
            .send(Message::Text(
                realtime_session_update(&self.language).to_string().into(),
            ))
            .await
            .map_err(realtime_send_error)?;
        wait_for_realtime_session_update(&mut socket).await?;

        let (writer, reader) = socket.split();
        Ok((
            RealtimeWhisperWriter { writer },
            RealtimeWhisperReader { reader },
        ))
    }
}

async fn connect_realtime_socket(
    request: tokio_tungstenite::tungstenite::handshake::client::Request,
) -> Result<(
    WebSocketStream<MaybeTlsStream<TcpStream>>,
    tokio_tungstenite::tungstenite::handshake::client::Response,
)> {
    let host = request
        .uri()
        .host()
        .ok_or_else(|| KoePipeError::Transcription("realtime URL is missing a host".to_string()))?
        .to_string();
    let port = request
        .uri()
        .port_u16()
        .unwrap_or(if request.uri().scheme_str() == Some("wss") {
            443
        } else {
            80
        });
    let addrs = lookup_host((host.as_str(), port))
        .await
        .map_err(|err| KoePipeError::Transcription(format!("realtime DNS lookup failed: {err}")))?;
    let mut ipv4_addrs = addrs.filter(|addr| addr.is_ipv4()).collect::<Vec<_>>();
    if ipv4_addrs.is_empty() {
        return Err(KoePipeError::Transcription(format!(
            "realtime DNS lookup returned no IPv4 address for {host}"
        )));
    }

    let mut last_error = None;
    for addr in ipv4_addrs.drain(..) {
        match timeout(Duration::from_secs(5), TcpStream::connect(addr)).await {
            Ok(Ok(stream)) => {
                stream.set_nodelay(true).map_err(|err| {
                    KoePipeError::Transcription(format!("failed to configure realtime TCP: {err}"))
                })?;
                return timeout(Duration::from_secs(8), client_async_tls(request, stream))
                    .await
                    .map_err(|_| {
                        KoePipeError::Transcription(
                            "realtime WebSocket handshake timed out".to_string(),
                        )
                    })?
                    .map_err(|err| {
                        KoePipeError::Transcription(format!(
                            "realtime WebSocket handshake failed: {err}"
                        ))
                    });
            }
            Ok(Err(err)) => {
                last_error = Some(format!("{addr}: {err}"));
            }
            Err(_) => {
                last_error = Some(format!("{addr}: TCP connect timed out"));
            }
        }
    }

    Err(KoePipeError::Transcription(format!(
        "realtime IPv4 connect failed{}",
        last_error.map(|err| format!(": {err}")).unwrap_or_default()
    )))
}

pub struct RealtimeWhisperWriter {
    writer: RealtimeSocketWriter,
}

impl RealtimeWhisperWriter {
    pub async fn append_audio(&mut self, pcm: &[u8]) -> Result<()> {
        self.writer
            .send(Message::Text(
                json!({
                    "type": "input_audio_buffer.append",
                    "audio": BASE64.encode(pcm),
                })
                .to_string()
                .into(),
            ))
            .await
            .map_err(realtime_send_error)
    }

    pub async fn commit(&mut self) -> Result<()> {
        self.writer
            .send(Message::Text(
                json!({ "type": "input_audio_buffer.commit" })
                    .to_string()
                    .into(),
            ))
            .await
            .map_err(realtime_send_error)
    }

    pub async fn close(&mut self) -> Result<()> {
        self.writer
            .close()
            .await
            .map_err(|err| KoePipeError::Transcription(format!("realtime close failed: {err}")))
    }
}

pub struct RealtimeWhisperReader {
    reader: RealtimeSocketReader,
}

impl RealtimeWhisperReader {
    pub async fn next_event(&mut self) -> Result<RealtimeWhisperEvent> {
        loop {
            let message = self
                .reader
                .next()
                .await
                .ok_or_else(|| {
                    KoePipeError::Transcription(
                        "realtime transcription socket closed before completion".to_string(),
                    )
                })?
                .map_err(|err| KoePipeError::Transcription(err.to_string()))?;

            let Message::Text(message) = message else {
                continue;
            };
            let event: Value = serde_json::from_str(&message).map_err(|err| {
                KoePipeError::Transcription(format!("invalid realtime event: {err}"))
            })?;
            return Ok(RealtimeWhisperEvent::from_json(event));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeWhisperEvent {
    Delta(String),
    Completed(String),
    Failed(String),
    Error(String),
    Other(String),
}

impl RealtimeWhisperEvent {
    fn from_json(event: Value) -> Self {
        let event_type = realtime_event_type(&event).to_string();
        match event_type.as_str() {
            "conversation.item.input_audio_transcription.delta" => event
                .get("delta")
                .and_then(Value::as_str)
                .map(|delta| Self::Delta(delta.to_string()))
                .unwrap_or(Self::Other(event_type)),
            "conversation.item.input_audio_transcription.completed" => event
                .get("transcript")
                .and_then(Value::as_str)
                .map(|transcript| Self::Completed(transcript.to_string()))
                .unwrap_or(Self::Other(event_type)),
            "conversation.item.input_audio_transcription.failed" => {
                Self::Failed(realtime_event_error_message(&event).to_string())
            }
            "error" => Self::Error(realtime_event_error_message(&event).to_string()),
            _ => Self::Other(event_type),
        }
    }
}

fn realtime_endpoint(base_url: &str) -> Result<String> {
    let Some(rest) = base_url.strip_prefix("https://") else {
        return Err(KoePipeError::Config(format!(
            "Realtime transcription requires an HTTPS OpenAI-compatible base URL, got `{base_url}`"
        )));
    };
    Ok(format!("wss://{rest}/realtime?intent=transcription"))
}

fn realtime_session_update(language: &str) -> Value {
    let mut transcription = json!({
        "model": REALTIME_WHISPER_MODEL,
        "delay": "low",
    });
    if !(language.is_empty() || language == "auto") {
        transcription["language"] = json!(language);
    }

    json!({
        "type": "session.update",
        "session": {
            "type": "transcription",
            "audio": {
                "input": {
                    "format": {
                        "type": "audio/pcm",
                        "rate": 24000
                    },
                    "transcription": transcription,
                    "turn_detection": null
                }
            }
        }
    })
}

async fn wait_for_realtime_session_update(socket: &mut RealtimeSocket) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut seen = Vec::new();
    loop {
        let Some(wait) = deadline.checked_duration_since(Instant::now()) else {
            return Err(KoePipeError::Transcription(format!(
                "realtime session update timed out; last events: {}",
                seen.join(", ")
            )));
        };
        let event = next_realtime_event(socket, wait).await?;
        let event_type = realtime_event_type(&event).to_string();
        remember_realtime_event(&mut seen, &event_type);
        match event_type.as_str() {
            "session.updated" | "transcription_session.updated" => return Ok(()),
            "error" => return Err(realtime_event_error(&event)),
            _ => {}
        }
    }
}

async fn next_realtime_event(socket: &mut RealtimeSocket, wait: Duration) -> Result<Value> {
    loop {
        let message = timeout(wait, socket.next())
            .await
            .map_err(|_| {
                KoePipeError::Transcription(
                    "realtime transcription timed out waiting for server event".to_string(),
                )
            })?
            .ok_or_else(|| {
                KoePipeError::Transcription(
                    "realtime transcription socket closed before completion".to_string(),
                )
            })?
            .map_err(|err| KoePipeError::Transcription(err.to_string()))?;

        let Message::Text(message) = message else {
            continue;
        };
        return serde_json::from_str(&message)
            .map_err(|err| KoePipeError::Transcription(format!("invalid realtime event: {err}")));
    }
}

fn realtime_event_type(event: &Value) -> &str {
    event
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("unknown")
}

fn remember_realtime_event(events: &mut Vec<String>, event_type: &str) {
    events.push(event_type.to_string());
    if events.len() > 10 {
        events.remove(0);
    }
}

fn realtime_event_error(event: &Value) -> KoePipeError {
    KoePipeError::Transcription(realtime_event_error_message(event).to_string())
}

fn realtime_event_error_message(event: &Value) -> &str {
    event
        .get("error")
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("unknown realtime transcription error")
}

fn realtime_send_error(err: tokio_tungstenite::tungstenite::Error) -> KoePipeError {
    KoePipeError::Transcription(format!("realtime send failed: {err}"))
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
    fn builds_realtime_transcription_session_update() {
        let update = realtime_session_update("ja");

        assert_eq!(update["type"], "session.update");
        assert_eq!(update["session"]["type"], "transcription");
        assert_eq!(
            update["session"]["audio"]["input"]["transcription"]["model"],
            REALTIME_WHISPER_MODEL
        );
        assert_eq!(
            update["session"]["audio"]["input"]["transcription"]["language"],
            "ja"
        );
        assert_eq!(
            update["session"]["audio"]["input"]["transcription"]["delay"],
            "low"
        );
        assert_eq!(update["session"]["audio"]["input"]["format"]["rate"], 24000);
        assert!(update["session"]["audio"]["input"]["turn_detection"].is_null());
    }

    #[test]
    fn parses_realtime_transcription_failed_event() {
        let event = RealtimeWhisperEvent::from_json(json!({
            "type": "conversation.item.input_audio_transcription.failed",
            "error": {
                "message": "invalid audio"
            }
        }));

        assert_eq!(
            event,
            RealtimeWhisperEvent::Failed("invalid audio".to_string())
        );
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
