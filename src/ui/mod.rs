use std::time::Duration;

use crate::core::{
    AppStatus, AudioFile, AudioRecorder, Clipboard, Config, KoePipeService, Notifier, PasteMode,
    Result, StreamingTranscriber, TextInjector, Transcriber, Transcript,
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

    pub async fn start_recording(&mut self) -> Result<()> {
        self.service.start_recording().await
    }

    pub async fn stop_recording(&mut self) -> Result<AudioFile> {
        self.service.stop_recording().await
    }

    pub async fn stop_and_insert(&mut self) -> Result<Transcript> {
        self.service.stop_and_insert(self.paste_mode.clone()).await
    }

    pub async fn stop_and_insert_streaming(
        &mut self,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript>
    where
        T: StreamingTranscriber,
    {
        self.service
            .stop_and_insert_streaming(self.paste_mode.clone(), on_delta)
            .await
    }

    pub async fn insert_audio_streaming(
        &mut self,
        audio: &AudioFile,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript>
    where
        T: StreamingTranscriber,
    {
        self.service
            .insert_audio_streaming(audio, self.paste_mode.clone(), on_delta)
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
