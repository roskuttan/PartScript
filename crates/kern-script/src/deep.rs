//! Recursive work on a stack of known size. Hosts call from threads of any size, and an
//! overflow would abort the whole process.
use crate::diag::Diag;
use std::panic::resume_unwind;
use std::thread::{Builder, scope};

/// Measured: up to 14 KB per nesting level in an unoptimised build.
const PER_LEVEL: usize = 64 << 10;
const BASE: usize = 4 << 20;

/// Runs `f` where `levels` nested levels are safe. `None` if the system gives no thread.
/// Only the pages that are used take memory.
pub fn deep<T: Send>(levels: usize, f: impl FnOnce() -> T + Send) -> Option<T> {
    scope(|s| {
        let h = Builder::new().name("kern-script".into()).stack_size(BASE.saturating_add(levels.saturating_mul(PER_LEVEL)).min(4 << 30)).spawn_scoped(s, f).ok()?;
        Some(h.join().unwrap_or_else(|p| resume_unwind(p)))
    })
}

/// Levels that parsing, checking and formatting need: nested expressions and blocks.
pub const SOURCE_LEVELS: usize = 200;

/// Reported when [`deep`] gives `None`.
pub fn no_thread() -> Diag { Diag::new(0, "the system gives no more threads").fix("this is a problem of the host, not of the script") }
