use std::time::Instant;

use crate::app::audio::Audio;
use crate::app::history::EntryId;
use crate::app::ports::{PasteError, TranscribeError};
use crate::app::target::Target;
use crate::config::{ConfigError, KeyError};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionId(u64);

impl SessionId {
    pub fn new(value: u64) -> Self {
        Self(value)
    }
}

pub(crate) enum Phase {
    Recording,
    Stopping,
    Processing,
    TransientFailure {
        audio: Audio,
        error: TranscribeError,
    },
    Review {
        draft: String,
        entry_id: Option<EntryId>,
    },
    SaveFailed {
        draft: String,
        entry_id: Option<EntryId>,
    },
    Inserting {
        draft: String,
        entry_id: Option<EntryId>,
    },
    TargetUnavailable {
        draft: String,
        error: PasteError,
    },
    MicUnavailable,
    Empty,
    ConfigError(ConfigError),
    KeyError(KeyError),
}

pub enum SessionView<'a> {
    Recording {
        started: Instant,
    },
    Stopping,
    Processing,
    TransientFailure {
        error: TranscribeError,
    },
    Review {
        draft: &'a str,
        target: Option<&'a Target>,
    },
    SaveFailed {
        draft: &'a str,
        target: Option<&'a Target>,
    },
    Inserting {
        draft: &'a str,
        target: Option<&'a Target>,
    },
    TargetUnavailable {
        draft: &'a str,
        target: Option<&'a Target>,
        error: PasteError,
    },
    MicUnavailable,
    Empty,
    ConfigError(&'a ConfigError),
    KeyError(&'a KeyError),
}

pub struct Session {
    id: SessionId,
    target: Option<Target>,
    phase: Phase,
    capture_id: Option<u64>,
    ready: bool,
    started: Option<Instant>,
}

impl Session {
    pub(crate) fn recording(
        id: SessionId,
        target: Option<Target>,
        capture_id: u64,
        started: Instant,
    ) -> Self {
        Self {
            id,
            target,
            phase: Phase::Recording,
            capture_id: Some(capture_id),
            ready: false,
            started: Some(started),
        }
    }

    pub(crate) fn with_phase(id: SessionId, phase: Phase) -> Self {
        Self {
            id,
            target: None,
            phase,
            capture_id: None,
            ready: false,
            started: None,
        }
    }

    pub fn id(&self) -> SessionId {
        self.id
    }

    pub fn target(&self) -> Option<&Target> {
        self.target.as_ref()
    }

    pub fn capture_id(&self) -> Option<u64> {
        self.capture_id
    }

    pub fn started(&self) -> Option<Instant> {
        self.started
    }

    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn mark_ready(&mut self) -> bool {
        if self.ready {
            return false;
        }
        self.ready = true;
        true
    }

    pub(crate) fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn view(&self) -> SessionView<'_> {
        let target = self.target.as_ref();
        match &self.phase {
            Phase::Recording => SessionView::Recording {
                started: self.started.unwrap_or_else(Instant::now),
            },
            Phase::Stopping => SessionView::Stopping,
            Phase::Processing => SessionView::Processing,
            Phase::TransientFailure { error, .. } => {
                SessionView::TransientFailure { error: *error }
            }
            Phase::Review { draft, .. } => SessionView::Review { draft, target },
            Phase::SaveFailed { draft, .. } => SessionView::SaveFailed { draft, target },
            Phase::Inserting { draft, .. } => SessionView::Inserting { draft, target },
            Phase::TargetUnavailable { draft, error } => SessionView::TargetUnavailable {
                draft,
                target,
                error: *error,
            },
            Phase::MicUnavailable => SessionView::MicUnavailable,
            Phase::Empty => SessionView::Empty,
            Phase::ConfigError(error) => SessionView::ConfigError(error),
            Phase::KeyError(error) => SessionView::KeyError(error),
        }
    }

    pub fn begin_stopping(&mut self) -> bool {
        if !matches!(self.phase, Phase::Recording) {
            return false;
        }
        self.phase = Phase::Stopping;
        true
    }

    pub fn finish_recording(&mut self) -> bool {
        if !matches!(self.phase, Phase::Recording | Phase::Stopping) {
            return false;
        }
        self.phase = Phase::Processing;
        true
    }

    pub fn capture_failed(&mut self) -> bool {
        if !matches!(self.phase, Phase::Recording | Phase::Stopping) {
            return false;
        }
        self.phase = Phase::MicUnavailable;
        true
    }

    pub fn transcription_failed(&mut self, audio: Audio, error: TranscribeError) -> bool {
        if !matches!(self.phase, Phase::Processing) {
            return false;
        }
        self.phase = Phase::TransientFailure { audio, error };
        true
    }

    pub fn transcription_completed(&mut self, draft: String, saved: Result<EntryId, ()>) -> bool {
        if !matches!(self.phase, Phase::Processing) {
            return false;
        }
        if draft.trim().is_empty() {
            self.phase = Phase::Empty;
            return true;
        }
        self.phase = match saved {
            Ok(entry_id) => Phase::Review {
                draft,
                entry_id: Some(entry_id),
            },
            Err(()) => Phase::SaveFailed {
                draft,
                entry_id: None,
            },
        };
        true
    }

    pub fn begin_retry(&mut self) -> Option<Audio> {
        let phase = std::mem::replace(&mut self.phase, Phase::Processing);
        match phase {
            Phase::TransientFailure { audio, .. } => Some(audio),
            other => {
                self.phase = other;
                None
            }
        }
    }

    pub fn review_save_target(&self) -> Option<(&str, Option<&EntryId>)> {
        match &self.phase {
            Phase::Review { draft, entry_id } => Some((draft, entry_id.as_ref())),
            _ => None,
        }
    }

    pub fn save_failed_draft(&self) -> Option<(&str, Option<&EntryId>)> {
        match &self.phase {
            Phase::SaveFailed { draft, entry_id } => Some((draft, entry_id.as_ref())),
            _ => None,
        }
    }

    pub fn mark_save_failed(&mut self) -> bool {
        let Phase::Review { draft, entry_id } = &mut self.phase else {
            return false;
        };
        let draft = std::mem::take(draft);
        let entry_id = entry_id.take();
        self.phase = Phase::SaveFailed { draft, entry_id };
        true
    }

    pub fn set_entry_id(&mut self, entry_id: EntryId) -> bool {
        match &mut self.phase {
            Phase::Review { entry_id: slot, .. } | Phase::SaveFailed { entry_id: slot, .. } => {
                *slot = Some(entry_id);
                true
            }
            _ => false,
        }
    }

    pub fn retry_save_succeeded(&mut self, entry_id: EntryId) -> bool {
        let Phase::SaveFailed { draft, .. } = &mut self.phase else {
            return false;
        };
        let draft = std::mem::take(draft);
        self.phase = Phase::Review {
            draft,
            entry_id: Some(entry_id),
        };
        true
    }

    pub fn begin_inserting(&mut self) -> bool {
        let Phase::Review { draft, entry_id } = &mut self.phase else {
            return false;
        };
        let draft = std::mem::take(draft);
        let entry_id = entry_id.take();
        self.phase = Phase::Inserting { draft, entry_id };
        true
    }

    pub fn mark_target_unavailable(&mut self, error: PasteError) -> bool {
        let Phase::Review { draft, .. } = &mut self.phase else {
            return false;
        };
        let draft = std::mem::take(draft);
        self.phase = Phase::TargetUnavailable { draft, error };
        true
    }

    pub fn insert_failed(&mut self, error: PasteError) -> bool {
        let Phase::Inserting { draft, .. } = &mut self.phase else {
            return false;
        };
        let draft = std::mem::take(draft);
        self.phase = Phase::TargetUnavailable { draft, error };
        true
    }

    pub fn edit_draft(&mut self, text: String) -> bool {
        match &mut self.phase {
            Phase::Review { draft, .. } | Phase::SaveFailed { draft, .. } => {
                *draft = text;
                true
            }
            _ => false,
        }
    }

    pub fn draft(&self) -> Option<&str> {
        match &self.phase {
            Phase::Review { draft, .. }
            | Phase::SaveFailed { draft, .. }
            | Phase::Inserting { draft, .. }
            | Phase::TargetUnavailable { draft, .. } => Some(draft),
            _ => None,
        }
    }

    pub fn clear_entry_id(&mut self, id: &EntryId) -> bool {
        match &mut self.phase {
            Phase::Review { entry_id, .. }
            | Phase::SaveFailed { entry_id, .. }
            | Phase::Inserting { entry_id, .. } => {
                if entry_id.as_ref() == Some(id) {
                    *entry_id = None;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    pub fn invalidate_target(&mut self, window_id: Option<u64>) -> bool {
        let Some(target) = &self.target else {
            return false;
        };
        if window_id.is_some() && window_id != Some(target.window_id) {
            return false;
        }
        self.target = None;
        true
    }

    pub fn set_key_error(&mut self, error: KeyError) -> bool {
        if matches!(self.phase, Phase::Processing) {
            self.phase = Phase::KeyError(error);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::audio::Audio;

    fn target(id: u64) -> Target {
        Target {
            window_id: id,
            app_id: "Alacritty".to_string(),
            title: "shell".to_string(),
        }
    }

    fn entry_id() -> EntryId {
        EntryId::new("entry-1".to_string())
    }

    #[test]
    fn recording_stops_and_processes() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());

        assert!(session.begin_stopping());
        assert!(session.finish_recording());

        assert!(matches!(session.phase(), Phase::Processing));
    }

    #[test]
    fn empty_transcription_creates_no_entry() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());
        session.begin_stopping();
        session.finish_recording();

        assert!(session.transcription_completed("   \n".to_string(), Ok(entry_id())));

        assert!(matches!(session.phase(), Phase::Empty));
        assert!(session.draft().is_none());
    }

    #[test]
    fn failed_transcription_keeps_audio_for_retry() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());
        session.begin_stopping();
        session.finish_recording();
        let audio = Audio::new(vec![1, 2, 3]).unwrap();

        assert!(session.transcription_failed(audio, TranscribeError::Transient));
        let retried = session.begin_retry();

        assert!(retried.is_some());
        assert!(matches!(session.phase(), Phase::Processing));
    }

    #[test]
    fn save_failure_keeps_draft_and_retry_restores_review() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());
        session.begin_stopping();
        session.finish_recording();
        session.transcription_completed("text".to_string(), Err(()));

        assert!(matches!(session.phase(), Phase::SaveFailed { .. }));
        assert!(session.retry_save_succeeded(entry_id()));
        assert!(matches!(session.phase(), Phase::Review { .. }));
    }

    #[test]
    fn insert_failure_keeps_draft_for_copy() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());
        session.begin_stopping();
        session.finish_recording();
        session.transcription_completed("text".to_string(), Ok(entry_id()));
        session.begin_inserting();

        assert!(session.insert_failed(PasteError::TargetUnavailable));

        assert_eq!(session.draft(), Some("text"));
        assert!(matches!(session.phase(), Phase::TargetUnavailable { .. }));
    }

    #[test]
    fn closed_window_invalidates_matching_target() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());

        assert!(!session.invalidate_target(Some(8)));
        assert!(session.invalidate_target(Some(7)));
        assert!(session.target().is_none());
    }

    #[test]
    fn disconnected_niri_invalidates_target() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());

        assert!(session.invalidate_target(None));
        assert!(session.target().is_none());
    }

    #[test]
    fn editing_only_applies_to_review_and_save_failed() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());
        session.begin_stopping();
        session.finish_recording();
        session.transcription_completed("old".to_string(), Ok(entry_id()));

        assert!(session.edit_draft("new".to_string()));
        assert_eq!(session.draft(), Some("new"));
        session.begin_inserting();
        assert!(!session.edit_draft("ignored".to_string()));
    }

    #[test]
    fn deleting_entry_clears_session_entry_id() {
        let mut session = Session::recording(SessionId::new(1), Some(target(7)), 3, Instant::now());
        session.begin_stopping();
        session.finish_recording();
        session.transcription_completed("text".to_string(), Ok(entry_id()));

        assert!(session.clear_entry_id(&entry_id()));
        assert!(
            session
                .review_save_target()
                .is_some_and(|(_, id)| id.is_none())
        );
    }
}
