//! Which host owns a desktop adapter. The macOS shell keeps one adapter per process and hands it
//! to every host it starts. When an old host finishes stopping after a new one started on the
//! same adapter, the old host must not take the new one's event sink, hotkeys or input monitor
//! off the adapter.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use aeris_platform::Desktop;

/// Adapter address -> token of the host that started on it last.
fn owners() -> &'static Mutex<HashMap<usize, u64>> {
    static OWNERS: OnceLock<Mutex<HashMap<usize, u64>>> = OnceLock::new();
    OWNERS.get_or_init(Mutex::default)
}

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

pub(crate) struct Ownership {
    key: usize,
    token: u64,
}

impl Ownership {
    /// The host starting now owns the adapter, whoever owned it before.
    pub(crate) fn claim(desktop: &Arc<dyn Desktop>) -> Self {
        // The data address identifies the adapter while it lives; the vtable half is dropped.
        Self::claim_key(Arc::as_ptr(desktop).cast::<()>() as usize)
    }

    fn claim_key(key: usize) -> Self {
        let token = NEXT_TOKEN.fetch_add(1, Ordering::Relaxed);
        owners()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, token);
        Self { key, token }
    }

    /// Give the adapter up. True when no later host claimed it: only then may this host clear
    /// what it registered on the adapter.
    pub(crate) fn release(&self) -> bool {
        let mut owners = owners().lock().unwrap_or_else(PoisonError::into_inner);
        if owners.get(&self.key) == Some(&self.token) {
            owners.remove(&self.key);
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Synthetic adapter keys: the map only compares numbers, and no real adapter lives there.

    #[test]
    fn only_the_last_host_to_start_releases_the_adapter() {
        let old = Ownership::claim_key(usize::MAX - 1);
        let new = Ownership::claim_key(usize::MAX - 1);
        assert!(!old.release(), "a replaced host owns nothing");
        assert!(new.release());
        assert!(!new.release(), "the adapter is released once");
    }

    #[test]
    fn hosts_on_different_adapters_do_not_interfere() {
        let a = Ownership::claim_key(usize::MAX - 3);
        let b = Ownership::claim_key(usize::MAX - 4);
        assert!(a.release());
        assert!(b.release());
    }
}
