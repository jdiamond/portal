//! A writer that sends each frame to the terminal as one synchronized update.
//!
//! A terminal can paint a big change, such as another theme's colors, as the
//! bytes arrive, which shows as tearing. Asking it to hold what it draws until
//! the frame is complete avoids that. A terminal that doesn't know the mode
//! ignores it.
//!
//! Ratatui flushes once at the end of a frame, and even a frame where nothing
//! changed ends with a color reset and a hidden cursor. Drawing a cell starts
//! with moving the cursor to it, so a frame with no such move is passed on
//! as it is, and nothing is added while nothing changes.

use std::io::{self, Write};

const BEGIN: &[u8] = b"\x1b[?2026h";
const END: &[u8] = b"\x1b[?2026l";

pub struct SyncWriter<W: Write> {
    inner: W,
    frame: Vec<u8>,
}

impl<W: Write> SyncWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            inner,
            frame: Vec::new(),
        }
    }
}

impl<W: Write> Write for SyncWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.frame.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !moves_cursor(&self.frame) {
            self.inner.write_all(&self.frame)?;
            self.frame.clear();
        } else {
            let mut out = Vec::with_capacity(BEGIN.len() + self.frame.len() + END.len());
            out.extend_from_slice(BEGIN);
            out.extend_from_slice(&self.frame);
            out.extend_from_slice(END);
            self.frame.clear();
            self.inner.write_all(&out)?;
        }
        self.inner.flush()
    }
}

/// Whether the bytes move the cursor to a position, as in `ESC [ 3 ; 7 H`.
fn moves_cursor(bytes: &[u8]) -> bool {
    let digits = |from: usize| {
        from + bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    bytes.windows(2).enumerate().any(|(start, pair)| {
        if pair != b"\x1b[" {
            return false;
        }
        let row = digits(start + 2);
        let end = if bytes.get(row) == Some(&b';') {
            digits(row + 1)
        } else {
            row
        };
        bytes.get(end) == Some(&b'H')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DRAW: &[u8] = b"\x1b[1;1H\x1b[38;2;1;2;3mx";
    /// What Ratatui ends every frame with, whether it drew anything or not.
    const IDLE: &[u8] = b"\x1b[39m\x1b[49m\x1b[59m\x1b[0m\x1b[?25l";

    #[test]
    fn a_frame_that_draws_nothing_goes_through_untouched() {
        let mut writer = SyncWriter::new(Vec::new());
        writer.flush().unwrap();
        assert!(writer.inner.is_empty());

        writer.write_all(IDLE).unwrap();
        writer.flush().unwrap();
        assert_eq!(writer.inner, IDLE);
    }

    #[test]
    fn a_frame_that_draws_is_wrapped_with_what_ends_it() {
        let mut writer = SyncWriter::new(Vec::new());
        writer.write_all(DRAW).unwrap();
        writer.write_all(IDLE).unwrap();
        assert!(writer.inner.is_empty(), "nothing is sent before the flush");
        writer.flush().unwrap();

        let expected = [b"\x1b[?2026h", DRAW, IDLE, b"\x1b[?2026l"].concat();
        assert_eq!(writer.inner, expected);
    }

    #[test]
    fn moving_the_cursor_is_found_however_it_is_written() {
        assert!(moves_cursor(b"abc\x1b[12;3Hdef"));
        assert!(moves_cursor(b"\x1b[H"));
        assert!(moves_cursor(b"\x1b[5H"));
        assert!(!moves_cursor(IDLE));
        assert!(!moves_cursor(b"\x1b[1;31m H"));
        assert!(!moves_cursor(b""));
    }
}
