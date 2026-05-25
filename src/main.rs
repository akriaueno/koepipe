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
use tauri::{Emitter, Manager, State};
#[cfg(feature = "gui")]
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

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
}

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
async fn record_once(
    config_path: String,
    seconds: u64,
) -> std::result::Result<RecordReport, String> {
    record_with_config(config_path, seconds).await
}

#[cfg(feature = "gui")]
async fn record_with_config(
    config_path: String,
    seconds: u64,
) -> std::result::Result<RecordReport, String> {
    let config = Config::load(config_path)
        .await
        .map_err(|err| err.to_string())?;
    let transcriber = OpenAiCompatibleTranscriber::from_config(&config.provider)
        .map_err(|err| err.to_string())?;
    let clipboard = LinuxClipboard::auto().map_err(|err| err.to_string())?;
    let mut shell = AppShell::new(
        LinuxAudioRecorder::new(),
        transcriber,
        clipboard,
        LinuxPasteInjector,
        LinuxNotifier,
        &config,
    );
    let transcript = shell
        .record_for(Duration::from_secs(seconds.clamp(1, 30)))
        .await
        .map_err(|err| err.to_string())?;

    Ok(RecordReport {
        status: format!("{:?}", shell.status()),
        provider: transcript.provider,
        char_count: transcript.text.chars().count(),
    })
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
        })
        .setup(move |app| {
            let shortcut_for_handler = shortcut.clone();
            let config_path_for_handler = app.state::<GuiState>().config_path.clone();
            let register_result = app.global_shortcut().on_shortcut(
                shortcut.as_str(),
                move |app, _shortcut, event| {
                    if event.state == ShortcutState::Pressed {
                        eprintln!("koepipe shortcut pressed: {shortcut_for_handler}");
                        let app = app.clone();
                        let shortcut = shortcut_for_handler.clone();
                        let config_path = config_path_for_handler.clone();
                        tauri::async_runtime::spawn(async move {
                            let _ = app.emit("koepipe://record-started", &shortcut);
                            match record_with_config(config_path, 5).await {
                                Ok(report) => {
                                    let _ = app.emit("koepipe://record-finished", report);
                                }
                                Err(error) => {
                                    let _ = app.emit("koepipe://record-error", error);
                                }
                            }
                        });
                    }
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
            record_once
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
