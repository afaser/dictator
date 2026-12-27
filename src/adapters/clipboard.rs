use gtk4::gdk;
use gtk4::prelude::*;

use crate::app::{Clipboard, ClipboardError};

pub struct GdkClipboard;

impl GdkClipboard {
    pub fn new() -> Self {
        Self
    }
}

impl Clipboard for GdkClipboard {
    fn copy(&self, text: &str) -> Result<(), ClipboardError> {
        let display = gdk::Display::default().ok_or(ClipboardError)?;
        display.clipboard().set_text(text);
        display.sync();
        Ok(())
    }
}
