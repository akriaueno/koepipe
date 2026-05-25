use std::{path::PathBuf, time::Duration};

use clap::{Parser, Subcommand};
use koepipe::{
    core::{AppStatus, AudioFile, Config, PermissionChecker, Result, Transcriber},
    platform::linux::{
        LinuxAudioRecorder, LinuxClipboard, LinuxNotifier, LinuxPasteInjector,
        LinuxPermissionChecker,
    },
    provider::OpenAiCompatibleTranscriber,
    ui::AppShell,
};
#[cfg(feature = "gui")]
use tauri::{AppHandle, Emitter, Manager, State};
#[cfg(feature = "gui")]
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};
#[cfg(feature = "gui")]
use tokio::sync::Mutex;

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
        #[arg(long, default_value = "koepipe.toml")]
        config: PathBuf,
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
            let status = LinuxPermissionChecker.check().await?;
            println!("microphone: {}", status.microphone);
            println!("clipboard: {}", status.clipboard);
            println!("paste_injection: {}", status.paste_injection);
            println!("hotkey: {}", status.hotkey);
            for missing in status.missing {
                println!("missing: {missing}");
            }
        }
        Command::Gui { config } => {
            run_gui(config)?;
        }
        Command::Record { config, seconds } => {
            let config = Config::load(config).await?;
            let transcriber = OpenAiCompatibleTranscriber::from_config(&config.provider)?;
            let clipboard = LinuxClipboard::auto()?;
            let mut shell = AppShell::new(
                LinuxAudioRecorder::new(),
                transcriber,
                clipboard,
                LinuxPasteInjector,
                LinuxNotifier,
                &config,
            );
            let transcript = shell.record_for(Duration::from_secs(seconds)).await?;
            match shell.status() {
                AppStatus::Inserted => {
                    println!(
                        "inserted transcript from {} ({} chars)",
                        transcript.provider,
                        transcript.text.chars().count()
                    );
                }
                AppStatus::ClipboardOnly => {
                    println!(
                        "copied transcript from {} to clipboard; paste injection failed ({} chars)",
                        transcript.provider,
                        transcript.text.chars().count()
                    );
                }
                status => {
                    println!(
                        "finished with status {status:?} from {} ({} chars)",
                        transcript.provider,
                        transcript.text.chars().count()
                    );
                }
            }
        }
        Command::TranscribeFile { audio, config } => {
            let config = Config::load(config).await?;
            let transcriber = OpenAiCompatibleTranscriber::from_config(&config.provider)?;
            let transcript = transcriber.transcribe(&AudioFile::wav(audio)).await?;
            println!("{}", transcript.text);
        }
    }

    Ok(())
}

#[cfg(feature = "gui")]
#[derive(Debug, serde::Serialize)]
struct PermissionReport {
    microphone: bool,
    clipboard: bool,
    paste_injection: bool,
    hotkey: bool,
    ready: bool,
    missing: Vec<String>,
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
    config_path: String,
    shortcut: String,
    recording: Mutex<Option<GuiShell>>,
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
type GuiShell = AppShell<
    LinuxAudioRecorder,
    OpenAiCompatibleTranscriber,
    LinuxClipboard,
    LinuxPasteInjector,
    LinuxNotifier,
>;

#[cfg(feature = "gui")]
#[tauri::command]
fn default_config(state: State<'_, GuiState>) -> String {
    state.config_path.clone()
}

#[cfg(feature = "gui")]
#[tauri::command]
fn default_shortcut(state: State<'_, GuiState>) -> String {
    state.shortcut.clone()
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn check_environment(config_path: String) -> std::result::Result<PermissionReport, String> {
    Config::load(config_path)
        .await
        .map_err(|err| err.to_string())?;
    let status = LinuxPermissionChecker
        .check()
        .await
        .map_err(|err| err.to_string())?;
    Ok(PermissionReport {
        microphone: status.microphone,
        clipboard: status.clipboard,
        paste_injection: status.paste_injection,
        hotkey: status.hotkey,
        ready: status.is_ready(),
        missing: status.missing,
    })
}

#[cfg(feature = "gui")]
#[tauri::command]
async fn start_recording(
    state: State<'_, GuiState>,
    config_path: String,
) -> std::result::Result<(), String> {
    begin_recording(&state, config_path).await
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
async fn begin_recording(state: &GuiState, config_path: String) -> std::result::Result<(), String> {
    let mut recording = state.recording.lock().await;
    if recording.is_some() {
        return Ok(());
    }

    let mut shell = build_gui_shell(config_path).await?;
    shell
        .start_recording()
        .await
        .map_err(|err| err.to_string())?;
    *recording = Some(shell);
    Ok(())
}

#[cfg(feature = "gui")]
async fn finish_recording(
    app: &AppHandle,
    state: &GuiState,
) -> std::result::Result<RecordReport, String> {
    let mut shell = {
        let mut recording = state.recording.lock().await;
        recording
            .take()
            .ok_or_else(|| "recording is not running".to_string())?
    };

    let app = app.clone();
    let mut on_delta = move |delta: &str| {
        emit_gui(&app, GUI_RECORD_DELTA, delta);
    };
    let transcript = shell
        .stop_and_insert_streaming(&mut on_delta)
        .await
        .map_err(|err| err.to_string())?;

    Ok(RecordReport {
        status: format!("{:?}", shell.status()),
        provider: transcript.provider,
        char_count: transcript.text.chars().count(),
    })
}

#[cfg(feature = "gui")]
async fn build_gui_shell(config_path: String) -> std::result::Result<GuiShell, String> {
    let config = Config::load(config_path)
        .await
        .map_err(|err| err.to_string())?;
    let transcriber = OpenAiCompatibleTranscriber::from_config(&config.provider)
        .map_err(|err| err.to_string())?;
    let clipboard = LinuxClipboard::auto().map_err(|err| err.to_string())?;
    Ok(AppShell::new(
        LinuxAudioRecorder::new(),
        transcriber,
        clipboard,
        LinuxPasteInjector,
        LinuxNotifier,
        &config,
    ))
}

#[cfg(feature = "gui")]
fn run_gui(config: PathBuf) -> Result<()> {
    let config_path = config.to_string_lossy().to_string();
    let shortcut = load_hotkey_for_gui(&config).unwrap_or_else(|err| {
        eprintln!("koepipe warning: {err}");
        "Ctrl+Shift+A".to_string()
    });
    tauri::Builder::default()
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .manage(GuiState {
            config_path,
            shortcut: shortcut.clone(),
            recording: Mutex::new(None),
        })
        .setup(move |app| {
            let shortcut_for_handler = shortcut.clone();
            let config_path_for_handler = app.state::<GuiState>().config_path.clone();
            let register_result = app.global_shortcut().on_shortcut(
                shortcut.as_str(),
                move |app, _shortcut, event| {
                    let app = app.clone();
                    let shortcut = shortcut_for_handler.clone();
                    let config_path = config_path_for_handler.clone();
                    match event.state {
                        ShortcutState::Pressed => {
                            eprintln!("koepipe shortcut pressed: {shortcut}");
                            tauri::async_runtime::spawn(async move {
                                emit_gui(&app, GUI_RECORD_STARTED, &shortcut);
                                let state = app.state::<GuiState>();
                                match begin_recording(&state, config_path).await {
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
            default_config,
            default_shortcut,
            check_environment,
            start_recording,
            stop_recording
        ])
        .run(tauri::generate_context!())
        .map_err(|err| koepipe::core::KoePipeError::Config(err.to_string()))
}

#[cfg(feature = "gui")]
fn load_hotkey_for_gui(config: &std::path::Path) -> Result<String> {
    let text = std::fs::read_to_string(config)
        .map_err(|source| koepipe::core::KoePipeError::io(config.to_path_buf(), source))?;
    let config: Config = toml::from_str(&text)
        .map_err(|err| koepipe::core::KoePipeError::Config(err.to_string()))?;
    Ok(config.hotkey.toggle)
}

#[cfg(not(feature = "gui"))]
fn run_gui(_config: PathBuf) -> Result<()> {
    Err(koepipe::core::KoePipeError::Unsupported(
        "GUI support is not compiled; run `cargo run --features gui -- gui --config koepipe.toml`"
            .to_string(),
    ))
}
