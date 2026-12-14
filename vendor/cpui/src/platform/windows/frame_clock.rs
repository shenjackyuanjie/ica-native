//! Requests a redraw after each composition of the desktop while running, from a thread that waits
//! for it with `DwmFlush`, as `DisplayLink` does on Apple platforms.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};

use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use winit::window::Window;

/// Ticks closer together than this wait out the rest, should `DwmFlush` return at once.
const SHORTEST: Duration = Duration::from_millis(4);

#[derive(Default)]
struct State {
    running: bool,
    closed: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    changed: Condvar,
    /// `DwmFlush` failed, as without composition: the caller animates on a timer instead.
    failed: AtomicBool,
}

/// The thread holds the window weakly and is not waited for, so that closing a window never waits
/// on a composition: it ends at its next tick.
pub(crate) struct FrameClock {
    shared: Arc<Shared>,
}

impl FrameClock {
    /// `None` if the thread does not start.
    pub(crate) fn new(window: &Arc<Window>) -> Option<FrameClock> {
        let shared = Arc::new(Shared::default());
        let (tick, window) = (Arc::clone(&shared), Arc::downgrade(window));
        thread::Builder::new()
            .name("cpui frame clock".into())
            .spawn(move || run(&tick, &window))
            .ok()?;
        Some(FrameClock { shared })
    }

    pub(crate) fn set_running(&mut self, running: bool) {
        self.shared.lock().running = running;
        self.shared.changed.notify_one();
    }

    /// Whether it requests redraws; if not, the caller animates on a timer.
    pub(crate) fn works(&self) -> bool {
        !self.shared.failed.load(Ordering::Relaxed)
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.changed.notify_one();
    }
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Waits while stopped, then requests a redraw after each composition until closed or the window
/// is gone.
fn run(shared: &Shared, window: &Weak<Window>) {
    let mut last = Instant::now();
    loop {
        {
            let mut state = shared.lock();
            while !state.running && !state.closed {
                state = (shared.changed.wait(state)).unwrap_or_else(PoisonError::into_inner);
            }
            if state.closed {
                return;
            }
        }
        // SAFETY: takes no arguments; blocks this thread until the next composition.
        if unsafe { DwmFlush() } < 0 {
            shared.failed.store(true, Ordering::Relaxed);
            // The caller animating now waits on this clock: a frame makes it start its timer.
            if let Some(window) = window.upgrade() {
                window.request_redraw();
            }
            return;
        }
        let since = last.elapsed();
        if since < SHORTEST {
            thread::sleep(SHORTEST - since);
        }
        last = Instant::now();
        let (closed, running) = {
            let state = shared.lock();
            (state.closed, state.running)
        };
        if closed {
            return;
        }
        if running {
            match window.upgrade() {
                Some(window) => window.request_redraw(),
                None => return,
            }
        }
    }
}
