# KoePipe

Desktop voice input for Linux. KoePipe records speech, transcribes it with an
OpenAI-compatible API, copies the transcript, and pastes it at the cursor.

## Status

Early prototype. The Linux path is the active target.

## Setup

For the GUI, choose the OpenAI transcription model, then save your OpenAI API
key and transcription language in the Settings panel. KoePipe stores them in an
embedded SQLite database under your user data directory.

Install Linux runtime tools as needed.

```sh
# audio
ffmpeg  # required for GPT Realtime Whisper

# clipboard / paste
wl-copy wl-paste  # Wayland
xclip xdotool     # X11
```

Building the GUI from source also requires the native Tauri development
packages for your distro. On Debian/Ubuntu this is typically:

```sh
sudo apt update
sudo apt install libwebkit2gtk-4.1-dev build-essential curl wget file \
  libxdo-dev libssl-dev libayatana-appindicator3-dev librsvg2-dev
```

## CLI

CLI commands still read provider defaults from a TOML file and use the same
SQLite API key saved by the GUI:

```sh
cp koepipe.example.toml koepipe.toml
```

```sh
cargo run -- check --config koepipe.toml
cargo run -- record --config koepipe.toml --seconds 5
cargo run -- transcribe-file sample.wav --config koepipe.toml
```

## GUI

Build:

```sh
cargo build --release --features gui
```

Run:

```sh
./target/release/koepipe gui
```

Hold the **Record** button to record. Release it to transcribe and paste.

Default global shortcut:

```text
Ctrl+Shift+A
```

Hold the shortcut to record, release it to transcribe.

`nix-shell` is only a development convenience for this repository. End users
should use a normal distro package or install the runtime libraries above.

## Configuration

The GUI uses built-in defaults plus the SQLite settings database. For CLI
usage, edit `koepipe.toml`. The default provider is:

```toml
[provider]
name = "openai-compatible"
base_url = "https://api.openai.com/v1"
model = "gpt-realtime-whisper"
```
