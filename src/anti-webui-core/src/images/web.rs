//! Pictures by path in a browser: the path is an address, and the platform fetches what is there.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

/// Told what was fetched, or why it couldn't be.
pub type Fetched = Box<dyn FnOnce(Result<Arc<[u8]>, String>)>;
type Fetcher = Rc<dyn Fn(&str, Fetched)>;

thread_local! {
    static FETCHER: RefCell<Option<Fetcher>> = const { RefCell::new(None) };
}

/// Says how to fetch what is at an address, relative to the page.
pub fn set_fetcher(fetcher: Fetcher) {
    FETCHER.with(|f| *f.borrow_mut() = Some(fetcher));
}

pub(super) fn fetch(path: &Path, then: Fetched) {
    let Some(fetcher) = FETCHER.with(|f| f.borrow().clone()) else {
        return then(Err("nothing fetches files here".into()));
    };
    fetcher(&path.to_string_lossy(), then);
}
