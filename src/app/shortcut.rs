#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub super_key: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Letter(char),
    Digit(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PasteShortcut {
    pub modifiers: Modifiers,
    pub key: Key,
}

impl Default for PasteShortcut {
    fn default() -> Self {
        Self {
            modifiers: Modifiers {
                ctrl: true,
                shift: false,
                alt: false,
                super_key: false,
            },
            key: Key::Letter('V'),
        }
    }
}

impl PasteShortcut {
    pub fn parse(input: &str) -> Result<Self, String> {
        let mut parts = input.split('+').map(str::trim);
        let Some(key_part) = parts.next_back() else {
            return Err("Paste shortcut is empty.".to_string());
        };
        let key = parse_key(key_part)?;
        let mut modifiers = Modifiers {
            ctrl: false,
            shift: false,
            alt: false,
            super_key: false,
        };
        for part in parts {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => modifiers.ctrl = true,
                "shift" => modifiers.shift = true,
                "alt" => modifiers.alt = true,
                "super" | "meta" | "logo" => modifiers.super_key = true,
                _ => return Err(format!("Unknown modifier '{part}'.")),
            }
        }
        if !modifiers.ctrl && !modifiers.shift && !modifiers.alt && !modifiers.super_key {
            return Err("Paste shortcut needs at least one modifier.".to_string());
        }
        Ok(Self { modifiers, key })
    }
}

fn parse_key(input: &str) -> Result<Key, String> {
    let mut chars = input.chars();
    let Some(ch) = chars.next() else {
        return Err("Paste shortcut has no key.".to_string());
    };
    if chars.next().is_some() {
        return Err(format!("Unknown paste key '{input}'."));
    }
    if ch.is_ascii_alphabetic() {
        return Ok(Key::Letter(ch.to_ascii_uppercase()));
    }
    if let Some(digit) = ch.to_digit(10) {
        return Ok(Key::Digit(digit as u8));
    }
    Err(format!("Unknown paste key '{input}'."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_shortcut_is_ctrl_v() {
        let shortcut = PasteShortcut::default();

        assert!(shortcut.modifiers.ctrl);
        assert!(!shortcut.modifiers.shift);
        assert_eq!(shortcut.key, Key::Letter('V'));
    }

    #[test]
    fn parse_ctrl_shift_v() {
        let shortcut = PasteShortcut::parse("Ctrl+Shift+V").unwrap();

        assert!(shortcut.modifiers.ctrl);
        assert!(shortcut.modifiers.shift);
        assert_eq!(shortcut.key, Key::Letter('V'));
    }

    #[test]
    fn parse_rejects_missing_modifier() {
        assert!(PasteShortcut::parse("V").is_err());
    }

    #[test]
    fn parse_rejects_unknown_modifier() {
        assert!(PasteShortcut::parse("Hyper+V").is_err());
    }
}
