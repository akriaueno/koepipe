use async_trait::async_trait;

use crate::core::{
    ActiveApp, AppStatus, AudioFile, Hotkey, HotkeyEvent, KoePipeError, PasteMode,
    PermissionStatus, Result, Transcript,
};

#[async_trait]
pub trait AudioRecorder: Send {
    async fn start(&mut self) -> Result<()>;
    async fn stop(&mut self) -> Result<AudioFile>;
}

#[async_trait]
pub trait Transcriber: Send + Sync {
    async fn transcribe(&self, audio: &AudioFile) -> Result<Transcript>;
}

#[async_trait]
pub trait StreamingTranscriber: Transcriber {
    async fn transcribe_streaming(
        &self,
        audio: &AudioFile,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript>;
}

pub trait Postprocessor: Send + Sync {
    fn postprocess(&self, transcript: Transcript) -> Result<Transcript>;
}

#[async_trait]
pub trait Clipboard: Send + Sync {
    async fn set_text(&self, text: &str) -> Result<()>;
    async fn get_text(&self) -> Result<String>;
}

#[async_trait]
pub trait TextInjector: Send + Sync {
    async fn paste_at_cursor(&self, mode: PasteMode) -> Result<()>;
}

#[async_trait]
pub trait HotkeyManager: Send {
    async fn register(&mut self, hotkey: Hotkey) -> Result<()>;
    async fn next_event(&mut self) -> Result<HotkeyEvent>;
}

#[async_trait]
pub trait Notifier: Send + Sync {
    async fn show_status(&self, status: AppStatus) -> Result<()>;
    async fn show_error(&self, error: &KoePipeError) -> Result<()>;
}

#[async_trait]
pub trait PermissionChecker: Send + Sync {
    async fn check(&self) -> Result<PermissionStatus>;
}

#[async_trait]
pub trait AutostartManager: Send + Sync {
    async fn enable(&self) -> Result<()>;
    async fn disable(&self) -> Result<()>;
    async fn is_enabled(&self) -> Result<bool>;
}

#[async_trait]
pub trait ActiveAppDetector: Send + Sync {
    async fn active_app(&self) -> Result<Option<ActiveApp>>;
}
