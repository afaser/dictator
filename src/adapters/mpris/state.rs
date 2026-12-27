use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk4::gio::{DBusConnection, SignalSubscription};
use gtk4::glib::{self, Variant};

use crate::adapters::mpris::bus;
use crate::adapters::mpris::model::{self, PlaybackStatus, PlayerSnapshot, PropertyUpdate};
use crate::app::MediaEvent;

const CLEANUP_DEADLINE: Duration = Duration::from_secs(2);

enum BusState {
    Unconnected,
    Connecting,
    Ready(DBusConnection),
    Failed,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecordState {
    PauseProbe,
    PauseSent {
        reply_ok: bool,
        observed_paused: bool,
    },
    Paused,
    RestoreRecheck,
    PlaySent,
}

struct PauseRecord {
    capture_id: u64,
    token: u64,
    state: RecordState,
    initial_track: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommandKind {
    Pause,
    Play,
}

struct Command {
    token: u64,
    kind: CommandKind,
}

struct Endpoint {
    names: HashSet<String>,
    alive: bool,
    status: PlaybackStatus,
    can_pause: bool,
    can_play: bool,
    track: Option<String>,
    record: Option<PauseRecord>,
    command: Option<Command>,
}

impl Endpoint {
    fn new() -> Self {
        Self {
            names: HashSet::new(),
            alive: true,
            status: PlaybackStatus::Unknown,
            can_pause: false,
            can_play: false,
            track: None,
            record: None,
            command: None,
        }
    }

    fn apply_snapshot(&mut self, snapshot: &PlayerSnapshot) {
        self.status = snapshot.status;
        self.can_pause = snapshot.can_pause;
        self.can_play = snapshot.can_play;
        self.track = snapshot.track.clone();
    }

    fn apply_update(&mut self, update: &PropertyUpdate) {
        if let Some(status) = update.status {
            self.status = status;
        }
        if let Some(can_pause) = update.can_pause {
            self.can_pause = can_pause;
        }
        if let Some(can_play) = update.can_play {
            self.can_play = can_play;
        }
        if update.metadata_present {
            self.track = update.track.clone();
        }
    }

    fn should_keep(&self) -> bool {
        self.record.is_some() || self.command.is_some()
    }
}

struct CaptureState {
    ready: bool,
    halted: bool,
    finished: bool,
    enumerated: bool,
    discovered_owners: HashSet<String>,
    deadline: Option<Instant>,
}

impl CaptureState {
    fn new() -> Self {
        Self {
            ready: false,
            halted: false,
            finished: false,
            enumerated: false,
            discovered_owners: HashSet::new(),
            deadline: None,
        }
    }
}

enum PropertyRequest {
    Discovery { capture_id: u64 },
    Confirm { token: u64 },
    RestoreRecheck { token: u64 },
    PauseProbe { capture_id: u64, token: u64 },
}

enum Action {
    Connect,
    ListNames {
        capture_id: u64,
    },
    GetOwner {
        capture_id: u64,
        name: String,
    },
    GetProperties {
        owner: String,
        request: PropertyRequest,
    },
    Pause {
        owner: String,
        token: u64,
    },
    Play {
        owner: String,
        token: u64,
    },
}

pub struct MprisState {
    bus: BusState,
    subscriptions: Vec<SignalSubscription>,
    captures: BTreeMap<u64, CaptureState>,
    endpoints: HashMap<String, Endpoint>,
    events: VecDeque<MediaEvent>,
    actions: VecDeque<Action>,
    next_token: u64,
}

impl MprisState {
    pub fn new() -> Self {
        Self {
            bus: BusState::Unconnected,
            subscriptions: Vec::new(),
            captures: BTreeMap::new(),
            endpoints: HashMap::new(),
            events: VecDeque::new(),
            actions: VecDeque::new(),
            next_token: 1,
        }
    }

    fn new_token(&mut self) -> u64 {
        let token = self.next_token;
        self.next_token = self.next_token.wrapping_add(1);
        token
    }

    fn connection(&self) -> Option<DBusConnection> {
        match &self.bus {
            BusState::Ready(connection) => Some(connection.clone()),
            _ => None,
        }
    }

    fn ensure_bus(&mut self) {
        if matches!(self.bus, BusState::Unconnected) {
            self.bus = BusState::Connecting;
            self.actions.push_back(Action::Connect);
        }
    }

    fn capture_wants_pause(&self, capture_id: u64) -> bool {
        self.captures
            .get(&capture_id)
            .is_some_and(|capture| capture.ready && !capture.halted && !capture.finished)
    }

    fn newer_active_than(&self, capture_id: u64) -> Option<u64> {
        self.captures
            .iter()
            .filter(|(id, capture)| **id > capture_id && !capture.finished)
            .map(|(id, _)| *id)
            .max()
    }

    fn newer_ready_capture(&self, capture_id: u64) -> Option<u64> {
        self.captures
            .iter()
            .filter(|(id, capture)| {
                **id > capture_id && !capture.finished && !capture.halted && capture.ready
            })
            .map(|(id, _)| *id)
            .max()
    }

    fn capture_started(&mut self, capture_id: u64) {
        self.captures.insert(capture_id, CaptureState::new());
        if matches!(self.bus, BusState::Failed) {
            self.bus = BusState::Unconnected;
        }
        self.ensure_bus();
    }

    fn recording_ready(&mut self, capture_id: u64) {
        {
            let Some(capture) = self.captures.get_mut(&capture_id) else {
                return;
            };
            if capture.finished || capture.halted {
                return;
            }
            capture.ready = true;
        }
        if matches!(self.bus, BusState::Failed) {
            self.bus = BusState::Unconnected;
        }
        self.ensure_bus();
        let connection_ready = self.connection().is_some();
        let enumerate = {
            let Some(capture) = self.captures.get_mut(&capture_id) else {
                return;
            };
            if connection_ready && !capture.enumerated && !capture.finished && !capture.halted {
                capture.enumerated = true;
                true
            } else {
                false
            }
        };
        if enumerate {
            self.actions.push_back(Action::ListNames { capture_id });
        }
    }

    fn stop_pausing(&mut self, capture_id: u64) {
        if let Some(capture) = self.captures.get_mut(&capture_id) {
            capture.halted = true;
        }
        let owners: Vec<String> = self
            .endpoints
            .iter()
            .filter_map(|(owner, endpoint)| {
                endpoint
                    .record
                    .as_ref()
                    .filter(|record| {
                        record.capture_id == capture_id && record.state == RecordState::PauseProbe
                    })
                    .map(|_| owner.clone())
            })
            .collect();
        for owner in owners {
            let Some(mut endpoint) = self.endpoints.remove(&owner) else {
                continue;
            };
            endpoint.record = None;
            self.restore_endpoint(&owner, endpoint);
        }
    }

    fn capture_finished(&mut self, capture_id: u64) {
        let newer = self.newer_active_than(capture_id);
        {
            let Some(capture) = self.captures.get_mut(&capture_id) else {
                return;
            };
            if capture.finished {
                return;
            }
            capture.finished = true;
            capture.halted = true;
            capture.deadline = Some(Instant::now() + CLEANUP_DEADLINE);
        }
        let owners: Vec<String> = self
            .endpoints
            .iter()
            .filter_map(|(owner, endpoint)| {
                endpoint
                    .record
                    .as_ref()
                    .filter(|record| record.capture_id == capture_id)
                    .map(|_| owner.clone())
            })
            .collect();
        for owner in owners {
            let Some(mut endpoint) = self.endpoints.remove(&owner) else {
                continue;
            };
            let token = self.new_token();
            let mut drop_record = false;
            if let Some(record) = endpoint.record.as_mut() {
                match record.state {
                    RecordState::PauseProbe => drop_record = true,
                    RecordState::PauseSent { .. } => {
                        if let Some(newer) = newer {
                            record.capture_id = newer;
                        }
                    }
                    RecordState::Paused => {
                        if let Some(newer) = newer {
                            record.capture_id = newer;
                        }
                    }
                    RecordState::RestoreRecheck => {
                        if let Some(newer) = newer {
                            record.capture_id = newer;
                            record.state = RecordState::Paused;
                            record.token = token;
                        }
                    }
                    RecordState::PlaySent => {}
                }
            }
            if drop_record {
                endpoint.record = None;
            }
            self.restore_endpoint(&owner, endpoint);
        }
    }

    fn on_names(&mut self, capture_id: u64, result: Result<Variant, glib::Error>) {
        if !self.capture_wants_pause(capture_id) {
            return;
        }
        let Some(names) = result.ok().and_then(|reply| model::parse_bus_names(&reply)) else {
            return;
        };
        for name in names {
            if model::is_player_name(&name) {
                self.actions
                    .push_back(Action::GetOwner { capture_id, name });
            }
        }
    }

    fn on_owner(&mut self, capture_id: u64, name: String, result: Result<Variant, glib::Error>) {
        if !self.capture_wants_pause(capture_id) {
            return;
        }
        let Some(owner) = result
            .ok()
            .and_then(|reply| model::parse_name_owner(&reply))
        else {
            return;
        };
        let first = {
            let Some(capture) = self.captures.get_mut(&capture_id) else {
                return;
            };
            capture.discovered_owners.insert(owner.clone())
        };
        let endpoint = self
            .endpoints
            .entry(owner.clone())
            .or_insert_with(Endpoint::new);
        endpoint.names.insert(name);
        if !first || !endpoint.alive {
            return;
        }
        self.actions.push_back(Action::GetProperties {
            owner,
            request: PropertyRequest::Discovery { capture_id },
        });
    }

    fn on_properties(
        &mut self,
        owner: String,
        request: PropertyRequest,
        result: Result<Variant, glib::Error>,
    ) {
        match request {
            PropertyRequest::Discovery { capture_id } => {
                self.handle_discovery_properties(&owner, capture_id, result);
            }
            PropertyRequest::Confirm { token } => {
                self.handle_confirm_properties(&owner, token, result);
            }
            PropertyRequest::RestoreRecheck { token } => {
                self.handle_restore_recheck(&owner, token, result);
            }
            PropertyRequest::PauseProbe { capture_id, token } => {
                self.handle_pause_probe(&owner, capture_id, token, result);
            }
        }
    }

    fn handle_discovery_properties(
        &mut self,
        owner: &str,
        capture_id: u64,
        result: Result<Variant, glib::Error>,
    ) {
        let Some(mut endpoint) = self.endpoints.remove(owner) else {
            return;
        };
        let Some(snapshot) = result
            .ok()
            .and_then(|reply| model::parse_player_properties(&reply))
        else {
            self.restore_endpoint(owner, endpoint);
            return;
        };
        endpoint.apply_snapshot(&snapshot);
        reconcile_record(&mut endpoint);
        if self.capture_wants_pause(capture_id)
            && endpoint.alive
            && endpoint.record.is_none()
            && endpoint.command.is_none()
            && snapshot.is_pausable()
        {
            let token = self.new_token();
            endpoint.record = Some(PauseRecord {
                capture_id,
                token,
                state: RecordState::PauseSent {
                    reply_ok: false,
                    observed_paused: false,
                },
                initial_track: snapshot.track.clone(),
            });
            endpoint.command = Some(Command {
                token,
                kind: CommandKind::Pause,
            });
            self.actions.push_back(Action::Pause {
                owner: owner.to_string(),
                token,
            });
        }
        self.restore_endpoint(owner, endpoint);
    }

    fn handle_confirm_properties(
        &mut self,
        owner: &str,
        token: u64,
        result: Result<Variant, glib::Error>,
    ) {
        let Some(mut endpoint) = self.endpoints.remove(owner) else {
            return;
        };
        let valid = endpoint.record.as_ref().is_some_and(|record| {
            record.token == token
                && matches!(record.state, RecordState::PauseSent { reply_ok: true, .. })
        });
        if !valid {
            self.restore_endpoint(owner, endpoint);
            return;
        }
        let Some(snapshot) = result
            .ok()
            .and_then(|reply| model::parse_player_properties(&reply))
        else {
            self.restore_endpoint(owner, endpoint);
            return;
        };
        endpoint.apply_snapshot(&snapshot);
        let track_matches = endpoint
            .record
            .as_ref()
            .is_some_and(|record| record.initial_track == snapshot.track);
        if endpoint.alive && track_matches && snapshot.status == PlaybackStatus::Paused {
            if let Some(record) = endpoint.record.as_mut() {
                record.state = RecordState::Paused;
            }
        } else if !track_matches || snapshot.status == PlaybackStatus::Stopped {
            endpoint.record = None;
        } else if let Some(record) = endpoint.record.as_mut() {
            record.state = RecordState::PauseSent {
                reply_ok: true,
                observed_paused: false,
            };
        }
        self.restore_endpoint(owner, endpoint);
    }

    fn handle_restore_recheck(
        &mut self,
        owner: &str,
        token: u64,
        result: Result<Variant, glib::Error>,
    ) {
        let Some(mut endpoint) = self.endpoints.remove(owner) else {
            return;
        };
        let valid = endpoint.record.as_ref().is_some_and(|record| {
            record.token == token && record.state == RecordState::RestoreRecheck
        });
        if !valid {
            self.restore_endpoint(owner, endpoint);
            return;
        }
        let Some(snapshot) = result
            .ok()
            .and_then(|reply| model::parse_player_properties(&reply))
        else {
            endpoint.record = None;
            self.restore_endpoint(owner, endpoint);
            return;
        };
        endpoint.apply_snapshot(&snapshot);
        let capture_id = match endpoint.record.as_ref() {
            Some(record) => record.capture_id,
            None => {
                self.restore_endpoint(owner, endpoint);
                return;
            }
        };
        let eligible = endpoint.alive
            && snapshot.status == PlaybackStatus::Paused
            && snapshot.can_play
            && endpoint
                .record
                .as_ref()
                .is_some_and(|record| record.initial_track == snapshot.track);
        if !eligible {
            endpoint.record = None;
            self.restore_endpoint(owner, endpoint);
            return;
        }
        if let Some(newer) = self.newer_active_than(capture_id) {
            let token = self.new_token();
            if let Some(record) = endpoint.record.as_mut() {
                record.capture_id = newer;
                record.state = RecordState::Paused;
                record.token = token;
            }
            self.restore_endpoint(owner, endpoint);
            return;
        }
        if endpoint.command.is_some() {
            self.restore_endpoint(owner, endpoint);
            return;
        }
        let token = self.new_token();
        if let Some(record) = endpoint.record.as_mut() {
            record.token = token;
            record.state = RecordState::PlaySent;
        }
        endpoint.command = Some(Command {
            token,
            kind: CommandKind::Play,
        });
        self.actions.push_back(Action::Play {
            owner: owner.to_string(),
            token,
        });
        self.restore_endpoint(owner, endpoint);
    }

    fn handle_pause_probe(
        &mut self,
        owner: &str,
        capture_id: u64,
        token: u64,
        result: Result<Variant, glib::Error>,
    ) {
        let Some(mut endpoint) = self.endpoints.remove(owner) else {
            return;
        };
        let valid = endpoint.record.as_ref().is_some_and(|record| {
            record.token == token
                && record.capture_id == capture_id
                && record.state == RecordState::PauseProbe
        });
        if !valid {
            self.restore_endpoint(owner, endpoint);
            return;
        }
        let Some(snapshot) = result
            .ok()
            .and_then(|reply| model::parse_player_properties(&reply))
        else {
            endpoint.record = None;
            self.restore_endpoint(owner, endpoint);
            return;
        };
        endpoint.apply_snapshot(&snapshot);
        if !self.capture_wants_pause(capture_id) || !endpoint.alive {
            endpoint.record = None;
        } else if snapshot.is_pausable() {
            let token = self.new_token();
            endpoint.record = Some(PauseRecord {
                capture_id,
                token,
                state: RecordState::PauseSent {
                    reply_ok: false,
                    observed_paused: false,
                },
                initial_track: snapshot.track.clone(),
            });
            endpoint.command = Some(Command {
                token,
                kind: CommandKind::Pause,
            });
            self.actions.push_back(Action::Pause {
                owner: owner.to_string(),
                token,
            });
        } else if snapshot.status == PlaybackStatus::Paused && snapshot.can_play {
            let token = self.new_token();
            if let Some(record) = endpoint.record.as_mut() {
                record.state = RecordState::Paused;
                record.initial_track = snapshot.track.clone();
                record.token = token;
            }
        } else {
            endpoint.record = None;
        }
        self.restore_endpoint(owner, endpoint);
    }

    fn on_pause_reply(&mut self, owner: &str, token: u64, result: Result<Variant, glib::Error>) {
        let Some(mut endpoint) = self.endpoints.remove(owner) else {
            return;
        };
        let matches_command = endpoint
            .command
            .as_ref()
            .is_some_and(|command| command.token == token && command.kind == CommandKind::Pause);
        if !matches_command {
            self.restore_endpoint(owner, endpoint);
            return;
        }
        endpoint.command = None;
        let valid = endpoint.record.as_ref().is_some_and(|record| {
            record.token == token && matches!(record.state, RecordState::PauseSent { .. })
        });
        if !valid || result.is_err() {
            if valid {
                endpoint.record = None;
            }
            self.restore_endpoint(owner, endpoint);
            return;
        }
        let observed_paused = match endpoint.record.as_mut() {
            Some(record) => match &mut record.state {
                RecordState::PauseSent {
                    reply_ok,
                    observed_paused,
                } => {
                    *reply_ok = true;
                    *observed_paused
                }
                _ => false,
            },
            None => false,
        };
        if observed_paused {
            if let Some(record) = endpoint.record.as_mut() {
                record.state = RecordState::Paused;
            }
            self.restore_endpoint(owner, endpoint);
            return;
        }
        self.restore_endpoint(owner, endpoint);
        self.actions.push_back(Action::GetProperties {
            owner: owner.to_string(),
            request: PropertyRequest::Confirm { token },
        });
    }

    fn on_play_reply(&mut self, owner: &str, token: u64, result: Result<Variant, glib::Error>) {
        let Some(mut endpoint) = self.endpoints.remove(owner) else {
            return;
        };
        let matches_command = endpoint
            .command
            .as_ref()
            .is_some_and(|command| command.token == token && command.kind == CommandKind::Play);
        if !matches_command {
            self.restore_endpoint(owner, endpoint);
            return;
        }
        endpoint.command = None;
        let valid = endpoint
            .record
            .as_ref()
            .is_some_and(|record| record.token == token && record.state == RecordState::PlaySent);
        if !valid || result.is_err() {
            if valid {
                endpoint.record = None;
            }
            self.restore_endpoint(owner, endpoint);
            return;
        }
        let capture_id = match endpoint.record.as_ref() {
            Some(record) => record.capture_id,
            None => {
                self.restore_endpoint(owner, endpoint);
                return;
            }
        };
        if let Some(newer) = self.newer_ready_capture(capture_id) {
            let token = self.new_token();
            endpoint.record = Some(PauseRecord {
                capture_id: newer,
                token,
                state: RecordState::PauseProbe,
                initial_track: None,
            });
            self.restore_endpoint(owner, endpoint);
            self.actions.push_back(Action::GetProperties {
                owner: owner.to_string(),
                request: PropertyRequest::PauseProbe {
                    capture_id: newer,
                    token,
                },
            });
            return;
        }
        endpoint.record = None;
        self.restore_endpoint(owner, endpoint);
    }

    fn on_properties_changed(&mut self, sender: &str, parameters: &Variant) {
        let Some(update) = model::parse_properties_changed(parameters) else {
            return;
        };
        let Some(mut endpoint) = self.endpoints.remove(sender) else {
            return;
        };
        if endpoint.alive {
            endpoint.apply_update(&update);
            reconcile_record(&mut endpoint);
        }
        self.restore_endpoint(sender, endpoint);
    }

    fn on_name_owner_changed(&mut self, parameters: &Variant) {
        let Some((name, _old_owner, new_owner)) = model::parse_name_owner_changed(parameters)
        else {
            return;
        };
        if name.starts_with(':') {
            if new_owner.is_empty() {
                self.kill_endpoint(&name);
            }
            return;
        }
        if !name.starts_with(model::PLAYER_PREFIX) {
            return;
        }
        let owners: Vec<String> = self
            .endpoints
            .iter()
            .filter(|(owner, endpoint)| {
                endpoint.names.contains(&name) && owner.as_str() != new_owner
            })
            .map(|(owner, _)| owner.clone())
            .collect();
        for owner in owners {
            self.kill_endpoint(&owner);
        }
    }

    fn kill_endpoint(&mut self, owner: &str) {
        if let Some(mut endpoint) = self.endpoints.remove(owner) {
            endpoint.alive = false;
            endpoint.record = None;
        }
    }

    fn handle_bus_lost(&mut self) {
        self.subscriptions.clear();
        self.endpoints.clear();
        self.actions.clear();
        self.bus = BusState::Unconnected;
    }

    fn restore_endpoint(&mut self, owner: &str, endpoint: Endpoint) {
        if endpoint.should_keep() {
            self.endpoints.insert(owner.to_string(), endpoint);
            self.advance(owner);
        }
    }

    fn advance(&mut self, owner: &str) {
        let Some(mut endpoint) = self.endpoints.remove(owner) else {
            return;
        };
        let mut action = None;
        let mut drop_record = false;
        if let Some(record) = endpoint.record.as_ref() {
            if !endpoint.alive || self.captures.get(&record.capture_id).is_none() {
                drop_record = true;
            }
        }
        if !drop_record {
            if let Some(record) = endpoint.record.as_mut() {
                if matches!(
                    record.state,
                    RecordState::PauseSent {
                        reply_ok: true,
                        observed_paused: true
                    }
                ) {
                    record.state = RecordState::Paused;
                }
            }
        }
        if !drop_record {
            if let Some(record) = endpoint.record.as_mut() {
                if record.state == RecordState::Paused && endpoint.alive {
                    let owner_finished = self
                        .captures
                        .get(&record.capture_id)
                        .is_none_or(|capture| capture.finished);
                    if owner_finished {
                        if let Some(newer) = self.newer_active_than(record.capture_id) {
                            record.capture_id = newer;
                        } else {
                            let token = self.new_token();
                            record.token = token;
                            record.state = RecordState::RestoreRecheck;
                            action = Some(Action::GetProperties {
                                owner: owner.to_string(),
                                request: PropertyRequest::RestoreRecheck { token },
                            });
                        }
                    }
                }
            }
        }
        if drop_record {
            endpoint.record = None;
        }
        if endpoint.should_keep() {
            self.endpoints.insert(owner.to_string(), endpoint);
        }
        if let Some(action) = action {
            self.actions.push_back(action);
        }
    }

    fn settle_ready(&mut self) {
        let now = Instant::now();
        let expired: Vec<u64> = self
            .captures
            .iter()
            .filter(|(_, capture)| {
                capture.finished && capture.deadline.is_some_and(|deadline| now >= deadline)
            })
            .map(|(id, _)| *id)
            .collect();
        for capture_id in &expired {
            for endpoint in self.endpoints.values_mut() {
                if endpoint
                    .record
                    .as_ref()
                    .is_some_and(|record| record.capture_id == *capture_id)
                {
                    endpoint.record = None;
                }
            }
        }
        let settled: Vec<u64> = self
            .captures
            .iter()
            .filter(|(id, capture)| {
                capture.finished
                    && !self.endpoints.values().any(|endpoint| {
                        endpoint
                            .record
                            .as_ref()
                            .is_some_and(|record| record.capture_id == **id)
                    })
            })
            .map(|(id, _)| *id)
            .collect();
        for capture_id in settled {
            if self.captures.remove(&capture_id).is_some() {
                self.events.push_back(MediaEvent::Settled { capture_id });
            }
        }
    }
}

fn reconcile_record(endpoint: &mut Endpoint) {
    let Some(record) = endpoint.record.as_ref() else {
        return;
    };
    if !endpoint.alive {
        endpoint.record = None;
        return;
    }
    if !matches!(
        record.state,
        RecordState::PauseProbe | RecordState::PlaySent
    ) && record.initial_track != endpoint.track
    {
        endpoint.record = None;
        return;
    }
    let Some(record) = endpoint.record.as_mut() else {
        return;
    };
    match record.state {
        RecordState::PauseSent {
            reply_ok,
            observed_paused,
        } => match endpoint.status {
            PlaybackStatus::Paused => {
                if reply_ok {
                    record.state = RecordState::Paused;
                } else {
                    record.state = RecordState::PauseSent {
                        reply_ok: false,
                        observed_paused: true,
                    };
                }
            }
            PlaybackStatus::Playing => {
                if observed_paused {
                    endpoint.record = None;
                }
            }
            PlaybackStatus::Stopped => endpoint.record = None,
            PlaybackStatus::Unknown => {}
        },
        RecordState::Paused | RecordState::RestoreRecheck => {
            if endpoint.status != PlaybackStatus::Paused {
                endpoint.record = None;
            }
        }
        RecordState::PauseProbe | RecordState::PlaySent => {}
    }
}

fn run(ctx: &Rc<RefCell<MprisState>>, handler: impl FnOnce(&mut MprisState)) {
    {
        let mut state = ctx.borrow_mut();
        handler(&mut state);
        state.settle_ready();
    }
    drain_actions(ctx);
}

fn drain_actions(ctx: &Rc<RefCell<MprisState>>) {
    loop {
        let action = ctx.borrow_mut().actions.pop_front();
        let Some(action) = action else {
            break;
        };
        match action {
            Action::Connect => {
                let weak = Rc::downgrade(ctx);
                bus::connect(move |result| {
                    if let Some(ctx) = weak.upgrade() {
                        on_bus_connected(&ctx, result);
                    }
                });
            }
            Action::ListNames { capture_id } => {
                let Some(connection) = ctx.borrow().connection() else {
                    continue;
                };
                let weak = Rc::downgrade(ctx);
                bus::list_names(&connection, move |result| {
                    if let Some(ctx) = weak.upgrade() {
                        run(&ctx, |state| state.on_names(capture_id, result));
                    }
                });
            }
            Action::GetOwner { capture_id, name } => {
                let Some(connection) = ctx.borrow().connection() else {
                    continue;
                };
                let callback_name = name.clone();
                let weak = Rc::downgrade(ctx);
                bus::get_name_owner(&connection, callback_name, move |result| {
                    if let Some(ctx) = weak.upgrade() {
                        run(&ctx, |state| state.on_owner(capture_id, name, result));
                    }
                });
            }
            Action::GetProperties { owner, request } => {
                let Some(connection) = ctx.borrow().connection() else {
                    continue;
                };
                let callback_owner = owner.clone();
                let weak = Rc::downgrade(ctx);
                bus::get_player_properties(&connection, callback_owner, move |result| {
                    if let Some(ctx) = weak.upgrade() {
                        run(&ctx, |state| state.on_properties(owner, request, result));
                    }
                });
            }
            Action::Pause { owner, token } => {
                let Some(connection) = ctx.borrow().connection() else {
                    continue;
                };
                let callback_owner = owner.clone();
                let weak = Rc::downgrade(ctx);
                bus::pause_player(&connection, callback_owner, move |result| {
                    if let Some(ctx) = weak.upgrade() {
                        run(&ctx, |state| state.on_pause_reply(&owner, token, result));
                    }
                });
            }
            Action::Play { owner, token } => {
                let Some(connection) = ctx.borrow().connection() else {
                    continue;
                };
                let callback_owner = owner.clone();
                let weak = Rc::downgrade(ctx);
                bus::play_player(&connection, callback_owner, move |result| {
                    if let Some(ctx) = weak.upgrade() {
                        run(&ctx, |state| state.on_play_reply(&owner, token, result));
                    }
                });
            }
        }
    }
}

fn on_bus_connected(ctx: &Rc<RefCell<MprisState>>, result: Result<DBusConnection, glib::Error>) {
    match result {
        Ok(connection) => {
            let weak = Rc::downgrade(ctx);
            let properties = bus::subscribe_properties(&connection, move |sender, parameters| {
                if let Some(ctx) = weak.upgrade() {
                    run(&ctx, |state| {
                        state.on_properties_changed(sender, parameters)
                    });
                }
            });
            let weak = Rc::downgrade(ctx);
            let owner_changes = bus::subscribe_name_owner_changed(&connection, move |parameters| {
                if let Some(ctx) = weak.upgrade() {
                    run(&ctx, |state| state.on_name_owner_changed(parameters));
                }
            });
            let mut state = ctx.borrow_mut();
            state.bus = BusState::Ready(connection);
            state.subscriptions.push(properties);
            state.subscriptions.push(owner_changes);
            let pending: Vec<u64> = state
                .captures
                .iter()
                .filter_map(|(id, capture)| {
                    (capture.ready && !capture.halted && !capture.finished && !capture.enumerated)
                        .then_some(*id)
                })
                .collect();
            for capture_id in pending {
                if let Some(capture) = state.captures.get_mut(&capture_id) {
                    capture.enumerated = true;
                }
                state.actions.push_back(Action::ListNames { capture_id });
            }
            state.settle_ready();
            drop(state);
            drain_actions(ctx);
        }
        Err(_) => {
            {
                let mut state = ctx.borrow_mut();
                state.bus = BusState::Failed;
                state.settle_ready();
            }
            drain_actions(ctx);
        }
    }
}

#[cfg(test)]
pub fn attach_connection(ctx: &Rc<RefCell<MprisState>>, connection: DBusConnection) {
    on_bus_connected(ctx, Ok(connection));
}

pub fn capture_started(ctx: &Rc<RefCell<MprisState>>, capture_id: u64) {
    run(ctx, |state| state.capture_started(capture_id));
}

pub fn recording_ready(ctx: &Rc<RefCell<MprisState>>, capture_id: u64) {
    run(ctx, |state| state.recording_ready(capture_id));
}

pub fn stop_pausing(ctx: &Rc<RefCell<MprisState>>, capture_id: u64) {
    run(ctx, |state| state.stop_pausing(capture_id));
}

pub fn capture_finished(ctx: &Rc<RefCell<MprisState>>, capture_id: u64) {
    run(ctx, |state| state.capture_finished(capture_id));
}

pub fn poll(ctx: &Rc<RefCell<MprisState>>) -> Vec<MediaEvent> {
    let mut state = ctx.borrow_mut();
    let closed = match &state.bus {
        BusState::Ready(connection) => connection.is_closed(),
        _ => false,
    };
    if closed {
        state.handle_bus_lost();
    }
    state.settle_ready();
    state.events.drain(..).collect()
}
