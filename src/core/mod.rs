pub mod config;
pub mod error;
pub mod service;
pub mod traits;
pub mod types;

pub use config::{
    Config, GeneralConfig, HotkeyConfig, PasteConfig, PlatformConfig, ProviderConfig,
};
pub use error::{KoePipeError, Result};
pub use service::KoePipeService;
pub use traits::{
    ActiveAppDetector, AudioRecorder, AutostartManager, Clipboard, HotkeyManager, Notifier,
    PermissionChecker, Postprocessor, StreamingTranscriber, TextInjector, Transcriber,
};
pub use types::{
    ActiveApp, AppStatus, AudioFile, Hotkey, HotkeyEvent, KeyChord, PasteFallback, PasteMode,
    PermissionStatus, Transcript,
};
