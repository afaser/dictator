pub const SAMPLE_RATE: u32 = 16_000;
pub const MAX_RECORD_SECONDS: u64 = 300;
pub const MAX_SAMPLES: usize = SAMPLE_RATE as usize * MAX_RECORD_SECONDS as usize;

pub struct Audio {
    samples: Vec<i16>,
}

impl Audio {
    pub fn new(samples: Vec<i16>) -> Option<Self> {
        if samples.len() > MAX_SAMPLES {
            return None;
        }
        Some(Self { samples })
    }

    pub fn empty() -> Self {
        Self {
            samples: Vec::new(),
        }
    }

    pub fn samples(&self) -> &[i16] {
        &self.samples
    }

    pub fn sample_rate(&self) -> u32 {
        SAMPLE_RATE
    }
}
