use std::time::Duration;

use crate::core::{
    AppStatus, AudioRecorder, Clipboard, Config, KoePipeService, Notifier, PasteMode, Result,
    TextInjector, Transcriber, Transcript,
};

pub struct AppShell<R, T, C, I, N> {
    service: KoePipeService<R, T, ProfilePostprocessor, C, I, N>,
    paste_mode: PasteMode,
}

impl<R, T, C, I, N> AppShell<R, T, C, I, N>
where
    R: AudioRecorder,
    T: Transcriber,
    C: Clipboard,
    I: TextInjector,
    N: Notifier,
{
    pub fn new(
        recorder: R,
        transcriber: T,
        clipboard: C,
        injector: I,
        notifier: N,
        config: &Config,
    ) -> Self {
        Self {
            service: KoePipeService::new(
                recorder,
                transcriber,
                ProfilePostprocessor::new("plain"),
                clipboard,
                injector,
                notifier,
                config.paste.fallback(),
            ),
            paste_mode: config.paste.paste_mode(),
        }
    }

    pub async fn record_for(&mut self, duration: Duration) -> Result<Transcript> {
        self.service
            .record_for_and_insert(duration, self.paste_mode.clone())
            .await
    }

    pub fn status(&self) -> &AppStatus {
        self.service.status()
    }
}

pub struct ProfilePostprocessor {
    mode: String,
}

impl ProfilePostprocessor {
    pub fn new(mode: impl Into<String>) -> Self {
        Self { mode: mode.into() }
    }
}

impl crate::core::Postprocessor for ProfilePostprocessor {
    fn postprocess(&self, mut transcript: Transcript) -> Result<Transcript> {
        match self.mode.as_str() {
            "plain" => {
                transcript.text = transcript.text.trim().to_string();
                Ok(transcript)
            }
            "prompt" => {
                transcript.text = transcript.text.trim().to_string();
                Ok(transcript)
            }
            mode => Err(crate::core::KoePipeError::Config(format!(
                "unsupported postprocess mode `{mode}`"
            ))),
        }
    }
}
