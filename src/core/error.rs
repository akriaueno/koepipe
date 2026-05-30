use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum KoePipeError {
    #[error("audio recorder error: {0}")]
    Audio(String),

    #[error("transcription error: {0}")]
    Transcription(String),

    #[error("clipboard error: {0}")]
    Clipboard(String),

    #[error("paste injection error: {0}")]
    Paste(String),

    #[error("hotkey error: {0}")]
    Hotkey(String),

    #[error("permission error: {0}")]
    Permission(String),

    #[error("notification error: {0}")]
    Notification(String),

    #[error("configuration error: {0}")]
    Config(String),

    #[error("settings error: {0}")]
    Settings(String),

    #[error("autostart error: {0}")]
    Autostart(String),

    #[error("active app detection error: {0}")]
    ActiveApp(String),

    #[error("I/O error at {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("process `{program}` failed with status {status}: {stderr}")]
    Process {
        program: String,
        status: String,
        stderr: String,
    },

    #[error("unsupported platform feature: {0}")]
    Unsupported(String),
}

pub type Result<T> = std::result::Result<T, KoePipeError>;

impl KoePipeError {
    pub fn io(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            source,
        }
    }
}
