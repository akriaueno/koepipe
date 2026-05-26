# KoePipe

Desktop voice input for Linux. KoePipe records speech, transcribes it with an
OpenAI-compatible API, copies the transcript, and pastes it at the cursor.

## Status

Early prototype. The Linux path is the active target.

## Setup

```sh
cp koepipe.example.toml koepipe.toml
export OPENAI_API_KEY=...
```

Install Linux runtime tools as needed.

```sh
# audio: one of these
parecord  # or arecord / ffmpeg

# clipboard / paste
wl-copy wl-paste  # Wayland
xclip xdotool     # X11
```

For the GUI, install GTK/WebKitGTK runtime libraries from your distro. On
Debian/Ubuntu this is typically:

```sh
sudo apt install libgtk-3-0 libwebkit2gtk-4.1-0 libsoup-3.0-0
```

## CLI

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
./target/release/koepipe gui --config koepipe.toml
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

Edit `koepipe.toml`. The default provider is:

```toml
[provider]
name = "openai-compatible"
base_url = "https://api.openai.com/v1"
model = "gpt-4o-mini-transcribe"
api_key_env = "OPENAI_API_KEY"
```
