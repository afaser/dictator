use std::io::Cursor;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hound::{SampleFormat, WavSpec, WavWriter};
use reqwest::blocking::multipart::{Form, Part};
use serde::Deserialize;

use crate::app::{
    Audio, TranscribeError, Transcriber, TranscriptionFailure, TranscriptionRequest,
    TranscriptionResult,
};

const ENDPOINT: &str = "https://opencode.ai/inference/openai/v1/audio/transcriptions";
const MODEL: &str = "gpt-transcribe";

pub struct ZenTranscriber {
    sender: Sender<TranscriptionResult>,
    receiver: Receiver<TranscriptionResult>,
}

impl ZenTranscriber {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self { sender, receiver }
    }
}

impl Transcriber for ZenTranscriber {
    fn transcribe(&self, request: TranscriptionRequest) -> Result<(), (Audio, TranscribeError)> {
        let sender = self.sender.clone();
        let session_id = request.session_id;
        let language = request.language;
        let key = request.key;
        let audio_slot = Arc::new(Mutex::new(Some(request.audio)));
        let thread_audio = Arc::clone(&audio_slot);
        let spawn = std::thread::Builder::new()
            .name("dictator-zen".to_string())
            .spawn(move || {
                let Some(audio) = thread_audio.lock().ok().and_then(|mut slot| slot.take()) else {
                    return;
                };
                let outcome = transcribe_blocking(&audio, language.as_deref(), &key);
                let result = match outcome {
                    Ok(text) => TranscriptionResult {
                        session_id,
                        outcome: Ok(text),
                    },
                    Err(error) => TranscriptionResult {
                        session_id,
                        outcome: Err(TranscriptionFailure { error, audio }),
                    },
                };
                let _ = sender.send(result);
            });
        if spawn.is_err() {
            let audio = audio_slot
                .lock()
                .ok()
                .and_then(|mut slot| slot.take())
                .unwrap_or_else(Audio::empty);
            return Err((audio, TranscribeError::Worker));
        }
        Ok(())
    }

    fn poll(&self) -> Vec<TranscriptionResult> {
        self.receiver.try_iter().collect()
    }
}

fn transcribe_blocking(
    audio: &Audio,
    language: Option<&str>,
    key: &str,
) -> Result<String, TranscribeError> {
    let wav = encode_wav(audio)?;
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| TranscribeError::Transient)?;
    let mut form = Form::new().text("model", MODEL);
    if let Some(language) = language {
        form = form.text("language", language.to_string());
    }
    let part = Part::bytes(wav)
        .file_name("audio.wav")
        .mime_str("audio/wav")
        .map_err(|_| TranscribeError::Worker)?;
    form = form.part("file", part);
    let response = client
        .post(endpoint())
        .bearer_auth(key)
        .multipart(form)
        .send()
        .map_err(|_| TranscribeError::Transient)?;
    let status = response.status();
    if !status.is_success() {
        if status.is_server_error() || status.as_u16() == 429 {
            return Err(TranscribeError::Transient);
        }
        return Err(TranscribeError::Rejected);
    }
    let body = response.text().map_err(|_| TranscribeError::Transient)?;
    let parsed: ZenResponse = serde_json::from_str(&body).map_err(|_| TranscribeError::Response)?;
    Ok(parsed.text.unwrap_or_default())
}

fn endpoint() -> String {
    if cfg!(debug_assertions) {
        if let Ok(value) = std::env::var("DICTATOR_ZEN_ENDPOINT") {
            if !value.is_empty() {
                return value;
            }
        }
    }
    ENDPOINT.to_string()
}

#[derive(Deserialize)]
struct ZenResponse {
    text: Option<String>,
}

fn encode_wav(audio: &Audio) -> Result<Vec<u8>, TranscribeError> {
    let spec = WavSpec {
        channels: 1,
        sample_rate: audio.sample_rate(),
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    };
    let mut buffer = Vec::new();
    {
        let cursor = Cursor::new(&mut buffer);
        let mut writer = WavWriter::new(cursor, spec).map_err(|_| TranscribeError::Worker)?;
        for sample in audio.samples().iter().copied() {
            writer
                .write_sample(sample)
                .map_err(|_| TranscribeError::Worker)?;
        }
        writer.finalize().map_err(|_| TranscribeError::Worker)?;
    }
    Ok(buffer)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::WavReader;

    #[test]
    fn encode_wav_preserves_samples() {
        let audio = Audio::new(vec![0, 100, -100, 32767]).unwrap();

        let wav = encode_wav(&audio).unwrap();
        let mut reader = WavReader::new(Cursor::new(wav)).unwrap();
        let spec = reader.spec();
        let samples: Vec<i16> = reader
            .samples::<i16>()
            .map(|sample| sample.unwrap())
            .collect();

        assert_eq!(spec.channels, 1);
        assert_eq!(spec.sample_rate, 16_000);
        assert_eq!(spec.bits_per_sample, 16);
        assert_eq!(samples, vec![0, 100, -100, 32767]);
    }
}
