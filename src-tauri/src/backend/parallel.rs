//! Shared capacity for bulk file processing. Interactive commands use the runtime directly.

use std::cell::Cell;
#[cfg(test)]
use std::env;
use std::iter::once;
use std::num::NonZeroUsize;
use std::sync::LazyLock;
use std::thread;

use parking_lot::FairMutex;
use parking_lot::FairMutexGuard;
use parking_lot::Mutex;
use tauri::async_runtime::spawn_blocking;

/// Execute synchronous application code outside the desktop event loop.
pub(super) async fn blocking<T: Send + 'static>(run: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
  spawn_blocking(run)
    .await
    .map_err(|error| format!("background task failed: {error}"))?
}

/// Running batches share one process-wide budget, including their calling threads.
struct Budget {
  /// One slot always exists, even on single-core hosts.
  first: FairMutex<()>,
  /// Additional slots are acquired without blocking.
  extra: Box<[FairMutex<()>]>,
}

impl Budget {
  /// Only wait when no slot is available. A batch holding a slot never waits for another.
  fn reserve(&self, count: usize) -> Vec<FairMutexGuard<'_, ()>> {
    let mut slots: Vec<_> = once(&self.first)
      .chain(self.extra.iter())
      .filter_map(FairMutex::try_lock)
      .take(count)
      .collect();
    if slots.is_empty() {
      slots.push(self.first.lock());
      slots.extend(self.extra.iter().filter_map(FairMutex::try_lock).take(count.saturating_sub(1)));
    }
    slots
  }
}

/// Leave one logical CPU available for the UI and SQLite writer on multicore hosts.
#[allow(
  clippy::single_call_fn,
  reason = "The process budget owns the CPU reservation policy for all workers."
)]
fn capacity(available: usize) -> usize {
  available.saturating_sub(1).max(1)
}

/// Share the host's available capacity across all bulk work.
static BUDGET: LazyLock<Budget> = LazyLock::new(|| {
  let available = capacity(thread::available_parallelism().map_or(1, NonZeroUsize::get));
  #[cfg(test)]
  let limit = env::var("KIRO_BENCH_WORKERS")
    .ok()
    .and_then(|raw| raw.parse().ok())
    .unwrap_or(available);
  #[cfg(not(test))]
  let limit = available;
  Budget {
    first: FairMutex::new(()),
    extra: (1..available.min(limit)).map(|_| FairMutex::new(())).collect(),
  }
});

/// Maximum reader count available to this pass.
pub(super) fn readers() -> usize {
  BUDGET.extra.len().saturating_add(1)
}

thread_local! {
  /// A nested operation borrows its parent's slot.
  static WORKING: Cell<bool> = const { Cell::new(false) };
}

/// Release a calling thread for subsequent independent batches.
struct Worker;

impl Drop for Worker {
  fn drop(&mut self) {
    WORKING.set(false);
  }
}

/// Distribute independent inputs dynamically and preserve their order for the reducer.
pub(super) fn map<T: Sync, R: Send>(inputs: &[T], apply: impl Fn(&T) -> R + Sync) -> Vec<R> {
  if inputs.is_empty() {
    return Vec::new();
  }
  if WORKING.get() {
    return inputs.iter().map(apply).collect();
  }
  let slots = BUDGET.reserve(inputs.len());
  let mut results: Vec<Option<R>> = inputs.iter().map(|_| None).collect();
  let jobs = Mutex::new(inputs.iter().zip(&mut results));
  let work = || {
    WORKING.set(true);
    let _worker = Worker;
    loop {
      let Some((input, result)) = jobs.lock().next() else { break };
      *result = Some(apply(input));
    }
  };
  workers(slots.len(), work);
  drop(slots);
  results.into_iter().flatten().collect()
}

/// Let interactive work borrow the slots between background reads and during a pause.
#[allow(
  clippy::single_call_fn,
  reason = "The indexer streams completed reads directly to its database writer."
)]
pub(super) fn background<T: Sync>(inputs: &[T], before: impl Fn() + Sync, apply: impl Fn(&T) + Sync) {
  let jobs = Mutex::new(inputs.iter());
  workers(inputs.len().min(readers()), || {
    loop {
      let Some(input) = jobs.lock().next() else { break };
      before();
      let _slot = BUDGET.reserve(1);
      WORKING.set(true);
      let _worker = Worker;
      apply(input);
    }
  });
}

/// Keep the calling thread productive when the host cannot create another worker.
fn workers(count: usize, work: impl Fn() + Sync) {
  thread::scope(|scope| {
    for _ in 1..count {
      if let Err(error) = thread::Builder::new().spawn_scoped(scope, &work) {
        log::warn!("Processing remaining files with fewer workers: {error}");
        break;
      }
    }
    work();
  });
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::backend::test_support::TestResult;
  use crate::backend::test_support::equal;

  #[test]
  fn capacity_includes_high_core_hosts_and_preserves_single_core_progress() -> TestResult {
    equal([1, 2, 10, 32, 96].map(capacity), [1, 1, 9, 31, 95])?;
    // The channel and worker pool must use every configured slot, including the caller.
    let slots = once(&BUDGET.first).chain(BUDGET.extra.iter());
    equal(readers(), slots.count())
  }

  #[test]
  fn nested_batches_share_capacity_and_keep_input_order() -> TestResult {
    let inputs: Vec<_> = (0..128).rev().collect();
    let observed = map(&inputs, |&number| {
      let owner = thread::current().id();
      map(&[number, 7], |&entry| (entry, thread::current().id() == owner))
    });
    equal(WORKING.get(), false)?;
    equal(
      observed,
      inputs.iter().map(|&number| vec![(number, true), (7, true)]).collect::<Vec<_>>(),
    )
  }

  #[test]
  fn concurrent_batches_share_slots_and_return_them_after_use() -> TestResult {
    let budget = Budget {
      first: FairMutex::new(()),
      extra: Box::new([FairMutex::new(()), FairMutex::new(())]),
    };
    let first = budget.reserve(1);
    equal(first.len(), 1)?;
    let remaining = thread::scope(|scope| scope.spawn(|| budget.reserve(4).len()).join());
    equal(remaining.map_err(|_panic| "reservation failed")?, 2)?;
    drop(first);
    equal(budget.reserve(4).len(), 3)
  }

  #[test]
  fn a_reused_caller_leaves_its_worker_scope_between_batches() -> TestResult {
    let empty: [u8; 0] = [];
    equal(map(&empty, |_| WORKING.get()), Vec::<bool>::new())?;
    for _ in 0..2 {
      equal(map(&[()], |&()| WORKING.get()), [true])?;
      equal(WORKING.get(), false)?;
    }
    Ok(())
  }
}
