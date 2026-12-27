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
    Audio, Capture, CaptureError, CaptureEvent, MAX_SAMPLES, SAMPLE_RATE, WaveformSlice,
};

const SLICE_SAMPLES: usize = SAMPLE_RATE as usize / 50;

struct ActiveCapture {
    stop: Arc<AtomicBool>,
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
            active.stop.store(true, Ordering::Relaxed);
        }
        let capture_id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let stop = Arc::new(AtomicBool::new(false));
        let buffer = Arc::new(Mutex::new(CaptureBuffer::new(
            self.sender.clone(),
            capture_id,
            Arc::clone(&stop),
        )));
        let thread_stop = Arc::clone(&stop);
        let thread_buffer = Arc::clone(&buffer);
        let sender = self.sender.clone();
        let spawn = std::thread::Builder::new()
            .name("dictator-capture".to_string())
            .spawn(move || {
                run_capture(capture_id, source, thread_stop, thread_buffer, sender);
            });
        if spawn.is_err() {
            return Err(CaptureError::Worker);
        }
        self.active = Some(ActiveCapture { stop });
        Ok(capture_id)
    }

    fn stop(&mut self) {
        if let Some(active) = &self.active {
            active.stop.store(true, Ordering::Relaxed);
        }
    }

    fn cancel(&mut self) {
        if let Some(active) = self.active.take() {
            active.stop.store(true, Ordering::Relaxed);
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
    stop: Arc<AtomicBool>,
}

impl CaptureBuffer {
    fn new(sender: Sender<CaptureEvent>, capture_id: u64, stop: Arc<AtomicBool>) -> Self {
        Self {
            samples: Vec::with_capacity(MAX_SAMPLES),
            slice_min: i16::MAX,
            slice_max: i16::MIN,
            slice_count: 0,
            sender,
            capture_id,
            stop,
        }
    }

    fn append(&mut self, bytes: &[u8]) {
        for chunk in bytes.chunks_exact(2) {
            if self.samples.len() >= MAX_SAMPLES {
                self.stop.store(true, Ordering::Relaxed);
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
    stop: Arc<AtomicBool>,
    sender: Sender<CaptureEvent>,
    capture_id: u64,
}

fn run_capture(
    capture_id: u64,
    source: Option<String>,
    stop: Arc<AtomicBool>,
    buffer: Arc<Mutex<CaptureBuffer>>,
    sender: Sender<CaptureEvent>,
) {
    if run_capture_inner(capture_id, source, stop, buffer, sender.clone()).is_err() {
        let _ = sender.send(CaptureEvent::Error { capture_id });
    }
}

fn run_capture_inner(
    capture_id: u64,
    source: Option<String>,
    stop: Arc<AtomicBool>,
    buffer: Arc<Mutex<CaptureBuffer>>,
    sender: Sender<CaptureEvent>,
) -> Result<(), CaptureError> {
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
        stop: Arc::clone(&stop),
        sender: sender.clone(),
        capture_id,
    };
    let listener = stream
        .add_local_listener_with_user_data(user_data)
        .state_changed(|_stream, user_data, _old, new| {
            if let StreamState::Error(_) = new {
                if !user_data.stop.load(Ordering::Relaxed) {
                    let _ = user_data.sender.send(CaptureEvent::Error {
                        capture_id: user_data.capture_id,
                    });
                    user_data.stop.store(true, Ordering::Relaxed);
                }
            }
        })
        .param_changed(|_stream, user_data, id, param| {
            let Some(param) = param else {
                return;
            };
            if id != ParamType::Format.as_raw() {
                return;
            }
            let Ok((media_type, media_subtype)) = format_utils::parse_format(param) else {
                fail_capture(user_data);
                return;
            };
            if media_type != MediaType::Audio || media_subtype != MediaSubtype::Raw {
                fail_capture(user_data);
                return;
            }
            let mut format = AudioInfoRaw::new();
            if format.parse(param).is_err()
                || format.format() != AudioFormat::S16LE
                || format.rate() != SAMPLE_RATE
                || format.channels() != 1
            {
                fail_capture(user_data);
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
                user_data.stop.store(true, Ordering::Relaxed);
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
    let timer_stop = Arc::clone(&stop);
    let timer = main_loop.loop_().add_timer(move |_| {
        if timer_stop.load(Ordering::Relaxed) {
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
    drop(core);
    drop(context);
    drop(main_loop);
    let audio = match buffer.lock() {
        Ok(mut buffer) => buffer.take_audio(),
        Err(_) => None,
    };
    match audio {
        Some(audio) => {
            let _ = sender.send(CaptureEvent::Stopped { capture_id, audio });
        }
        None => {
            let _ = sender.send(CaptureEvent::Error { capture_id });
        }
    }
    Ok(())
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

fn fail_capture(user_data: &mut CaptureUserData) {
    if !user_data.stop.load(Ordering::Relaxed) {
        let _ = user_data.sender.send(CaptureEvent::Error {
            capture_id: user_data.capture_id,
        });
        user_data.stop.store(true, Ordering::Relaxed);
    }
}
