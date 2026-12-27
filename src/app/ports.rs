use crate::app::audio::Audio;
use crate::app::capture::{CaptureError, CaptureEvent};
use crate::app::history::{EntryId, HistoryEntry, HistoryError};
use crate::app::session::SessionId;
use crate::app::shortcut::PasteShortcut;
use crate::app::target::Target;

pub trait Capture {
    fn start(&mut self, source: Option<String>) -> Result<u64, CaptureError>;
    fn stop(&mut self);
    fn cancel(&mut self);
    fn poll(&mut self) -> Vec<CaptureEvent>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TranscribeError {
    Transient,
    Rejected,
    Response,
    Worker,
}

impl TranscribeError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Transient | Self::Worker => {
                "The service didn't respond. Retry with the same recording."
            }
            Self::Rejected => "The service rejected the request. Check the Zen key and try again.",
            Self::Response => "The service returned an unreadable response. Retry the recording.",
        }
    }
}

pub struct TranscriptionRequest {
    pub session_id: SessionId,
    pub audio: Audio,
    pub language: Option<String>,
    pub key: String,
}

pub struct TranscriptionFailure {
    pub error: TranscribeError,
    pub audio: Audio,
}

pub struct TranscriptionResult {
    pub session_id: SessionId,
    pub outcome: Result<String, TranscriptionFailure>,
}

pub trait Transcriber {
    fn transcribe(&self, request: TranscriptionRequest) -> Result<(), (Audio, TranscribeError)>;
    fn poll(&self) -> Vec<TranscriptionResult>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteError {
    TargetUnavailable,
    Keyboard,
    Worker,
}

impl PasteError {
    pub fn heading(self) -> &'static str {
        match self {
            Self::TargetUnavailable => "Original window unavailable",
            Self::Keyboard | Self::Worker => "Couldn't send paste shortcut",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::TargetUnavailable => "Saved to history. No paste shortcut sent.",
            Self::Keyboard | Self::Worker => "Saved to history. Copy the text instead.",
        }
    }
}

pub struct PasteRequest {
    pub session_id: SessionId,
    pub target: Target,
    pub shortcut: PasteShortcut,
}

pub struct PasteResult {
    pub session_id: SessionId,
    pub outcome: Result<(), PasteError>,
}

pub trait Paster {
    fn paste(&self, request: PasteRequest) -> Result<(), PasteError>;
    fn poll(&self) -> Vec<PasteResult>;
}

pub enum NiriEvent {
    WindowClosed(u64),
    Disconnected,
}

pub trait Niri {
    fn focused_window(&self) -> Option<Target>;
    fn poll_events(&self) -> Vec<NiriEvent>;
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PlacementWindow {
    Panel,
    History,
}

pub trait Placement {
    fn window_visible(&self, window: PlacementWindow, visible: bool);
    fn refresh_outputs(&self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipboardError;

pub trait Clipboard {
    fn copy(&self, text: &str) -> Result<(), ClipboardError>;
}

pub trait HistoryStore {
    fn list(&mut self) -> Result<Vec<HistoryEntry>, HistoryError>;
    fn insert(&mut self, text: &str) -> Result<HistoryEntry, HistoryError>;
    fn update(&mut self, id: &EntryId, text: &str) -> Result<(), HistoryError>;
    fn delete(&mut self, id: &EntryId) -> Result<(), HistoryError>;
}
