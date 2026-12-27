use std::ffi::CString;
use std::io::{Seek, SeekFrom, Write};
use std::os::fd::{AsFd, FromRawFd, OwnedFd};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use xkbcommon::xkb;

use crate::app::{Key, Modifiers, PasteShortcut};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyboardError;

pub struct VirtualKeyboard {
    connection: Connection,
    _queue: EventQueue<State>,
    keyboard: ZwpVirtualKeyboardV1,
    _seat: WlSeat,
    _manager: ZwpVirtualKeyboardManagerV1,
}

impl VirtualKeyboard {
    pub fn connect() -> Result<Self, KeyboardError> {
        Self::connect_with_layout("us")
    }

    fn connect_with_layout(layout: &str) -> Result<Self, KeyboardError> {
        let connection = Connection::connect_to_env().map_err(|_| KeyboardError)?;
        let (globals, queue) =
            registry_queue_init::<State>(&connection).map_err(|_| KeyboardError)?;
        let qh = queue.handle();
        let seat: WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|_| KeyboardError)?;
        let manager: ZwpVirtualKeyboardManagerV1 =
            globals.bind(&qh, 1..=1, ()).map_err(|_| KeyboardError)?;
        let keyboard = manager.create_virtual_keyboard(&seat, &qh, ());
        let (fd, size) = keymap_fd(layout)?;
        keyboard.keymap(1, fd.as_fd(), size);
        connection.roundtrip().map_err(|_| KeyboardError)?;
        drop(fd);
        Ok(Self {
            connection,
            _queue: queue,
            keyboard,
            _seat: seat,
            _manager: manager,
        })
    }

    pub fn send_shortcut(&self, shortcut: PasteShortcut) -> Result<(), KeyboardError> {
        let mask = modifier_mask(shortcut.modifiers);
        let keycode = keycode(shortcut.key).ok_or(KeyboardError)?;
        self.keyboard.modifiers(mask, 0, 0, 0);
        self.connection.roundtrip().map_err(|_| KeyboardError)?;
        self.keyboard.key(0, keycode, 1);
        self.connection.roundtrip().map_err(|_| KeyboardError)?;
        self.keyboard.key(0, keycode, 0);
        self.connection.roundtrip().map_err(|_| KeyboardError)?;
        self.keyboard.modifiers(0, 0, 0, 0);
        self.connection.roundtrip().map_err(|_| KeyboardError)?;
        Ok(())
    }
}

#[cfg(test)]
impl VirtualKeyboard {
    pub fn connect_for_test(layout: &str) -> Result<Self, KeyboardError> {
        Self::connect_with_layout(layout)
    }

    pub fn send_keycode(&self, keycode: u32) -> Result<(), KeyboardError> {
        self.keyboard.key(0, keycode, 1);
        self.connection.roundtrip().map_err(|_| KeyboardError)?;
        self.keyboard.key(0, keycode, 0);
        self.connection.roundtrip().map_err(|_| KeyboardError)?;
        Ok(())
    }
}

impl Drop for VirtualKeyboard {
    fn drop(&mut self) {
        self.keyboard.destroy();
        let _ = self.connection.flush();
    }
}

struct State;

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(State: ignore WlSeat);
delegate_noop!(State: ignore ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ignore ZwpVirtualKeyboardV1);

fn keymap_fd(layout: &str) -> Result<(OwnedFd, u32), KeyboardError> {
    let context = xkb::Context::new(0);
    let keymap = xkb::Keymap::new_from_names(&context, "evdev", "pc105", layout, "", None, 0)
        .ok_or(KeyboardError)?;
    let text = keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
    let bytes = text.as_bytes();
    let name = CString::new("dictator-keymap").map_err(|_| KeyboardError)?;
    let raw_fd = unsafe { libc::memfd_create(name.as_ptr(), 0) };
    if raw_fd < 0 {
        return Err(KeyboardError);
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes).map_err(|_| KeyboardError)?;
    file.seek(SeekFrom::Start(0)).map_err(|_| KeyboardError)?;
    let fd = OwnedFd::from(file);
    let size = u32::try_from(bytes.len()).map_err(|_| KeyboardError)?;
    Ok((fd, size))
}

fn modifier_mask(modifiers: Modifiers) -> u32 {
    let mut mask = 0;
    if modifiers.shift {
        mask |= 1;
    }
    if modifiers.ctrl {
        mask |= 4;
    }
    if modifiers.alt {
        mask |= 8;
    }
    if modifiers.super_key {
        mask |= 64;
    }
    mask
}

fn keycode(key: Key) -> Option<u32> {
    let code = match key {
        Key::Letter(letter) => match letter {
            'Q' => 16,
            'W' => 17,
            'E' => 18,
            'R' => 19,
            'T' => 20,
            'Y' => 21,
            'U' => 22,
            'I' => 23,
            'O' => 24,
            'P' => 25,
            'A' => 30,
            'S' => 31,
            'D' => 32,
            'F' => 33,
            'G' => 34,
            'H' => 35,
            'J' => 36,
            'K' => 37,
            'L' => 38,
            'Z' => 44,
            'X' => 45,
            'C' => 46,
            'V' => 47,
            'B' => 48,
            'N' => 49,
            'M' => 50,
            _ => return None,
        },
        Key::Digit(0) => 11,
        Key::Digit(1) => 2,
        Key::Digit(2) => 3,
        Key::Digit(3) => 4,
        Key::Digit(4) => 5,
        Key::Digit(5) => 6,
        Key::Digit(6) => 7,
        Key::Digit(7) => 8,
        Key::Digit(8) => 9,
        Key::Digit(9) => 10,
        Key::Digit(_) => return None,
    };
    Some(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_v_maps_to_evdev_codes() {
        let shortcut = PasteShortcut::default();

        assert_eq!(modifier_mask(shortcut.modifiers), 4);
        assert_eq!(keycode(shortcut.key), Some(47));
    }

    #[test]
    fn ctrl_shift_v_sets_both_modifiers() {
        let shortcut = PasteShortcut::parse("Ctrl+Shift+V").unwrap();

        assert_eq!(modifier_mask(shortcut.modifiers), 5);
    }

    #[test]
    fn digit_zero_maps_to_evdev_eleven() {
        assert_eq!(keycode(Key::Digit(0)), Some(11));
    }

    #[test]
    #[ignore]
    fn send_standard_keys() {
        let keys = std::env::var("DICTATOR_TEST_KEYS").unwrap_or_default();
        let layout =
            std::env::var("DICTATOR_TEST_KEYMAP_LAYOUT").unwrap_or_else(|_| "us".to_string());
        let keyboard = VirtualKeyboard::connect_for_test(&layout).unwrap();
        for part in keys.split(',').filter(|part| !part.is_empty()) {
            let code: u32 = part.parse().unwrap();
            keyboard.send_keycode(code).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }

    #[test]
    #[ignore]
    fn send_shortcut_from_env() {
        let shortcut = std::env::var("DICTATOR_TEST_SHORTCUT").unwrap();
        let shortcut = PasteShortcut::parse(&shortcut).unwrap();
        let layout =
            std::env::var("DICTATOR_TEST_KEYMAP_LAYOUT").unwrap_or_else(|_| "us".to_string());
        let keyboard = VirtualKeyboard::connect_for_test(&layout).unwrap();
        keyboard.send_shortcut(shortcut).unwrap();
    }
}
