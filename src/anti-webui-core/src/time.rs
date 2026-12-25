//! `std::time`, which has no clock in a browser: there these read the browser's. Programs that also
//! run on the web use them instead of the ones in `std`, which they are everywhere else. See
//! `docs/design/42-platform-web.md`.

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
#[cfg(target_arch = "wasm32")]
pub use web_time::{Duration, Instant, SystemTime, UNIX_EPOCH};
