//! What happens when code panics: usually the end of Portal, with the terminal
//! put back first, but only an error where the code runs what a view wrote.

use std::any::Any;
use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};

thread_local! {
    /// Whether a panic on this thread is about to be caught.
    static CATCHING: Cell<bool> = const { Cell::new(false) };
}

/// Do `first` when Portal panics, before whatever was to be done until now.
/// Neither is done for a panic that `catch` stops.
pub fn on_panic(first: impl Fn() + Send + Sync + 'static) {
    let hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        if !CATCHING.get() {
            first();
            hook(info);
        }
    }));
}

/// Do `work`, with a panic in it as an error. For work that leaves nothing half
/// done that is used again. It can't stop a stack overflow or an endless loop.
pub(crate) fn catch<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    let before = CATCHING.replace(true);
    let result = panic::catch_unwind(AssertUnwindSafe(work));
    CATCHING.set(before);
    result.map_err(|panic| format!("panicked, which is a bug: {}", message(&*panic)))
}

/// What a panic said.
fn message(panic: &(dyn Any + Send)) -> &str {
    if let Some(text) = panic.downcast_ref::<&str>() {
        text
    } else if let Some(text) = panic.downcast_ref::<String>() {
        text
    } else {
        "it didn't say why"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panic_is_an_error_that_says_what_it_said() {
        assert_eq!(catch(|| 1), Ok(1));
        let plain = catch(|| panic!("plain")).unwrap_err();
        assert_eq!(plain, "panicked, which is a bug: plain");
        let number = 2;
        let formatted = catch(|| panic!("number {number}")).unwrap_err();
        assert_eq!(formatted, "panicked, which is a bug: number 2");
    }

    #[test]
    fn only_a_panic_that_will_be_caught_is_kept_quiet() {
        assert!(!CATCHING.get());
        let inside = catch(|| {
            catch(|| panic!("inner")).unwrap_err();
            CATCHING.get()
        });
        assert_eq!(inside, Ok(true), "still inside the outer one");
        assert!(!CATCHING.get());
    }
}
