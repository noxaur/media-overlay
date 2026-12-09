//! The GLib main loop is the app's one thread. Everything else (the audio recorder, D-Bus) hands its news to it
//! through channels or futures, and timers run on it.

use std::cell::RefCell;
use std::time::Duration;

use async_channel::Receiver;

thread_local! {
    static LOOP: RefCell<Option<glib::MainLoop>> = const { RefCell::new(None) };
}

/// Makes this thread the owner of the main context (the one `run` will spin), so futures and timers can be added
/// before the loop starts. Safe to call more than once.
pub fn init() {
    let ctx = glib::MainContext::ref_thread_default();
    if !ctx.is_owner() {
        // Held for the life of the process.
        let ctx: &'static glib::MainContext = Box::leak(Box::new(ctx));
        if let Ok(guard) = ctx.acquire() {
            std::mem::forget(guard);
        }
    }
}

/// Runs the future `f` on the main loop.
pub fn spawn<F: std::future::Future + 'static>(f: F) -> glib::JoinHandle<F::Output> {
    init();
    glib::MainContext::ref_thread_default().spawn_local(f)
}

/// Calls `handler` on the main loop for everything sent on the channel, until it returns false
/// or every sender is gone.
pub fn listen<T: 'static>(rx: Receiver<T>, mut handler: impl FnMut(T) -> bool + 'static) {
    spawn(async move {
        while let Ok(v) = rx.recv().await {
            if !handler(v) {
                break;
            }
        }
    });
}

/// Calls `handler` on the main loop for each line typed on stdin, until it returns false or stdin closes.
pub fn stdin_lines(handler: impl FnMut(String) -> bool + 'static) {
    let (tx, rx) = async_channel::unbounded();
    std::thread::spawn(move || {
        let mut line = String::new();
        let stdin = std::io::stdin();
        while let Ok(n) = stdin.read_line(&mut line) {
            if n == 0 || tx.send_blocking(std::mem::take(&mut line)).is_err() {
                break;
            }
        }
    });
    listen(rx, handler);
}

// Timers go on this thread's main context, like `listen`. glib's `timeout_add_local` would put them on the
// process-wide default context instead and claim it for this thread: the same context in the app, but a test
// running in a context of its own then never sees its timer fire, and tests on two threads race to claim it.

/// Runs `f` once on the main loop after `delay`.
pub fn after(delay: Duration, f: impl FnOnce() + 'static) {
    spawn(async move {
        glib::timeout_future(delay).await;
        f();
    });
}

/// Runs `f` on the main loop every `period` while it returns true.
pub fn every(period: Duration, mut f: impl FnMut() -> bool + 'static) {
    spawn(async move {
        loop {
            glib::timeout_future(period).await;
            if !f() {
                break;
            }
        }
    });
}

/// Runs the loop until `quit`.
pub fn run() {
    init();
    let main_loop = glib::MainLoop::new(Some(&glib::MainContext::ref_thread_default()), false);
    LOOP.with(|l| *l.borrow_mut() = Some(main_loop.clone()));
    main_loop.run();
    LOOP.with(|l| *l.borrow_mut() = None);
}

/// Stops `run`; with no loop running, ends the process.
pub fn quit() {
    let main_loop = LOOP.with(|l| l.borrow().clone());
    match main_loop {
        Some(l) => l.quit(),
        None => std::process::exit(0),
    }
}

/// Spins the main loop for `d` (tests, and waiting for D-Bus replies in tools).
pub fn spin(d: Duration) {
    init();
    let ctx = glib::MainContext::ref_thread_default();
    let end = std::time::Instant::now() + d;
    while std::time::Instant::now() < end {
        ctx.iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Spins the loop until `done` is true or `timeout` passes. True if it got there.
pub fn spin_until(timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    init();
    let ctx = glib::MainContext::ref_thread_default();
    let end = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < end {
        while ctx.iteration(false) {}
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    done()
}

/// Runs `f` on a main context of its own, so tests on different threads don't fight over the default one.
#[cfg(test)]
pub(crate) fn in_own_context<R>(f: impl FnOnce() -> R) -> R {
    glib::MainContext::new().with_thread_default(f).expect("a fresh main context is free")
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    #[test]
    fn timers_run_on_this_threads_context() {
        in_own_context(|| {
            let (once, ticks) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(0)));
            let o = once.clone();
            after(Duration::from_millis(5), move || o.set(true));
            let t = ticks.clone();
            every(Duration::from_millis(5), move || {
                t.set(t.get() + 1);
                t.get() < 3
            });
            assert!(spin_until(Duration::from_secs(2), || once.get() && ticks.get() == 3));
            spin(Duration::from_millis(30));
            assert_eq!(ticks.get(), 3, "every stops once it returns false");
        })
    }
}
