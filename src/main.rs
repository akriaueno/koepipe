use std::{path::PathBuf, time::Duration};

use clap::{Parser, Subcommand};
use koepipe::{
    app::{DesktopRuntime, NativeDesktopRuntime, report_record_result, transcriber_from_config},
    core::{AudioFile, Config, Result, Transcriber},
    settings::SettingsStore,
};
#[cfg(feature = "gui")]
use tauri::{AppHandle, Emitter, Manager, State};
#[cfg(feature = "gui")]
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
#[cfg(feature = "gui")]
use tokio::sync::Mutex;

type Runtime = NativeDesktopRuntime;

#[derive(Debug, Parser)]
#[command(name = "koepipe")]
#[command(about = "Desktop voice input that transcribes speech and pastes it at the cursor")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Check {
        #[arg(long, default_value = "koepipe.toml")]
        config: PathBuf,
    },
    Gui {
        #[arg(long, hide = true)]
        config: Option<PathBuf>,
    },
    Record {
        #[arg(long, default_value = "koepipe.toml")]
        config: PathBuf,
        #[arg(long, default_value_t = 5)]
        seconds: u64,
    },
    TranscribeFile {
        audio: PathBuf,
        #[arg(long, default_value = "koepipe.toml")]
        config: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::Check { config } => {
            let _ = Config::load(config).await?;
            let status = Runtime::default().permissions().await?;
            let settings = SettingsStore::open_default()?;
            let has_api_key = settings.has_api_key()?;
            println!("microphone: {}", status.microphone);
            println!("clipboard: {}", status.clipboard);
            println!("paste_injection: {}", status.paste_injection);
            println!("hotkey: {}", status.hotkey);
            println!("provider_api_key: {has_api_key}");
            for missing in status.missing {
                println!("missing: {missing}");
            }
            if !has_api_key {
                println!("missing: OpenAI API key in Settings");
            }
        }
        Command::Gui { config: _ } => {
            run_gui()?;
        }
        Command::Record { config, seconds } => {
            let config = load_config_with_saved_settings(config).await?;
            let mut session = Runtime::default().session(&config).await?;
            let transcript = session.record_for(Duration::from_secs(seconds)).await?;
            println!("{}", report_record_result(session.status(), &transcript));
        }
        Command::TranscribeFile { audio, config } => {
            let config = load_config_with_saved_settings(config).await?;
            let transcriber = transcriber_from_config(&config)?;
            let transcript = transcriber.transcribe(&AudioFile::wav(audio)).await?;
            println!("{}", transcript.text);
        }
    }

    Ok(())
}

async fn load_config_with_saved_settings(config: PathBuf) -> Result<Config> {
    let config = Config::load(config).await?;
    let settings = SettingsStore::open_default()?;
    config_with_saved_settings(config, &settings)
}

#[cfg(feature = "gui")]
fn gui_config_with_saved_settings(settings: &SettingsStore) -> Result<Config> {
    config_with_saved_settings(Config::default(), settings)
}

fn config_with_saved_settings(config: Config, settings: &SettingsStore) -> Result<Config> {
    let mut config = config.with_provider_api_key(require_saved_api_key(settings)?);
    if let Some(language) = settings.language()? {
        config = config.with_language(language);
    }
    Ok(config)
}

fn require_saved_api_key(settings: &SettingsStore) -> Result<String> {
    settings.api_key()?.ok_or_else(|| {
        koepipe::core::KoePipeError::Config(
            "OpenAI API key is not configured; save it in Settings".to_string(),
        )
    })
}

#[cfg(feature = "gui")]
#[derive(Debug, serde::Serialize)]
struct PermissionReport {
    microphone: bool,
    clipboard: bool,
    paste_injection: bool,
    hotkey: bool,
    provider_api_key: bool,
    ready: bool,
    missing: Vec<String>,
}

#[cfg(feature = "gui")]
#[derive(Debug, serde::Serialize)]
struct ProviderSettingsReport {
    base_url: String,
    model: String,
    language: String,
    has_api_key: bool,
    database_path: String,
}

#[cfg(feature = "gui")]
#[derive(Clone, Debug, serde::Serialize)]
struct RecordReport {
    status: String,
    provider: String,
    char_count: usize,
}

#[cfg(feature = "gui")]
struct GuiState {
    shortcut: String,
    runtime: Runtime,
    settings: SettingsStore,
    recording: Mutex<Option<ManagedSession>>,
}

#[cfg(feature = "gui")]
const GUI_RECORD_STARTED: &str = "koepipe-record-started";
#[cfg(feature = "gui")]
const GUI_RECORD_STOPPING: &str = "koepipe-record-stopping";
#[cfg(feature = "gui")]
const GUI_RECORD_DELTA: &str = "koepipe-record-delta";
#[cfg(feature = "gui")]
const GUI_RECORD_FINISHED: &str = "koepipe-record-finished";
#[cfg(feature = "gui")]
const GUI_RECORD_ERROR: &str = "koepipe-record-error";

#[cfg(feature = "gui")]
fn emit_gui<S>(app: &AppHandle, event: &str, payload: S)
where
    S: serde::Serialize + Clone,
{
    if let Err(err) = app.emit(event, payload) {
        eprintln!("koepipe warning: failed to emit GUI event `{event}`: {err}");
    }
}

#[cfg(feature = "gui")]
type ManagedSession = <Runtime as DesktopRuntime>::Session;

#[cfg(feature = "gui")]
#[tauri::command]
fn default_shortcut(state: State<'_, GuiState>) -> String {
    state.shortcut.clone()
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn provider_settings(
    state: State<'_, GuiState>,
) -> std::result::Result<ProviderSettingsReport, String> {
    let config = Config::default();
    let language = state
        .settings
        .language()
        .map_err(|err| err.to_string())?
        .unwrap_or(config.general.language);
    Ok(ProviderSettingsReport {
        base_url: config.provider.base_url,
        model: config.provider.model,
        language,
        has_api_key: state
            .settings
            .has_api_key()
            .map_err(|err| err.to_string())?,
        database_path: state.settings.path().display().to_string(),
    })
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn save_provider_settings(
    state: State<'_, GuiState>,
    api_key: String,
    language: String,
) -> std::result::Result<ProviderSettingsReport, String> {
    if !api_key.trim().is_empty() {
        state
            .settings
            .save_api_key(&api_key)
            .map_err(|err| err.to_string())?;
    }
    state
        .settings
        .save_language(&language)
        .map_err(|err| err.to_string())?;
    provider_settings(state).await
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn check_environment(
    state: State<'_, GuiState>,
) -> std::result::Result<PermissionReport, String> {
    let status = Runtime::default()
        .permissions()
        .await
        .map_err(|err| err.to_string())?;
    let provider_api_key = state
        .settings
        .has_api_key()
        .map_err(|err| err.to_string())?;
    let ready = status.is_ready() && provider_api_key;
    let mut missing = status.missing;
    if !provider_api_key {
        missing.push("OpenAI API key in Settings".to_string());
    }
    Ok(PermissionReport {
        microphone: status.microphone,
        clipboard: status.clipboard,
        paste_injection: status.paste_injection,
        hotkey: status.hotkey,
        provider_api_key,
        ready,
        missing,
    })
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn start_recording(state: State<'_, GuiState>) -> std::result::Result<(), String> {
    begin_recording(&state).await
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn stop_recording(
    app: AppHandle,
    state: State<'_, GuiState>,
) -> std::result::Result<RecordReport, String> {
    finish_recording(&app, &state).await
}

#[cfg(feature = "gui")]
async fn begin_recording(state: &GuiState) -> std::result::Result<(), String> {
    let mut recording = state.recording.lock().await;
    if recording.is_some() {
        return Ok(());
    }

    let config = gui_config_with_saved_settings(&state.settings).map_err(|err| err.to_string())?;
    let mut session = state
        .runtime
        .session(&config)
        .await
        .map_err(|err| err.to_string())?;
    session
        .start_recording()
        .await
        .map_err(|err| err.to_string())?;
    *recording = Some(session);
    Ok(())
}

#[cfg(feature = "gui")]
async fn finish_recording(
    app: &AppHandle,
    state: &GuiState,
) -> std::result::Result<RecordReport, String> {
    let mut session = {
        let mut recording = state.recording.lock().await;
        recording
            .take()
            .ok_or_else(|| "recording is not running".to_string())?
    };

    let app = app.clone();
    let mut on_delta = move |delta: &str| {
        emit_gui(&app, GUI_RECORD_DELTA, delta);
    };
    let transcript = session
        .stop_and_insert_streaming(&mut on_delta)
        .await
        .map_err(|err| err.to_string())?;

    Ok(RecordReport {
        status: format!("{:?}", session.status()),
        provider: transcript.provider,
        char_count: transcript.text.chars().count(),
    })
}

#[cfg(feature = "gui")]
fn run_gui() -> Result<()> {
    let settings = SettingsStore::open_default()?;
    let shortcut = Config::default().hotkey.toggle;
    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(GuiState {
            shortcut: shortcut.clone(),
            runtime: Runtime::default(),
            settings,
            recording: Mutex::new(None),
        })
        .setup(move |app| {
            let shortcut_for_handler = shortcut.clone();
            let register_result = app.global_shortcut().on_shortcut(
                shortcut.as_str(),
                move |app, _shortcut, event| {
                    let app = app.clone();
                    let shortcut = shortcut_for_handler.clone();
                    match event.state {
                        ShortcutState::Pressed => {
                            eprintln!("koepipe shortcut pressed: {shortcut}");
                            tauri::async_runtime::spawn(async move {
                                emit_gui(&app, GUI_RECORD_STARTED, &shortcut);
                                let state = app.state::<GuiState>();
                                match begin_recording(&state).await {
                                    Ok(()) => {}
                                    Err(error) => {
                                        emit_gui(&app, GUI_RECORD_ERROR, error);
                                    }
                                }
                            });
                        }
                        ShortcutState::Released => {
                            eprintln!("koepipe shortcut released: {shortcut}");
                            tauri::async_runtime::spawn(async move {
                                let state = app.state::<GuiState>();
                                emit_gui(&app, GUI_RECORD_STOPPING, &shortcut);
                                match finish_recording(&app, &state).await {
                                    Ok(report) => {
                                        emit_gui(&app, GUI_RECORD_FINISHED, report);
                                    }
                                    Err(error) => {
                                        emit_gui(&app, GUI_RECORD_ERROR, error);
                                    }
                                }
                            });
                        }
                    };
                },
            );

            if let Err(err) = register_result {
                eprintln!("koepipe warning: failed to register shortcut `{shortcut}`: {err}");
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            default_shortcut,
            provider_settings,
            save_provider_settings,
            check_environment,
            start_recording,
            stop_recording
        ])
        .run(tauri::generate_context!())
        .map_err(|err| koepipe::core::KoePipeError::Config(err.to_string()))
}

#[cfg(not(feature = "gui"))]
fn run_gui() -> Result<()> {
    Err(koepipe::core::KoePipeError::Unsupported(
        "GUI support is not compiled; run `cargo run --features gui -- gui`".to_string(),
    ))
}
