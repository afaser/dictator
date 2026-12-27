use std::collections::HashSet;
use std::time::{Duration, Instant};

use gtk4::gdk;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PhysicalKey {
    Q,
    W,
    E,
    R,
    T,
    Y,
    U,
    I,
    O,
    P,
    A,
    S,
    D,
    F,
    G,
    H,
    J,
    K,
    L,
    Z,
    X,
    C,
    V,
    B,
    N,
    M,
    Enter,
    Escape,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: PhysicalKey,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub super_key: bool,
    pub repeat: bool,
}

impl KeyEvent {
    pub fn plain(&self) -> bool {
        !self.ctrl && !self.alt && !self.super_key
    }
}

pub struct KeyTracker {
    pressed: HashSet<PhysicalKey>,
}

impl KeyTracker {
    pub fn new() -> Self {
        Self {
            pressed: HashSet::new(),
        }
    }

    pub fn press(&mut self, key: PhysicalKey) -> bool {
        !self.pressed.insert(key)
    }

    pub fn release(&mut self, key: PhysicalKey) {
        self.pressed.remove(&key);
    }
}

pub struct EscapeThrottle {
    last: Option<Instant>,
}

impl EscapeThrottle {
    pub fn new() -> Self {
        Self { last: None }
    }

    pub fn accept(&mut self, now: Instant, repeat: bool) -> bool {
        if repeat {
            return false;
        }
        if let Some(last) = self.last {
            if now.saturating_duration_since(last) < Duration::from_millis(150) {
                return false;
            }
        }
        self.last = Some(now);
        true
    }
}

pub fn physical_key(keycode: u32, keyval: gdk::Key) -> Option<PhysicalKey> {
    let key = match keycode {
        24 => PhysicalKey::Q,
        25 => PhysicalKey::W,
        26 => PhysicalKey::E,
        27 => PhysicalKey::R,
        28 => PhysicalKey::T,
        29 => PhysicalKey::Y,
        30 => PhysicalKey::U,
        31 => PhysicalKey::I,
        32 => PhysicalKey::O,
        33 => PhysicalKey::P,
        38 => PhysicalKey::A,
        39 => PhysicalKey::S,
        40 => PhysicalKey::D,
        41 => PhysicalKey::F,
        42 => PhysicalKey::G,
        43 => PhysicalKey::H,
        44 => PhysicalKey::J,
        45 => PhysicalKey::K,
        46 => PhysicalKey::L,
        52 => PhysicalKey::Z,
        53 => PhysicalKey::X,
        54 => PhysicalKey::C,
        55 => PhysicalKey::V,
        56 => PhysicalKey::B,
        57 => PhysicalKey::N,
        58 => PhysicalKey::M,
        36 => PhysicalKey::Enter,
        9 => PhysicalKey::Escape,
        _ => {
            if keyval == gdk::Key::Escape {
                PhysicalKey::Escape
            } else if keyval == gdk::Key::Return || keyval == gdk::Key::KP_Enter {
                PhysicalKey::Enter
            } else {
                return None;
            }
        }
    };
    Some(key)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xkb_letter_maps_to_physical_position() {
        assert_eq!(physical_key(46, gdk::Key::VoidSymbol), Some(PhysicalKey::L));
        assert_eq!(physical_key(55, gdk::Key::VoidSymbol), Some(PhysicalKey::V));
    }

    #[test]
    fn enter_and_escape_fall_back_to_keyval() {
        assert_eq!(physical_key(0, gdk::Key::Return), Some(PhysicalKey::Enter));
        assert_eq!(physical_key(0, gdk::Key::Escape), Some(PhysicalKey::Escape));
    }

    #[test]
    fn tracker_detects_repeat_until_release() {
        let mut tracker = KeyTracker::new();

        assert!(!tracker.press(PhysicalKey::L));
        assert!(tracker.press(PhysicalKey::L));
        tracker.release(PhysicalKey::L);
        assert!(!tracker.press(PhysicalKey::L));
    }

    #[test]
    fn escape_throttle_accepts_first_press_and_rejects_150ms_window() {
        let mut throttle = EscapeThrottle::new();
        let start = Instant::now();

        assert!(throttle.accept(start, false));
        assert!(!throttle.accept(start + Duration::from_millis(149), false));
        assert!(throttle.accept(start + Duration::from_millis(150), false));
    }

    #[test]
    fn escape_throttle_ignores_repeat() {
        let mut throttle = EscapeThrottle::new();
        let start = Instant::now();

        assert!(!throttle.accept(start, true));
        assert!(throttle.accept(start, false));
    }
}
