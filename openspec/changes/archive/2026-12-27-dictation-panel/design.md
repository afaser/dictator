## Context

This is a new native application for one Niri 26.04 / Wayland workstation. PipeWire, `pw-record`, `wl-copy`, and `wtype` are already available. The agreed workflow uses two windows, manual config, and OpenCode Zen's documented file transcription API. See `proposal.md` for motivation and `specs/dictation-panel/spec.md` for observable behavior.

## Goals / Non-Goals

**Goals:** Keep the code in one package, isolate the compositor-specific insertion path, keep the UI responsive while capturing and transcribing, and make the transcript durable before trying to paste it.

**Non-Goals:** Cross-compositor abstraction, a daemon, a WebView runtime, a settings GUI, live transcription while speaking, and targeting a particular tab or input field inside a window.

## Decisions

```mermaid
flowchart LR
    UI["ui: GTK4 / Cairo"] --> APP["app: session + history actions"]
    CFG["config: KDL"] --> APP
    APP --> IO["adapters: audio / zen / paste / history"]
```

1. **One Rust package, one GTK process.** `main.rs` wires `ui`, `app`, `config`, and the adapters. GTK4/GIO provide the two native windows and a single application instance. The `dictate` and `history` commands activate that instance; no process is kept alive after its windows and active work close. The session controller owns state transitions and rejects stale worker results, while GTK consumes view state and sends actions. Workers handle capture and blocking HTTP away from the GLib UI loop. Compared to a resident agent or using exported HTML in a WebView, this keeps runtime ownership in one place and lets Niri own bindings and placement. Export the interactive OpenDesign prototype under `design/` for reference only.
2. **One capture stream for both the WAV and the moving waveform.** `pw-record` reads from the default or configured PipeWire source into a bounded mono PCM buffer in memory; `hound` encodes WAV after capture stops. As data comes in, reduce each 20 ms slice to min/max amplitude and keep the most recent two seconds in a small ring. One `GtkDrawingArea` renders it with Cairo, advancing from the GTK frame clock only during recording. Move only the waveform summaries into UI state, not PCM. This represents actual audio, unlike a decorative animation, and avoids a separate visualizer pipeline. Enforce a recording cap below Zen's multipart limit: at 16 kHz, signed 16-bit mono, five minutes is about 9.6 MB of PCM. At the cap, stop and process the existing recording; never let capture run unbounded.
3. **Direct Zen HTTP, after Stop.** Use `reqwest::blocking` on a worker with a finite timeout and `serde` for the small JSON response. Send WAV only to `https://opencode.ai/inference/openai/v1/audio/transcriptions` with `model=gpt-transcribe` and the configured language hint if present. Default to one JSON result instead of SSE: response streaming from an uploaded file is not live microphone transcription. Keep the audio in memory for an explicit retry on a transient error, discard it on success or cancel, and ignore results from canceled sessions. Cancel before upload means no audio leaves the machine; cancel after upload cannot unsend it.
4. **Paste is a guarded adapter, not a guaranteed delivery receipt.** Read the focused window ID and `app_id` through Niri IPC before presenting the panel, and bind that target to the session. The ID is valid for the lifetime of the window on that compositor connection; invalidate the target on a window-close event or loss of the Niri event stream. On explicit Insert, commit text, return focus by ID, set the clipboard with `wl-copy`, check the actual focused window immediately before `wtype` sends the selected shortcut, and never redirect to a different window. Default to `Ctrl+V`; use exact `app_id` rules for exceptions such as `Ctrl+Shift+V` in a terminal. Unlike typing each Unicode character as keystrokes, the clipboard preserves multiline text and avoids turning line breaks into Enter keypresses. Do not synthesize an extra Enter or retry the shortcut automatically.
5. **One typed SQLite history table.** Use Diesel with embedded `diesel_migrations`, no server or connection pool. Store an ID, timestamp, and text in `$XDG_STATE_HOME/dictator/history.sqlite3` (default `~/.local/state/dictator/history.sqlite3`). Create an entry on a successful nonempty transcription and update that same entry on Insert. This recovers text if the target closes and avoids duplicates on repeated actions. Keep the editor draft visible if saving fails; block insertion until saved and allow explicit Copy. No audio, window IDs, or credentials go in SQLite. Unlike an append-only file, SQLite supports editing and deleting individual entries without rewriting the history.
6. **KDL only for user config; credentials stay separate.** Parse `$XDG_CONFIG_HOME/dictator/config.kdl` (default `~/.config/dictator/config.kdl`) with `kdl` into a typed config at launch. Support the audio source, optional language hint, default paste shortcut, and exact `app_id` overrides. Missing file uses defaults; invalid settings report the file and line instead of silently falling back. Read the key from `zen.key` beside the config, owned by the user with mode `0600`; without a usable key, dictation reports setup instructions and history remains available. Keep the actual key out of logs, arguments, KDL, SQLite, and the Nix store. A separate GUI or settings table would duplicate the hand-edited config. Niri's own KDL remains the authority for hotkeys and placement.

## Approved UI reference

[`design/index.html`](../../../design/index.html) is the approved visual and interaction reference. It uses sample data and simulates insertion; the native app does not embed it. The click-to-focus hint and the history handle at the right edge are preview-only controls; Niri owns the global launch bindings and native window placement.

- **Dictation:** Catppuccin Mocha Green. Recording and processing share a compact animated capsule. The recording dot is static; only the scrolling waveform represents audio. Review expands from the capsule to show the original destination, transcript, and compact Close/Insert controls in the header. A click on the text enters ordinary editing; there is no Vim mode in the field.
- **History:** An independent floating window to the right, without hiding an active dictation panel on the left. The history list and transcript detail scroll independently. The list uses a rounded draggable thumb only when content overflows, with no arrows or adjacent divider. No boxed shortcut badges in the history window.

## Risks / Trade-offs

- **[Focus can change after the last check]** → Niri focus and Wayland input injection are not atomic. Require explicit confirmation, display the original destination, check immediately before sending keys, and do not claim that the receiving application accepted the text. A target that cannot be verified gets Copy only.
- **[Niri cannot identify the original input field]** → Target the original window, not its tab, widget or cursor. Verify multiline Russian paste on the intended terminal and a GUI editor as the first implementation check; only the paste adapter should need changing if a platform detail fails.
- **[Clipboard mutation is observable]** → Copy and Insert replace the clipboard as needed. Do not restore it on a timer that can race the consumer or overwrite a newer selection. Mark dictated text sensitive where supported; this is a hint, not a guarantee that another clipboard manager will ignore it.
- **[No server-side recall on cancellation]** → Do not start network activity until Stop. Once a request is sent, cancellation suppresses the local result, not the already uploaded copy. History remains local; it is not encrypted by the application.

## Migration Plan

No existing application or database to migrate. Build the app and runtime tools through Nix, install the private key outside the store, and add two Niri bindings plus a floating-window rule for the app ID. Apply the embedded initial migration when the database opens. Rollback removes the bindings/rule and the package; keep the history file unless the user explicitly deletes it.
