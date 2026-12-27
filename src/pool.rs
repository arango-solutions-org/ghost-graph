//! The threads the bindings run parallel work on.
//!
//! Rayon's own global pool lasts as long as the process, but `fork` copies the
//! pool without its threads, and work given to it in the child would wait for
//! ever. Python programs do fork: a `multiprocessing` pool, a preloading web
//! server. So each process gets a pool of its own, made when it first needs one.

use std::ptr;
use std::sync::atomic::{AtomicPtr, Ordering};

use rayon::{ThreadPool, ThreadPoolBuildError, ThreadPoolBuilder};

struct ProcessPool {
    pid: u32,
    pool: ThreadPool,
}

/// The pool last made, by this process or by one it was forked from. Not
/// behind a lock, since a fork while another thread held it would leave it
/// locked in the child.
static CURRENT: AtomicPtr<ProcessPool> = AtomicPtr::new(ptr::null_mut());

/// This process's pool. It is sized as Rayon's global one is: a thread per
/// core, or `RAYON_NUM_THREADS`.
pub(crate) fn pool() -> Result<&'static ThreadPool, ThreadPoolBuildError> {
    let pid = std::process::id();
    let mut current = CURRENT.load(Ordering::Acquire);
    loop {
        // SAFETY: `CURRENT` is null or a leaked box, which is never freed or
        // changed. A parent's is leaked too: dropping it would signal threads
        // that are not there.
        if let Some(made) = unsafe { current.as_ref() } {
            if made.pid == pid {
                return Ok(&made.pool);
            }
        }
        let made = Box::new(ProcessPool {
            pid,
            pool: ThreadPoolBuilder::new().build()?,
        });
        let made = Box::into_raw(made);
        match CURRENT.compare_exchange(current, made, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => current = made,
            Err(other) => {
                // Another thread made this process's pool first.
                // SAFETY: `made` came from `into_raw` above and was not shared.
                drop(unsafe { Box::from_raw(made) });
                current = other;
            }
        }
    }
}
