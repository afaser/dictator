## 1. Capture lifecycle

- [x] 1.1 Make PipeWire capture report readiness and a single post-teardown terminal outcome keyed by capture ID. Check a controlled input on an isolated PipeWire instance: successful Stop, recording cap including the PCM limit, cancellation, startup failure or timeout, and stream error. Verify no canceled or failed capture is submitted for transcription.
- [x] 1.2 Add a capture-scoped media port and drive it from the controller independently of the panel lifetime. In controller tests, verify no pause before readiness, no duplicate pause on the hotkey, and restoration at capture teardown before transcription dispatch without waiting for the media operation. Exercise Stop, cap, cancel/close, microphone failure, history-only invocation, invalid setup, retry/review, and late events from a previous capture.

## 2. MPRIS and application lifetime

- [x] 2.1 Implement the asynchronous GIO MPRIS adapter and wire it at the composition root. On a private session bus, verify that only eligible playing endpoints are paused and restored, aliases are deduplicated, `playerctld` is excluded, and initially paused or stopped players are untouched. Exercise manual resume followed by re-pause, track change, stop, player replacement, no compatible players, rejected commands, and timeouts; verify that no command falls back to another player.
- [x] 2.2 Keep outstanding cleanup alive with a bounded GTK hold and serialize commands for each player across capture generations. With delayed replies on the private bus, verify a late confirmed pause is restored after cancel, including when the last window closes. Check rapid restart before `Play` is sent and after it has already been dispatched, and confirm the application can exit when cleanup settles or reaches its deadline.

## 3. End-to-end acceptance

- [x] 3.1 In the restricted rootless Podman sandbox, use an isolated headless Niri session, private D-Bus, controlled PipeWire input, and a deterministic MPRIS test service. Verify observable Pause and Play ordering on Stop and panel close, that switching focus or pressing the hotkey again does not alter playback, and that a slow player does not delay entry to processing. Record effective sandbox limits and tested component versions; do not use the user's graphical session, microphone, or the paid transcription API in the automated run. Leave real-player acceptance to the user in their session.
