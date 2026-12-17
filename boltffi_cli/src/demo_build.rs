use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

static LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

pub fn hold() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}
