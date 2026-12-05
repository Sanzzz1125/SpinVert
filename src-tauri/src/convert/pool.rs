//! Parallel map over files on scoped threads. Results keep input order, and a
//! panic in one item becomes an error for that item instead of killing the batch.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

/// Worker count: one per core, capped so big images don't exhaust memory.
pub fn workers(items: usize) -> usize {
    let cores = thread::available_parallelism().map_or(4, |n| n.get());
    cores.clamp(1, 8).min(items.max(1))
}

pub fn par_map<T: Sync, R: Send>(
    items: &[T],
    workers: usize,
    f: impl Fn(&T) -> anyhow::Result<R> + Sync,
) -> Vec<anyhow::Result<R>> {
    let next = AtomicUsize::new(0);
    let slots: Vec<Mutex<Option<anyhow::Result<R>>>> =
        items.iter().map(|_| Mutex::new(None)).collect();

    thread::scope(|scope| {
        for _ in 0..workers.max(1) {
            scope.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(item) = items.get(i) else { break };
                    let result = catch_unwind(AssertUnwindSafe(|| f(item)))
                        .unwrap_or_else(|panic| Err(anyhow::anyhow!(panic_message(&panic))));
                    *slots[i].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
                }
            });
        }
    });

    slots
        .into_iter()
        .map(|m| {
            m.into_inner()
                .unwrap_or_else(|e| e.into_inner())
                .unwrap_or_else(|| Err(anyhow::anyhow!("not processed")))
        })
        .collect()
}

fn panic_message(panic: &Box<dyn std::any::Any + Send>) -> String {
    let detail = panic
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| panic.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown error".into());
    format!("internal error while converting ({detail})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_order_and_isolates_panics() {
        let items: Vec<u32> = (0..50).collect();
        let out = par_map(&items, 4, |&n| {
            if n == 7 {
                panic!("boom");
            }
            Ok(n * 2)
        });
        assert_eq!(out.len(), 50);
        for (i, r) in out.iter().enumerate() {
            if i == 7 {
                assert!(r.as_ref().unwrap_err().to_string().contains("boom"));
            } else {
                assert_eq!(*r.as_ref().unwrap(), i as u32 * 2);
            }
        }
    }
}
