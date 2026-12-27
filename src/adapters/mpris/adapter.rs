use std::cell::RefCell;
use std::rc::Rc;

use crate::adapters::mpris::state;
use crate::app::{Media, MediaEvent};

pub struct MprisMedia {
    state: Rc<RefCell<state::MprisState>>,
}

impl MprisMedia {
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(state::MprisState::new())),
        }
    }

    #[cfg(test)]
    pub fn with_connection(connection: gtk4::gio::DBusConnection) -> Self {
        let state = Rc::new(RefCell::new(state::MprisState::new()));
        state::attach_connection(&state, connection);
        Self { state }
    }
}

impl Media for MprisMedia {
    fn capture_started(&mut self, capture_id: u64) {
        state::capture_started(&self.state, capture_id);
    }

    fn recording_ready(&mut self, capture_id: u64) {
        state::recording_ready(&self.state, capture_id);
    }

    fn stop_pausing(&mut self, capture_id: u64) {
        state::stop_pausing(&self.state, capture_id);
    }

    fn capture_finished(&mut self, capture_id: u64) {
        state::capture_finished(&self.state, capture_id);
    }

    fn poll(&mut self) -> Vec<MediaEvent> {
        state::poll(&self.state)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::rc::Rc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use gtk4::gio::{
        self, Cancellable, DBusCallFlags, DBusConnection, DBusConnectionFlags,
        DBusMethodInvocation, RegistrationId, prelude::ToVariant,
    };
    use gtk4::glib::{self, Variant, VariantDict, VariantTy};

    use super::*;
    use crate::adapters::mpris::model::{
        BUS_INTERFACE, BUS_NAME, BUS_PATH, MPRIS_OBJECT_PATH, PLAYER_INTERFACE, PLAYERCTLD,
        PROPERTIES_INTERFACE, PlaybackStatus,
    };
    use crate::app::{Media, MediaEvent};

    const BUS_CONFIG: &str = r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:tmpdir=/tmp</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#;

    const PLAYER_XML: &str = r#"<node>
  <interface name="org.mpris.MediaPlayer2.Player">
    <method name="Pause"/>
    <method name="Play"/>
    <property name="PlaybackStatus" type="s" access="read"/>
    <property name="CanPause" type="b" access="read"/>
    <property name="CanPlay" type="b" access="read"/>
    <property name="Metadata" type="a{sv}" access="read"/>
  </interface>
</node>"#;

    static BUS_COUNTER: AtomicUsize = AtomicUsize::new(1);

    struct PrivateBus {
        child: Child,
        address: String,
        dir: PathBuf,
    }

    impl PrivateBus {
        fn new() -> Self {
            let id = BUS_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir =
                std::env::temp_dir().join(format!("dictator-mpris-{}-{id}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let config = dir.join("bus.conf");
            std::fs::write(&config, BUS_CONFIG).unwrap();
            let mut child = Command::new("dbus-daemon")
                .arg(format!("--config-file={}", config.display()))
                .arg("--nofork")
                .arg("--print-address=1")
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let mut reader = BufReader::new(child.stdout.take().unwrap());
            let mut address = String::new();
            reader.read_line(&mut address).unwrap();
            let address = address.trim().to_string();
            assert!(
                !address.is_empty(),
                "dbus-daemon did not print a bus address"
            );
            Self {
                child,
                address,
                dir,
            }
        }

        fn connect(&self) -> DBusConnection {
            DBusConnection::for_address_sync(
                &self.address,
                DBusConnectionFlags::AUTHENTICATION_CLIENT
                    | DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
                None::<&gio::DBusAuthObserver>,
                Cancellable::NONE,
            )
            .unwrap()
        }
    }

    impl Drop for PrivateBus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Behavior {
        Immediate,
        ApplyHoldReply,
        Hold,
        Reject,
        Ignore,
    }

    struct PlayerState {
        status: PlaybackStatus,
        can_pause: bool,
        can_play: bool,
        track: Option<String>,
        pause_behavior: Behavior,
        play_behavior: Behavior,
        pause_calls: usize,
        play_calls: usize,
        property_reads: usize,
        pending_pause: VecDeque<DBusMethodInvocation>,
        pending_play: VecDeque<DBusMethodInvocation>,
    }

    struct FakePlayer {
        connection: DBusConnection,
        registration: Option<RegistrationId>,
        state: Rc<RefCell<PlayerState>>,
    }

    impl FakePlayer {
        fn new(
            bus: &PrivateBus,
            names: &[&str],
            status: PlaybackStatus,
            can_pause: bool,
            can_play: bool,
            track: Option<&str>,
        ) -> Self {
            let connection = bus.connect();
            for name in names {
                request_name(&connection, name);
            }
            let state = Rc::new(RefCell::new(PlayerState {
                status,
                can_pause,
                can_play,
                track: track.map(str::to_string),
                pause_behavior: Behavior::Immediate,
                play_behavior: Behavior::Immediate,
                pause_calls: 0,
                play_calls: 0,
                property_reads: 0,
                pending_pause: VecDeque::new(),
                pending_play: VecDeque::new(),
            }));
            let node = gio::DBusNodeInfo::for_xml(PLAYER_XML).unwrap();
            let interface = node.lookup_interface(PLAYER_INTERFACE).unwrap();
            let property_state = Rc::clone(&state);
            let method_state = Rc::clone(&state);
            let registration = connection
                .register_object(MPRIS_OBJECT_PATH, &interface)
                .method_call(
                    move |connection, _sender, _path, _iface, method, _params, invocation| {
                        handle_method(&connection, &method_state, method, invocation);
                    },
                )
                .property(move |_connection, _sender, _path, _iface, property| {
                    read_property(&property_state, property)
                })
                .build()
                .unwrap();
            Self {
                connection,
                registration: Some(registration),
                state,
            }
        }

        fn set_pause_behavior(&self, behavior: Behavior) {
            self.state.borrow_mut().pause_behavior = behavior;
        }

        fn set_play_behavior(&self, behavior: Behavior) {
            self.state.borrow_mut().play_behavior = behavior;
        }

        fn set_status(&self, status: PlaybackStatus) {
            self.state.borrow_mut().status = status;
            emit_status(&self.connection, status);
        }

        fn set_track(&self, track: Option<&str>) {
            self.state.borrow_mut().track = track.map(str::to_string);
            let dict = VariantDict::new(None);
            dict.insert_value("Metadata", &metadata_variant(track));
            let params = Variant::tuple_from_iter([
                PLAYER_INTERFACE.to_variant(),
                dict.end(),
                Vec::<String>::new().to_variant(),
            ]);
            let _ = self.connection.emit_signal(
                None,
                MPRIS_OBJECT_PATH,
                PROPERTIES_INTERFACE,
                "PropertiesChanged",
                Some(&params),
            );
        }

        fn reply_pause_ok(&self) {
            let invocation = self.state.borrow_mut().pending_pause.pop_front();
            if let Some(invocation) = invocation {
                invocation.return_value(None);
            }
        }

        fn reply_play_ok(&self) {
            let invocation = self.state.borrow_mut().pending_play.pop_front();
            if let Some(invocation) = invocation {
                invocation.return_value(None);
            }
        }

        fn pause_calls(&self) -> usize {
            self.state.borrow().pause_calls
        }

        fn play_calls(&self) -> usize {
            self.state.borrow().play_calls
        }

        fn property_reads(&self) -> usize {
            self.state.borrow().property_reads
        }
    }

    impl Drop for FakePlayer {
        fn drop(&mut self) {
            {
                let mut state = self.state.borrow_mut();
                state.pending_pause.clear();
                state.pending_play.clear();
            }
            if let Some(registration) = self.registration.take() {
                let _ = self.connection.unregister_object(registration);
            }
            let _ = self.connection.close_sync(Cancellable::NONE);
        }
    }

    fn request_name(connection: &DBusConnection, name: &str) {
        let parameters = (name, 0u32).to_variant();
        let reply_type = VariantTy::new("(u)").ok();
        let _ = connection
            .call_sync(
                Some(BUS_NAME),
                BUS_PATH,
                BUS_INTERFACE,
                "RequestName",
                Some(&parameters),
                reply_type,
                DBusCallFlags::NO_AUTO_START,
                1000,
                Cancellable::NONE,
            )
            .unwrap();
    }

    fn status_text(status: PlaybackStatus) -> &'static str {
        match status {
            PlaybackStatus::Playing => "Playing",
            PlaybackStatus::Paused => "Paused",
            PlaybackStatus::Stopped => "Stopped",
            PlaybackStatus::Unknown => "Unknown",
        }
    }

    fn metadata_variant(track: Option<&str>) -> Variant {
        let dict = VariantDict::new(None);
        if let Some(track) = track {
            dict.insert_value("mpris:trackid", &track.to_variant());
        }
        dict.end()
    }

    fn read_property(state: &Rc<RefCell<PlayerState>>, property: &str) -> Variant {
        let mut state = state.borrow_mut();
        state.property_reads += 1;
        match property {
            "PlaybackStatus" => status_text(state.status).to_variant(),
            "CanPause" => state.can_pause.to_variant(),
            "CanPlay" => state.can_play.to_variant(),
            "Metadata" => metadata_variant(state.track.as_deref()),
            _ => "".to_variant(),
        }
    }

    fn emit_status(connection: &DBusConnection, status: PlaybackStatus) {
        let dict = VariantDict::new(None);
        dict.insert_value("PlaybackStatus", &status_text(status).to_variant());
        let params = Variant::tuple_from_iter([
            PLAYER_INTERFACE.to_variant(),
            dict.end(),
            Vec::<String>::new().to_variant(),
        ]);
        let _ = connection.emit_signal(
            None,
            MPRIS_OBJECT_PATH,
            PROPERTIES_INTERFACE,
            "PropertiesChanged",
            Some(&params),
        );
    }

    fn handle_method(
        connection: &DBusConnection,
        state: &Rc<RefCell<PlayerState>>,
        method: &str,
        invocation: DBusMethodInvocation,
    ) {
        let (behavior, target, is_pause) = {
            let mut state = state.borrow_mut();
            match method {
                "Pause" => {
                    state.pause_calls += 1;
                    (state.pause_behavior, PlaybackStatus::Paused, true)
                }
                "Play" => {
                    state.play_calls += 1;
                    (state.play_behavior, PlaybackStatus::Playing, false)
                }
                _ => {
                    invocation.return_error(gio::DBusError::Failed, "unknown method");
                    return;
                }
            }
        };
        match behavior {
            Behavior::Immediate => {
                state.borrow_mut().status = target;
                emit_status(connection, target);
                invocation.return_value(None);
            }
            Behavior::ApplyHoldReply => {
                state.borrow_mut().status = target;
                emit_status(connection, target);
                let mut state = state.borrow_mut();
                if is_pause {
                    state.pending_pause.push_back(invocation);
                } else {
                    state.pending_play.push_back(invocation);
                }
            }
            Behavior::Hold | Behavior::Ignore => {
                let mut state = state.borrow_mut();
                if is_pause {
                    state.pending_pause.push_back(invocation);
                } else {
                    state.pending_play.push_back(invocation);
                }
            }
            Behavior::Reject => invocation.return_error(gio::DBusError::Failed, "rejected"),
        }
    }

    fn pump(context: &glib::MainContext, duration: Duration) {
        let start = Instant::now();
        while start.elapsed() < duration {
            while context.iteration(false) {}
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn pump_until(
        context: &glib::MainContext,
        timeout: Duration,
        mut condition: impl FnMut() -> bool,
    ) -> bool {
        let start = Instant::now();
        loop {
            while context.iteration(false) {}
            if condition() {
                return true;
            }
            if start.elapsed() >= timeout {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn wait_settled(
        context: &glib::MainContext,
        media: &mut MprisMedia,
        events: &mut Vec<MediaEvent>,
        capture_id: u64,
    ) -> bool {
        pump_until(context, Duration::from_secs(3), || {
            events.extend(media.poll());
            events.iter().any(|event| {
                matches!(event, MediaEvent::Settled { capture_id: id } if *id == capture_id)
            })
        })
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn pauses_playing_players_deduplicates_aliases_and_excludes_playerctld() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let aliased = FakePlayer::new(
                &bus,
                &[
                    "org.mpris.MediaPlayer2.alpha",
                    "org.mpris.MediaPlayer2.beta",
                ],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-1"),
            );
            let paused = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.paused"],
                PlaybackStatus::Paused,
                true,
                true,
                Some("track-2"),
            );
            let stopped = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.stopped"],
                PlaybackStatus::Stopped,
                true,
                true,
                Some("track-3"),
            );
            let playerctld = FakePlayer::new(
                &bus,
                &[PLAYERCTLD],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-4"),
            );
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();

            media.capture_started(1);
            media.recording_ready(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                aliased.pause_calls() == 1
            }));
            pump(&context, Duration::from_millis(100));

            assert_eq!(aliased.pause_calls(), 1);
            assert_eq!(paused.pause_calls(), 0);
            assert_eq!(stopped.pause_calls(), 0);
            assert_eq!(playerctld.pause_calls(), 0);
            assert_eq!(playerctld.property_reads(), 0);

            media.capture_finished(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                aliased.play_calls() == 1
            }));
            assert!(wait_settled(&context, &mut media, &mut events, 1));
            assert_eq!(paused.play_calls(), 0);
            assert_eq!(stopped.play_calls(), 0);
            assert_eq!(playerctld.play_calls(), 0);
        });
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn manual_resume_and_repause_is_not_restored_or_paused_again() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let player = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.music"],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-1"),
            );
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();

            media.capture_started(1);
            media.recording_ready(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.pause_calls() == 1
            }));
            pump(&context, Duration::from_millis(100));
            player.set_status(PlaybackStatus::Playing);
            pump(&context, Duration::from_millis(50));
            player.set_status(PlaybackStatus::Paused);
            pump(&context, Duration::from_millis(50));
            media.capture_finished(1);
            pump(&context, Duration::from_millis(150));

            assert_eq!(player.pause_calls(), 1);
            assert_eq!(player.play_calls(), 0);
            assert!(wait_settled(&context, &mut media, &mut events, 1));
        });
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn track_change_stop_and_replacement_do_not_restore() {
        for scenario in ["track", "stop", "replace"] {
            let bus = PrivateBus::new();
            let context = glib::MainContext::new();
            let _ = context.with_thread_default(|| {
                let name = "org.mpris.MediaPlayer2.music";
                let player = FakePlayer::new(
                    &bus,
                    &[name],
                    PlaybackStatus::Playing,
                    true,
                    true,
                    Some("track-1"),
                );
                let mut media = MprisMedia::with_connection(bus.connect());
                let mut events = Vec::new();
                media.capture_started(1);
                media.recording_ready(1);
                assert!(pump_until(&context, Duration::from_secs(2), || {
                    player.pause_calls() == 1
                }));
                pump(&context, Duration::from_millis(100));
                let replacement = match scenario {
                    "track" => {
                        player.set_track(Some("track-2"));
                        None
                    }
                    "stop" => {
                        player.set_status(PlaybackStatus::Stopped);
                        None
                    }
                    _ => {
                        drop(player);
                        pump(&context, Duration::from_millis(50));
                        Some(FakePlayer::new(
                            &bus,
                            &[name],
                            PlaybackStatus::Playing,
                            true,
                            true,
                            Some("track-1"),
                        ))
                    }
                };
                pump(&context, Duration::from_millis(50));
                media.capture_finished(1);
                pump(&context, Duration::from_millis(150));
                assert!(
                    wait_settled(&context, &mut media, &mut events, 1),
                    "capture did not settle for scenario {scenario}"
                );
                if let Some(replacement) = replacement {
                    assert_eq!(replacement.play_calls(), 0);
                    assert_eq!(replacement.pause_calls(), 0);
                }
            });
        }
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn rejected_pause_does_not_fallback_to_another_player() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let rejecting = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.rejecting"],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-1"),
            );
            rejecting.set_pause_behavior(Behavior::Reject);
            let accepting = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.accepting"],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-2"),
            );
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();
            media.capture_started(1);
            media.recording_ready(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                rejecting.pause_calls() == 1 && accepting.pause_calls() == 1
            }));
            pump(&context, Duration::from_millis(100));
            media.capture_finished(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                accepting.play_calls() == 1
            }));
            assert!(wait_settled(&context, &mut media, &mut events, 1));
            assert_eq!(rejecting.pause_calls(), 1);
            assert_eq!(rejecting.play_calls(), 0);
            assert_eq!(accepting.pause_calls(), 1);
            assert_eq!(accepting.play_calls(), 1);
        });
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn unresponsive_pause_times_out_and_settles_without_restore() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let player = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.slow"],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-1"),
            );
            player.set_pause_behavior(Behavior::Ignore);
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();
            media.capture_started(1);
            media.recording_ready(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.pause_calls() == 1
            }));
            media.capture_finished(1);
            assert!(wait_settled(&context, &mut media, &mut events, 1));
            assert_eq!(player.play_calls(), 0);
        });
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn late_confirmed_pause_is_restored_after_cancel() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let player = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.late"],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-1"),
            );
            player.set_pause_behavior(Behavior::Hold);
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();
            media.capture_started(1);
            media.recording_ready(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.pause_calls() == 1
            }));
            media.stop_pausing(1);
            media.capture_finished(1);
            pump(&context, Duration::from_millis(80));
            assert_eq!(player.play_calls(), 0);

            player.set_status(PlaybackStatus::Paused);
            player.reply_pause_ok();
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.play_calls() == 1
            }));
            assert!(wait_settled(&context, &mut media, &mut events, 1));
        });
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn rejected_or_timed_out_play_does_not_retry_or_fallback() {
        for scenario in ["reject", "timeout"] {
            let bus = PrivateBus::new();
            let context = glib::MainContext::new();
            let _ = context.with_thread_default(|| {
                let target = FakePlayer::new(
                    &bus,
                    &["org.mpris.MediaPlayer2.target"],
                    PlaybackStatus::Playing,
                    true,
                    true,
                    Some("track-1"),
                );
                let other = FakePlayer::new(
                    &bus,
                    &["org.mpris.MediaPlayer2.other"],
                    PlaybackStatus::Playing,
                    true,
                    true,
                    Some("track-2"),
                );
                let mut media = MprisMedia::with_connection(bus.connect());
                let mut events = Vec::new();
                media.capture_started(1);
                media.recording_ready(1);
                assert!(pump_until(&context, Duration::from_secs(2), || {
                    target.pause_calls() == 1 && other.pause_calls() == 1
                }));
                pump(&context, Duration::from_millis(100));
                match scenario {
                    "reject" => target.set_play_behavior(Behavior::Reject),
                    _ => target.set_play_behavior(Behavior::Ignore),
                }
                media.capture_finished(1);
                assert!(pump_until(&context, Duration::from_secs(2), || {
                    target.play_calls() == 1 && other.play_calls() == 1
                }));
                assert!(
                    wait_settled(&context, &mut media, &mut events, 1),
                    "capture did not settle for scenario {scenario}"
                );
                pump(&context, Duration::from_millis(150));
                assert_eq!(target.pause_calls(), 1);
                assert_eq!(target.play_calls(), 1);
                assert_eq!(other.pause_calls(), 1);
                assert_eq!(other.play_calls(), 1);
            });
        }
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn no_compatible_players_settles_without_commands() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();
            media.capture_started(1);
            media.recording_ready(1);
            pump(&context, Duration::from_millis(100));
            media.capture_finished(1);
            assert!(wait_settled(&context, &mut media, &mut events, 1));
        });
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn rapid_restart_before_play_carries_pause_to_new_capture() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let player = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.music"],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-1"),
            );
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();
            media.capture_started(1);
            media.recording_ready(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.pause_calls() == 1
            }));
            pump(&context, Duration::from_millis(100));

            media.capture_finished(1);
            media.capture_started(2);
            media.recording_ready(2);
            assert!(wait_settled(&context, &mut media, &mut events, 1));
            pump(&context, Duration::from_millis(150));

            assert_eq!(player.play_calls(), 0);
            assert_eq!(player.pause_calls(), 1);

            media.capture_finished(2);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.play_calls() == 1
            }));
            assert!(wait_settled(&context, &mut media, &mut events, 2));
        });
    }

    #[test]
    #[ignore = "requires dbus-daemon"]
    fn rapid_restart_after_dispatched_play_settles_it_then_pauses_again() {
        let bus = PrivateBus::new();
        let context = glib::MainContext::new();
        let _ = context.with_thread_default(|| {
            let player = FakePlayer::new(
                &bus,
                &["org.mpris.MediaPlayer2.music"],
                PlaybackStatus::Playing,
                true,
                true,
                Some("track-1"),
            );
            player.set_play_behavior(Behavior::ApplyHoldReply);
            let mut media = MprisMedia::with_connection(bus.connect());
            let mut events = Vec::new();
            media.capture_started(1);
            media.recording_ready(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.pause_calls() == 1
            }));
            pump(&context, Duration::from_millis(100));
            media.capture_finished(1);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.play_calls() == 1
            }));

            media.capture_started(2);
            media.recording_ready(2);
            pump(&context, Duration::from_millis(100));
            assert_eq!(player.pause_calls(), 1);

            player.reply_play_ok();
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.pause_calls() == 2
            }));
            assert!(wait_settled(&context, &mut media, &mut events, 1));
            media.capture_finished(2);
            assert!(pump_until(&context, Duration::from_secs(2), || {
                player.play_calls() == 2
            }));
            player.reply_play_ok();
            assert!(wait_settled(&context, &mut media, &mut events, 2));
        });
    }
}
