//! A minimal, lock-free worker pool for IO-bound jobs (each mostly waits on a `git` child).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

/// Workers only spawn a process & parse its output: a small stack is plenty
const STACK_SIZE: usize = 256 * 1024;

/// Default number of workers: one per core. Workers mostly block on their `git`
/// child, which does the CPU-bound work; oversubscribing measured slightly slower.
pub fn default_jobs() -> usize {
    thread::available_parallelism().map_or(4, |n| n.get())
}

/// Run `f(job)` for every job in `order` (a permutation of `0..order.len()`, giving
/// the order in which jobs are claimed) on up to `jobs` threads.
/// Returns the results indexed by job, independent of scheduling.
pub fn map_jobs<T, F>(order: &[usize], jobs: usize, f: F) -> Vec<T>
where
    T: Send,
    F: Fn(usize) -> T + Sync,
{
    let n = order.len();
    let jobs = jobs.clamp(1, n.max(1));
    let mut slots: Vec<Option<T>> = (0..n).map(|_| None).collect();
    if jobs == 1 {
        for &job in order {
            slots[job] = Some(f(job));
        }
    } else {
        let next = AtomicUsize::new(0);
        thread::scope(|s| {
            let workers: Vec<_> = (0..jobs)
                .map(|_| {
                    thread::Builder::new()
                        .stack_size(STACK_SIZE)
                        .spawn_scoped(s, || {
                            let mut done = Vec::new();
                            loop {
                                let k = next.fetch_add(1, Ordering::Relaxed);
                                let Some(&job) = order.get(k) else { break };
                                done.push((job, f(job)));
                            }
                            done
                        })
                        .expect("failed to spawn worker thread")
                })
                .collect();
            for worker in workers {
                for (job, res) in worker.join().expect("worker thread panicked") {
                    slots[job] = Some(res);
                }
            }
        });
    }
    slots.into_iter().map(|r| r.expect("every job runs exactly once")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_are_indexed_by_job() {
        let order = [3, 1, 0, 2, 4];
        for jobs in [1, 2, 8] {
            assert_eq!(map_jobs(&order, jobs, |i| i * 10), [0, 10, 20, 30, 40]);
        }
        assert!(map_jobs(&[], 4, |i| i).is_empty());
    }
}
