//! Errors of the port as one line for the script.
use kern_script::kernel::{KernelError, KResult};
use std::cell::Cell;
use std::fmt::Debug;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Once, OnceLock};

pub type Res<T> = KResult<T>;

/// With `KERN_DEBUG` set, the port's own words go to standard error.
pub fn note(what: &str, detail: &dyn Debug) {
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var_os("KERN_DEBUG").is_some()) { eprintln!("[kern-occt] {what}: {detail:?}"); }
}

pub trait Explain<T> {
    fn because(self, what: &str) -> Res<T>;
}

impl<T, E: Debug> Explain<T> for Result<T, E> {
    fn because(self, what: &str) -> Res<T> { self.map_err(|e| { note(what, &e); KernelError::failed(what) }) }
}

impl<T> Explain<T> for Option<T> {
    fn because(self, what: &str) -> Res<T> { self.ok_or_else(|| KernelError::failed(what)) }
}

thread_local! { static QUIET: Cell<bool> = const { Cell::new(false) }; }

/// Runs a call into the port. A panic in there is an error like any other.
pub fn guard<T>(what: &str, f: impl FnOnce() -> Res<T>) -> Res<T> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let old = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| if QUIET.get() { note("panic", &info.to_string()) } else { old(info) }));
    });
    let before = QUIET.replace(true);
    let r = catch_unwind(AssertUnwindSafe(f));
    QUIET.set(before);
    r.unwrap_or_else(|_| Err(KernelError::failed(what)))
}

/// A length as it is shown in a message.
pub fn short(x: f64) -> String {
    let y = format!("{:.4}", x);
    let y = y.trim_end_matches('0').trim_end_matches('.');
    if y == "-0" || y.is_empty() { "0".into() } else { y.into() }
}
