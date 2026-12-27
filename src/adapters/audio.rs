use std::cell::RefCell;
use std::io::Cursor;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use pw::spa::param::ParamType;
use pw::spa::param::audio::{AudioFormat, AudioInfoRaw};
use pw::spa::param::format::{MediaSubtype, MediaType};
use pw::spa::param::format_utils;
use pw::spa::pod::Pod;
use pw::spa::pod::serialize::PodSerializer;
use pw::spa::utils::Direction;
use pw::stream::{StreamBox, StreamFlags, StreamState};

use crate::app::{
    Audio, Capture, CaptureError, CaptureEvent, CaptureOutcome, MAX_SAMPLES, SAMPLE_RATE,
    WaveformSlice,
};

const SLICE_SAMPLES: usize = SAMPLE_RATE as usize / 50;

struct CaptureControl {
    stop: AtomicBool,
    cancel: AtomicBool,
    failed: AtomicBool,
    ready: AtomicBool,
}

impl CaptureControl {
    fn new() -> Self {
        Self {
            stop: AtomicBool::new(false),
            cancel: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            ready: AtomicBool::new(false),
        }
    }

    fn request_stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn request_cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.stop.store(true, Ordering::Relaxed);
    }

    fn fail(&self) {
        self.failed.store(true, Ordering::Relaxed);
        self.stop.store(true, Ordering::Relaxed);
    }

    fn should_exit(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn has_failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }

    fn mark_ready(&self) -> bool {
        !self.ready.swap(true, Ordering::Relaxed)
    }
}

struct ActiveCapture {
    control: Arc<CaptureControl>,
}

pub struct PipeWireCapture {
    sender: Sender<CaptureEvent>,
    receiver: Receiver<CaptureEvent>,
    active: Option<ActiveCapture>,
    next_id: u64,
}

impl PipeWireCapture {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            sender,
            receiver,
            active: None,
            next_id: 1,
        }
    }
}

impl Capture for PipeWireCapture {
    fn start(&mut self, source: Option<String>) -> Result<u64, CaptureError> {
        if let Some(active) = self.active.take() {
            active.control.request_cancel();
        }
        let capture_id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let control = Arc::new(CaptureControl::new());
        let buffer = Arc::new(Mutex::new(CaptureBuffer::new(
            self.sender.clone(),
            capture_id,
            Arc::clone(&control),
        )));
        let thread_control = Arc::clone(&control);
        let thread_buffer = Arc::clone(&buffer);
        let sender = self.sender.clone();
        let spawn = std::thread::Builder::new()
            .name("dictator-capture".to_string())
            .spawn(move || {
                run_capture(capture_id, source, thread_control, thread_buffer, sender);
            });
        if spawn.is_err() {
            return Err(CaptureError::Worker);
        }
        self.active = Some(ActiveCapture { control });
        Ok(capture_id)
    }

    fn stop(&mut self) {
        if let Some(active) = &self.active {
            active.control.request_stop();
        }
    }

    fn cancel(&mut self) {
        if let Some(active) = self.active.take() {
            active.control.request_cancel();
        }
    }

    fn poll(&mut self) -> Vec<CaptureEvent> {
        self.receiver.try_iter().collect()
    }
}

struct CaptureBuffer {
    samples: Vec<i16>,
    slice_min: i16,
    slice_max: i16,
    slice_count: usize,
    sender: Sender<CaptureEvent>,
    capture_id: u64,
    control: Arc<CaptureControl>,
}

impl CaptureBuffer {
    fn new(sender: Sender<CaptureEvent>, capture_id: u64, control: Arc<CaptureControl>) -> Self {
        Self {
            samples: Vec::with_capacity(MAX_SAMPLES),
            slice_min: i16::MAX,
            slice_max: i16::MIN,
            slice_count: 0,
            sender,
            capture_id,
            control,
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks_exact(2) {
            if self.samples.len() >= MAX_SAMPLES {
                self.control.request_stop();
                break;
            }
            let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
            self.samples.push(sample);
            self.slice_min = self.slice_min.min(sample);
            self.slice_max = self.slice_max.max(sample);
            self.slice_count += 1;
            if self.slice_count == SLICE_SAMPLES {
                let _ = self.sender.send(CaptureEvent::Waveform {
                    capture_id: self.capture_id,
                    slice: WaveformSlice {
                        min: self.slice_min,
                        max: self.slice_max,
                    },
                });
                self.slice_min = i16::MAX;
                self.slice_max = i16::MIN;
                self.slice_count = 0;
            }
        }
    }

    fn take_audio(&mut self) -> Option<Audio> {
        Audio::new(std::mem::take(&mut self.samples))
    }
}

struct CaptureUserData {
    buffer: Arc<Mutex<CaptureBuffer>>,
    control: Arc<CaptureControl>,
    sender: Sender<CaptureEvent>,
    capture_id: u64,
}

fn run_capture(
    capture_id: u64,
    source: Option<String>,
    control: Arc<CaptureControl>,
    buffer: Arc<Mutex<CaptureBuffer>>,
    sender: Sender<CaptureEvent>,
) {
    let outcome = match run_capture_inner(capture_id, source, &control, buffer, sender.clone()) {
        Ok(outcome) => outcome,
        Err(_) if control.is_cancelled() => CaptureOutcome::Cancelled,
        Err(_) => CaptureOutcome::Failed,
    };
    let _ = sender.send(CaptureEvent::Finished {
        capture_id,
        outcome,
    });
}

fn run_capture_inner(
    capture_id: u64,
    source: Option<String>,
    control: &Arc<CaptureControl>,
    buffer: Arc<Mutex<CaptureBuffer>>,
    sender: Sender<CaptureEvent>,
) -> Result<CaptureOutcome, CaptureError> {
    if let Some(source) = &source {
        if !source_exists(source) {
            return Err(CaptureError::Unavailable);
        }
    }
    let main_loop = pw::main_loop::MainLoopRc::new(None).map_err(|_| CaptureError::Unavailable)?;
    let context =
        pw::context::ContextRc::new(&main_loop, None).map_err(|_| CaptureError::Unavailable)?;
    let core = context
        .connect_rc(None)
        .map_err(|_| CaptureError::Unavailable)?;
    let core_control = Arc::clone(control);
    let core_listener = core
        .add_listener_local()
        .info(|_| {})
        .done(|_, _| {})
        .error(move |_, _, _, _| core_control.fail())
        .register();
    let mut props = properties! {
        *pw::keys::MEDIA_TYPE => "Audio",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Music",
    };
    if let Some(source) = source {
        props.insert(*pw::keys::TARGET_OBJECT, source);
    }
    let stream =
        StreamBox::new(&core, "dictator-capture", props).map_err(|_| CaptureError::Unavailable)?;
    let user_data = CaptureUserData {
        buffer: Arc::clone(&buffer),
        control: Arc::clone(control),
        sender: sender.clone(),
        capture_id,
    };
    let listener = stream
        .add_local_listener_with_user_data(user_data)
        .state_changed(|_stream, user_data, _old, new| match new {
            StreamState::Streaming => {
                if user_data.control.mark_ready() {
                    let _ = user_data.sender.send(CaptureEvent::Ready {
                        capture_id: user_data.capture_id,
                    });
                }
            }
            StreamState::Error(_) => user_data.control.fail(),
            _ => {}
        })
        .param_changed(|_stream, user_data, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = format_utils::parse_format(param) else {
                user_data.control.fail();
                return;
            };
            if media_type != MediaType::Audio || media_subtype != MediaSubtype::Raw {
                user_data.control.fail();
                return;
            }
            let mut format = AudioInfoRaw::new();
            if format.parse(param).is_err()
                || format.format() != AudioFormat::S16LE
                || format.rate() != SAMPLE_RATE
                || format.channels() != 1
            {
                user_data.control.fail();
            }
        })
        .process(|stream, user_data| {
            let Some(mut buffer) = stream.dequeue_buffer() else {
                return;
            };
            let datas = buffer.datas_mut();
            let Some(data) = datas.first_mut() else {
                return;
            };
            let offset = usize::try_from(data.chunk().offset()).unwrap_or(0);
            let size = usize::try_from(data.chunk().size()).unwrap_or(0);
            let Some(bytes) = data.data() else {
                return;
            };
            let Some(end) = offset.checked_add(size) else {
                return;
            };
            let Some(slice) = bytes.get(offset..end) else {
                return;
            };
            if let Ok(mut buffer) = user_data.buffer.lock() {
                buffer.append(slice);
            } else {
                user_data.control.fail();
            }
        })
        .register()
        .map_err(|_| CaptureError::Worker)?;
    let mut audio_info = AudioInfoRaw::new();
    audio_info.set_format(AudioFormat::S16LE);
    audio_info.set_rate(SAMPLE_RATE);
    audio_info.set_channels(1);
    let object = spa::pod::Object {
        type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
        id: ParamType::EnumFormat.as_raw(),
        properties: audio_info.into(),
    };
    let values =
        PodSerializer::serialize(Cursor::new(Vec::new()), &spa::pod::Value::Object(object))
            .map_err(|_| CaptureError::Worker)?
            .0
            .into_inner();
    let pod = Pod::from_bytes(&values).ok_or(CaptureError::Worker)?;
    let mut params = [pod];
    stream
        .connect(
            Direction::Input,
            None,
            StreamFlags::AUTOCONNECT | StreamFlags::MAP_BUFFERS | StreamFlags::RT_PROCESS,
            &mut params,
        )
        .map_err(|_| CaptureError::Unavailable)?;
    let timer_loop = main_loop.clone();
    let timer_control = Arc::clone(control);
    let timer = main_loop.loop_().add_timer(move |_| {
        if timer_control.should_exit() {
            timer_loop.quit();
        }
    });
    let _ = timer.update_timer(
        Some(Duration::from_millis(20)),
        Some(Duration::from_millis(20)),
    );
    main_loop.run();
    drop(timer);
    let _ = stream.disconnect();
    drop(listener);
    drop(stream);
    drop(core_listener);
    drop(core);
    drop(context);
    drop(main_loop);
    let outcome = if control.is_cancelled() {
        CaptureOutcome::Cancelled
    } else if control.has_failed() || !control.should_exit() {
        CaptureOutcome::Failed
    } else {
        match buffer.lock() {
            Ok(mut buffer) => match buffer.take_audio() {
                Some(audio) => CaptureOutcome::Stopped { audio },
                None => CaptureOutcome::Failed,
            },
            Err(_) => CaptureOutcome::Failed,
        }
    };
    Ok(outcome)
}

fn source_exists(source: &str) -> bool {
    let Ok(main_loop) = pw::main_loop::MainLoopRc::new(None) else {
        return false;
    };
    let Ok(context) = pw::context::ContextRc::new(&main_loop, None) else {
        return false;
    };
    let Ok(core) = context.connect_rc(None) else {
        return false;
    };
    let Ok(registry) = core.get_registry() else {
        return false;
    };
    let nodes: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let nodes_for_listener = Rc::clone(&nodes);
    let _listener = registry
        .add_listener_local()
        .global(move |global| {
            let Some(props) = global.props else {
                return;
            };
            let Some(class) = props.get("media.class") else {
                return;
            };
            if class != "Audio/Source" && class != "Audio/Source/Virtual" {
                return;
            }
            let name = props.get("node.name").unwrap_or("");
            let serial = props.get("object.serial").unwrap_or("");
            nodes_for_listener
                .borrow_mut()
                .push((name.to_string(), serial.to_string()));
        })
        .register();
    let timer_loop = main_loop.clone();
    let timer = main_loop.loop_().add_timer(move |_| {
        timer_loop.quit();
    });
    let _ = timer.update_timer(Some(Duration::from_millis(200)), None);
    main_loop.run();
    drop(timer);
    drop(_listener);
    drop(registry);
    drop(core);
    drop(context);
    drop(main_loop);
    nodes
        .borrow()
        .iter()
        .any(|(name, serial)| name == source || serial == source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn wait_event(
        capture: &mut PipeWireCapture,
        timeout: Duration,
        mut predicate: impl FnMut(&CaptureEvent) -> bool,
    ) -> Option<CaptureEvent> {
        let start = Instant::now();
        loop {
            if let Some(event) = capture.poll().into_iter().find(|event| predicate(event)) {
                return Some(event);
            }
            if start.elapsed() >= timeout {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn collect_events(capture: &mut PipeWireCapture, duration: Duration) -> Vec<CaptureEvent> {
        let start = Instant::now();
        let mut events = Vec::new();
        while start.elapsed() < duration {
            events.extend(capture.poll());
            std::thread::sleep(Duration::from_millis(5));
        }
        events
    }

    #[test]
    fn pcm_limit_requests_stop_and_keeps_max_samples() {
        let (sender, _receiver) = channel();
        let control = Arc::new(CaptureControl::new());
        let mut buffer = CaptureBuffer::new(sender, 1, Arc::clone(&control));
        let bytes = vec![0u8; (MAX_SAMPLES + 16) * 2];

        buffer.append(&bytes);

        assert!(control.should_exit());
        assert!(!control.has_failed());
        assert!(!control.is_cancelled());
        let audio = buffer.take_audio().unwrap();
        assert_eq!(audio.samples().len(), MAX_SAMPLES);
    }

    #[test]
    #[ignore = "requires isolated PipeWire daemon with test-source"]
    fn pipewire_capture_outcomes_on_isolated_instance() {
        let mut capture = PipeWireCapture::new();

        let stopped_id = capture.start(Some("test-source".to_string())).unwrap();
        assert!(matches!(
            wait_event(&mut capture, Duration::from_secs(3), |event| {
                matches!(event, CaptureEvent::Ready { capture_id } if *capture_id == stopped_id)
            }),
            Some(CaptureEvent::Ready { .. })
        ));
        std::thread::sleep(Duration::from_millis(150));
        capture.stop();
        let terminal = wait_event(
            &mut capture,
            Duration::from_secs(3),
            |event| matches!(event, CaptureEvent::Finished { capture_id, .. } if *capture_id == stopped_id),
        );
        let Some(CaptureEvent::Finished { outcome, .. }) = terminal else {
            panic!("capture did not produce a terminal outcome");
        };
        match outcome {
            CaptureOutcome::Stopped { audio } => assert!(!audio.samples().is_empty()),
            _ => panic!("stop did not produce captured audio"),
        }
        assert!(
            collect_events(&mut capture, Duration::from_millis(100))
                .iter()
                .all(|event| !matches!(event, CaptureEvent::Finished { .. }))
        );

        let cancelled_id = capture.start(Some("test-source".to_string())).unwrap();
        assert!(matches!(
            wait_event(&mut capture, Duration::from_secs(3), |event| {
                matches!(event, CaptureEvent::Ready { capture_id } if *capture_id == cancelled_id)
            }),
            Some(CaptureEvent::Ready { .. })
        ));
        capture.cancel();
        assert!(matches!(
            wait_event(&mut capture, Duration::from_secs(3), |event| {
                matches!(event, CaptureEvent::Finished { capture_id, .. } if *capture_id == cancelled_id)
            }),
            Some(CaptureEvent::Finished {
                outcome: CaptureOutcome::Cancelled,
                ..
            })
        ));
        assert!(
            collect_events(&mut capture, Duration::from_millis(100))
                .iter()
                .all(|event| !matches!(event, CaptureEvent::Finished { .. }))
        );

        let failed_id = capture
            .start(Some("dictator-missing-source".to_string()))
            .unwrap();
        assert!(matches!(
            wait_event(&mut capture, Duration::from_secs(3), |event| {
                matches!(event, CaptureEvent::Finished { capture_id, .. } if *capture_id == failed_id)
            }),
            Some(CaptureEvent::Finished {
                outcome: CaptureOutcome::Failed,
                ..
            })
        ));
        assert!(
            collect_events(&mut capture, Duration::from_millis(100))
                .iter()
                .all(|event| !matches!(event, CaptureEvent::Finished { .. }))
        );

        let error_id = capture.start(Some("test-source".to_string())).unwrap();
        assert!(matches!(
            wait_event(&mut capture, Duration::from_secs(3), |event| {
                matches!(event, CaptureEvent::Ready { capture_id } if *capture_id == error_id)
            }),
            Some(CaptureEvent::Ready { .. })
        ));
        let pid = std::env::var("DICTATOR_PIPEWIRE_PID")
            .expect("DICTATOR_PIPEWIRE_PID must point to the isolated daemon")
            .parse::<i32>()
            .unwrap();
        unsafe {
            libc::kill(pid, libc::SIGTERM);
        }
        assert!(matches!(
            wait_event(&mut capture, Duration::from_secs(3), |event| {
                matches!(event, CaptureEvent::Finished { capture_id, .. } if *capture_id == error_id)
            }),
            Some(CaptureEvent::Finished {
                outcome: CaptureOutcome::Failed,
                ..
            })
        ));
    }
}
