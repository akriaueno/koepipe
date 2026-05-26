use std::{
    env,
    path::PathBuf,
    process::{ExitStatus, Stdio},
};

use async_trait::async_trait;
use tempfile::TempDir;
use tokio::{
    io::AsyncWriteExt,
    process::{Child, Command},
};

use crate::app::{DesktopRuntime, NativeDesktopRuntime, VoiceInputSession};
use crate::core::{ActiveApp, ActiveAppDetector, AutostartManager};
use crate::core::{
    AppStatus, AudioFile, AudioRecorder, Clipboard, Hotkey, HotkeyEvent, HotkeyManager,
    KoePipeError, Notifier, PasteMode, PermissionChecker, PermissionStatus, Result, TextInjector,
};
use crate::provider::OpenAiCompatibleTranscriber;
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
        if command_exists("xdotool") {
            let key = match mode {
                PasteMode::Standard => "ctrl+v".to_string(),
                PasteMode::Terminal => "ctrl+shift+v".to_string(),
                PasteMode::Custom(chord) => chord_to_xdotool(&chord.modifiers, &chord.key),
            };
            return spawn_delayed("xdotool", &["key", "--clearmodifiers", &key]).map(|_| ());
        }

        if command_exists("wtype") {
            let args = match mode {
                PasteMode::Standard => vec!["-M", "ctrl", "v", "-m", "ctrl"],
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
    async fn show_status(&self, status: AppStatus) -> Result<()> {
        let message = format!("{status:?}");
        if command_exists("notify-send") && run_notification("KoePipe", &message).await.is_ok() {
            return Ok(());
        }

        eprintln!("koepipe status: {status:?}");
        Ok(())
    }

    async fn show_error(&self, error: &KoePipeError) -> Result<()> {
        if command_exists("notify-send")
            && run_notification("KoePipe error", &error.to_string())
                .await
                .is_ok()
        {
            return Ok(());
        }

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
    type Session = VoiceInputSession<
        LinuxAudioRecorder,
        OpenAiCompatibleTranscriber,
        LinuxClipboard,
        LinuxPasteInjector,
        LinuxNotifier,
    >;

    async fn permissions(&self) -> Result<PermissionStatus> {
        LinuxPermissionChecker.check().await
    }

    async fn session(&self, config: &crate::core::Config) -> Result<Self::Session> {
        let transcriber = OpenAiCompatibleTranscriber::from_config(&config.provider)?;
        let clipboard = LinuxClipboard::auto()?;
        Ok(VoiceInputSession::new(AppShell::new(
            LinuxAudioRecorder::new(),
            transcriber,
            clipboard,
            LinuxPasteInjector,
            LinuxNotifier,
            config,
        )))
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

async fn run_notification(title: &str, message: &str) -> Result<()> {
    let output = Command::new("notify-send")
        .args([title, message])
        .output()
        .await
        .map_err(|err| KoePipeError::Notification(format!("failed to run `notify-send`: {err}")))?;
    process_result(
        "notify-send",
        output.status,
        output.stderr,
        KoePipeError::Notification,
    )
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
