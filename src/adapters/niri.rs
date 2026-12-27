use std::sync::mpsc::{Receiver, Sender, channel};

use niri_ipc::socket::Socket;
use niri_ipc::{Event, Reply, Request, Response};

use crate::app::{Niri, NiriEvent, Target};

pub struct NiriIpc {
    receiver: Receiver<NiriEvent>,
}

impl NiriIpc {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        let _ = std::thread::Builder::new()
            .name("dictator-niri-events".to_string())
            .spawn(move || {
                let _ = run_event_stream(&sender);
                let _ = sender.send(NiriEvent::Disconnected);
            });
        Self { receiver }
    }
}

impl Niri for NiriIpc {
    fn focused_window(&self) -> Option<Target> {
        let mut socket = Socket::connect().ok()?;
        let reply = socket.send(Request::FocusedWindow).ok()?;
        let Response::FocusedWindow(Some(window)) = reply.ok()? else {
            return None;
        };
        Some(Target {
            window_id: window.id,
            app_id: window.app_id.unwrap_or_default(),
            title: window.title.unwrap_or_default(),
        })
    }

    fn poll_events(&self) -> Vec<NiriEvent> {
        self.receiver.try_iter().collect()
    }
}

fn run_event_stream(sender: &Sender<NiriEvent>) -> std::io::Result<()> {
    let mut socket = Socket::connect()?;
    let reply: Reply = socket.send(Request::EventStream)?;
    if !matches!(reply, Ok(Response::Handled)) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::Other,
            "niri refused event stream",
        ));
    }
    let mut read_event = socket.read_events();
    loop {
        let event = read_event()?;
        if let Event::WindowClosed { id } = event {
            if sender.send(NiriEvent::WindowClosed(id)).is_err() {
                return Ok(());
            }
        }
    }
}
