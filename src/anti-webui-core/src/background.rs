//! Work that shouldn't hold up the UI: on a thread of its own, or in a browser, which has none for
//! us, between frames on the only one. See "スレッド" in `docs/design/42-platform-web.md`.

/// Runs `job` away from the UI. It is told by a [`ui_channel`](crate::channel::ui_channel) or the
/// like that it is done.
#[cfg(not(target_arch = "wasm32"))]
pub fn spawn(name: &str, job: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(job)
        .expect("threads can be made");
}

#[cfg(target_arch = "wasm32")]
pub use web::{run_for, set_waker, spawn};

#[cfg(target_arch = "wasm32")]
mod web {
    use crate::time::{Duration, Instant};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    type Job = Box<dyn FnOnce()>;

    thread_local! {
        static JOBS: RefCell<VecDeque<Job>> = const { RefCell::new(VecDeque::new()) };
        static WAKER: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
    }

    pub fn spawn(_name: &str, job: impl FnOnce() + 'static) {
        JOBS.with(|j| j.borrow_mut().push_back(Box::new(job)));
        let waker = WAKER.with(|w| w.borrow().clone());
        if let Some(wake) = waker {
            wake();
        }
    }

    /// Says how to have [`run_for`] called soon.
    pub fn set_waker(waker: Rc<dyn Fn()>) {
        WAKER.with(|w| *w.borrow_mut() = Some(waker.clone()));
        if JOBS.with(|j| !j.borrow().is_empty()) {
            waker();
        }
    }

    /// Starts jobs until `time` has gone by. Whether there are more.
    pub fn run_for(time: Duration) -> bool {
        let start = Instant::now();
        while let Some(job) = JOBS.with(|j| j.borrow_mut().pop_front()) {
            job();
            if start.elapsed() >= time {
                break;
            }
        }
        JOBS.with(|j| !j.borrow().is_empty())
    }
}
