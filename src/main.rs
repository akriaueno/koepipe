use std::{path::PathBuf, time::Duration};

use clap::{Parser, Subcommand};
use koepipe::{
    app::{
        DesktopRuntime, NativeDesktopRuntime, VoiceSession, report_record_result,
        transcriber_from_config,
    },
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

#[cfg(feature = "gui")]
const OPENAI_PROVIDER: &str = "openai-compatible";
const OPENAI_TRANSCRIPTION_MODELS: &[&str] = &[
    "gpt-realtime-whisper",
    "gpt-4o-transcribe",
    "gpt-4o-mini-transcribe-2025-12-15",
];

#[cfg(feature = "gui")]
const OPENAI_MODEL_OPTIONS: &[(&str, &str)] = &[
    ("gpt-realtime-whisper", "GPT Realtime Whisper"),
    ("gpt-4o-transcribe", "GPT-4o Transcribe"),
    (
        "gpt-4o-mini-transcribe-2025-12-15",
        "GPT-4o mini Transcribe 2025-12-15",
    ),
];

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
    if let Some(model) = settings.model()?
        && is_supported_openai_transcription_model(&model)
    {
        config = config.with_provider_model(model);
    }
    if let Some(language) = settings.language()? {
        config = config.with_language(language);
    }
    Ok(config)
}

fn is_supported_openai_transcription_model(model: &str) -> bool {
    OPENAI_TRANSCRIPTION_MODELS.contains(&model)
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
    shortcut_registered: bool,
    missing: Vec<String>,
}

#[cfg(feature = "gui")]
#[derive(Debug, serde::Serialize)]
struct ProviderSettingsReport {
    provider: String,
    base_url: String,
    model: String,
    models: Vec<ModelOption>,
    language: String,
    has_api_key: bool,
}

#[cfg(feature = "gui")]
#[derive(Debug, serde::Serialize)]
struct ModelOption {
    value: String,
    label: String,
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
    shortcut_registered: std::sync::Arc<std::sync::atomic::AtomicBool>,
    runtime: Runtime,
    settings: SettingsStore,
    prepared: Mutex<Option<ManagedSession>>,
    recording: Mutex<Option<ManagedSession>>,
}

#[cfg(feature = "gui")]
const GUI_RECORD_STARTED: &str = "koepipe-record-started";
#[cfg(feature = "gui")]
const GUI_RECORD_STARTING: &str = "koepipe-record-starting";
#[cfg(feature = "gui")]
const GUI_RECORD_PREPARED: &str = "koepipe-record-prepared";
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
    let saved_model = state.settings.model().map_err(|err| err.to_string())?;
    let model = saved_model
        .filter(|model| is_supported_openai_transcription_model(model))
        .unwrap_or(config.provider.model);
    let language = state
        .settings
        .language()
        .map_err(|err| err.to_string())?
        .unwrap_or(config.general.language);
    Ok(ProviderSettingsReport {
        provider: OPENAI_PROVIDER.to_string(),
        base_url: config.provider.base_url,
        model,
        models: OPENAI_MODEL_OPTIONS
            .iter()
            .map(|(value, label)| ModelOption {
                value: (*value).to_string(),
                label: (*label).to_string(),
            })
            .collect(),
        language,
        has_api_key: state
            .settings
            .has_api_key()
            .map_err(|err| err.to_string())?,
    })
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn save_provider_settings(
    state: State<'_, GuiState>,
    provider: String,
    model: String,
    api_key: String,
    language: String,
) -> std::result::Result<ProviderSettingsReport, String> {
    if provider != OPENAI_PROVIDER {
        return Err("only OpenAI is supported".to_string());
    }
    if !is_supported_openai_transcription_model(&model) {
        return Err(format!("unsupported OpenAI model `{model}`"));
    }
    if !api_key.trim().is_empty() {
        state
            .settings
            .save_api_key(&api_key)
            .map_err(|err| err.to_string())?;
    }
    state
        .settings
        .save_model(&model)
        .map_err(|err| err.to_string())?;
    state
        .settings
        .save_language(&language)
        .map_err(|err| err.to_string())?;
    *state.prepared.lock().await = None;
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
    let shortcut_registered = state
        .shortcut_registered
        .load(std::sync::atomic::Ordering::Relaxed);
    if !shortcut_registered {
        missing.push(format!(
            "global shortcut `{}` was not registered; bind it in your desktop settings or check terminal logs",
            state.shortcut
        ));
    }
    if !provider_api_key {
        missing.push("OpenAI API key in Settings".to_string());
    }
    Ok(PermissionReport {
        microphone: status.microphone,
        clipboard: status.clipboard,
        paste_injection: status.paste_injection,
        hotkey: status.hotkey && shortcut_registered,
        provider_api_key,
        ready: ready && shortcut_registered,
        shortcut_registered,
        missing,
    })
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn prepare_recording(state: State<'_, GuiState>) -> std::result::Result<(), String> {
    let mut prepared = state.prepared.lock().await;
    if prepared.is_some() || state.recording.lock().await.is_some() {
        return Ok(());
    }

    let config = gui_config_with_saved_settings(&state.settings).map_err(|err| err.to_string())?;
    if config.provider.model != "gpt-realtime-whisper" {
        return Ok(());
    }

    let mut session = state
        .runtime
        .session(&config)
        .await
        .map_err(|err| err.to_string())?;
    session.prepare().await.map_err(|err| err.to_string())?;
    *prepared = Some(session);
    Ok(())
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
    let mut prepared = state.prepared.lock().await;
    let mut recording = state.recording.lock().await;
    if recording.is_some() {
        return Ok(());
    }

    let mut session = if let Some(session) = prepared.take() {
        session
    } else {
        let config =
            gui_config_with_saved_settings(&state.settings).map_err(|err| err.to_string())?;
        state
            .runtime
            .session(&config)
            .await
            .map_err(|err| err.to_string())?
    };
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
    let _lock = GuiSingleInstanceLock::acquire()?;
    let settings = SettingsStore::open_default()?;
    let shortcut = Config::default().hotkey.toggle;
    let shortcut_registered = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let shortcut_registered_for_state = shortcut_registered.clone();
    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(GuiState {
            shortcut: shortcut.clone(),
            shortcut_registered: shortcut_registered_for_state,
            runtime: Runtime::default(),
            settings,
            prepared: Mutex::new(None),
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
                                emit_gui(&app, GUI_RECORD_STARTING, &shortcut);
                                let state = app.state::<GuiState>();
                                match begin_recording(&state).await {
                                    Ok(()) => {
                                        emit_gui(&app, GUI_RECORD_STARTED, &shortcut);
                                    }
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

            match register_result {
                Ok(()) => {
                    shortcut_registered.store(true, std::sync::atomic::Ordering::Relaxed);
                    let handle = app.handle().clone();
                    emit_gui(
                        &handle,
                        GUI_RECORD_PREPARED,
                        format!("Shortcut {shortcut} registered"),
                    );
                }
                Err(err) => {
                    eprintln!("koepipe warning: failed to register shortcut `{shortcut}`: {err}");
                    let handle = app.handle().clone();
                    emit_gui(
                        &handle,
                        GUI_RECORD_ERROR,
                        format!("failed to register shortcut `{shortcut}`: {err}"),
                    );
                }
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            default_shortcut,
            provider_settings,
            save_provider_settings,
            check_environment,
            prepare_recording,
            start_recording,
            stop_recording
        ])
        .run(tauri::generate_context!())
        .map_err(|err| koepipe::core::KoePipeError::Config(err.to_string()))
}

#[cfg(feature = "gui")]
struct GuiSingleInstanceLock {
    path: PathBuf,
}

#[cfg(feature = "gui")]
impl GuiSingleInstanceLock {
    fn acquire() -> Result<Self> {
        let path = std::env::temp_dir().join("koepipe-gui.lock");
        let pid = std::process::id();

        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                use std::io::Write;
                writeln!(file, "{pid}")
                    .map_err(|err| koepipe::core::KoePipeError::Config(err.to_string()))?;
                Ok(Self { path })
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                let existing = std::fs::read_to_string(&path).unwrap_or_default();
                let running = existing
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .is_some_and(process_is_running);
                if running {
                    return Err(koepipe::core::KoePipeError::Config(format!(
                        "KoePipe GUI is already running with pid {}",
                        existing.trim()
                    )));
                }

                let _ = std::fs::remove_file(&path);
                Self::acquire()
            }
            Err(err) => Err(koepipe::core::KoePipeError::Config(err.to_string())),
        }
    }
}

#[cfg(feature = "gui")]
impl Drop for GuiSingleInstanceLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(all(feature = "gui", target_os = "linux"))]
fn process_is_running(pid: u32) -> bool {
    std::path::Path::new("/proc").join(pid.to_string()).exists()
}

#[cfg(all(feature = "gui", not(target_os = "linux")))]
fn process_is_running(_pid: u32) -> bool {
    false
}

#[cfg(not(feature = "gui"))]
fn run_gui() -> Result<()> {
    Err(koepipe::core::KoePipeError::Unsupported(
        "GUI support is not compiled; run `cargo run --features gui -- gui`".to_string(),
    ))
}
