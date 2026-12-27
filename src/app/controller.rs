use std::time::{Duration, Instant};

use crate::app::audio::Audio;
use crate::app::capture::{CaptureEvent, WaveformSlice};
use crate::app::history::HistoryState;
use crate::app::ports::{
    Capture, Clipboard, HistoryStore, Niri, NiriEvent, PasteError, PasteRequest, PasteResult,
    Paster, Transcriber, TranscriptionRequest, TranscriptionResult,
};
use crate::app::session::{Phase, Session, SessionId, SessionView};
use crate::config::{Config, ConfigError, Key, KeyError};

pub struct Ports {
    pub capture: Box<dyn Capture>,
    pub transcriber: Box<dyn Transcriber>,
    pub paster: Box<dyn Paster>,
    pub niri: Box<dyn Niri>,
    pub clipboard: Box<dyn Clipboard>,
    pub history_store: Box<dyn HistoryStore>,
}

pub enum StartOutcome {
    Started,
    PresentPanel,
}

pub struct TickOutcome {
    pub changed: bool,
    pub waveform: Vec<WaveformSlice>,
}

pub enum InsertOutcome {
    Ignored,
    SaveFailed,
    TargetUnavailable,
    ClipboardFailed,
    Pasting,
}

pub enum CopyOutcome {
    Ignored,
    Copied,
    Failed,
}

pub struct Controller {
    session: Option<Session>,
    next_session_id: u64,
    history: HistoryState,
    config: Config,
    config_error: Option<ConfigError>,
    key: Option<Key>,
    key_error: Option<KeyError>,
    ports: Ports,
    record_cap: Duration,
    startup_timeout: Duration,
}

impl Controller {
    pub fn new(
        config: Config,
        config_error: Option<ConfigError>,
        key: Option<Key>,
        key_error: Option<KeyError>,
        ports: Ports,
        record_cap: Duration,
        startup_timeout: Duration,
    ) -> Self {
        Self {
            session: None,
            next_session_id: 1,
            history: HistoryState::new(),
            config,
            config_error,
            key,
            key_error,
            ports,
            record_cap,
            startup_timeout,
        }
    }

    pub fn start_dictation(&mut self) -> StartOutcome {
        if self.session.is_some() {
            return StartOutcome::PresentPanel;
        }
        let id = SessionId::new(self.next_session_id);
        self.next_session_id = self.next_session_id.wrapping_add(1);
        if let Some(error) = self.config_error.clone() {
            self.session = Some(Session::with_phase(id, Phase::ConfigError(error)));
            return StartOutcome::Started;
        }
        if let Some(error) = self.key_error.clone() {
            self.session = Some(Session::with_phase(id, Phase::KeyError(error)));
            return StartOutcome::Started;
        }
        let target = self.ports.niri.focused_window();
        let capture_id = match self.ports.capture.start(self.config.source.clone()) {
            Ok(capture_id) => capture_id,
            Err(_) => {
                self.session = Some(Session::with_phase(id, Phase::MicUnavailable));
                return StartOutcome::Started;
            }
        };
        self.session = Some(Session::recording(id, target, capture_id, Instant::now()));
        StartOutcome::Started
    }

    pub fn tick(&mut self) -> TickOutcome {
        let mut changed = false;
        let mut waveform = Vec::new();
        let capture_events = self.ports.capture.poll();
        for event in capture_events {
            changed |= self.handle_capture_event(event, &mut waveform);
        }
        changed |= self.check_recording_limits();
        let niri_events = self.ports.niri.poll_events();
        for event in niri_events {
            changed |= self.handle_niri_event(event);
        }
        let transcription_results = self.ports.transcriber.poll();
        for result in transcription_results {
            changed |= self.handle_transcription_result(result);
        }
        let paste_results = self.ports.paster.poll();
        for result in paste_results {
            changed |= self.handle_paste_result(result);
        }
        TickOutcome { changed, waveform }
    }

    pub fn stop_recording(&mut self) -> bool {
        let started = self
            .session
            .as_mut()
            .map(|session| session.begin_stopping())
            .unwrap_or(false);
        if started {
            self.ports.capture.stop();
        }
        started
    }

    pub fn cancel(&mut self) -> bool {
        if self.session.take().is_none() {
            return false;
        }
        self.ports.capture.cancel();
        true
    }

    pub fn retry_transcription(&mut self) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        let Some(audio) = session.begin_retry() else {
            return false;
        };
        self.start_transcription(audio);
        true
    }

    pub fn retry_save(&mut self) -> bool {
        let Some(session) = self.session.as_ref() else {
            return false;
        };
        let Some((draft, entry_id)) = session.save_failed_draft() else {
            return false;
        };
        let draft = draft.to_string();
        let entry_id = entry_id.cloned();
        let saved = match entry_id {
            Some(id) => self.ports.history_store.update(&id, &draft).map(|()| id),
            None => self
                .ports
                .history_store
                .insert(&draft)
                .map(|entry| entry.id),
        };
        let Ok(id) = saved else {
            return false;
        };
        if let Some(session) = self.session.as_mut() {
            session.retry_save_succeeded(id);
        }
        self.refresh_history();
        true
    }

    pub fn confirm_insert(&mut self) -> InsertOutcome {
        let Some(session) = self.session.as_ref() else {
            return InsertOutcome::Ignored;
        };
        let Some((draft, entry_id)) = session.review_save_target() else {
            return InsertOutcome::Ignored;
        };
        if draft.trim().is_empty() {
            return InsertOutcome::Ignored;
        }
        let draft = draft.to_string();
        let entry_id = entry_id.cloned();
        let saved = match entry_id {
            Some(id) => self.ports.history_store.update(&id, &draft).map(|()| id),
            None => self
                .ports
                .history_store
                .insert(&draft)
                .map(|entry| entry.id),
        };
        let Ok(id) = saved else {
            if let Some(session) = self.session.as_mut() {
                session.mark_save_failed();
            }
            return InsertOutcome::SaveFailed;
        };
        if let Some(session) = self.session.as_mut() {
            session.set_entry_id(id);
        }
        self.refresh_history();
        let target = self
            .session
            .as_ref()
            .and_then(|session| session.target().cloned());
        let Some(target) = target else {
            if let Some(session) = self.session.as_mut() {
                session.mark_target_unavailable(PasteError::TargetUnavailable);
            }
            return InsertOutcome::TargetUnavailable;
        };
        if self.ports.clipboard.copy(&draft).is_err() {
            return InsertOutcome::ClipboardFailed;
        }
        let shortcut = self.config.paste_for(&target.app_id);
        let Some(session) = self.session.as_mut() else {
            return InsertOutcome::Ignored;
        };
        let session_id = session.id();
        if !session.begin_inserting() {
            return InsertOutcome::Ignored;
        }
        let request = PasteRequest {
            session_id,
            target,
            shortcut,
        };
        if self.ports.paster.paste(request).is_err() {
            if let Some(session) = self.session.as_mut() {
                session.insert_failed(PasteError::Worker);
            }
            return InsertOutcome::TargetUnavailable;
        }
        InsertOutcome::Pasting
    }

    pub fn copy_draft(&mut self) -> CopyOutcome {
        let Some(session) = self.session.as_ref() else {
            return CopyOutcome::Ignored;
        };
        let Some(draft) = session.draft() else {
            return CopyOutcome::Ignored;
        };
        if draft.trim().is_empty() {
            return CopyOutcome::Ignored;
        }
        match self.ports.clipboard.copy(draft) {
            Ok(()) => CopyOutcome::Copied,
            Err(_) => CopyOutcome::Failed,
        }
    }

    pub fn edit_draft(&mut self, text: String) -> bool {
        self.session
            .as_mut()
            .map(|session| session.edit_draft(text))
            .unwrap_or(false)
    }

    pub fn open_history(&mut self) -> bool {
        self.history.reload(&mut *self.ports.history_store)
    }

    pub fn history_state(&self) -> &HistoryState {
        &self.history
    }

    pub fn session_view(&self) -> Option<SessionView<'_>> {
        self.session.as_ref().map(|session| session.view())
    }

    pub fn select_history(&mut self, index: usize) -> bool {
        self.history.select(index)
    }

    pub fn select_history_next(&mut self) -> bool {
        self.history.select_next()
    }

    pub fn select_history_previous(&mut self) -> bool {
        self.history.select_previous()
    }

    pub fn select_history_first(&mut self) -> bool {
        self.history.select_first()
    }

    pub fn select_history_last(&mut self) -> bool {
        self.history.select_last()
    }

    pub fn copy_history_selected(&mut self) -> bool {
        self.history.copy_selected(&*self.ports.clipboard)
    }

    pub fn delete_history_selected(&mut self) -> bool {
        let deleted = self.history.delete_selected(&mut *self.ports.history_store);
        let Some(id) = deleted else {
            return false;
        };
        if let Some(session) = self.session.as_mut() {
            session.clear_entry_id(&id);
        }
        true
    }

    fn start_transcription(&mut self, audio: Audio) {
        let Some(session) = self.session.as_ref() else {
            return;
        };
        let session_id = session.id();
        let Some(key) = self.key.as_ref() else {
            if let Some(error) = self.key_error.clone() {
                if let Some(session) = self.session.as_mut() {
                    session.set_key_error(error);
                }
            }
            return;
        };
        let request = TranscriptionRequest {
            session_id,
            audio,
            language: self.config.language.clone(),
            key: key.value().to_string(),
        };
        if let Err((audio, error)) = self.ports.transcriber.transcribe(request) {
            if let Some(session) = self.session.as_mut() {
                session.transcription_failed(audio, error);
            }
        }
    }

    fn refresh_history(&mut self) {
        if self.history.loaded() {
            self.history.reload(&mut *self.ports.history_store);
        }
    }

    fn handle_capture_event(
        &mut self,
        event: CaptureEvent,
        waveform: &mut Vec<WaveformSlice>,
    ) -> bool {
        match event {
            CaptureEvent::Waveform { capture_id, slice } => {
                let Some(session) = self.session.as_mut() else {
                    return false;
                };
                if session.capture_id() != Some(capture_id)
                    || !matches!(session.phase(), Phase::Recording)
                {
                    return false;
                }
                session.mark_audio_seen();
                waveform.push(slice);
                false
            }
            CaptureEvent::Stopped { capture_id, audio } => {
                let action = self.session.as_mut().and_then(|session| {
                    if session.capture_id() != Some(capture_id) {
                        return None;
                    }
                    match session.phase() {
                        Phase::Stopping => session.finish_capture().then_some(true),
                        Phase::Recording => session.capture_failed().then_some(false),
                        _ => None,
                    }
                });
                match action {
                    Some(true) => {
                        self.start_transcription(audio);
                        true
                    }
                    Some(false) => true,
                    None => false,
                }
            }
            CaptureEvent::Error { capture_id } => {
                let Some(session) = self.session.as_mut() else {
                    return false;
                };
                if session.capture_id() != Some(capture_id) {
                    return false;
                }
                session.capture_failed()
            }
        }
    }

    fn check_recording_limits(&mut self) -> bool {
        let recording = self
            .session
            .as_ref()
            .and_then(|session| match session.phase() {
                Phase::Recording => Some((session.started(), session.audio_seen())),
                _ => None,
            });
        let Some((started, audio_seen)) = recording else {
            return false;
        };
        let Some(started) = started else {
            return false;
        };
        let elapsed = started.elapsed();
        if !audio_seen && elapsed >= self.startup_timeout {
            self.ports.capture.cancel();
            if let Some(session) = self.session.as_mut() {
                session.capture_failed();
            }
            return true;
        }
        if elapsed >= self.record_cap {
            self.ports.capture.stop();
            if let Some(session) = self.session.as_mut() {
                session.begin_stopping();
            }
            return true;
        }
        false
    }

    fn handle_niri_event(&mut self, event: NiriEvent) -> bool {
        let Some(session) = self.session.as_mut() else {
            return false;
        };
        match event {
            NiriEvent::WindowClosed(id) => session.invalidate_target(Some(id)),
            NiriEvent::Disconnected => session.invalidate_target(None),
        }
    }

    fn handle_transcription_result(&mut self, result: TranscriptionResult) -> bool {
        let matches = self
            .session
            .as_ref()
            .map(|session| {
                session.id() == result.session_id && matches!(session.phase(), Phase::Processing)
            })
            .unwrap_or(false);
        if !matches {
            return false;
        }
        match result.outcome {
            Ok(text) => {
                if text.trim().is_empty() {
                    if let Some(session) = self.session.as_mut() {
                        session.transcription_completed(text, Err(()));
                    }
                    return true;
                }
                let saved = self
                    .ports
                    .history_store
                    .insert(&text)
                    .map(|entry| entry.id)
                    .map_err(|_| ());
                if let Some(session) = self.session.as_mut() {
                    session.transcription_completed(text, saved);
                }
                self.refresh_history();
                true
            }
            Err(failure) => {
                if let Some(session) = self.session.as_mut() {
                    session.transcription_failed(failure.audio, failure.error);
                }
                true
            }
        }
    }

    fn handle_paste_result(&mut self, result: PasteResult) -> bool {
        let matches = self
            .session
            .as_ref()
            .map(|session| {
                session.id() == result.session_id
                    && matches!(session.phase(), Phase::Inserting { .. })
            })
            .unwrap_or(false);
        if !matches {
            return false;
        }
        match result.outcome {
            Ok(()) => {
                self.session = None;
            }
            Err(error) => {
                if let Some(session) = self.session.as_mut() {
                    session.insert_failed(error);
                }
            }
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::capture::{CaptureError, CaptureEvent, WaveformSlice};
    use crate::app::history::{EntryId, HistoryEntry, HistoryError};
    use crate::app::ports::{
        Capture, Clipboard, ClipboardError, HistoryStore, Niri, NiriEvent, PasteError,
        PasteRequest, PasteResult, Paster, TranscribeError, Transcriber, TranscriptionFailure,
        TranscriptionRequest, TranscriptionResult,
    };
    use crate::app::session::SessionView;
    use crate::app::shortcut::PasteShortcut;
    use crate::app::target::Target;
    use crate::config::{Config, ConfigError, Key, KeyError};
    use std::collections::VecDeque;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    struct FakeCaptureState {
        started: Vec<Option<String>>,
        stopped: usize,
        cancelled: usize,
        events: VecDeque<CaptureEvent>,
        next_id: u64,
        fail_start: bool,
    }

    struct FakeCapture {
        state: Arc<Mutex<FakeCaptureState>>,
    }

    impl Capture for FakeCapture {
        fn start(&mut self, source: Option<String>) -> Result<u64, CaptureError> {
            let mut state = self.state.lock().unwrap();
            if state.fail_start {
                return Err(CaptureError::Unavailable);
            }
            state.started.push(source);
            let id = state.next_id;
            state.next_id += 1;
            Ok(id)
        }

        fn stop(&mut self) {
            self.state.lock().unwrap().stopped += 1;
        }

        fn cancel(&mut self) {
            self.state.lock().unwrap().cancelled += 1;
        }

        fn poll(&mut self) -> Vec<CaptureEvent> {
            self.state.lock().unwrap().events.drain(..).collect()
        }
    }

    struct FakeTranscriberState {
        requests: Vec<TranscriptionRequest>,
        results: VecDeque<TranscriptionResult>,
        fail_spawn: bool,
    }

    struct FakeTranscriber {
        state: Arc<Mutex<FakeTranscriberState>>,
    }

    impl Transcriber for FakeTranscriber {
        fn transcribe(
            &self,
            request: TranscriptionRequest,
        ) -> Result<(), (Audio, TranscribeError)> {
            let mut state = self.state.lock().unwrap();
            if state.fail_spawn {
                return Err((request.audio, TranscribeError::Worker));
            }
            state.requests.push(request);
            Ok(())
        }

        fn poll(&self) -> Vec<TranscriptionResult> {
            self.state.lock().unwrap().results.drain(..).collect()
        }
    }

    struct FakePasterState {
        requests: Vec<PasteRequest>,
        results: VecDeque<PasteResult>,
        fail_spawn: bool,
    }

    struct FakePaster {
        state: Arc<Mutex<FakePasterState>>,
    }

    impl Paster for FakePaster {
        fn paste(&self, request: PasteRequest) -> Result<(), PasteError> {
            let mut state = self.state.lock().unwrap();
            if state.fail_spawn {
                return Err(PasteError::Worker);
            }
            state.requests.push(request);
            Ok(())
        }

        fn poll(&self) -> Vec<PasteResult> {
            self.state.lock().unwrap().results.drain(..).collect()
        }
    }

    struct FakeNiriState {
        focused: Option<Target>,
        events: VecDeque<NiriEvent>,
    }

    struct FakeNiri {
        state: Arc<Mutex<FakeNiriState>>,
    }

    impl Niri for FakeNiri {
        fn focused_window(&self) -> Option<Target> {
            self.state.lock().unwrap().focused.clone()
        }

        fn poll_events(&self) -> Vec<NiriEvent> {
            self.state.lock().unwrap().events.drain(..).collect()
        }
    }

    struct FakeClipboardState {
        copied: Vec<String>,
        fail: bool,
    }

    struct FakeClipboard {
        state: Arc<Mutex<FakeClipboardState>>,
    }

    impl Clipboard for FakeClipboard {
        fn copy(&self, text: &str) -> Result<(), ClipboardError> {
            let mut state = self.state.lock().unwrap();
            if state.fail {
                return Err(ClipboardError);
            }
            state.copied.push(text.to_string());
            Ok(())
        }
    }

    struct FakeHistoryStoreState {
        entries: Vec<HistoryEntry>,
        next_id: u64,
        fail_list: bool,
        fail_insert: bool,
        fail_update: bool,
        fail_delete: bool,
    }

    struct FakeHistoryStore {
        state: Arc<Mutex<FakeHistoryStoreState>>,
    }

    impl HistoryStore for FakeHistoryStore {
        fn list(&mut self) -> Result<Vec<HistoryEntry>, HistoryError> {
            let state = self.state.lock().unwrap();
            if state.fail_list {
                return Err(HistoryError);
            }
            Ok(state.entries.clone())
        }

        fn insert(&mut self, text: &str) -> Result<HistoryEntry, HistoryError> {
            let mut state = self.state.lock().unwrap();
            if state.fail_insert {
                return Err(HistoryError);
            }
            let id = EntryId::new(format!("id-{}", state.next_id));
            state.next_id += 1;
            let entry = HistoryEntry {
                id,
                created_at: 0,
                text: text.to_string(),
            };
            state.entries.insert(0, entry.clone());
            Ok(entry)
        }

        fn update(&mut self, id: &EntryId, text: &str) -> Result<(), HistoryError> {
            let mut state = self.state.lock().unwrap();
            if state.fail_update {
                return Err(HistoryError);
            }
            let Some(entry) = state.entries.iter_mut().find(|entry| &entry.id == id) else {
                return Err(HistoryError);
            };
            entry.text = text.to_string();
            Ok(())
        }

        fn delete(&mut self, id: &EntryId) -> Result<(), HistoryError> {
            let mut state = self.state.lock().unwrap();
            if state.fail_delete {
                return Err(HistoryError);
            }
            state.entries.retain(|entry| &entry.id != id);
            Ok(())
        }
    }

    struct Fixture {
        controller: Controller,
        capture: Arc<Mutex<FakeCaptureState>>,
        transcriber: Arc<Mutex<FakeTranscriberState>>,
        paster: Arc<Mutex<FakePasterState>>,
        niri: Arc<Mutex<FakeNiriState>>,
        clipboard: Arc<Mutex<FakeClipboardState>>,
        history: Arc<Mutex<FakeHistoryStoreState>>,
    }

    fn target(id: u64) -> Target {
        Target {
            window_id: id,
            app_id: "Alacritty".to_string(),
            title: "shell".to_string(),
        }
    }

    fn audio() -> Audio {
        Audio::new(vec![1, 2, 3]).unwrap()
    }

    fn fixture_with(
        config: Config,
        config_error: Option<ConfigError>,
        key: Option<Key>,
        key_error: Option<KeyError>,
        record_cap: Duration,
        startup_timeout: Duration,
    ) -> Fixture {
        let capture = Arc::new(Mutex::new(FakeCaptureState {
            started: Vec::new(),
            stopped: 0,
            cancelled: 0,
            events: VecDeque::new(),
            next_id: 1,
            fail_start: false,
        }));
        let transcriber = Arc::new(Mutex::new(FakeTranscriberState {
            requests: Vec::new(),
            results: VecDeque::new(),
            fail_spawn: false,
        }));
        let paster = Arc::new(Mutex::new(FakePasterState {
            requests: Vec::new(),
            results: VecDeque::new(),
            fail_spawn: false,
        }));
        let niri = Arc::new(Mutex::new(FakeNiriState {
            focused: Some(target(7)),
            events: VecDeque::new(),
        }));
        let clipboard = Arc::new(Mutex::new(FakeClipboardState {
            copied: Vec::new(),
            fail: false,
        }));
        let history = Arc::new(Mutex::new(FakeHistoryStoreState {
            entries: Vec::new(),
            next_id: 1,
            fail_list: false,
            fail_insert: false,
            fail_update: false,
            fail_delete: false,
        }));
        let ports = Ports {
            capture: Box::new(FakeCapture {
                state: Arc::clone(&capture),
            }),
            transcriber: Box::new(FakeTranscriber {
                state: Arc::clone(&transcriber),
            }),
            paster: Box::new(FakePaster {
                state: Arc::clone(&paster),
            }),
            niri: Box::new(FakeNiri {
                state: Arc::clone(&niri),
            }),
            clipboard: Box::new(FakeClipboard {
                state: Arc::clone(&clipboard),
            }),
            history_store: Box::new(FakeHistoryStore {
                state: Arc::clone(&history),
            }),
        };
        let controller = Controller::new(
            config,
            config_error,
            key,
            key_error,
            ports,
            record_cap,
            startup_timeout,
        );
        Fixture {
            controller,
            capture,
            transcriber,
            paster,
            niri,
            clipboard,
            history,
        }
    }

    fn fixture() -> Fixture {
        fixture_with(
            Config::default(),
            None,
            Some(Key::for_test("secret")),
            None,
            Duration::from_secs(5),
            Duration::from_secs(5),
        )
    }

    fn session_id(fixture: &Fixture) -> SessionId {
        fixture.controller.session.as_ref().unwrap().id()
    }

    fn push_stopped(fixture: &Fixture, capture_id: u64, audio: Audio) {
        fixture
            .capture
            .lock()
            .unwrap()
            .events
            .push_back(CaptureEvent::Stopped { capture_id, audio });
    }

    fn push_transcription(
        fixture: &Fixture,
        session_id: SessionId,
        outcome: Result<String, TranscriptionFailure>,
    ) {
        fixture
            .transcriber
            .lock()
            .unwrap()
            .results
            .push_back(TranscriptionResult {
                session_id,
                outcome,
            });
    }

    fn push_paste(fixture: &Fixture, session_id: SessionId, outcome: Result<(), PasteError>) {
        fixture
            .paster
            .lock()
            .unwrap()
            .results
            .push_back(PasteResult {
                session_id,
                outcome,
            });
    }

    fn start_and_stop(fixture: &mut Fixture) -> SessionId {
        fixture.controller.start_dictation();
        let id = session_id(fixture);
        let capture_id = fixture
            .controller
            .session
            .as_ref()
            .unwrap()
            .capture_id()
            .unwrap();
        fixture.controller.stop_recording();
        push_stopped(fixture, capture_id, audio());
        fixture.controller.tick();
        id
    }

    fn review_with_text(fixture: &mut Fixture, text: &str) -> SessionId {
        let id = start_and_stop(fixture);
        push_transcription(fixture, id, Ok(text.to_string()));
        fixture.controller.tick();
        id
    }

    #[test]
    fn config_error_blocks_capture() {
        let mut fixture = fixture_with(
            Config::default(),
            Some(ConfigError {
                path: PathBuf::from("config.kdl"),
                line: 2,
                message: "bad".to_string(),
            }),
            Some(Key::for_test("secret")),
            None,
            Duration::from_secs(5),
            Duration::from_secs(5),
        );

        fixture.controller.start_dictation();

        assert!(fixture.capture.lock().unwrap().started.is_empty());
        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::ConfigError(_))
        ));
    }

    #[test]
    fn key_error_blocks_capture() {
        let mut fixture = fixture_with(
            Config::default(),
            None,
            None,
            Some(KeyError::missing_for_test(PathBuf::from("zen.key"))),
            Duration::from_secs(5),
            Duration::from_secs(5),
        );

        fixture.controller.start_dictation();

        assert!(fixture.capture.lock().unwrap().started.is_empty());
        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::KeyError(_))
        ));
    }

    #[test]
    fn second_invocation_keeps_active_session_and_target() {
        let mut fixture = fixture();
        fixture.controller.start_dictation();
        fixture.niri.lock().unwrap().focused = Some(target(8));

        let outcome = fixture.controller.start_dictation();

        assert!(matches!(outcome, StartOutcome::PresentPanel));
        assert_eq!(fixture.capture.lock().unwrap().started.len(), 1);
        assert_eq!(
            fixture
                .controller
                .session
                .as_ref()
                .unwrap()
                .target()
                .map(|target| target.window_id),
            Some(7)
        );
    }

    #[test]
    fn microphone_unavailable_shows_error_and_no_transcription() {
        let mut fixture = fixture();
        fixture.capture.lock().unwrap().fail_start = true;

        fixture.controller.start_dictation();

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::MicUnavailable)
        ));
        assert!(fixture.transcriber.lock().unwrap().requests.is_empty());
    }

    #[test]
    fn cancel_before_upload_discards_audio_and_creates_no_history() {
        let mut fixture = fixture();
        fixture.controller.start_dictation();
        let capture_id = fixture
            .controller
            .session
            .as_ref()
            .unwrap()
            .capture_id()
            .unwrap();
        fixture.controller.stop_recording();

        fixture.controller.cancel();
        push_stopped(&fixture, capture_id, audio());
        fixture.controller.tick();

        assert_eq!(fixture.capture.lock().unwrap().cancelled, 1);
        assert!(fixture.transcriber.lock().unwrap().requests.is_empty());
        assert!(fixture.history.lock().unwrap().entries.is_empty());
        assert!(fixture.controller.session.is_none());
    }

    #[test]
    fn cancel_during_processing_ignores_late_result() {
        let mut fixture = fixture();
        let id = start_and_stop(&mut fixture);

        fixture.controller.cancel();
        push_transcription(&fixture, id, Ok("text".to_string()));
        fixture.controller.tick();

        assert!(fixture.history.lock().unwrap().entries.is_empty());
        assert!(fixture.controller.session.is_none());
    }

    #[test]
    fn transient_failure_retries_with_same_audio() {
        let mut fixture = fixture();
        let id = start_and_stop(&mut fixture);
        push_transcription(
            &fixture,
            id,
            Err(TranscriptionFailure {
                error: TranscribeError::Transient,
                audio: audio(),
            }),
        );
        fixture.controller.tick();

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::TransientFailure { .. })
        ));
        assert!(fixture.controller.retry_transcription());
        let requests = fixture.transcriber.lock().unwrap();
        assert_eq!(requests.requests.len(), 2);
        assert_eq!(requests.requests[1].audio.samples(), &[1, 2, 3]);
        drop(requests);
        push_transcription(&fixture, id, Ok("text".to_string()));
        fixture.controller.tick();

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::Review { draft: "text", .. })
        ));
        assert_eq!(fixture.history.lock().unwrap().entries.len(), 1);
    }

    #[test]
    fn empty_transcription_creates_no_history() {
        let mut fixture = fixture();

        review_with_text(&mut fixture, "   \n");

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::Empty)
        ));
        assert!(fixture.history.lock().unwrap().entries.is_empty());
        assert!(fixture.paster.lock().unwrap().requests.is_empty());
    }

    #[test]
    fn save_failure_blocks_paste_and_keeps_draft() {
        let mut fixture = fixture();
        fixture.history.lock().unwrap().fail_insert = true;

        review_with_text(&mut fixture, "text");

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::SaveFailed { draft: "text", .. })
        ));
        assert!(matches!(
            fixture.controller.confirm_insert(),
            InsertOutcome::Ignored
        ));
        assert!(fixture.paster.lock().unwrap().requests.is_empty());
        assert!(matches!(
            fixture.controller.copy_draft(),
            CopyOutcome::Copied
        ));
        assert_eq!(fixture.clipboard.lock().unwrap().copied, vec!["text"]);
        fixture.history.lock().unwrap().fail_insert = false;
        assert!(fixture.controller.retry_save());
        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::Review { .. })
        ));
        assert_eq!(fixture.history.lock().unwrap().entries.len(), 1);
    }

    #[test]
    fn insert_with_unavailable_target_saves_text_and_sends_no_keys() {
        let mut fixture = fixture();
        fixture.niri.lock().unwrap().focused = None;

        review_with_text(&mut fixture, "text");
        let outcome = fixture.controller.confirm_insert();

        assert!(matches!(outcome, InsertOutcome::TargetUnavailable));
        assert_eq!(fixture.history.lock().unwrap().entries.len(), 1);
        assert!(fixture.paster.lock().unwrap().requests.is_empty());
        assert!(fixture.clipboard.lock().unwrap().copied.is_empty());
        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::TargetUnavailable { draft: "text", .. })
        ));
    }

    #[test]
    fn insert_with_available_target_uses_app_shortcut_and_closes_on_success() {
        let config = Config::parse(
            "paste \"Ctrl+V\"\napp \"Alacritty\" {\n    paste \"Ctrl+Shift+V\"\n}\n",
            std::path::Path::new("config.kdl"),
        )
        .unwrap();
        let mut fixture = fixture_with(
            config,
            None,
            Some(Key::for_test("secret")),
            None,
            Duration::from_secs(5),
            Duration::from_secs(5),
        );
        let id = review_with_text(&mut fixture, "text");

        let outcome = fixture.controller.confirm_insert();

        assert!(matches!(outcome, InsertOutcome::Pasting));
        let paster = fixture.paster.lock().unwrap();
        assert_eq!(paster.requests.len(), 1);
        assert_eq!(paster.requests[0].session_id, id);
        assert_eq!(paster.requests[0].target.window_id, 7);
        assert_eq!(
            paster.requests[0].shortcut,
            PasteShortcut::parse("Ctrl+Shift+V").unwrap()
        );
        drop(paster);
        assert_eq!(fixture.clipboard.lock().unwrap().copied, vec!["text"]);
        push_paste(&fixture, id, Ok(()));
        fixture.controller.tick();
        assert!(fixture.controller.session.is_none());
    }

    #[test]
    fn paste_failure_keeps_text_for_copy() {
        let mut fixture = fixture();
        let id = review_with_text(&mut fixture, "text");
        fixture.controller.confirm_insert();

        push_paste(&fixture, id, Err(PasteError::TargetUnavailable));
        fixture.controller.tick();

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::TargetUnavailable { draft: "text", .. })
        ));
    }

    #[test]
    fn closed_window_invalidates_target_before_insert() {
        let mut fixture = fixture();
        fixture.controller.start_dictation();
        fixture
            .niri
            .lock()
            .unwrap()
            .events
            .push_back(NiriEvent::WindowClosed(7));
        fixture.controller.tick();
        let capture_id = fixture
            .controller
            .session
            .as_ref()
            .unwrap()
            .capture_id()
            .unwrap();
        fixture.controller.stop_recording();
        push_stopped(&fixture, capture_id, audio());
        fixture.controller.tick();
        let id = session_id(&fixture);
        push_transcription(&fixture, id, Ok("text".to_string()));
        fixture.controller.tick();

        let outcome = fixture.controller.confirm_insert();

        assert!(matches!(outcome, InsertOutcome::TargetUnavailable));
        assert!(fixture.paster.lock().unwrap().requests.is_empty());
    }

    #[test]
    fn niri_disconnected_invalidates_target() {
        let mut fixture = fixture();
        fixture.controller.start_dictation();
        fixture
            .niri
            .lock()
            .unwrap()
            .events
            .push_back(NiriEvent::Disconnected);
        fixture.controller.tick();
        let capture_id = fixture
            .controller
            .session
            .as_ref()
            .unwrap()
            .capture_id()
            .unwrap();
        fixture.controller.stop_recording();
        push_stopped(&fixture, capture_id, audio());
        fixture.controller.tick();
        let id = session_id(&fixture);
        push_transcription(&fixture, id, Ok("text".to_string()));
        fixture.controller.tick();

        let outcome = fixture.controller.confirm_insert();

        assert!(matches!(outcome, InsertOutcome::TargetUnavailable));
        assert!(fixture.paster.lock().unwrap().requests.is_empty());
    }

    #[test]
    fn recording_cap_stops_capture() {
        let mut fixture = fixture_with(
            Config::default(),
            None,
            Some(Key::for_test("secret")),
            None,
            Duration::from_millis(20),
            Duration::from_secs(5),
        );
        fixture.controller.start_dictation();
        let capture_id = fixture
            .controller
            .session
            .as_ref()
            .unwrap()
            .capture_id()
            .unwrap();
        fixture
            .capture
            .lock()
            .unwrap()
            .events
            .push_back(CaptureEvent::Waveform {
                capture_id,
                slice: WaveformSlice { min: -1, max: 1 },
            });
        std::thread::sleep(Duration::from_millis(30));

        fixture.controller.tick();

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::Stopping)
        ));
        assert_eq!(fixture.capture.lock().unwrap().stopped, 1);
        push_stopped(&fixture, capture_id, audio());
        fixture.controller.tick();
        assert_eq!(fixture.transcriber.lock().unwrap().requests.len(), 1);
    }

    #[test]
    fn startup_timeout_reports_microphone_error() {
        let mut fixture = fixture_with(
            Config::default(),
            None,
            Some(Key::for_test("secret")),
            None,
            Duration::from_secs(5),
            Duration::from_millis(20),
        );
        fixture.controller.start_dictation();
        std::thread::sleep(Duration::from_millis(30));

        fixture.controller.tick();

        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::MicUnavailable)
        ));
        assert_eq!(fixture.capture.lock().unwrap().cancelled, 1);
        assert!(fixture.transcriber.lock().unwrap().requests.is_empty());
    }

    #[test]
    fn history_delete_clears_session_entry_id() {
        let mut fixture = fixture();
        review_with_text(&mut fixture, "text");
        fixture.controller.open_history();

        assert!(fixture.controller.delete_history_selected());
        assert!(fixture.history.lock().unwrap().entries.is_empty());
        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::Review { .. })
        ));
        assert!(matches!(
            fixture.controller.confirm_insert(),
            InsertOutcome::Pasting
        ));
        assert_eq!(fixture.history.lock().unwrap().entries.len(), 1);
    }

    #[test]
    fn copy_draft_does_not_send_paste_or_close() {
        let mut fixture = fixture();
        review_with_text(&mut fixture, "text");

        let outcome = fixture.controller.copy_draft();

        assert!(matches!(outcome, CopyOutcome::Copied));
        assert_eq!(fixture.clipboard.lock().unwrap().copied, vec!["text"]);
        assert!(fixture.paster.lock().unwrap().requests.is_empty());
        assert!(matches!(
            fixture.controller.session_view(),
            Some(SessionView::Review { .. })
        ));
    }

    #[test]
    fn edit_draft_updates_review_and_saved_entry() {
        let mut fixture = fixture();
        review_with_text(&mut fixture, "old");

        assert!(fixture.controller.edit_draft("new".to_string()));
        assert!(matches!(
            fixture.controller.confirm_insert(),
            InsertOutcome::Pasting
        ));

        assert_eq!(fixture.history.lock().unwrap().entries[0].text, "new");
        assert_eq!(fixture.clipboard.lock().unwrap().copied, vec!["new"]);
    }

    #[test]
    fn open_history_does_not_start_capture() {
        let mut fixture = fixture();

        assert!(fixture.controller.open_history());

        assert!(fixture.capture.lock().unwrap().started.is_empty());
        assert!(fixture.controller.history_state().loaded());
    }
}
