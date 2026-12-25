//! What is left in the reactive runtime when its thread ends.

use anti_webui_core::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

/// Reaches for the runtime as it is dropped, which panics when that is what drops it.
struct Reaches(Arc<AtomicU32>);

impl Drop for Reaches {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::Relaxed);
        signal(0).set(1);
    }
}

/// A panic that got out would abort the whole test program.
#[test]
fn values_that_panic_as_their_thread_ends_are_contained() {
    let dropped = Arc::new(AtomicU32::new(0));
    let of = dropped.clone();
    let ended = std::thread::spawn(move || {
        for _ in 0..3 {
            signal(Some(Reaches(of.clone())));
        }
        // Several in one node: what its cleanups and its computation hold.
        let (a, b, c) = (Reaches(of.clone()), Reaches(of.clone()), Reaches(of));
        effect(move || {
            let _ = &a;
        });
        create_root(move || {
            on_cleanup(move || drop(b));
            on_cleanup(move || drop(c));
        });
    })
    .join();
    assert!(ended.is_ok());
    assert_eq!(dropped.load(Ordering::Relaxed), 6);
}
