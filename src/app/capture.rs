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

pub enum CaptureEvent {
    Waveform {
        capture_id: u64,
        slice: WaveformSlice,
    },
    Stopped {
        capture_id: u64,
        audio: Audio,
    },
    Error {
        capture_id: u64,
    },
}
