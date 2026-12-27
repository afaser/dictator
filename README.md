# Dictator

A local-first dictation panel for Niri/Wayland. Press a Niri hotkey, dictate,
review the transcript, and insert it into the window that was focused when
dictation started. Transcripts are stored in SQLite; audio never leaves memory.

## Build

```sh
nix build .#default
```

Add `result/bin` to `PATH` (or install the package with `nix profile install .`).

## Installation

```sh
nix profile add github:afaser/dictator/v0.1.0
```

This installs the binary from the latest GitHub Release, not from the current
branch. Nix downloads the release archive and patches it for the libraries in
`flake.lock`; Rust is not compiled. A network connection is required for the
archive and for library paths from `cache.nixos.org`. There is no binary cache.

The release archive is tied to `release.json`, so `default.version` is the
released artifact version. `Cargo.toml` can already name the next version;
`default` keeps the previous release until the next release is published.
To build the current sources instead:

```sh
nix build github:afaser/dictator#source
```

The release archive is not a standalone binary: it is patched against Nix
store libraries and is meant to be installed through this flake.

## Configuration

Create `$XDG_CONFIG_HOME/dictator/config.kdl` (default
`~/.config/dictator/config.kdl`). All settings are optional:

```kdl
// PipeWire source node.name or object.serial. Omit for the system default.
source "alsa_input.usb-Microphone-00.analog-stereo"
language "ru"

// Default paste shortcut.
paste "Ctrl+V"

// Exact Niri app_id overrides.
app "Alacritty" {
    paste "Ctrl+Shift+V"
}
```

Put the OpenCode Zen API key in `zen.key` beside the config and restrict it to
the current user:

```sh
install -m 600 /dev/null ~/.config/dictator/zen.key
$EDITOR ~/.config/dictator/zen.key
```

The key is sent only to the transcription endpoint. It is never written to the
config, history, or logs.

## Niri setup

Add two bindings and floating-window placement rules to Niri's `config.kdl`.
The panel rule places the dictation panel 32 px above the bottom edge, centered;
history opens 12 px from the bottom-right edge. When both are open, Dictator
keeps the panel in place and moves history next to it with a 16 px gap.

```kdl
binds {
    Mod+Shift+D { spawn "dictator" "dictate"; }
    Mod+Shift+H { spawn "dictator" "history"; }
}

window-rule {
    match app-id=r#"^space\.afaser\.Dictator$"# title=r#"^Dictator$"#
    open-floating true
    default-floating-position x=0 y=32 relative-to="bottom"
    focus-ring {
        off
    }
    border {
        off
    }
}

window-rule {
    match app-id=r#"^space\.afaser\.Dictator$"# title=r#"^Dictation history$"#
    open-floating true
    default-floating-position x=12 y=12 relative-to="bottom-right"
    focus-ring {
        off
    }
    border {
        off
    }
}
```

The hotkeys above are examples; choose any unused keys. Niri must have the
package's `dictator` binary on `PATH`.

## Usage

- `dictator --version` prints the version; `dictator --help` lists commands.
- Invoke the dictation binding with the destination window focused.
- Compatible MPRIS players that are already playing are paused while recording;
  paused or stopped players are left alone. Playback resumes when capture ends.
- Press `l` or `Enter`, click **Stop**, or let the five-minute cap stop capture.
- Review the transcript. Click it or press `e` to edit. `Esc` leaves editing;
  `q` closes the session.
- Press `p`, `l`, or `Enter`, or click **Insert** to save, return focus to the
  original window, and send its paste shortcut. No extra Enter is sent.
- Press `y` in review, a missing-target state, or a save-error state to copy the
  text without pasting.
- In the dictation panel, `Shift+l` opens history without stopping dictation.
- In history: `j`/`k` move, `gg`/`Shift+g` jump, `y` copies, `d` deletes, and
  `q`/`Esc`/`Shift+h` close history.

`Esc` requires a fresh press and ignores autorepeat and presses less than
150 ms after the last accepted press. Letter shortcuts follow physical QWERTY
positions, so they work in non-English layouts and do not intercept typing in
the transcript editor.

## Data

History lives at `$XDG_STATE_HOME/dictator/history.sqlite3` (default
`~/.local/state/dictator/history.sqlite3`). It contains transcript text and
timestamps only. Recording audio is held in memory and discarded after
transcription, cancellation, or exit.
