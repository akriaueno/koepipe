use std::time::Duration;

use crate::{
    core::{
        AppStatus, Config, PermissionStatus, Result, StreamingTranscriber, Transcriber, Transcript,
    },
    provider::OpenAiCompatibleTranscriber,
    ui::AppShell,
};
use async_trait::async_trait;

pub struct VoiceInputSession<R, T, C, I, N> {
    shell: AppShell<R, T, C, I, N>,
}

impl<R, T, C, I, N> VoiceInputSession<R, T, C, I, N>
where
    R: crate::core::AudioRecorder,
    T: Transcriber,
    C: crate::core::Clipboard,
    I: crate::core::TextInjector,
    N: crate::core::Notifier,
{
    pub fn new(shell: AppShell<R, T, C, I, N>) -> Self {
        Self { shell }
    }

    pub async fn record_for(&mut self, duration: Duration) -> Result<Transcript> {
        self.shell.record_for(duration).await
    }

    pub async fn start_recording(&mut self) -> Result<()> {
        self.shell.start_recording().await
    }

    pub async fn stop_and_insert_streaming(
        &mut self,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript>
    where
        T: StreamingTranscriber,
    {
        self.shell.stop_and_insert_streaming(on_delta).await
    }

    pub fn status(&self) -> &AppStatus {
        self.shell.status()
    }
}

#[async_trait]
pub trait DesktopRuntime: Send + Sync {
    type Session: VoiceSession;

    async fn permissions(&self) -> Result<PermissionStatus>;

    async fn session(&self, config: &Config) -> Result<Self::Session>;
}

#[async_trait]
pub trait VoiceSession: Send {
    async fn prepare(&mut self) -> Result<()> {
        Ok(())
    }

    async fn record_for(&mut self, duration: Duration) -> Result<Transcript>;

    async fn start_recording(&mut self) -> Result<()>;

    async fn stop_and_insert_streaming(
        &mut self,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript>;

    fn status(&self) -> &AppStatus;
}

#[async_trait]
impl<R, T, C, I, N> VoiceSession for VoiceInputSession<R, T, C, I, N>
where
    R: crate::core::AudioRecorder + 'static,
    T: StreamingTranscriber + 'static,
    C: crate::core::Clipboard + 'static,
    I: crate::core::TextInjector + 'static,
    N: crate::core::Notifier + 'static,
{
    async fn prepare(&mut self) -> Result<()> {
        Ok(())
    }

    async fn record_for(&mut self, duration: Duration) -> Result<Transcript> {
        VoiceInputSession::record_for(self, duration).await
    }

    async fn start_recording(&mut self) -> Result<()> {
        VoiceInputSession::start_recording(self).await
    }

    async fn stop_and_insert_streaming(
        &mut self,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript> {
        VoiceInputSession::stop_and_insert_streaming(self, on_delta).await
    }

    fn status(&self) -> &AppStatus {
        VoiceInputSession::status(self)
    }
}

#[derive(Debug, Clone, Default)]
pub struct NativeDesktopRuntime;

#[cfg(not(target_os = "linux"))]
#[async_trait]
impl DesktopRuntime for NativeDesktopRuntime {
    type Session = UnsupportedVoiceSession;

    async fn permissions(&self) -> Result<PermissionStatus> {
        Err(crate::core::KoePipeError::Unsupported(
            "this platform does not have a native KoePipe runtime yet".to_string(),
        ))
    }

    async fn session(&self, _config: &Config) -> Result<Self::Session> {
        Err(crate::core::KoePipeError::Unsupported(
            "this platform does not have a native KoePipe runtime yet".to_string(),
        ))
    }
}

pub struct UnsupportedVoiceSession;

#[async_trait]
impl VoiceSession for UnsupportedVoiceSession {
    async fn prepare(&mut self) -> Result<()> {
        Err(crate::core::KoePipeError::Unsupported(
            "this platform does not have a native KoePipe runtime yet".to_string(),
        ))
    }

    async fn record_for(&mut self, _duration: Duration) -> Result<Transcript> {
        Err(crate::core::KoePipeError::Unsupported(
            "this platform does not have a native KoePipe runtime yet".to_string(),
        ))
    }

    async fn start_recording(&mut self) -> Result<()> {
        Err(crate::core::KoePipeError::Unsupported(
            "this platform does not have a native KoePipe runtime yet".to_string(),
        ))
    }

    async fn stop_and_insert_streaming(
        &mut self,
        _on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript> {
        Err(crate::core::KoePipeError::Unsupported(
            "this platform does not have a native KoePipe runtime yet".to_string(),
        ))
    }

    fn status(&self) -> &AppStatus {
        &AppStatus::Error
    }
}

pub fn transcriber_from_config(config: &Config) -> Result<OpenAiCompatibleTranscriber> {
    OpenAiCompatibleTranscriber::from_config(config)
}

pub fn report_record_result(status: &AppStatus, transcript: &Transcript) -> String {
    match status {
        AppStatus::Inserted => format!(
            "inserted transcript from {} ({} chars)",
            transcript.provider,
            transcript.text.chars().count()
        ),
        AppStatus::ClipboardOnly => format!(
            "copied transcript from {} to clipboard; paste injection failed ({} chars)",
            transcript.provider,
            transcript.text.chars().count()
        ),
        status => format!(
            "finished with status {status:?} from {} ({} chars)",
            transcript.provider,
            transcript.text.chars().count()
        ),
    }
}
