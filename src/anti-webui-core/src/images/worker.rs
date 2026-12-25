//! The threads pictures are decoded on. Nobody using the framework sees them: what they make arrives
//! on the UI thread, in [`super::ImageStore::poll`]. See `docs/design/22-images.md`.

use super::decode;
use super::{Decoded, Info};
use anti_webui_style::ImageSource;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::VecDeque;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// A thread with nothing to do goes away after this.
#[cfg(not(target_arch = "wasm32"))]
const IDLE: Duration = Duration::from_secs(10);

pub(crate) enum Task {
    Probe,
    Decode { target: (u32, u32) },
}

pub(crate) enum Outcome {
    Info(Info),
    Decoded(Decoded),
    Failed(String),
}

pub(crate) struct Done {
    pub source: ImageSource,
    pub target: Option<(u32, u32)>,
    pub outcome: Outcome,
}

/// Where what is done goes.
#[derive(Default)]
pub(crate) struct Reply {
    done: Mutex<Vec<Done>>,
    arrived: Condvar,
    waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl Reply {
    fn send(&self, done: Done) {
        self.done.lock().expect("no panics in here").push(done);
        self.arrived.notify_all();
        let waker = self.waker.lock().expect("no panics in here").clone();
        if let Some(wake) = waker {
            wake();
        }
    }

    pub fn take(&self) -> Vec<Done> {
        std::mem::take(&mut self.done.lock().expect("no panics in here"))
    }

    pub fn put_back(&self, mut rest: Vec<Done>) {
        let mut done = self.done.lock().expect("no panics in here");
        rest.append(&mut done);
        *done = rest;
    }

    pub fn set_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        *self.waker.lock().expect("no panics in here") = Some(waker.clone());
        if !self.done.lock().expect("no panics in here").is_empty() {
            waker();
        }
    }

    /// Waits until something has arrived, for at most `timeout`.
    pub fn wait(&self, timeout: Duration) {
        let done = self.done.lock().expect("no panics in here");
        if done.is_empty() {
            let _ = self.arrived.wait_timeout(done, timeout);
        }
    }
}

pub(crate) struct Job {
    pub source: ImageSource,
    pub task: Task,
    /// Nobody wants it any more.
    pub cancelled: Arc<AtomicBool>,
    pub reply: Arc<Reply>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Queue {
    /// These only read a little and everything waits for them: they go first.
    probes: VecDeque<Job>,
    /// The latest go first: what was asked for last is what is on the screen by now.
    decodes: Vec<Job>,
    threads: usize,
    idle: usize,
    /// Something has been decoded since memory was last given back.
    decoded: bool,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct Pool {
    queue: Mutex<Queue>,
    work: Condvar,
}

#[cfg(not(target_arch = "wasm32"))]
static POOL: OnceLock<Pool> = OnceLock::new();

#[cfg(not(target_arch = "wasm32"))]
fn most_threads() -> usize {
    std::thread::available_parallelism()
        .map_or(2, |n| n.get().saturating_sub(1))
        .clamp(1, 4)
}

/// A browser has no threads for us: each picture is decoded between frames. A path is fetched.
#[cfg(target_arch = "wasm32")]
pub(crate) fn submit(job: Job) {
    let ImageSource::Path(path) = &job.source else {
        return crate::background::spawn("anti-webui images", move || {
            let source = job.source.clone();
            work(job, &source);
        });
    };
    let path = path.clone();
    super::web::fetch(
        &path.clone(),
        Box::new(move |bytes| match bytes {
            Ok(bytes) => crate::background::spawn("anti-webui images", move || {
                work(job, &ImageSource::Bytes(bytes))
            }),
            Err(e) => job.reply.send(Done {
                source: job.source,
                target: match job.task {
                    Task::Probe => None,
                    Task::Decode { target } => Some(target),
                },
                outcome: Outcome::Failed(format!("{}: {e}", path.display())),
            }),
        }),
    );
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn submit(job: Job) {
    keep_heaps_small();
    let pool = POOL.get_or_init(Pool::default);
    let mut queue = pool.queue.lock().expect("no panics in here");
    match job.task {
        Task::Probe => queue.probes.push_back(job),
        Task::Decode { .. } => queue.decodes.push(job),
    }
    if queue.idle > 0 {
        pool.work.notify_one();
    } else if queue.threads < most_threads() {
        queue.threads += 1;
        drop(queue);
        std::thread::Builder::new()
            .name("anti-webui images".into())
            .spawn(move || run(pool))
            .expect("threads can be made");
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run(pool: &'static Pool) {
    let mut queue = pool.queue.lock().expect("no panics in here");
    loop {
        let job = queue.probes.pop_front().or_else(|| queue.decodes.pop());
        let Some(job) = job else {
            if std::mem::take(&mut queue.decoded) {
                drop(queue);
                give_back_memory();
                queue = pool.queue.lock().expect("no panics in here");
                continue;
            }
            queue.idle += 1;
            let (back, timeout) = pool
                .work
                .wait_timeout(queue, IDLE)
                .expect("no panics in here");
            queue = back;
            queue.idle -= 1;
            if timeout.timed_out() && queue.probes.is_empty() && queue.decodes.is_empty() {
                queue.threads -= 1;
                return;
            }
            continue;
        };
        let decodes = matches!(job.task, Task::Decode { .. });
        drop(queue);
        let source = job.source.clone();
        work(job, &source);
        queue = pool.queue.lock().expect("no panics in here");
        queue.decoded |= decodes;
    }
}

/// The allocator keeps what was freed in the middle of its heaps for later. After decoding, that
/// is the full size of every picture, for as long as the program runs: it goes back to the system
/// once there is nothing left to decode.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn give_back_memory() {
    // SAFETY: it only looks at the allocator's own state, under its locks.
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub(crate) fn give_back_memory() {}

/// What is left free at the end of a thread's heap only goes back to the system past a threshold,
/// which glibc raises as big blocks come and go, up to 64 MiB a thread: for decoders, that is
/// tens of megabytes each for good. Fixed, it stays at a few. Done once, before the first
/// decode; a program that sets these itself afterwards has the last word.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub(crate) fn keep_heaps_small() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        const LIMIT: libc::c_int = 4 << 20;
        // SAFETY: it only sets numbers the allocator reads under its locks.
        unsafe {
            libc::mallopt(libc::M_MMAP_THRESHOLD, LIMIT);
            libc::mallopt(libc::M_TRIM_THRESHOLD, LIMIT);
        }
    });
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
pub(crate) fn keep_heaps_small() {}

/// `data` is where the picture is read from: the source, or what was fetched for it.
fn work(job: Job, data: &ImageSource) {
    if job.cancelled.load(Ordering::Relaxed) {
        return;
    }
    let target = match job.task {
        Task::Probe => None,
        Task::Decode { target } => Some(target),
    };
    // Decoders are fed whatever is in the file. If one panics on it, that picture has failed.
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match target {
        None => decode::probe(data).map(Outcome::Info),
        Some(target) => decode::decode(data, target).map(Outcome::Decoded),
    }))
    .unwrap_or_else(|_| Err("the decoder panicked".into()))
    .unwrap_or_else(Outcome::Failed);
    job.reply.send(Done {
        source: job.source,
        target,
        outcome,
    });
}
