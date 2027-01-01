//! Counts the heap allocations a piece of code makes, for tests that check how
//! its work grows with the input.
//!
//! Elapsed time also says how busy the machine is, and on a shared CI runner
//! that decided the result. An allocation count is the same on every run, and it
//! covers whatever the measured code calls, where a counter placed by hand only
//! sees the paths that go through it.
//!
//! Work that allocates nothing is invisible here: comparing every pair of
//! states, for example, changes neither number.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

/// Heap requests made by one thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Allocations {
    /// Calls that returned memory. Growing a block counts as one.
    pub count: usize,
    /// Bytes asked for, over all of those calls. Growing a block adds its whole
    /// new size, since the contents may be copied.
    pub bytes: usize,
}

thread_local! {
    // `const` and without a destructor, so reading it never allocates and the
    // allocator can use it at any point of a thread's life.
    static TOTAL: Cell<Allocations> = const { Cell::new(Allocations { count: 0, bytes: 0 }) };
}

/// Run `work` and return its result with the allocations it made on this thread.
pub fn count<T>(work: impl FnOnce() -> T) -> (T, Allocations) {
    let before = TOTAL.get();
    let result = work();
    let after = TOTAL.get();
    (
        result,
        Allocations {
            count: after.count - before.count,
            bytes: after.bytes - before.bytes,
        },
    )
}

struct Counting;

#[global_allocator]
static ALLOCATOR: Counting = Counting;

fn record(block: *mut u8, bytes: usize) -> *mut u8 {
    if !block.is_null() {
        let _ = TOTAL.try_with(|total| {
            let t = total.get();
            total.set(Allocations {
                count: t.count + 1,
                bytes: t.bytes + bytes,
            });
        });
    }
    block
}

// SAFETY: every method passes its arguments to `System` unchanged and returns
// what `System` returned, so `System`'s guarantees carry over. `record` neither
// allocates nor panics.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(unsafe { System.alloc(layout) }, layout.size())
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        record(unsafe { System.alloc_zeroed(layout) }, layout.size())
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record(unsafe { System.realloc(block, layout, new_size) }, new_size)
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        unsafe { System.dealloc(block, layout) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_each_request_and_its_size() {
        let (_, none) = count(|| std::hint::black_box(1 + 1));
        assert_eq!(none, Allocations { count: 0, bytes: 0 });

        let (v, one) = count(|| Vec::<u8>::with_capacity(100));
        assert_eq!(
            one,
            Allocations {
                count: 1,
                bytes: 100
            }
        );
        drop(v);

        let mut v = Vec::<u8>::with_capacity(100);
        let ((), grown) = count(|| v.reserve_exact(300));
        assert_eq!(
            grown,
            Allocations {
                count: 1,
                bytes: 300
            }
        );
    }

    #[test]
    fn leaves_out_other_threads() {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let other = std::thread::spawn(move || {
            rx.recv().unwrap();
            std::hint::black_box(vec![0u8; 1 << 20]);
        });
        let ((), here) = count(|| {
            tx.send(()).unwrap();
            other.join().unwrap();
        });
        assert!(here.bytes < 1 << 20, "{here:?}");
    }
}
