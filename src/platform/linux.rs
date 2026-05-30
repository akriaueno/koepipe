use std::{
    env,
    path::PathBuf,
    process::{ExitStatus, Stdio},
    time::{Duration, Instant},
};

use async_trait::async_trait;
use tempfile::TempDir;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel},
    task::JoinHandle,
    time::{sleep, timeout},
};

use crate::app::{DesktopRuntime, NativeDesktopRuntime, VoiceInputSession, VoiceSession};
use crate::core::{ActiveApp, ActiveAppDetector, AutostartManager};
use crate::core::{
    AppStatus, AudioFile, AudioRecorder, Clipboard, Hotkey, HotkeyEvent, HotkeyManager,
    KoePipeError, Notifier, PasteFallback, PasteMode, PermissionChecker, PermissionStatus, Result,
    TextInjector, Transcript,
};
use crate::provider::{
    OpenAiCompatibleTranscriber, REALTIME_WHISPER_MODEL, RealtimeWhisperClient,
    RealtimeWhisperEvent, RealtimeWhisperReader, RealtimeWhisperWriter,
};
use crate::ui::AppShell;

pub struct LinuxAudioRecorder {
    child: Option<Child>,
    temp_dir: Option<TempDir>,
    output_path: Option<std::path::PathBuf>,
}

impl LinuxAudioRecorder {
    pub fn new() -> Self {
        Self {
            child: None,
            temp_dir: None,
            output_path: None,
        }
    }
}

impl Default for LinuxAudioRecorder {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl AudioRecorder for LinuxAudioRecorder {
    async fn start(&mut self) -> Result<()> {
        if self.child.is_some() {
            return Err(KoePipeError::Audio(
                "recording is already running".to_string(),
            ));
        }

        let temp_dir = tempfile::tempdir().map_err(|err| KoePipeError::Audio(err.to_string()))?;
        let output_path = temp_dir.path().join("koepipe-recording.wav");

        let mut candidates = vec![
            (
                "parecord",
                vec![
                    "--file-format=wav",
                    output_path.to_str().unwrap_or_default(),
                ],
            ),
            (
                "arecord",
                vec![
                    "-f",
                    "cd",
                    "-t",
                    "wav",
                    output_path.to_str().unwrap_or_default(),
                ],
            ),
            (
                "ffmpeg",
                vec![
                    "-y",
                    "-f",
                    "pulse",
                    "-i",
                    "default",
                    output_path.to_str().unwrap_or_default(),
                ],
            ),
        ];

        let Some((program, args)) = candidates
            .drain(..)
            .find(|(program, _)| command_exists(program))
        else {
            return Err(KoePipeError::Audio(
                "no Linux recorder command found; install parecord, arecord, or ffmpeg".to_string(),
            ));
        };

        let child = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| KoePipeError::Audio(format!("failed to start `{program}`: {err}")))?;

        self.child = Some(child);
        self.output_path = Some(output_path);
        self.temp_dir = Some(temp_dir);
        Ok(())
    }

    async fn stop(&mut self) -> Result<AudioFile> {
        let mut child = self
            .child
            .take()
            .ok_or_else(|| KoePipeError::Audio("recording is not running".to_string()))?;
        let output_path = self
            .output_path
            .take()
            .ok_or_else(|| KoePipeError::Audio("recording output path is missing".to_string()))?;

        child
            .kill()
            .await
            .map_err(|err| KoePipeError::Audio(format!("failed to stop recorder: {err}")))?;
        let _ = child.wait().await;

        if !output_path.exists() {
            return Err(KoePipeError::Audio(format!(
                "recording command did not create {}",
                output_path.display()
            )));
        }

        Ok(AudioFile::wav(output_path))
    }
}

#[derive(Debug, Clone)]
pub struct LinuxClipboard {
    backend: ClipboardBackend,
}

impl LinuxClipboard {
    pub fn auto() -> Result<Self> {
        let backend = if command_exists("wl-copy") && command_exists("wl-paste") {
            ClipboardBackend::Wayland
        } else if command_exists("xclip") {
            ClipboardBackend::Xclip
        } else if command_exists("xsel") {
            ClipboardBackend::Xsel
        } else {
            return Err(KoePipeError::Clipboard(
                "no clipboard backend found; install wl-clipboard, xclip, or xsel".to_string(),
            ));
        };
        Ok(Self { backend })
    }
}

#[derive(Debug, Clone)]
enum ClipboardBackend {
    Wayland,
    Xclip,
    Xsel,
}

#[async_trait]
impl Clipboard for LinuxClipboard {
    async fn set_text(&self, text: &str) -> Result<()> {
        match self.backend {
            ClipboardBackend::Wayland => write_stdin("wl-copy", &[], text).await,
            ClipboardBackend::Xclip => {
                write_stdin("xclip", &["-selection", "clipboard"], text).await
            }
            ClipboardBackend::Xsel => write_stdin("xsel", &["--clipboard", "--input"], text).await,
        }
    }

    async fn get_text(&self) -> Result<String> {
        match self.backend {
            ClipboardBackend::Wayland => read_stdout("wl-paste", &[]).await,
            ClipboardBackend::Xclip => {
                read_stdout("xclip", &["-selection", "clipboard", "-o"]).await
            }
            ClipboardBackend::Xsel => read_stdout("xsel", &["--clipboard", "--output"]).await,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LinuxPasteInjector;

impl LinuxPasteInjector {
    pub fn is_available() -> bool {
        command_exists("xdotool") || command_exists("wtype")
    }
}

#[async_trait]
impl TextInjector for LinuxPasteInjector {
    async fn paste_at_cursor(&self, mode: PasteMode) -> Result<()> {
        let mode = resolve_paste_mode(mode).await;
        if command_exists("xdotool") {
            let key = match mode {
                PasteMode::Standard => "ctrl+v".to_string(),
                PasteMode::Terminal => "ctrl+shift+v".to_string(),
                PasteMode::Auto => "ctrl+v".to_string(),
                PasteMode::Custom(chord) => chord_to_xdotool(&chord.modifiers, &chord.key),
            };
            return spawn_delayed("xdotool", &["key", "--clearmodifiers", &key]).map(|_| ());
        }

        if command_exists("wtype") {
            let args = match mode {
                PasteMode::Auto | PasteMode::Standard => vec!["-M", "ctrl", "v", "-m", "ctrl"],
                PasteMode::Terminal => {
                    vec![
                        "-M", "ctrl", "-M", "shift", "v", "-m", "shift", "-m", "ctrl",
                    ]
                }
                PasteMode::Custom(_) => {
                    return Err(KoePipeError::Paste(
                        "custom key chords are only supported through xdotool on Linux".to_string(),
                    ));
                }
            };
            return spawn_delayed("wtype", &args).map(|_| ());
        }

        Err(KoePipeError::Paste(
            "no paste injector found; install xdotool or wtype".to_string(),
        ))
    }
}

async fn resolve_paste_mode(mode: PasteMode) -> PasteMode {
    match mode {
        PasteMode::Auto if active_window_is_terminal().await => PasteMode::Terminal,
        PasteMode::Auto => PasteMode::Standard,
        mode => mode,
    }
}

async fn active_window_is_terminal() -> bool {
    if !command_exists("xdotool") {
        return false;
    }

    let output = Command::new("xdotool")
        .args(["getactivewindow", "getwindowclassname"])
        .output()
        .await;
    let Ok(output) = output else {
        return false;
    };
    if !output.status.success() {
        return false;
    }

    let class = String::from_utf8_lossy(&output.stdout);
    is_terminal_class_name(&class)
}

fn is_terminal_class_name(class: &str) -> bool {
    let class = class.to_lowercase();
    [
        "alacritty",
        "foot",
        "ghostty",
        "gnome-terminal",
        "kgx",
        "kitty",
        "konsole",
        "rio",
        "st",
        "terminator",
        "tilix",
        "urxvt",
        "wezterm",
        "xfce4-terminal",
        "xterm",
    ]
    .iter()
    .any(|terminal| class.contains(terminal))
}

#[derive(Debug, Clone, Default)]
pub struct LinuxPermissionChecker;

#[async_trait]
impl PermissionChecker for LinuxPermissionChecker {
    async fn check(&self) -> Result<PermissionStatus> {
        let clipboard = (command_exists("wl-copy") && command_exists("wl-paste"))
            || command_exists("xclip")
            || command_exists("xsel");
        let paste_injection = LinuxPasteInjector::is_available();
        let microphone =
            command_exists("parecord") || command_exists("arecord") || command_exists("ffmpeg");
        let hotkey = true;

        let mut missing = Vec::new();
        if !microphone {
            missing.push("audio recorder command: parecord, arecord, or ffmpeg".to_string());
        }
        if !clipboard {
            missing.push("clipboard command: wl-copy/wl-paste, xclip, or xsel".to_string());
        }
        if !paste_injection {
            missing.push("paste injector command: xdotool on X11 or wtype on Wayland".to_string());
        }
        Ok(PermissionStatus {
            microphone,
            clipboard,
            paste_injection,
            hotkey,
            missing,
        })
    }
}

#[derive(Debug, Clone)]
pub struct LinuxHotkeyManager {
    executable: PathBuf,
    data_home: PathBuf,
}

impl LinuxHotkeyManager {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            data_home: data_home(),
        }
    }

    fn desktop_file_path(&self) -> PathBuf {
        self.data_home
            .join("applications")
            .join("koepipe-record.desktop")
    }

    fn desktop_file(&self, hotkey: &Hotkey) -> String {
        let shortcut = format!("{}+{}", hotkey.chord.modifiers.join("+"), hotkey.chord.key);
        format!(
            "[Desktop Entry]\nType=Application\nName=KoePipe Record\nComment=Bind this launcher to {shortcut} in your desktop keyboard settings\nExec={} record\nTerminal=false\n",
            self.executable.display()
        )
    }
}

impl Default for LinuxHotkeyManager {
    fn default() -> Self {
        let executable = env::current_exe().unwrap_or_else(|_| PathBuf::from("koepipe"));
        Self::new(executable)
    }
}

#[async_trait]
impl HotkeyManager for LinuxHotkeyManager {
    async fn register(&mut self, hotkey: Hotkey) -> Result<()> {
        let path = self.desktop_file_path();
        let parent = path
            .parent()
            .ok_or_else(|| KoePipeError::Hotkey("invalid launcher path".to_string()))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| KoePipeError::io(parent, err))?;
        tokio::fs::write(&path, self.desktop_file(&hotkey))
            .await
            .map_err(|err| KoePipeError::io(&path, err))?;
        Ok(())
    }

    async fn next_event(&mut self) -> Result<HotkeyEvent> {
        Err(KoePipeError::Unsupported(
            "desktop-managed Linux hotkeys launch `koepipe record`; they do not produce in-process events"
                .to_string(),
        ))
    }
}

#[derive(Debug, Clone, Default)]
pub struct LinuxNotifier;

#[async_trait]
impl Notifier for LinuxNotifier {
    async fn show_status(&self, _status: AppStatus) -> Result<()> {
        Ok(())
    }

    async fn show_error(&self, error: &KoePipeError) -> Result<()> {
        eprintln!("koepipe error: {error}");
        Ok(())
    }
}

pub type ConsoleNotifier = LinuxNotifier;

#[derive(Debug, Clone)]
pub struct LinuxAutostartManager {
    executable: PathBuf,
    config_home: PathBuf,
}

impl LinuxAutostartManager {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            config_home: config_home(),
        }
    }

    fn desktop_file_path(&self) -> PathBuf {
        self.config_home.join("autostart").join("koepipe.desktop")
    }

    fn desktop_file(&self) -> String {
        format!(
            "[Desktop Entry]\nType=Application\nName=KoePipe\nExec={} record\nX-GNOME-Autostart-enabled=true\n",
            self.executable.display()
        )
    }
}

#[async_trait]
impl AutostartManager for LinuxAutostartManager {
    async fn enable(&self) -> Result<()> {
        let path = self.desktop_file_path();
        let parent = path
            .parent()
            .ok_or_else(|| KoePipeError::Autostart("invalid autostart path".to_string()))?;
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|err| KoePipeError::io(parent, err))?;
        tokio::fs::write(&path, self.desktop_file())
            .await
            .map_err(|err| KoePipeError::io(&path, err))?;
        Ok(())
    }

    async fn disable(&self) -> Result<()> {
        let path = self.desktop_file_path();
        match tokio::fs::remove_file(&path).await {
            Ok(()) => Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(err) => Err(KoePipeError::io(path, err)),
        }
    }

    async fn is_enabled(&self) -> Result<bool> {
        Ok(tokio::fs::try_exists(self.desktop_file_path())
            .await
            .map_err(|err| KoePipeError::Autostart(err.to_string()))?)
    }
}

#[derive(Debug, Clone, Default)]
pub struct LinuxActiveAppDetector;

#[async_trait]
impl ActiveAppDetector for LinuxActiveAppDetector {
    async fn active_app(&self) -> Result<Option<ActiveApp>> {
        if command_exists("xdotool") {
            let window_id = read_stdout("xdotool", &["getactivewindow"])
                .await
                .map_err(|err| KoePipeError::ActiveApp(err.to_string()))?
                .trim()
                .to_string();
            let name = read_stdout("xdotool", &["getwindowname", &window_id])
                .await
                .map_err(|err| KoePipeError::ActiveApp(err.to_string()))?
                .trim()
                .to_string();
            return Ok(Some(ActiveApp {
                id: Some(window_id),
                name,
            }));
        }

        Ok(None)
    }
}

#[async_trait]
impl DesktopRuntime for NativeDesktopRuntime {
    type Session = LinuxVoiceSession;

    async fn permissions(&self) -> Result<PermissionStatus> {
        LinuxPermissionChecker.check().await
    }

    async fn session(&self, config: &crate::core::Config) -> Result<Self::Session> {
        let clipboard = LinuxClipboard::auto()?;
        if config.provider.model == REALTIME_WHISPER_MODEL {
            return Ok(LinuxVoiceSession::Realtime(
                RealtimeWhisperVoiceSession::new(config.clone(), clipboard),
            ));
        }

        let transcriber = OpenAiCompatibleTranscriber::from_config(config)?;
        Ok(LinuxVoiceSession::File(VoiceInputSession::new(
            AppShell::new(
                LinuxAudioRecorder::new(),
                transcriber,
                clipboard,
                LinuxPasteInjector,
                LinuxNotifier,
                config,
            ),
        )))
    }
}

type LinuxFileVoiceSession = VoiceInputSession<
    LinuxAudioRecorder,
    OpenAiCompatibleTranscriber,
    LinuxClipboard,
    LinuxPasteInjector,
    LinuxNotifier,
>;

pub enum LinuxVoiceSession {
    File(LinuxFileVoiceSession),
    Realtime(RealtimeWhisperVoiceSession),
}

#[async_trait]
impl VoiceSession for LinuxVoiceSession {
    async fn prepare(&mut self) -> Result<()> {
        match self {
            Self::File(session) => session.prepare().await,
            Self::Realtime(session) => session.prepare().await,
        }
    }

    async fn record_for(&mut self, duration: Duration) -> Result<Transcript> {
        match self {
            Self::File(session) => session.record_for(duration).await,
            Self::Realtime(session) => session.record_for(duration).await,
        }
    }

    async fn start_recording(&mut self) -> Result<()> {
        match self {
            Self::File(session) => session.start_recording().await,
            Self::Realtime(session) => session.start_recording().await,
        }
    }

    async fn stop_and_insert_streaming(
        &mut self,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript> {
        match self {
            Self::File(session) => session.stop_and_insert_streaming(on_delta).await,
            Self::Realtime(session) => session.stop_and_insert_streaming(on_delta).await,
        }
    }

    fn status(&self) -> &AppStatus {
        match self {
            Self::File(session) => session.status(),
            Self::Realtime(session) => session.status(),
        }
    }
}

pub struct RealtimeWhisperVoiceSession {
    config: crate::core::Config,
    clipboard: LinuxClipboard,
    injector: LinuxPasteInjector,
    notifier: LinuxNotifier,
    status: AppStatus,
    recorder: Option<RealtimeRecorderHandle>,
    preconnected: Option<RealtimeWhisperConnection>,
}

impl RealtimeWhisperVoiceSession {
    fn new(config: crate::core::Config, clipboard: LinuxClipboard) -> Self {
        Self {
            config,
            clipboard,
            injector: LinuxPasteInjector,
            notifier: LinuxNotifier,
            status: AppStatus::Idle,
            recorder: None,
            preconnected: None,
        }
    }

    async fn set_status(&mut self, status: AppStatus) -> Result<()> {
        self.status = status.clone();
        self.notifier.show_status(status).await
    }

    async fn fail(&mut self, error: &KoePipeError) -> Result<()> {
        self.set_status(AppStatus::Error).await?;
        self.notifier.show_error(error).await
    }

    async fn insert_transcript(&mut self, transcript: Transcript) -> Result<Transcript> {
        self.set_status(AppStatus::CopyingToClipboard).await?;
        if let Err(err) = self.clipboard.set_text(&transcript.text).await {
            self.fail(&err).await?;
            return Err(err);
        }

        self.set_status(AppStatus::Pasting).await?;
        if let Err(err) = self
            .injector
            .paste_at_cursor(self.config.paste.paste_mode())
            .await
        {
            match self.config.paste.fallback() {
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
}

#[async_trait]
impl VoiceSession for RealtimeWhisperVoiceSession {
    async fn prepare(&mut self) -> Result<()> {
        if self.preconnected.is_some() || self.recorder.is_some() {
            return Ok(());
        }

        self.preconnected = Some(RealtimeWhisperConnection::connect(&self.config).await?);
        Ok(())
    }

    async fn record_for(&mut self, duration: Duration) -> Result<Transcript> {
        self.start_recording().await?;
        sleep(duration).await;
        let mut ignore_delta = |_delta: &str| {};
        self.stop_and_insert_streaming(&mut ignore_delta).await
    }

    async fn start_recording(&mut self) -> Result<()> {
        if self.recorder.is_some() {
            return Err(KoePipeError::Audio(
                "recording is already running".to_string(),
            ));
        }

        self.set_status(AppStatus::Recording).await?;
        match RealtimeRecorderHandle::start(&self.config, self.preconnected.take()).await {
            Ok(recorder) => {
                self.recorder = Some(recorder);
                Ok(())
            }
            Err(err) => {
                self.fail(&err).await?;
                Err(err)
            }
        }
    }

    async fn stop_and_insert_streaming(
        &mut self,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript> {
        let recorder = self
            .recorder
            .take()
            .ok_or_else(|| KoePipeError::Audio("recording is not running".to_string()))?;

        self.set_status(AppStatus::StoppingRecording).await?;
        self.set_status(AppStatus::Transcribing).await?;
        let mut transcript = match recorder.stop_and_finish(&self.config, on_delta).await {
            Ok(transcript) => transcript,
            Err(err) => {
                self.fail(&err).await?;
                return Err(err);
            }
        };
        transcript.text = transcript.text.trim().to_string();
        self.insert_transcript(transcript).await
    }

    fn status(&self) -> &AppStatus {
        &self.status
    }
}

struct RealtimeRecorderHandle {
    command_tx: UnboundedSender<RealtimeCommand>,
    output_rx: UnboundedReceiver<RealtimeOutput>,
    join: JoinHandle<Result<()>>,
    started_at: Instant,
}

struct RealtimeWhisperConnection {
    writer: RealtimeWhisperWriter,
    reader: RealtimeWhisperReader,
}

impl RealtimeWhisperConnection {
    async fn connect(config: &crate::core::Config) -> Result<Self> {
        let client = RealtimeWhisperClient::from_config(config)?;
        let (writer, reader) = client.connect().await?;
        Ok(Self { writer, reader })
    }
}

impl RealtimeRecorderHandle {
    async fn start(
        config: &crate::core::Config,
        preconnected: Option<RealtimeWhisperConnection>,
    ) -> Result<Self> {
        if !command_exists("ffmpeg") {
            return Err(KoePipeError::Audio(
                "gpt-realtime-whisper requires ffmpeg for live 24 kHz PCM capture".to_string(),
            ));
        }

        let mut child = Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "pulse",
                "-i",
                "default",
                "-f",
                "s16le",
                "-acodec",
                "pcm_s16le",
                "-ac",
                "1",
                "-ar",
                "24000",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| KoePipeError::Audio(format!("failed to start `ffmpeg`: {err}")))?;

        sleep(Duration::from_millis(150)).await;
        if let Some(status) = child
            .try_wait()
            .map_err(|err| KoePipeError::Audio(format!("failed to inspect ffmpeg: {err}")))?
        {
            let mut stderr = String::new();
            if let Some(mut stream) = child.stderr.take() {
                let _ = stream.read_to_string(&mut stderr).await;
            }
            return Err(KoePipeError::Audio(format!(
                "ffmpeg exited before recording started with status {status}: {}",
                stderr.trim()
            )));
        }

        let Some(stdout) = child.stdout.take() else {
            let _ = child.kill().await;
            return Err(KoePipeError::Audio(
                "failed to capture ffmpeg stdout".to_string(),
            ));
        };

        let connection = match preconnected {
            Some(connection) => connection,
            None => match RealtimeWhisperConnection::connect(config).await {
                Ok(connection) => connection,
                Err(err) => {
                    let _ = child.kill().await;
                    return Err(err);
                }
            },
        };
        let RealtimeWhisperConnection { writer, reader } = connection;

        let (command_tx, command_rx) = unbounded_channel();
        let (output_tx, output_rx) = unbounded_channel();
        let join = tokio::spawn(realtime_recorder_worker(
            child, stdout, writer, reader, command_rx, output_tx,
        ));

        Ok(Self {
            command_tx,
            output_rx,
            join,
            started_at: Instant::now(),
        })
    }

    async fn stop_and_finish(
        mut self,
        config: &crate::core::Config,
        on_delta: &mut (dyn for<'a> FnMut(&'a str) + Send),
    ) -> Result<Transcript> {
        let _ = self.command_tx.send(RealtimeCommand::Stop);
        let finish_timeout = realtime_finish_timeout(self.started_at.elapsed());
        let mut text = String::new();

        loop {
            match timeout(finish_timeout, self.output_rx.recv()).await {
                Ok(Some(RealtimeOutput::Delta(delta))) => {
                    text.push_str(&delta);
                    on_delta(&delta);
                }
                Ok(Some(RealtimeOutput::Completed(transcript))) => {
                    let _ = self.join.await;
                    return Ok(Transcript {
                        text: transcript,
                        language: transcript_language(config),
                        duration_ms: None,
                        provider: "openai-compatible".to_string(),
                    });
                }
                Ok(Some(RealtimeOutput::Error(error))) => {
                    self.join.abort();
                    return Err(KoePipeError::Transcription(error));
                }
                Ok(None) => {
                    return match self.join.await {
                        Ok(Ok(())) if !text.is_empty() => Ok(Transcript {
                            text,
                            language: transcript_language(config),
                            duration_ms: None,
                            provider: "openai-compatible".to_string(),
                        }),
                        Ok(Ok(())) => Err(KoePipeError::Transcription(
                            "realtime transcription ended without transcript".to_string(),
                        )),
                        Ok(Err(err)) => Err(err),
                        Err(err) => Err(KoePipeError::Transcription(format!(
                            "realtime worker failed: {err}"
                        ))),
                    };
                }
                Err(_) => {
                    self.join.abort();
                    return Err(KoePipeError::Transcription(
                        "realtime transcription timed out waiting for completion".to_string(),
                    ));
                }
            }
        }
    }
}

enum RealtimeCommand {
    Stop,
}

enum RealtimeOutput {
    Delta(String),
    Completed(String),
    Error(String),
}

async fn realtime_recorder_worker(
    mut child: Child,
    mut stdout: tokio::process::ChildStdout,
    mut writer: crate::provider::openai::RealtimeWhisperWriter,
    mut reader: crate::provider::openai::RealtimeWhisperReader,
    mut command_rx: UnboundedReceiver<RealtimeCommand>,
    output_tx: UnboundedSender<RealtimeOutput>,
) -> Result<()> {
    let mut buffer = vec![0_u8; 4_800];
    let mut stopping = false;

    loop {
        tokio::select! {
            command = command_rx.recv(), if !stopping => {
                if matches!(command, Some(RealtimeCommand::Stop) | None) {
                    stopping = true;
                    stop_child_and_commit(&mut child, &mut stdout, &mut writer).await?;
                }
            }
            read = stdout.read(&mut buffer), if !stopping => {
                let read = read.map_err(|err| {
                    KoePipeError::Audio(format!("failed to read live PCM from ffmpeg: {err}"))
                })?;
                if read == 0 {
                    stopping = true;
                    writer.commit().await?;
                    let _ = child.wait().await;
                } else {
                    writer.append_audio(&buffer[..read]).await?;
                }
            }
            event = reader.next_event() => {
                match event {
                    Ok(RealtimeWhisperEvent::Delta(delta)) => {
                        let _ = output_tx.send(RealtimeOutput::Delta(delta));
                    }
                    Ok(RealtimeWhisperEvent::Completed(transcript)) => {
                        let _ = output_tx.send(RealtimeOutput::Completed(transcript));
                        let _ = writer.close().await;
                        return Ok(());
                    }
                    Ok(RealtimeWhisperEvent::Failed(error)) => {
                        let _ = output_tx.send(RealtimeOutput::Error(error.clone()));
                        return Err(KoePipeError::Transcription(error));
                    }
                    Ok(RealtimeWhisperEvent::Error(error)) => {
                        let _ = output_tx.send(RealtimeOutput::Error(error.clone()));
                        return Err(KoePipeError::Transcription(error));
                    }
                    Ok(RealtimeWhisperEvent::Other(_)) => {}
                    Err(err) => {
                        let _ = output_tx.send(RealtimeOutput::Error(err.to_string()));
                        return Err(err);
                    }
                }
            }
        }
    }
}

async fn stop_child_and_commit(
    child: &mut Child,
    stdout: &mut tokio::process::ChildStdout,
    writer: &mut crate::provider::openai::RealtimeWhisperWriter,
) -> Result<()> {
    let _ = child.start_kill();

    let mut buffer = vec![0_u8; 4_800];
    loop {
        match timeout(Duration::from_millis(300), stdout.read(&mut buffer)).await {
            Ok(Ok(0)) => break,
            Ok(Ok(read)) => writer.append_audio(&buffer[..read]).await?,
            Ok(Err(err)) => {
                return Err(KoePipeError::Audio(format!(
                    "failed to drain live PCM from ffmpeg: {err}"
                )));
            }
            Err(_) => break,
        }
    }

    let _ = child.wait().await;
    writer.commit().await
}

fn realtime_finish_timeout(recording_duration: Duration) -> Duration {
    Duration::from_secs(30 + recording_duration.as_secs().saturating_mul(2))
}

fn transcript_language(config: &crate::core::Config) -> Option<String> {
    let language = config.general.language.trim();
    if language.is_empty() || language == "auto" {
        None
    } else {
        Some(language.to_string())
    }
}

async fn write_stdin(program: &str, args: &[&str], text: &str) -> Result<()> {
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| KoePipeError::Clipboard(format!("failed to start `{program}`: {err}")))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).await.map_err(|err| {
            KoePipeError::Clipboard(format!("failed to write to `{program}`: {err}"))
        })?;
    }

    let output = child
        .wait_with_output()
        .await
        .map_err(|err| KoePipeError::Clipboard(format!("failed to wait for `{program}`: {err}")))?;
    process_result(
        program,
        output.status,
        output.stderr,
        KoePipeError::Clipboard,
    )
}

async fn read_stdout(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program)
        .args(args)
        .output()
        .await
        .map_err(|err| KoePipeError::Clipboard(format!("failed to run `{program}`: {err}")))?;
    process_result(
        program,
        output.status,
        output.stderr,
        KoePipeError::Clipboard,
    )?;
    String::from_utf8(output.stdout)
        .map_err(|err| KoePipeError::Clipboard(format!("clipboard text is not UTF-8: {err}")))
}

fn spawn_delayed(program: &str, args: &[&str]) -> Result<()> {
    Command::new("sh")
        .arg("-c")
        .arg("sleep 0.20; exec \"$@\"")
        .arg("koepipe-delayed-paste")
        .arg(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| KoePipeError::Paste(format!("failed to schedule `{program}`: {err}")))?;
    Ok(())
}

fn process_result(
    program: &str,
    status: ExitStatus,
    stderr: Vec<u8>,
    map_error: fn(String) -> KoePipeError,
) -> Result<()> {
    if status.success() {
        return Ok(());
    }

    let stderr = String::from_utf8_lossy(&stderr).trim().to_string();
    Err(map_error(format!(
        "`{program}` failed with status {status}: {stderr}"
    )))
}

fn command_exists(program: &str) -> bool {
    std::env::var_os("PATH")
        .and_then(|paths| {
            std::env::split_paths(&paths)
                .map(|path| path.join(program))
                .find(|path| path.is_file())
        })
        .is_some()
}

fn config_home() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
}

fn data_home() -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from(".local/share"))
}

fn chord_to_xdotool(modifiers: &[String], key: &str) -> String {
    let mut parts = modifiers.iter().map(String::as_str).collect::<Vec<_>>();
    parts.push(key);
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_common_terminal_window_classes() {
        assert!(is_terminal_class_name("Alacritty"));
        assert!(is_terminal_class_name("org.wezfurlong.wezterm"));
        assert!(is_terminal_class_name("gnome-terminal-server"));
        assert!(!is_terminal_class_name("Google-chrome"));
        assert!(!is_terminal_class_name("Code"));
    }
}
