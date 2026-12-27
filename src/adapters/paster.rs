use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use niri_ipc::socket::Socket;
use niri_ipc::{Action, Request, Response};

use crate::adapters::virtual_keyboard::VirtualKeyboard;
use crate::app::{PasteError, PasteRequest, PasteResult, Paster, Target};

pub struct NiriPaster {
    sender: Sender<PasteResult>,
    receiver: Receiver<PasteResult>,
}

impl NiriPaster {
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self { sender, receiver }
    }
}

impl Paster for NiriPaster {
    fn paste(&self, request: PasteRequest) -> Result<(), PasteError> {
        let sender = self.sender.clone();
        let session_id = request.session_id;
        let target = request.target;
        let shortcut = request.shortcut;
        std::thread::Builder::new()
            .name("dictator-paste".to_string())
            .spawn(move || {
                let outcome = paste_blocking(&target, shortcut);
                let _ = sender.send(PasteResult {
                    session_id,
                    outcome,
                });
            })
            .map_err(|_| PasteError::Worker)?;
        Ok(())
    }

    fn poll(&self) -> Vec<PasteResult> {
        self.receiver.try_iter().collect()
    }
}

fn paste_blocking(target: &Target, shortcut: crate::app::PasteShortcut) -> Result<(), PasteError> {
    let mut socket = Socket::connect().map_err(|_| PasteError::TargetUnavailable)?;
    let reply = socket
        .send(Request::Action(Action::FocusWindow {
            id: target.window_id,
        }))
        .map_err(|_| PasteError::TargetUnavailable)?;
    reply.map_err(|_| PasteError::TargetUnavailable)?;
    if !wait_for_focus(&mut socket, target.window_id) {
        return Err(PasteError::TargetUnavailable);
    }
    let keyboard = VirtualKeyboard::connect().map_err(|_| PasteError::Keyboard)?;
    if focused_window_id(&mut socket) != Some(target.window_id) {
        return Err(PasteError::TargetUnavailable);
    }
    keyboard
        .send_shortcut(shortcut)
        .map_err(|_| PasteError::Keyboard)?;
    Ok(())
}

fn wait_for_focus(socket: &mut Socket, target_id: u64) -> bool {
    for _ in 0..50 {
        if focused_window_id(socket) == Some(target_id) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

fn focused_window_id(socket: &mut Socket) -> Option<u64> {
    let reply = socket.send(Request::FocusedWindow).ok()?;
    let Response::FocusedWindow(Some(window)) = reply.ok()? else {
        return None;
    };
    Some(window.id)
}
