use std::{collections::BTreeMap, path::Path};

use serde::Deserialize;

use crate::core::{KoePipeError, PasteFallback, PasteMode, Result};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub general: GeneralConfig,
    #[serde(default)]
    pub hotkey: HotkeyConfig,
    pub provider: ProviderConfig,
    #[serde(default)]
    pub paste: PasteConfig,
    #[serde(default)]
    pub profiles: BTreeMap<String, ProfileConfig>,
    #[serde(default)]
    pub platform: PlatformConfig,
}

impl Config {
    pub async fn load(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let text = tokio::fs::read_to_string(path)
            .await
            .map_err(|source| KoePipeError::io(path, source))?;
        toml::from_str(&text).map_err(|err| KoePipeError::Config(err.to_string()))
    }

    pub fn with_provider_api_key(mut self, api_key: impl Into<String>) -> Self {
        self.provider.api_key = Some(api_key.into());
        self
    }

    pub fn with_language(mut self, language: impl Into<String>) -> Self {
        self.general.language = language.into();
        self
    }

    pub fn with_provider_model(mut self, model: impl Into<String>) -> Self {
        self.provider.model = model.into();
        self
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct GeneralConfig {
    #[serde(default = "default_language")]
    pub language: String,
    #[serde(default = "default_true")]
    pub show_overlay: bool,
    #[serde(default = "default_true")]
    pub copy_to_clipboard: bool,
    #[serde(default = "default_true")]
    pub paste_after_transcribe: bool,
}

impl Default for GeneralConfig {
    fn default() -> Self {
        Self {
            language: default_language(),
            show_overlay: true,
            copy_to_clipboard: true,
            paste_after_transcribe: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct HotkeyConfig {
    #[serde(default = "default_hotkey")]
    pub toggle: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            toggle: default_hotkey(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProviderConfig {
    pub name: String,
    pub base_url: String,
    pub model: String,
    #[serde(default)]
    pub api_key: Option<String>,
}

impl Default for ProviderConfig {
    fn default() -> Self {
        Self {
            name: "openai-compatible".to_string(),
            base_url: "https://api.openai.com/v1".to_string(),
            model: "gpt-realtime-whisper".to_string(),
            api_key: None,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct PasteConfig {
    #[serde(default = "default_auto")]
    pub mode: String,
    #[serde(default = "default_clipboard_only")]
    pub fallback: String,
}

impl Default for PasteConfig {
    fn default() -> Self {
        Self {
            mode: default_auto(),
            fallback: default_clipboard_only(),
        }
    }
}

impl PasteConfig {
    pub fn paste_mode(&self) -> PasteMode {
        match self.mode.as_str() {
            "auto" => PasteMode::Auto,
            "terminal" => PasteMode::Terminal,
            "standard" => PasteMode::Standard,
            custom => PasteMode::Custom(crate::core::KeyChord {
                modifiers: Vec::new(),
                key: custom.to_string(),
            }),
        }
    }

    pub fn fallback(&self) -> PasteFallback {
        match self.fallback.as_str() {
            "error" => PasteFallback::Error,
            _ => PasteFallback::ClipboardOnly,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ProfileConfig {
    #[serde(default = "default_standard")]
    pub paste_mode: String,
    #[serde(default = "default_plain")]
    pub postprocess: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PlatformConfig {
    #[serde(default)]
    pub linux: Option<LinuxPlatformConfig>,
    #[serde(default)]
    pub macos: Option<MacosPlatformConfig>,
    #[serde(default)]
    pub windows: Option<WindowsPlatformConfig>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct LinuxPlatformConfig {
    #[serde(default = "default_uinput")]
    pub injector: String,
    #[serde(default = "default_auto")]
    pub clipboard: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MacosPlatformConfig {
    #[serde(default = "default_accessibility")]
    pub injector: String,
    #[serde(default = "default_native")]
    pub clipboard: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WindowsPlatformConfig {
    #[serde(default = "default_sendinput")]
    pub injector: String,
    #[serde(default = "default_native")]
    pub clipboard: String,
}

fn default_language() -> String {
    "ja".to_string()
}

fn default_hotkey() -> String {
    "Ctrl+Shift+A".to_string()
}

fn default_true() -> bool {
    true
}

fn default_auto() -> String {
    "auto".to_string()
}

fn default_clipboard_only() -> String {
    "clipboard_only".to_string()
}

fn default_standard() -> String {
    "standard".to_string()
}

fn default_plain() -> String {
    "plain".to_string()
}

fn default_uinput() -> String {
    "uinput".to_string()
}

fn default_accessibility() -> String {
    "accessibility".to_string()
}

fn default_sendinput() -> String {
    "sendinput".to_string()
}

fn default_native() -> String {
    "native".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_goal_config_shape() {
        let config: Config = toml::from_str(
            r#"
            [general]
            language = "ja"
            show_overlay = true
            copy_to_clipboard = true
            paste_after_transcribe = true

            [hotkey]
            toggle = "Ctrl+Shift+A"

            [provider]
            name = "openai-compatible"
            base_url = "https://api.openai.com/v1"
            model = "gpt-4o-mini-transcribe"

            [paste]
            mode = "auto"
            fallback = "clipboard_only"

            [profiles.default]
            paste_mode = "standard"
            postprocess = "plain"

            [profiles.terminal]
            paste_mode = "terminal"
            postprocess = "plain"

            [profiles.codex]
            paste_mode = "terminal"
            postprocess = "prompt"

            [platform.linux]
            injector = "uinput"
            clipboard = "auto"

            [platform.macos]
            injector = "accessibility"
            clipboard = "native"

            [platform.windows]
            injector = "sendinput"
            clipboard = "native"
            "#,
        )
        .expect("config should parse");

        assert_eq!(config.general.language, "ja");
        assert_eq!(config.provider.name, "openai-compatible");
        assert_eq!(config.paste.paste_mode(), PasteMode::Auto);
        assert_eq!(config.paste.fallback(), PasteFallback::ClipboardOnly);
        assert!(config.profiles.contains_key("codex"));
        assert_eq!(
            config
                .platform
                .linux
                .as_ref()
                .map(|linux| linux.injector.as_str()),
            Some("uinput")
        );
    }
}
