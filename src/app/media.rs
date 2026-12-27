#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaEvent {
    Settled { capture_id: u64 },
}

pub trait Media {
    fn capture_started(&mut self, capture_id: u64);
    fn recording_ready(&mut self, capture_id: u64);
    fn stop_pausing(&mut self, capture_id: u64);
    fn capture_finished(&mut self, capture_id: u64);
    fn poll(&mut self) -> Vec<MediaEvent>;
}
