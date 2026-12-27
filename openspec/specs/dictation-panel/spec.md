# dictation-panel Specification

## Purpose

Let a user on Niri dictate text, review it, and insert it into the window where they started. Keep a local history so transcripts remain available independently of insertion.

## Requirements

### Requirement: Hotkey-driven capture with live waveform
Dictator SHALL provide a Niri-bindable command that opens a compact dictation panel and starts capture from the configured microphone or system default without a second action. While receiving audio, it SHALL show the recording duration and a scrolling waveform based on actual microphone samples. At most one dictation session SHALL be active.

#### Scenario: Start dictation in another application
- **WHEN** the user invokes the dictation hotkey with a normal application window focused and the microphone available
- **THEN** Dictator remembers the original window before opening its panel, begins recording, and shows new waveform samples moving in from the right

#### Scenario: Invoke the hotkey again during a session
- **WHEN** the user invokes the dictation hotkey again before closing the active session
- **THEN** Dictator brings up the active panel without starting a second recording or replacing the original window

#### Scenario: Microphone is unavailable
- **WHEN** Dictator cannot start capture from the selected source
- **THEN** it shows a microphone error rather than indicating that it is recording and does not send a transcription request

### Requirement: Transcribe completed audio with OpenCode Zen
Dictator SHALL stop capture before submitting audio to OpenCode Zen's `gpt-transcribe` and distinguish processing from recording. It SHALL retain audio only in memory for the current session and never persist it in history or on disk.

#### Scenario: Stop and review
- **WHEN** the user presses `l` or `Enter`, clicks Stop, or the recording reaches its five-minute cap
- **THEN** capture and the moving waveform stop, the panel shows that it is processing, and Dictator submits the completed recording
- **AND** a nonempty response is shown in a read-only review with the original destination label when known; clicking the transcript or pressing `e` enters ordinary text editing

#### Scenario: Cancel before submission
- **WHEN** the user cancels with `q`, `h`, `Esc`, or the Cancel control while recording before the upload starts
- **THEN** Dictator stops the microphone, discards the audio, and creates neither a request nor a history entry

#### Scenario: Cancel while processing
- **WHEN** the user cancels a pending transcription with `q`, `h`, `Esc`, or the Cancel control
- **THEN** Dictator closes the session and ignores any later response, without making a history entry or initiating insertion

#### Scenario: Recover from a transient request failure
- **WHEN** a transient network or service error prevents transcription
- **THEN** the panel shows the failure and lets the user explicitly retry using the same audio or cancel and discard it

#### Scenario: No text returned
- **WHEN** a successful response contains no non-whitespace text
- **THEN** the panel reports that no text was recognized and creates no history entry or paste action

### Requirement: Confirmed insertion into the original window
Dictator SHALL request insertion only after explicit confirmation of the reviewed text. It SHALL target the window captured on invocation, verify that Niri reports focus on that window immediately before sending input, and use the configured shortcut for its application or the default shortcut. It SHALL NOT infer the original tab, field, or cursor location, nor indicate that the application received the text merely because the shortcut was sent.

#### Scenario: Insert a reviewed transcript
- **WHEN** the user confirms a nonempty result with `p`, `l`, `Enter`, or the Insert control and Niri confirms focus on the original window
- **THEN** Dictator saves the final text, sends that window's paste shortcut with the full multiline result, and closes the panel once the shortcut has been sent
- **AND** it does not send an extra Enter or submit the result as a command or message

#### Scenario: Target cannot be verified
- **WHEN** the original window was not available on invocation, has closed, or its focus cannot be confirmed at insertion time
- **THEN** Dictator does not send paste keys, keeps the saved text, and offers explicit Copy instead

#### Scenario: Copy without insertion
- **WHEN** the user presses `y` in review, including the unavailable-target and save-error states
- **THEN** Dictator copies the full draft without sending paste keys or closing the panel

#### Scenario: Review without insertion
- **WHEN** the user closes the review without confirming insertion, including via `q`
- **THEN** Dictator sends no paste keys and retains the saved transcript in history

### Requirement: Durable local transcript history
Dictator SHALL store the text and timestamp of each successful nonempty transcription locally. It SHALL update the same entry with the final text on confirmation before attempting insertion. The history window SHALL be independently invocable, list entries by date with most recent first, and allow viewing, copying, and deleting individual entries.

#### Scenario: Reopen history after an unsuccessful insertion
- **WHEN** a user confirms edited text, the original window cannot be confirmed, and the user later reopens history after restarting Dictator
- **THEN** history opens without turning on the microphone and shows one entry for the session containing the confirmed text

#### Scenario: Open history during an active session
- **WHEN** the user opens history independently or presses `Shift+l` in the focused dictation panel outside text editing
- **THEN** history opens on the right without hiding or restarting the active dictation panel, changing its original destination, or losing its draft
- **AND** `q`, `Esc`, or `Shift+h` in history closes only history and returns to dictation if it is still open

#### Scenario: Navigate, copy, or delete a past transcript
- **WHEN** the history window has focus
- **THEN** `j` and `k` move the selection and keep it visible, `gg` selects the first entry, and `Shift+g` selects the last
- **AND** `y` or Copy copies the full selected text without sending paste keys; `d` or Delete removes only the selected entry across subsequent launches, and holding `d` does not delete subsequent entries
- **AND** `h` and `l` do not cycle focus through the action buttons

#### Scenario: History cannot be saved
- **WHEN** persistence fails for the recognized transcript or a confirmed edit
- **THEN** Dictator shows the failure, keeps the text available in the panel for retry or explicit Copy, and does not send paste keys before saving succeeds

### Requirement: Keyboard shortcuts independent of layout
Letter shortcuts SHALL use physical key positions labeled by their QWERTY equivalents, regardless of the active layout. In the editable transcript, letter keys and `Enter` SHALL retain their normal text-entry behavior rather than triggering commands. `Esc` SHALL act on its first press, ignore autorepeat and further presses less than 150 ms after the last accepted press, and leave editing before closing the review. When both windows are visible, unmodified commands act on the focused window.

#### Scenario: Use a shortcut in a different layout
- **WHEN** recording is focused with a non-English keyboard layout and the user presses the physical QWERTY `l` key
- **THEN** recording stops and transcription starts regardless of the character the layout assigns to that key

#### Scenario: Exit text editing without closing the review
- **WHEN** the draft editor has focus and the user types letters or presses `Enter`
- **THEN** the editor handles the input normally without executing dictation commands
- **AND** the first `Esc` leaves editing; autorepeat and another press before 150 ms do not close the review

### Requirement: Hand-edited configuration and separate credentials
Dictator SHALL read `dictator/config.kdl` under `$XDG_CONFIG_HOME` (default `~/.config`) for microphone source, language hint, and default and per-application paste shortcuts. It SHALL use the system microphone, automatic language detection, and Ctrl+V as defaults in the absence of configuration. Global bindings and window placement SHALL be controlled by Niri; Dictator SHALL NOT provide a settings screen or rewrite the Niri config. The Zen key SHALL be read from a separate private `zen.key` beside the config and SHALL NOT be written to history or logs.

#### Scenario: Configure a terminal shortcut
- **WHEN** a valid config specifies Ctrl+Shift+V for a terminal's Niri `app_id`
- **THEN** Dictator uses that shortcut for that app and uses its default shortcut for apps with no matching rule

#### Scenario: Invalid application configuration
- **WHEN** `config.kdl` is present but contains invalid syntax or an invalid value
- **THEN** Dictator reports the configuration file and line without silently starting a dictation with substituted defaults

#### Scenario: Missing or insecure Zen key
- **WHEN** the key file is missing, empty, not owned by the user, or lacks mode `0600`
- **THEN** Dictator explains where and how to install the key without starting capture or exposing credentials
- **AND** the history command remains available
