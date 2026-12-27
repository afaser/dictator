## Why

Dictation should replace typing in the terminal or editor already open, without switching to a transcription app and shuffling text through the clipboard by hand. Dictator targets one user's Niri workstation and keeps past transcripts available locally.

## What Changes

- Design an interactive OpenDesign prototype of the dictation panel and history window. Export HTML as the visual and interaction reference, not as the runtime UI.
- Add a Niri hotkey workflow: record immediately, show a live microphone waveform, send the recording to OpenCode Zen's `gpt-transcribe` on Stop, and let the user review and edit the result.
- On explicit confirmation, return focus to the window from which dictation was invoked and send its paste shortcut. If that window cannot be confirmed, keep the transcript and offer Copy instead.
- Persist text and timestamps locally; offer a separate history window for viewing, copying, and deleting entries. Do not retain audio on disk.
- Use a hand-edited KDL application config and a separate Zen key file. Niri owns global hotkeys and window placement; no settings screen, daemon, or cross-desktop support.

## Capabilities

### New Capabilities

- `dictation-panel`: Hotkey-driven recording, transcription, review and insertion into the originating window, local history, and file-based configuration on Niri.

### Modified Capabilities

## Impact

- Introduces a native Rust/GTK4 desktop application, an OpenDesign prototype, and a Nix package for the workstation.
- Integrates with PipeWire, Niri IPC, the Wayland clipboard and virtual keyboard, local SQLite, and the paid OpenCode Zen transcription API. Audio leaves the workstation on Stop or an explicit retry.
