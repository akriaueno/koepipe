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
