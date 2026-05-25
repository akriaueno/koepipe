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

Install Linux runtime tools as needed:

```sh
# audio: one of these
parecord  # or arecord / ffmpeg

# clipboard / paste
wl-copy wl-paste  # Wayland
xclip xdotool     # X11
```

## CLI

```sh
cargo run -- check --config koepipe.toml
cargo run -- record --config koepipe.toml --seconds 5
cargo run -- transcribe-file sample.wav --config koepipe.toml
```

## GUI

```sh
nix-shell --run 'cargo run --features gui -- gui --config koepipe.toml'
```

Hold the **Record** button to record. Release it to transcribe and paste.

Default global shortcut:

```text
Ctrl+Shift+A
```

Hold the shortcut to record, release it to transcribe.

## Configuration

Edit `koepipe.toml`. The default provider is:

```toml
[provider]
name = "openai-compatible"
base_url = "https://api.openai.com/v1"
model = "gpt-4o-mini-transcribe"
api_key_env = "OPENAI_API_KEY"
```
