use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFile {
    pub path: PathBuf,
    pub mime_type: String,
}

impl AudioFile {
    pub fn wav(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            mime_type: "audio/wav".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Transcript {
    pub text: String,
    pub language: Option<String>,
    pub duration_ms: Option<u64>,
    pub provider: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveApp {
    pub id: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppStatus {
    Idle,
    Recording,
    StoppingRecording,
    Transcribing,
    CopyingToClipboard,
    Pasting,
    Inserted,
    ClipboardOnly,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PasteMode {
    Auto,
    Standard,
    Terminal,
    Custom(KeyChord),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyChord {
    pub modifiers: Vec<String>,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hotkey {
    pub chord: KeyChord,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HotkeyEvent {
    Pressed(Hotkey),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionStatus {
    pub microphone: bool,
    pub clipboard: bool,
    pub paste_injection: bool,
    pub hotkey: bool,
    pub missing: Vec<String>,
}

impl PermissionStatus {
    pub fn allowed() -> Self {
        Self {
            microphone: true,
            clipboard: true,
            paste_injection: true,
            hotkey: true,
            missing: Vec::new(),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.microphone && self.clipboard && self.paste_injection && self.hotkey
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasteFallback {
    ClipboardOnly,
    Error,
}
