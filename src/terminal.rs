//! Taking the terminal for the TUI, giving it back, and waiting on it.

use std::fs::File;
use std::io::{self, Read, Write};

use crossterm::cursor;
use crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
    PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use crossterm::terminal::{EnterAlternateScreen, disable_raw_mode, enable_raw_mode};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use rustix::termios::{QueueSelector, tcflush};

use crate::ui::sync::SyncWriter;

/// The terminal Portal draws on, which shows each frame at once.
pub(crate) type AppTerminal = Terminal<CrosstermBackend<SyncWriter<std::io::Stdout>>>;

/// Start the TUI, asking the terminal to report keys such as Shift+Enter
/// distinctly if it can.
pub(crate) fn open_terminal(enhanced: bool) -> AppTerminal {
    // Not `ratatui::init`, which would add a panic hook each time.
    enable_raw_mode().expect("Failed to set raw mode");
    crossterm::execute!(std::io::stdout(), EnterAlternateScreen)
        .expect("Failed to open the alternate screen");
    let terminal = Terminal::new(CrosstermBackend::new(SyncWriter::new(std::io::stdout())))
        .expect("Failed to initialize terminal");
    // So that pasted text arrives as text, not as keys that act.
    let _ = crossterm::execute!(std::io::stdout(), EnableBracketedPaste);
    if enhanced {
        let flags = KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES;
        let _ = crossterm::execute!(std::io::stdout(), PushKeyboardEnhancementFlags(flags));
    }
    terminal
}

/// Undo what `open_terminal` did, and show the cursor, for whatever has the
/// terminal next.
pub(crate) fn close_terminal(enhanced: bool) {
    let _ = crossterm::execute!(std::io::stdout(), DisableBracketedPaste);
    if enhanced {
        let _ = crossterm::execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    ratatui::restore();
    // Ratatui hid it to draw, and shows it only when the `Terminal` is dropped,
    // which is too late for a foreground command.
    let _ = crossterm::execute!(std::io::stdout(), cursor::Show);
}

/// Keep what commands printed on screen until `Enter` or `Ctrl+C`. This reads
/// the terminal itself, since crossterm reads one that has gone away forever.
pub(crate) fn wait_to_go_back() -> io::Result<()> {
    let mut terminal = File::open("/dev/tty")?;
    enable_raw_mode()?;
    let waited = (|| {
        // What was typed while the commands ran is no answer.
        tcflush(&terminal, QueueSelector::IFlush)?;
        let mut out = io::stdout();
        // A blank line first, or just the end of a line the command left open.
        write!(out, "\r\nPress Enter to go back to Portal")?;
        out.flush()?;
        read_until_answered(&mut terminal);
        // So that what runs next starts on a line of its own.
        write!(out, "\r\n")
    })();
    disable_raw_mode().and(waited)
}

/// Read keys until `Enter` or `Ctrl+C`, which in raw mode is only a key, or
/// until there is no more to read.
fn read_until_answered(input: &mut impl Read) {
    let mut key = [0];
    while input.read_exact(&mut key).is_ok() && !matches!(key[0], b'\r' | b'\n' | 3) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_or_ctrl_c_or_the_end_of_input_ends_the_wait() {
        let left = |keys: &[u8]| {
            let mut input = keys;
            read_until_answered(&mut input);
            input.len()
        };
        assert_eq!(left(b"q y\rmore"), 4);
        assert_eq!(left(b"\nmore"), 4);
        assert_eq!(left(b"\x03more"), 4);
        assert_eq!(left(b"q"), 0);
    }
}
