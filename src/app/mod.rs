mod audio;
mod capture;
mod controller;
mod history;
mod ports;
mod session;
mod shortcut;
mod target;

pub use audio::{Audio, MAX_SAMPLES, SAMPLE_RATE};
pub use capture::{CaptureError, CaptureEvent, WaveformSlice};
pub use controller::{Controller, CopyOutcome, InsertOutcome, Ports, StartOutcome, TickOutcome};
pub use history::{EntryId, HistoryEntry, HistoryError, HistoryState};
pub use ports::{
    Capture, Clipboard, ClipboardError, HistoryStore, Niri, NiriEvent, PasteError, PasteRequest,
    PasteResult, Paster, Placement, PlacementWindow, TranscribeError, Transcriber,
    TranscriptionFailure, TranscriptionRequest, TranscriptionResult,
};
pub use session::SessionView;
pub use shortcut::{Key, Modifiers, PasteShortcut};
pub use target::Target;
