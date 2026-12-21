//! Copying text to the system clipboard, behind a small interface so tests can
//! record copies without touching the real clipboard.
//!
//! The system backend uses `arboard`'s text support, which doesn't need a shell
//! command and works on macOS, Windows, X11, and Wayland (through its
//! `wayland-data-control` feature). Clipboards can fail to open without a
//! display or session, so failures come back as messages for the error log
//! rather than panicking.

/// Where a copy action sends its text.
pub trait Clipboard {
    fn copy(&mut self, text: &str) -> Result<(), String>;
}

/// The desktop clipboard, opened on first use and kept open so the clipboard's
/// contents last as long as Portal on platforms that host them in the process.
#[derive(Default)]
pub struct SystemClipboard {
    clipboard: Option<arboard::Clipboard>,
}

impl Clipboard for SystemClipboard {
    fn copy(&mut self, text: &str) -> Result<(), String> {
        let mut clipboard = match self.clipboard.take() {
            Some(clipboard) => clipboard,
            None => arboard::Clipboard::new().map_err(|error| error.to_string())?,
        };
        let result = clipboard.set_text(text).map_err(|error| error.to_string());
        self.clipboard = Some(clipboard);
        result
    }
}
