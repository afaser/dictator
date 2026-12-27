# dictation-media-pause Specification

## Purpose

Keep compatible desktop media from competing with the microphone during dictation, and restore playback without making the user wait for a transcript.

## Requirements

### Requirement: Automatic pause is scoped to recording
Dictator SHALL request a pause from each controllable MPRIS player that is already playing when a new microphone recording starts. It SHALL leave paused and stopped players alone. Pausing SHALL be tied to recording rather than window focus, and Dictator SHALL NOT repeatedly pause a player during the same recording.

#### Scenario: Multiple players have different playback states
- **WHEN** the user starts recording while two compatible players are playing and other players are paused or stopped
- **THEN** Dictator pauses the two playing players and leaves the other players unchanged

#### Scenario: Switch windows or invoke the hotkey again
- **WHEN** the user changes focus or invokes the dictation hotkey again while the same recording is active
- **THEN** playback paused by Dictator is not restored on account of the window change, and no new pause is sent

#### Scenario: Start playback by hand during recording
- **WHEN** the user starts or resumes playback after Dictator's initial pause attempt for that recording
- **THEN** Dictator does not pause that playback again during the recording

### Requirement: Restore only playback paused by Dictator
When microphone capture ends, Dictator SHALL request playback restoration only for the same player instances it paused and that remain paused from that action. It SHALL NOT wait for transcription or review to restore playback and SHALL NOT start a stopped, replaced, or otherwise unrelated player. If Dictator observes that a player leaves the paused state after its automatic pause, it SHALL NOT restore that player even if it is later paused again.

#### Scenario: Stop recording or reach the recording limit
- **WHEN** recording ends via Stop or the recording limit
- **THEN** Dictator requests playback restoration at the end of capture, as transcription begins, without waiting for a transcript or another user action

#### Scenario: Cancel, close the panel, or lose the microphone
- **WHEN** the user cancels recording, closes the panel while recording, or a microphone error ends capture
- **THEN** Dictator requests the same playback restoration without waiting for transcription, even if no Dictator window remains open

#### Scenario: A pause completes after capture ends
- **WHEN** an in-flight pause is confirmed after the recording has already ended and no newer recording is active
- **THEN** Dictator requests restoration for that player rather than leaving it paused because the recording ended first

#### Scenario: A new recording begins before restoration settles
- **WHEN** a new recording starts while playback restoration from the previous one is still pending
- **THEN** Dictator does not send a new restore command from the ended recording while the newer recording is active, and restores any still-eligible playback when the newer capture ends

#### Scenario: The player is replaced or manually controlled
- **WHEN** a player Dictator paused exits, is replaced, stops, or is observed resuming during recording
- **THEN** Dictator does not send a restore command to that player or its replacement on account of that pause

### Requirement: Media control does not gate dictation
Media control SHALL be best effort and SHALL NOT block microphone capture, cancellation, or submission for transcription. Dictator SHALL NOT trigger a pause when capture does not start, when opening history alone, or during transcription, retry, or review.

#### Scenario: The player or media interface is unavailable
- **WHEN** no compatible player is available, a player rejects a media command, or the media interface does not respond
- **THEN** recording and transcription continue according to their normal rules without waiting for media control or changing playback in another player as a fallback

#### Scenario: No recording is requested or accepted
- **WHEN** Dictator only opens history, retries a transcription, or rejects capture because configuration or credentials are invalid
- **THEN** it sends no media pause command
