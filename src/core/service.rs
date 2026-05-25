use std::time::Duration;

use tokio::time::sleep;

use crate::core::{
    AppStatus, AudioFile, AudioRecorder, Clipboard, KoePipeError, Notifier, PasteFallback,
    PasteMode, Postprocessor, Result, TextInjector, Transcriber, Transcript,
};

pub struct KoePipeService<R, T, P, C, I, N> {
    recorder: R,
    transcriber: T,
    postprocessor: P,
    clipboard: C,
    injector: I,
    notifier: N,
    status: AppStatus,
    paste_fallback: PasteFallback,
}

impl<R, T, P, C, I, N> KoePipeService<R, T, P, C, I, N>
where
    R: AudioRecorder,
    T: Transcriber,
    P: Postprocessor,
    C: Clipboard,
    I: TextInjector,
    N: Notifier,
{
    pub fn new(
        recorder: R,
        transcriber: T,
        postprocessor: P,
        clipboard: C,
        injector: I,
        notifier: N,
        paste_fallback: PasteFallback,
    ) -> Self {
        Self {
            recorder,
            transcriber,
            postprocessor,
            clipboard,
            injector,
            notifier,
            status: AppStatus::Idle,
            paste_fallback,
        }
    }

    pub fn status(&self) -> &AppStatus {
        &self.status
    }

    pub async fn record_for_and_insert(
        &mut self,
        duration: Duration,
        paste_mode: PasteMode,
    ) -> Result<Transcript> {
        self.set_status(AppStatus::Recording).await?;
        self.recorder.start().await.inspect_err(|err| {
            self.status = AppStatus::Error;
            let _ = err;
        })?;

        sleep(duration).await;

        self.set_status(AppStatus::StoppingRecording).await?;
        let audio = match self.recorder.stop().await {
            Ok(audio) => audio,
            Err(err) => {
                self.fail(&err).await?;
                return Err(err);
            }
        };

        self.insert_audio(&audio, paste_mode).await
    }

    pub async fn insert_audio(
        &mut self,
        audio: &AudioFile,
        paste_mode: PasteMode,
    ) -> Result<Transcript> {
        self.set_status(AppStatus::Transcribing).await?;
        let transcript = match self.transcriber.transcribe(audio).await {
            Ok(transcript) => transcript,
            Err(err) => {
                self.fail(&err).await?;
                return Err(err);
            }
        };

        let transcript = match self.postprocessor.postprocess(transcript) {
            Ok(transcript) => transcript,
            Err(err) => {
                self.fail(&err).await?;
                return Err(err);
            }
        };

        self.insert_transcript(transcript, paste_mode).await
    }

    async fn insert_transcript(
        &mut self,
        transcript: Transcript,
        paste_mode: PasteMode,
    ) -> Result<Transcript> {
        self.set_status(AppStatus::CopyingToClipboard).await?;
        if let Err(err) = self.clipboard.set_text(&transcript.text).await {
            self.fail(&err).await?;
            return Err(err);
        }

        self.set_status(AppStatus::Pasting).await?;
        if let Err(err) = self.injector.paste_at_cursor(paste_mode).await {
            match self.paste_fallback {
                PasteFallback::ClipboardOnly => {
                    self.set_status(AppStatus::ClipboardOnly).await?;
                    self.notifier.show_error(&err).await?;
                    return Ok(transcript);
                }
                PasteFallback::Error => {
                    self.fail(&err).await?;
                    return Err(err);
                }
            }
        }

        self.set_status(AppStatus::Inserted).await?;
        Ok(transcript)
    }

    async fn set_status(&mut self, status: AppStatus) -> Result<()> {
        self.status = status.clone();
        self.notifier.show_status(status).await
    }

    async fn fail(&mut self, error: &KoePipeError) -> Result<()> {
        self.set_status(AppStatus::Error).await?;
        self.notifier.show_error(error).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use async_trait::async_trait;

    use super::*;
    use crate::core::{AudioFile, KoePipeError};

    #[derive(Default)]
    struct MockRecorder;

    #[async_trait]
    impl AudioRecorder for MockRecorder {
        async fn start(&mut self) -> Result<()> {
            Ok(())
        }

        async fn stop(&mut self) -> Result<AudioFile> {
            Ok(AudioFile::wav("test.wav"))
        }
    }

    struct MockTranscriber;

    #[async_trait]
    impl Transcriber for MockTranscriber {
        async fn transcribe(&self, _audio: &AudioFile) -> Result<Transcript> {
            Ok(Transcript {
                text: "hello from voice".to_string(),
                language: Some("en".to_string()),
                duration_ms: Some(1200),
                provider: "mock".to_string(),
            })
        }
    }

    struct PlainPostprocessor;

    impl Postprocessor for PlainPostprocessor {
        fn postprocess(&self, transcript: Transcript) -> Result<Transcript> {
            Ok(transcript)
        }
    }

    #[derive(Default)]
    struct MockClipboard {
        text: Arc<Mutex<String>>,
    }

    #[async_trait]
    impl Clipboard for MockClipboard {
        async fn set_text(&self, text: &str) -> Result<()> {
            *self.text.lock().expect("clipboard lock") = text.to_string();
            Ok(())
        }

        async fn get_text(&self) -> Result<String> {
            Ok(self.text.lock().expect("clipboard lock").clone())
        }
    }

    struct MockInjector {
        fail: bool,
        calls: Arc<Mutex<Vec<PasteMode>>>,
    }

    #[async_trait]
    impl TextInjector for MockInjector {
        async fn paste_at_cursor(&self, mode: PasteMode) -> Result<()> {
            self.calls.lock().expect("injector lock").push(mode);
            if self.fail {
                Err(KoePipeError::Paste("paste failed".to_string()))
            } else {
                Ok(())
            }
        }
    }

    #[derive(Default)]
    struct MockNotifier {
        statuses: Arc<Mutex<Vec<AppStatus>>>,
        errors: Arc<Mutex<usize>>,
    }

    #[async_trait]
    impl Notifier for MockNotifier {
        async fn show_status(&self, status: AppStatus) -> Result<()> {
            self.statuses.lock().expect("status lock").push(status);
            Ok(())
        }

        async fn show_error(&self, _error: &KoePipeError) -> Result<()> {
            *self.errors.lock().expect("error lock") += 1;
            Ok(())
        }
    }

    #[tokio::test]
    async fn inserts_transcript_via_clipboard_then_paste_event() {
        let clipboard = MockClipboard::default();
        let clipboard_text = clipboard.text.clone();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let notifier = MockNotifier::default();
        let statuses = notifier.statuses.clone();
        let mut service = KoePipeService::new(
            MockRecorder,
            MockTranscriber,
            PlainPostprocessor,
            clipboard,
            MockInjector {
                fail: false,
                calls: calls.clone(),
            },
            notifier,
            PasteFallback::ClipboardOnly,
        );

        let transcript = service
            .insert_audio(&AudioFile::wav("test.wav"), PasteMode::Terminal)
            .await
            .expect("insert should succeed");

        assert_eq!(transcript.text, "hello from voice");
        assert_eq!(
            clipboard_text.lock().expect("clipboard lock").as_str(),
            "hello from voice"
        );
        assert_eq!(
            calls.lock().expect("injector lock").as_slice(),
            [PasteMode::Terminal]
        );
        assert_eq!(
            statuses.lock().expect("status lock").as_slice(),
            [
                AppStatus::Transcribing,
                AppStatus::CopyingToClipboard,
                AppStatus::Pasting,
                AppStatus::Inserted,
            ]
        );
    }

    #[tokio::test]
    async fn paste_failure_falls_back_to_clipboard_only() {
        let notifier = MockNotifier::default();
        let statuses = notifier.statuses.clone();
        let errors = notifier.errors.clone();
        let mut service = KoePipeService::new(
            MockRecorder,
            MockTranscriber,
            PlainPostprocessor,
            MockClipboard::default(),
            MockInjector {
                fail: true,
                calls: Arc::new(Mutex::new(Vec::new())),
            },
            notifier,
            PasteFallback::ClipboardOnly,
        );

        service
            .insert_audio(&AudioFile::wav("test.wav"), PasteMode::Standard)
            .await
            .expect("clipboard-only fallback should be success");

        assert_eq!(service.status(), &AppStatus::ClipboardOnly);
        assert_eq!(*errors.lock().expect("error lock"), 1);
        assert!(
            statuses
                .lock()
                .expect("status lock")
                .contains(&AppStatus::ClipboardOnly)
        );
    }
}
