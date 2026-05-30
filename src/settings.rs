use std::{
    env,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, OptionalExtension, params};

use crate::core::{KoePipeError, Result};

const API_KEY_NAME: &str = "provider.api_key";
const MODEL_NAME: &str = "provider.model";
const LANGUAGE_NAME: &str = "general.language";

#[derive(Clone, Debug)]
pub struct SettingsStore {
    path: PathBuf,
}

impl SettingsStore {
    pub fn open_default() -> Result<Self> {
        Self::open(default_settings_path()?)
    }

    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|err| {
                KoePipeError::Settings(format!(
                    "failed to create settings directory `{}`: {err}",
                    parent.display()
                ))
            })?;
        }

        let store = Self { path };
        store.initialize()?;
        Ok(store)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn has_api_key(&self) -> Result<bool> {
        Ok(self.api_key()?.is_some())
    }

    pub fn api_key(&self) -> Result<Option<String>> {
        self.connection()?
            .query_row(
                "SELECT value FROM settings WHERE key = ?1",
                [API_KEY_NAME],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(settings_error)
            .map(|key| key.filter(|value| !value.trim().is_empty()))
    }

    pub fn save_api_key(&self, api_key: &str) -> Result<()> {
        let api_key = api_key.trim();
        if api_key.is_empty() {
            return Err(KoePipeError::Settings(
                "OpenAI API key cannot be empty".to_string(),
            ));
        }

        self.connection()?
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![API_KEY_NAME, api_key, unix_timestamp()],
            )
            .map_err(settings_error)?;
        Ok(())
    }

    pub fn model(&self) -> Result<Option<String>> {
        self.setting(MODEL_NAME)
    }

    pub fn save_model(&self, model: &str) -> Result<()> {
        let model = model.trim();
        if model.is_empty() {
            return Err(KoePipeError::Settings("model cannot be empty".to_string()));
        }

        self.save_setting(MODEL_NAME, model)
    }

    pub fn language(&self) -> Result<Option<String>> {
        self.setting(LANGUAGE_NAME)
    }

    pub fn save_language(&self, language: &str) -> Result<()> {
        let language = language.trim();
        if language.is_empty() {
            return Err(KoePipeError::Settings(
                "language cannot be empty".to_string(),
            ));
        }

        self.save_setting(LANGUAGE_NAME, language)
    }

    fn initialize(&self) -> Result<()> {
        self.connection()?
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS settings (
                    key TEXT PRIMARY KEY NOT NULL,
                    value TEXT NOT NULL,
                    updated_at INTEGER NOT NULL
                );",
            )
            .map_err(settings_error)
    }

    fn connection(&self) -> Result<Connection> {
        Connection::open(&self.path).map_err(settings_error)
    }

    fn setting(&self, name: &str) -> Result<Option<String>> {
        self.connection()?
            .query_row("SELECT value FROM settings WHERE key = ?1", [name], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(settings_error)
            .map(|value| value.filter(|value| !value.trim().is_empty()))
    }

    fn save_setting(&self, name: &str, value: &str) -> Result<()> {
        self.connection()?
            .execute(
                "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                params![name, value, unix_timestamp()],
            )
            .map_err(settings_error)?;
        Ok(())
    }
}

pub fn default_settings_path() -> Result<PathBuf> {
    if let Some(data_home) = env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(data_home).join("koepipe/settings.sqlite3"));
    }

    let home = env::var_os("HOME").ok_or_else(|| {
        KoePipeError::Settings(
            "HOME is not set; cannot choose a settings database path".to_string(),
        )
    })?;
    Ok(PathBuf::from(home).join(".local/share/koepipe/settings.sqlite3"))
}

fn unix_timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs() as i64)
        .unwrap_or_default()
}

fn settings_error(err: rusqlite::Error) -> KoePipeError {
    KoePipeError::Settings(err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persists_api_key_in_sqlite() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("settings.sqlite3");

        let store = SettingsStore::open(&path).expect("open settings");
        assert!(!store.has_api_key().expect("has api key"));

        store.save_api_key("  sk-test  ").expect("save api key");

        let reopened = SettingsStore::open(&path).expect("reopen settings");
        assert!(reopened.has_api_key().expect("has api key"));
        assert_eq!(
            reopened.api_key().expect("read api key"),
            Some("sk-test".to_string())
        );
    }

    #[test]
    fn persists_language_in_sqlite() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("settings.sqlite3");

        let store = SettingsStore::open(&path).expect("open settings");
        assert_eq!(store.language().expect("read missing language"), None);

        store.save_language(" en ").expect("save language");

        let reopened = SettingsStore::open(&path).expect("reopen settings");
        assert_eq!(
            reopened.language().expect("read language"),
            Some("en".to_string())
        );
    }

    #[test]
    fn persists_model_in_sqlite() {
        let temp = tempfile::tempdir().expect("tempdir");
        let path = temp.path().join("settings.sqlite3");

        let store = SettingsStore::open(&path).expect("open settings");
        assert_eq!(store.model().expect("read missing model"), None);

        store.save_model(" gpt-4o-transcribe ").expect("save model");

        let reopened = SettingsStore::open(&path).expect("reopen settings");
        assert_eq!(
            reopened.model().expect("read model"),
            Some("gpt-4o-transcribe".to_string())
        );
    }
}
