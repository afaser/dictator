## Why

Music and video can interfere with dictation while the microphone is recording. Playback should continue as soon as recording ends, without waiting for transcription or review.

## What Changes

- When a new recording starts, pause media players that are already playing and support media controls. Leave players that are paused or stopped alone.
- Keep the pause tied to recording, not window focus. Switching windows does not end the pause; invoking the hotkey again for the same session does not pause players again.
- When recording ends, resume only the same player instances that Dictator paused and that are still paused. On Stop or the recording limit, resume when capture ends as transcription begins; on cancellation, panel close, or microphone failure, restore playback without waiting for transcription. Do not re-pause playback the user has already resumed.
- Missing or unresponsive media controls must not block dictation. Transcription, retry, review, and history do not trigger a new pause.

## Capabilities

### New Capabilities

- `dictation-media-pause`: Pause compatible media for microphone recording and restore playback when recording ends.

### Modified Capabilities

## Impact

The capture lifecycle gains a local MPRIS (session D-Bus) integration. No changes to the dictation or history UI, compositor bindings, or transcription requests.
