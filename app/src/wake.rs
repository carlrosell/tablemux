//! How background threads tell the window there is news.

use std::sync::Arc;

/// Called by a background thread after it sends something the window should show.
/// The window then reads its channel on its own thread.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// A waker that does nothing, for tests and code without a window.
pub fn noop() -> Waker {
    Arc::new(|| {})
}
