use crate::app::audio::Audio;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaveformSlice {
    pub min: i16,
    pub max: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureError {
    Unavailable,
    Worker,
}

pub enum CaptureOutcome {
    Stopped { audio: Audio },
    Cancelled,
    Failed,
}

pub enum CaptureEvent {
    Ready {
        capture_id: u64,
    },
    Waveform {
        capture_id: u64,
        slice: WaveformSlice,
    },
    Finished {
        capture_id: u64,
        outcome: CaptureOutcome,
    },
}
