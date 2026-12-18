//! Bounded, producer-separated heaps for GPU-owned and uploaded shadow buffers.
//!
//! Small buffers are placed into size-classed heaps instead of creating one
//! committed allocation per buffer. Heap creation is performed outside the
//! placement lock; reservations account for concurrent creators and roll
//! back on failure. Idle heaps are trimmed under card-memory pressure.
//!
//! Reuse of retired ranges is deliberately separate: it requires
//! queue-ordered GPU zeroing and COM lifetime pins. This allocator never
//! reuses a range, so every placed buffer starts with fresh, zeroed heap
//! memory just like the committed allocation it replaces.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use windows::Win32::Graphics::Direct3D12::{
    D3D12_HEAP_DESC, D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS, D3D12_HEAP_PROPERTIES,
    D3D12_HEAP_TYPE_DEFAULT, ID3D12Heap,
};

const HEAP: u64 = 16 << 20;
const LARGEST: u64 = 1 << 20;
const ALIGN: u64 = 1 << 16;
const SLACK: u64 = 64 << 20;
const CLASSES: usize = (LARGEST / ALIGN) as usize;
const MAX_CLASS_HEAP: u64 = 2 << 20;

#[derive(Default)]
struct Counts {
    live: AtomicU64,
    kept: AtomicU64,
    reserved: AtomicU64,
}

static COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
    reserved: AtomicU64::new(0),
};

struct Book {
    counts: &'static Counts,
    capacity: u64,
    published: bool,
}

impl Drop for Book {
    fn drop(&mut self) {
        if self.published {
            self.counts.kept.fetch_sub(self.capacity, Relaxed);
        }
        self.counts.reserved.fetch_sub(self.capacity, Relaxed);
    }
}

/// A bump placement's lifetime accounting. The resource separately retains
/// the heap through poolheap::hold.
pub(crate) struct Placed {
    book: Option<Arc<Book>>,
    bytes: u64,
}

impl Drop for Placed {
    fn drop(&mut self) {
        if let Some(book) = &self.book {
            book.counts.live.fetch_sub(self.bytes, Relaxed);
        }
    }
}

fn fit(next: u64, size: u64, capacity: u64) -> Option<(u64, u64)> {
    let at = next.checked_next_multiple_of(ALIGN)?;
    let end = at.checked_add(size.checked_next_multiple_of(ALIGN)?)?;
    (end <= capacity).then_some((at, end))
}

fn may_grow(live: u64, reserved: u64, size: u64, capacity: u64) -> bool {
    reserved.saturating_add(capacity)
        <= live.saturating_add(size).saturating_mul(2).saturating_add(SLACK)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Shared,
    Legacy,
    Owned,
    Uploaded,
}

impl Kind {
    fn bin(self, bytes: u64) -> usize {
        match self {
            Self::Shared | Self::Legacy => 0,
            Self::Owned => (bytes / ALIGN - 1) as usize,
            Self::Uploaded => CLASSES + (bytes / ALIGN - 1) as usize,
        }
    }

    fn capacity(self, bytes: u64, slack: u64) -> u64 {
        if matches!(self, Self::Legacy | Self::Shared) {
            return HEAP;
        }
        let slots: u64 = if slack >= 128 << 20 {
            2
        } else if slack >= 64 << 20 {
            4
        } else {
            8
        };
        bytes * slots.min(MAX_CLASS_HEAP / bytes)
    }
}

struct Now<H> {
    heap: H,
    next: u64,
    book: Arc<Book>,
    last_used: u64,
}

impl<H: Clone> Now<H> {
    fn place(&mut self, bytes: u64) -> Option<(H, u64, Placed)> {
        let (at, end) = fit(self.next, bytes, self.book.capacity)?;
        self.next = end;
        self.last_used = crate::host::moment();
        self.book.counts.live.fetch_add(bytes, Relaxed);
        Some((self.heap.clone(), at, Placed {
            book: Some(self.book.clone()),
            bytes,
        }))
    }
}

struct Slabs<H> {
    counts: &'static Counts,
    bins: [Option<Now<H>>; CLASSES * 2],
}

impl<H> Slabs<H> {
    const fn new(counts: &'static Counts) -> Self {
        Self { counts, bins: [const { None }; CLASSES * 2] }
    }
}

/// Reserve while serialized with other producers. Driver allocation and
/// final COM releases always happen after the placement lock is dropped.
fn allocate<H: Clone>(
    slabs: &Mutex<Slabs<H>>,
    size: u64,
    kind: Kind,
    allow: impl FnOnce(u64) -> bool,
    make: impl FnOnce(u64) -> Option<H>,
) -> Option<(H, u64, Placed)> {
    if size == 0 || size > LARGEST {
        return None;
    }
    let bytes = size.next_multiple_of(ALIGN);
    let index = kind.bin(bytes);
    let mut locked = slabs.lock().unwrap_or_else(|e| e.into_inner());
    let counts = locked.counts;
    let bin = &mut locked.bins[index];

    if let Some(hit) = bin.as_mut().and_then(|now| now.place(bytes)) {
        let full = bin.take_if(|now| now.next == now.book.capacity);
        drop(locked);
        drop(full);
        return Some(hit);
    }

    let gone = bin.take().map(|now| now.heap);
    let live = counts.live.load(Relaxed);
    let reserved = counts.reserved.load(Relaxed);
    let capacity = kind.capacity(bytes, reserved.saturating_sub(live));
    let admitted = may_grow(live, reserved, bytes, capacity) && allow(capacity);
    let reservation = admitted.then(|| {
        counts.reserved.fetch_add(capacity, Relaxed);
        Book { counts, capacity, published: false }
    });
    drop(locked);
    drop(gone);

    let mut book = reservation?;
    let heap = make(capacity)?;

    let mut locked = slabs.lock().unwrap_or_else(|e| e.into_inner());
    let bin = &mut locked.bins[index];
    if let Some(hit) = bin.as_mut().and_then(|now| now.place(bytes)) {
        let full = bin.take_if(|now| now.next == now.book.capacity);
        drop(locked);
        drop(full);
        drop(heap);
        return Some(hit);
    }

    counts.kept.fetch_add(capacity, Relaxed);
    book.published = true;
    let mut now = Now { heap, next: 0, book: Arc::new(book), last_used: 0 };
    let placed = now.place(bytes);
    let replaced = bin.replace(now);
    drop(locked);
    drop(replaced);
    placed
}

static SHARED_COUNTS: Counts = Counts {
    live: AtomicU64::new(0),
    kept: AtomicU64::new(0),
    reserved: AtomicU64::new(0),
};
static SLABS: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs::new(&COUNTS));
static SHARED: Mutex<Slabs<ID3D12Heap>> = Mutex::new(Slabs::new(&SHARED_COUNTS));

static COPY_SLABS_ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

fn bins_enabled() -> bool {
    // Experimental allocator layout stays OFF unless explicitly enabled.
    // The existing 16 MiB shared slab is the known-good default; smaller
    // per-class heaps can increase heap creation frequency on mixed workloads.
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_COPY_SLAB_BINS")
            .is_ok_and(|value| value.trim() == "1");
        tracing::info!(on, "perf: experimental size-class copy slabs (LARP_COPY_SLAB_BINS)");
        on
    })
}

fn budget_gate_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| {
        let on = std::env::var("LARP_COPY_SLAB_BUDGET").is_ok_and(|value| value.trim() == "1");
        tracing::info!(on, "perf: gate copy slab growth on card budget (LARP_COPY_SLAB_BUDGET)");
        on
    })
}

fn local_place(size: u64, kind: Kind) -> Option<(ID3D12Heap, u64, Placed)> {
    let kind = if bins_enabled() { kind } else { Kind::Legacy };
    let gate = budget_gate_enabled();
    allocate(&SLABS, size, kind,
        |capacity| !gate || crate::cardmem::may_grow(capacity),
        |capacity| make(false, capacity))
}

/// A fresh, never-before-used range for an owned title-memory copy.
pub(crate) fn place(size: u64) -> Option<(ID3D12Heap, u64, Placed)> {
    if !crate::perf_flags::env_bool(&COPY_SLABS_ON, "LARP_COPY_SLAB", "owned-copy slab heaps") {
        return None;
    }
    local_place(size, Kind::Owned)
}

pub(crate) fn shadow_buffer(
    size: u64,
    shared: bool,
) -> Option<(windows::Win32::Graphics::Direct3D12::ID3D12Resource, Placed)> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if size == 0 || size > LARGEST
        || !crate::perf_flags::env_bool(&ON, "LARP_SHADOW_SLABS", "pool small shadow buffers")
    {
        return None;
    }
    let (heap, offset, placed) = if shared {
        allocate(&SHARED, size, Kind::Shared, |_| true, |capacity| make(true, capacity))?
    } else {
        if !crate::perf_flags::env_bool(&COPY_SLABS_ON, "LARP_COPY_SLAB", "owned-copy slab heaps") {
            return None;
        }
        local_place(size, Kind::Uploaded)?
    };
    let buffer = crate::host::host()?.uav_buffer_from(&heap, offset, size)?;
    if !crate::poolheap::hold(&buffer, &heap) {
        return None;
    }
    crate::host::note_buffer(if shared { "shared" } else { "unordered access" }, &buffer, size);
    Some((buffer, placed))
}

fn properties(shared: bool) -> D3D12_HEAP_PROPERTIES {
    use windows::Win32::Graphics::Direct3D12::{
        D3D12_CPU_PAGE_PROPERTY_WRITE_BACK, D3D12_HEAP_TYPE_CUSTOM, D3D12_MEMORY_POOL_L0,
    };
    if shared {
        D3D12_HEAP_PROPERTIES {
            Type: D3D12_HEAP_TYPE_CUSTOM,
            CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
            MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
            ..Default::default()
        }
    } else {
        D3D12_HEAP_PROPERTIES { Type: D3D12_HEAP_TYPE_DEFAULT, ..Default::default() }
    }
}

fn make(shared: bool, capacity: u64) -> Option<ID3D12Heap> {
    let host = crate::host::host()?;
    let counts = if shared { &SHARED_COUNTS } else { &COUNTS };
    let desc = D3D12_HEAP_DESC {
        SizeInBytes: capacity,
        Properties: properties(shared),
        Alignment: 0,
        Flags: D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS,
    };
    let mut heap: Option<ID3D12Heap> = None;
    // SAFETY: plain creation of a heap on the live D3D12 device.
    let made = unsafe { host.device.CreateHeap(&desc, &mut heap) };
    let Some(heap) = made.as_ref().ok().and(heap) else {
        static SAID: [std::sync::Once; 2] = [const { std::sync::Once::new() }; 2];
        SAID[usize::from(shared)].call_once(|| {
            tracing::warn!(error = ?made.err(), shared,
                "host copies: no heap to place them in; each buffer falls back to its own allocation (said once)")
        });
        return None;
    };
    crate::hostmem::heap(crate::hostmem::Pool::Copies, &heap);
    crate::host::name(&heap, || if shared {
        "shared buffer copies".to_owned()
    } else {
        "GPU buffer copies".to_owned()
    });
    tracing::debug!(
        shared,
        live_mb = counts.live.load(Relaxed) >> 20,
        kept_mb = (counts.kept.load(Relaxed) + capacity) >> 20,
        reserved_mb = counts.reserved.load(Relaxed) >> 20,
        heap_mb = capacity >> 20,
        "host copies: a size-class heap made for buffer copies"
    );
    Some(heap)
}

fn trim_idle<H>(slabs: &Mutex<Slabs<H>>, idle: impl Fn(u64) -> bool) {
    let Ok(mut locked) = slabs.try_lock() else { return };
    let mut gone = Vec::new();
    for bin in &mut locked.bins {
        if let Some(now) = bin.take_if(|now| Arc::strong_count(&now.book) == 1 && idle(now.last_used)) {
            gone.push(now);
        }
    }
    drop(locked);
    drop(gone);
}

/// Called by the host's once-per-second memory sweep.
pub(crate) fn sweep() {
    if !crate::perf_flags::env_bool(&COPY_SLABS_ON, "LARP_COPY_SLAB", "owned-copy slab heaps") {
        return;
    }
    let Some(figures) = crate::cardmem::figures().filter(|f| f.budget != 0) else { return };
    let (ms, frames) = if figures.used > figures.target() {
        (2_000, 60)
    } else if crate::cardmem::tight_budget() {
        (10_000, 300)
    } else {
        return;
    };
    let idle = |stamp| crate::host::long_ago(stamp, ms, frames);
    trim_idle(&SLABS, idle);
    trim_idle(&SHARED, idle);
}

pub(crate) fn stats() -> [(u64, u64, u64); 2] {
    [
        (COUNTS.live.load(Relaxed), COUNTS.kept.load(Relaxed), COUNTS.reserved.load(Relaxed)),
        (SHARED_COUNTS.live.load(Relaxed), SHARED_COUNTS.kept.load(Relaxed), SHARED_COUNTS.reserved.load(Relaxed)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn counts() -> &'static Counts {
        Box::leak(Box::default())
    }

    #[test]
    fn fit_obeys_alignment_capacity_and_overflow() {
        assert_eq!(fit(0, 1, HEAP), Some((0, ALIGN)));
        assert_eq!(fit(ALIGN, 3 * ALIGN, HEAP), Some((ALIGN, 4 * ALIGN)));
        assert_eq!(fit(ALIGN + 1, ALIGN, HEAP), Some((2 * ALIGN, 3 * ALIGN)));
        assert_eq!(fit(HEAP - ALIGN, ALIGN, HEAP), Some((HEAP - ALIGN, HEAP)));
        assert_eq!(fit(HEAP - ALIGN, ALIGN + 1, HEAP), None);
        assert_eq!(fit(u64::MAX - 1, ALIGN, HEAP), None);
    }

    #[test]
    fn size_classes_separate_owned_and_uploaded_producers() {
        assert_eq!(Kind::Owned.bin(ALIGN), 0);
        assert_eq!(Kind::Owned.bin(2 * ALIGN), 1);
        assert_eq!(Kind::Uploaded.bin(ALIGN), CLASSES);
        assert_eq!(Kind::Uploaded.bin(LARGEST), CLASSES * 2 - 1);
        assert_eq!(Kind::Shared.bin(ALIGN), 0);
    }

    #[test]
    fn class_capacity_shrinks_with_memory_slack_and_never_exceeds_two_mib() {
        let bytes = 2 * ALIGN;
        assert_eq!(Kind::Owned.capacity(bytes, 0), 8 * bytes);
        assert_eq!(Kind::Owned.capacity(bytes, 64 << 20), 4 * bytes);
        assert_eq!(Kind::Owned.capacity(bytes, 128 << 20), 2 * bytes);
        assert!(Kind::Owned.capacity(LARGEST, 0) <= MAX_CLASS_HEAP);
        assert_eq!(Kind::Legacy.capacity(bytes, 0), HEAP);
        assert_eq!(Kind::Shared.capacity(bytes, 0), HEAP);
    }

    #[test]
    fn growth_is_bounded_by_live_bytes_slack_and_reserved_heaps() {
        assert!(may_grow(0, 0, ALIGN, HEAP));
        assert!(!may_grow(0, 128 << 20, ALIGN, HEAP));
        assert!(may_grow(64 << 20, 64 << 20, ALIGN, HEAP));
    }

    #[test]
    fn placements_are_counted_until_the_last_placed_reference_drops() {
        let counts = counts();
        let slabs = Mutex::new(Slabs::<u32>::new(counts));
        let a = allocate(&slabs, ALIGN - 1, Kind::Owned, |_| true, |_| Some(7)).unwrap();
        let b = allocate(&slabs, ALIGN, Kind::Owned, |_| unreachable!(), |_| unreachable!()).unwrap();
        assert_eq!((a.0, a.1, b.0, b.1), (7, 0, 7, ALIGN));
        assert_eq!(counts.live.load(Relaxed), 2 * ALIGN);
        assert_eq!(counts.kept.load(Relaxed), 8 * ALIGN);
        drop((a, b));
        assert_eq!(counts.live.load(Relaxed), 0);
        assert_eq!(counts.reserved.load(Relaxed), 8 * ALIGN);
        drop(slabs.into_inner().unwrap().bins);
        assert_eq!(counts.kept.load(Relaxed), 0);
        assert_eq!(counts.reserved.load(Relaxed), 0);
    }

    #[test]
    fn create_failure_rolls_back_reserved_capacity() {
        let counts = counts();
        let slabs = Mutex::new(Slabs::<u32>::new(counts));
        assert!(allocate(&slabs, ALIGN, Kind::Owned, |_| true, |_| None).is_none());
        assert_eq!(counts.reserved.load(Relaxed), 0);
        assert_eq!(counts.kept.load(Relaxed), 0);
        assert_eq!(counts.live.load(Relaxed), 0);
    }

    #[test]
    fn heap_creation_runs_outside_the_placement_lock() {
        let counts = counts();
        let slabs = Mutex::new(Slabs::<u32>::new(counts));
        let placed = allocate(&slabs, ALIGN, Kind::Owned, |_| true, |_| {
            assert!(slabs.try_lock().is_ok());
            Some(11)
        }).unwrap();
        assert_eq!(placed.0, 11);
        drop(placed);
    }

    #[test]
    fn churn_stays_within_the_heap_retention_bound() {
        let counts = counts();
        let slabs = Mutex::new(Slabs::<u32>::new(counts));
        let mut alive: std::collections::BTreeMap<u32, Vec<Placed>> = Default::default();
        let mut most_live = 0u64;
        for n in 0..20_000u32 {
            alive.remove(&n);
            if let Some((_, _, placed)) = allocate(&slabs, ALIGN, Kind::Owned, |_| true, |_| Some(n)) {
                alive.entry(n + 100).or_default().push(placed);
            }
            let live = counts.live.load(Relaxed);
            let kept = counts.kept.load(Relaxed);
            most_live = most_live.max(live);
            assert!(kept <= 2 * most_live + SLACK + MAX_CLASS_HEAP,
                "kept={kept} max_live={most_live} n={n}");
        }
    }
}
