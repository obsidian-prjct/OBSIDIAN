//! The performance panel, in the output's top-centred floating position
//! ([`super::show_in_corner`]): the title's frame rate and frame time over
//! the last second (with the rate frame generation presents at, while it
//! runs, in brackets after the title's) and a graph of the last frames'
//! times, the same pair
//! for the slowest hundredth and thousandth of the last minute's frames and
//! for its longest frame, how busy the card is and what a frame copies, how
//! busy the processors are (this process and the whole PC), the
//! process's and the card's memory (VRAM use, streaming target and DXGI
//! budget), what of the card's memory each of the layer's
//! pools holds (`crate::hostmem`), and the host pipelines made and being
//! made. Toggled with F9 (`larp_hle`'s
//! gameinput), shown from the start with `LARP_PERF_OVERLAY=1`. The
//! settings menu, in the middle, shows beside it.
//!
//! Hidden, a present reads one atomic here. Shown, each of the title's
//! frames at the host's present notes its time ([`frame`]), and four times a
//! second a worker makes and draws the panel from the recorded times, the
//! frame line's figures ([`second`]), and the system's memory queries.

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

/// F9 visibility: off or the compact performance sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Size {
    Off = 0,
    Simple = 1,
    Full = 2,
}

impl Size {
    pub fn of(n: u32) -> Size {
        match n % 3 {
            1 => Size::Simple,
            _ => Size::Off,
        }
    }
}

/// Whether the F9 sidebar is enabled and should be anchored to the left.
pub(crate) fn expanded() -> bool {
    Size::of(toggles()) != Size::Off
}

/// Whether the pointer is over the F9 sidebar, revealing its detailed view.
fn details_expanded() -> bool {
    HOVERED.load(Ordering::Acquire)
}

/// Update the F9 hover state from the normalized pointer position.
pub(crate) fn update_hover(cursor: Option<[f32; 2]>, width: u32, height: u32) {
    if Size::of(toggles()) == Size::Off {
        HOVERED.store(false, Ordering::Release);
        return;
    }
    let was_expanded = HOVERED.load(Ordering::Acquire);
    let inside = cursor.is_some_and(|[x, y]| {
        let max_width = if was_expanded { 520.0 } else { 430.0 };
        let max_height = if was_expanded { 980.0 } else { 570.0 };
        x >= 0.0 && x <= max_width / width.max(1) as f32
            && y >= 0.0 && y <= max_height / height.max(1) as f32
    });
    HOVERED.store(inside, Ordering::Release);
}

/// F9 visibility state (0 = off, 1 = on);
/// [`UNREAD`] until the environment was read.
static TOGGLES: AtomicU32 = AtomicU32::new(UNREAD);
static HOVERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
const UNREAD: u32 = u32::MAX;

/// [`TOGGLES`], read from the environment the first time.
fn toggles() -> u32 {
    let t = TOGGLES.load(Ordering::Acquire);
    if t != UNREAD {
        return t;
    }
    let start = match std::env::var("LARP_PERF_OVERLAY").unwrap_or_default().trim().to_ascii_lowercase().as_str() {
        "" | "0" | "off" => Size::Off,
        "mini" | "small" | "simple" => Size::Simple,
        _ => Size::Simple,
    };
    let _ = TOGGLES.compare_exchange(UNREAD, start as u32, Ordering::AcqRel, Ordering::Acquire);
    TOGGLES.load(Ordering::Acquire)
}

/// Toggles the performance sidebar: Off <-> On.
pub fn toggle() {
    toggles();
    // Under the sampler's lock, so that a panel being made as it is hidden
    // is not shown after.
    let mut held = sampler::lock();
    let next = if Size::of(TOGGLES.load(Ordering::Acquire)) == Size::Off { 1 } else { 0 };
    TOGGLES.store(next, Ordering::Release);
    HOVERED.store(false, Ordering::Release);
    match Size::of(next) {
        Size::Off => {
            *held = None;
            sampler::clear();
            super::hide_corner();
        }
        Size::Simple | Size::Full => {
            // Start the compact sidebar immediately; hover expands it.
            if let Some(s) = held.as_mut() {
                s.switch_session(next);
            }
        }
    }
}

/// Swap chain presents so far, on either path (the title's frames, and
/// frame generation's own with them).
static PRESENTS: AtomicU64 = AtomicU64::new(0);

/// A swap chain present was made.
pub(crate) fn presented() {
    PRESENTS.fetch_add(1, Ordering::Relaxed);
}

/// Frames shown by a present beyond the one it was given: those Streamline's
/// frame generation adds to it.
pub(crate) fn presented_more(n: u64) {
    PRESENTS.fetch_add(n, Ordering::Relaxed);
}

/// The frame line's figures of its last second, as f32 bits (NaN before
/// the first): the card's busy share in percent, and the megabytes of title
/// memory a frame copied.
static BUSY: AtomicU32 = AtomicU32::new(u32::MAX);
static COPIED: AtomicU32 = AtomicU32::new(u32::MAX);

/// The frame line's figures of the second just counted (`host`'s meter).
pub(crate) fn second(busy_percent: f64, copied_mb: f64) {
    BUSY.store((busy_percent as f32).to_bits(), Ordering::Relaxed);
    COPIED.store((copied_mb as f32).to_bits(), Ordering::Relaxed);
}

/// Thread IDs and kernel + user times from a Windows x64 SystemProcessInformation snapshot.
#[cfg(any(test, all(windows, target_arch = "x86_64")))]
fn process_threads(mut buf: &[u8], me: u32) -> Vec<(u32, u64)> {
    const HEADER: usize = 0x100;
    const THREAD: usize = 0x50;
    while buf.len() >= HEADER {
        let next = u32::from_le_bytes(buf[..4].try_into().unwrap()) as usize;
        let end = if next == 0 { buf.len() } else { next };
        if !(HEADER..=buf.len()).contains(&end) {
            break;
        }
        // UniqueProcessId is at +0x50. +0x68 is the process key (#315).
        let pid = u64::from_le_bytes(buf[0x50..0x58].try_into().unwrap());
        if pid == u64::from(me) {
            let count = u32::from_le_bytes(buf[4..8].try_into().unwrap()) as usize;
            let mut out = Vec::with_capacity(count.min((end - HEADER) / THREAD));
            for thread in buf[HEADER..end].chunks_exact(THREAD).take(count) {
                let tid = u64::from_le_bytes(thread[0x30..0x38].try_into().unwrap()) as u32;
                if tid != 0 {
                    let kernel = i64::from_le_bytes(thread[..8].try_into().unwrap()).max(0) as u64;
                    let user = i64::from_le_bytes(thread[8..16].try_into().unwrap()).max(0) as u64;
                    out.push((tid, kernel + user));
                }
            }
            return out;
        }
        buf = &buf[end..];
    }
    Vec::new()
}

#[cfg(test)]
#[test]
fn thread_sample_matches_the_process_id_and_stays_within_its_record() {
    let mut buf = [0u8; 0x350];
    buf[..4].copy_from_slice(&0x100u32.to_le_bytes());
    buf[0x68..0x70].copy_from_slice(&42u64.to_le_bytes()); // Decoy process key.
    let process = &mut buf[0x100..];
    process[..4].copy_from_slice(&0x150u32.to_le_bytes());
    process[4..8].copy_from_slice(&2u32.to_le_bytes()); // Only one complete thread fits.
    process[0x50..0x58].copy_from_slice(&42u64.to_le_bytes());
    process[0x100..0x108].copy_from_slice(&7i64.to_le_bytes());
    process[0x108..0x110].copy_from_slice(&11i64.to_le_bytes());
    process[0x130..0x138].copy_from_slice(&17u64.to_le_bytes());
    process[0x180..0x188].copy_from_slice(&99u64.to_le_bytes()); // In the next process.
    assert_eq!(process_threads(&buf, 42), [(17, 18)]);
    assert!(process_threads(&buf, 43).is_empty());
}

/// Total physical RAM use (system-wide), not just this process's working set.
fn ram_usage() -> Option<(f32, u64, u64)> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        // SAFETY: MEMORYSTATUSEX is initialized with its documented size before the query.
        let mut status: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
        status.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if unsafe { GlobalMemoryStatusEx(&mut status) } == 0 || status.ullTotalPhys == 0 {
            return None;
        }
        let total = status.ullTotalPhys;
        let used = total.saturating_sub(status.ullAvailPhys);
        Some(((used as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as f32, used, total))
    }
    #[cfg(not(windows))]
    { None }
}

type CpuPercentages = (f32, f32, Option<f32>);

/// CPU use over the last second or more: this process's and the whole PC's,
/// in percent of all the PC's logical processors, and the busiest thread of
/// this process, in percent of one processor (near 100% that thread is what
/// holds the frame rate back). `None` until two readings a second apart.
/// The thread percentage needs at least one thread common to both readings.
fn cpu_percent() -> Option<CpuPercentages> {
    use std::sync::Mutex;
    use std::time::Instant;

    /// One reading: when, this process's kernel + user time, and the PC's
    /// idle and kernel + user time (all in 100 ns units).
    #[derive(Clone, Copy)]
    struct Reading {
        at: Instant,
        process: u64,
        idle: u64,
        total: u64,
    }
    /// The last reading, the figures of the last full second, and each
    /// thread's kernel + user time at the last reading.
    static LAST: Mutex<(Option<Reading>, Option<CpuPercentages>, Vec<(u32, u64)>)> = Mutex::new((None, None, Vec::new()));

    /// Each thread of this process: its id and kernel + user time (100 ns units).
    /// Uses `NtQuerySystemInformation(SystemProcessInformation)` directly instead
    /// of `CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD)` so it avoids mapping and
    /// unmapping a kernel section (`ZwUnmapViewOfSection`) and ~100 OpenThread
    /// syscalls every second while the F9 overlay is open.
    #[cfg(all(windows, target_arch = "x86_64"))]
    fn threads() -> Vec<(u32, u64)> {
        use std::ffi::c_void;
        use windows_sys::Win32::System::Threading::GetCurrentProcessId;

        #[link(name = "ntdll", kind = "raw-dylib")]
        unsafe extern "system" {
            fn NtQuerySystemInformation(
                class: u32,
                info: *mut c_void,
                len: u32,
                ret_len: *mut u32,
            ) -> i32;
        }

        const SYSTEM_PROCESS_INFORMATION: u32 = 5;
        const STATUS_INFO_LENGTH_MISMATCH: i32 = -1073741820; // 0xC0000004
        static BUF: Mutex<Vec<u8>> = Mutex::new(Vec::new());
        let mut buf = BUF.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if buf.len() < 256 * 1024 {
            buf.resize(256 * 1024, 0);
        }
        let mut ret_len = 0u32;
        for _ in 0..4 {
            // SAFETY: querying SystemProcessInformation into a reusable buffer.
            let st = unsafe {
                NtQuerySystemInformation(
                    SYSTEM_PROCESS_INFORMATION,
                    buf.as_mut_ptr().cast(),
                    buf.len() as u32,
                    &mut ret_len,
                )
            };
            if st >= 0 {
                // SAFETY: plain process ID query.
                let me = unsafe { GetCurrentProcessId() };
                return process_threads(&buf[..ret_len as usize], me);
            }
            if st == STATUS_INFO_LENGTH_MISMATCH {
                let next_len = (ret_len as usize).max(buf.len() * 2).min(32 * 1024 * 1024);
                buf.resize(next_len, 0);
            } else {
                break;
            }
        }
        Vec::new()
    }
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    fn threads() -> Vec<(u32, u64)> {
        Vec::new()
    }

    #[cfg(windows)]
    fn read() -> Option<Reading> {
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes, GetSystemTimes};
        let ticks = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
        let zero = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        let (mut created, mut exited, mut kernel, mut user) = (zero, zero, zero, zero);
        let (mut idle, mut sys_kernel, mut sys_user) = (zero, zero, zero);
        // SAFETY: plain queries filling the FILETIMEs given.
        let ok = unsafe {
            GetProcessTimes(GetCurrentProcess(), &mut created, &mut exited, &mut kernel, &mut user) != 0
                && GetSystemTimes(&mut idle, &mut sys_kernel, &mut sys_user) != 0
        };
        // The PC's kernel time includes its idle time.
        ok.then(|| Reading {
            at: Instant::now(),
            process: ticks(kernel) + ticks(user),
            idle: ticks(idle),
            total: ticks(sys_kernel) + ticks(sys_user),
        })
    }
    #[cfg(not(windows))]
    fn read() -> Option<Reading> {
        None
    }

    let mut last = LAST.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let now = read()?;
    match last.0 {
        Some(before) if now.at.duration_since(before.at).as_secs_f32() >= 1.0 => {
            let total = now.total.saturating_sub(before.total);
            let wall = now.at.duration_since(before.at).as_secs_f64() * 1e7;
            let threads = threads();
            if total > 0 {
                let busy = total.saturating_sub(now.idle.saturating_sub(before.idle));
                let process = now.process.saturating_sub(before.process);
                let pct = |part: u64| (part as f64 * 100.0 / total as f64).clamp(0.0, 100.0) as f32;
                let busiest = threads
                    .iter()
                    .filter_map(|&(id, t)| last.2.iter().find(|p| p.0 == id).map(|p| t.saturating_sub(p.1)))
                    .max();
                let one_core = busiest.map(|t| (t as f64 * 100.0 / wall).clamp(0.0, 100.0) as f32);
                last.1 = Some((pct(process), pct(busy), one_core));
            }
            last.0 = Some(now);
            last.2 = threads;
        }
        Some(_) => {}
        None => {
            last.0 = Some(now);
            last.2 = threads();
        }
    }
    last.1
}

pub(crate) use sampler::frame;
pub(super) use sampler::{drawn, off_present};

/// Frame times (ms) for the 1% low, 0.1% low, and longest frame. Uses
/// `select_nth_unstable_by` for the mean duration of the slowest fraction.
pub(super) fn frame_lows(times: impl ExactSizeIterator<Item = f32>) -> Option<[f32; 3]> {
    let count = times.len();
    if count < 100 {
        return None;
    }
    let mut samples: Vec<_> = times.collect();
    let one = count.div_ceil(100);
    let tenth = count.div_ceil(1000);
    let descending = |a: &f32, b: &f32| b.total_cmp(a);
    samples.select_nth_unstable_by(one - 1, descending);
    let tail = &mut samples[..one];
    tail.sort_unstable_by(descending);
    Some([
        tail.iter().sum::<f32>() / one as f32,
        tail[..tenth].iter().sum::<f32>() / tenth as f32,
        tail[0],
    ])
}

#[cfg(test)]
#[test]
fn frame_lows_match_the_sorted_tail_across_cutoffs_and_ties() {
    for n in [0usize, 99, 100, 101, 200, 999, 1000, 1001, 3600] {
        let mut times: Vec<_> = (0..n).map(|i| (i * 37 % 53 + 5) as f32).collect();
        let got = frame_lows(times.iter().copied());
        if n < 100 {
            assert_eq!(got, None);
            continue;
        }
        times.sort_by(|a, b| b.total_cmp(a));
        let mean = |k: usize| times[..k].iter().sum::<f32>() / k as f32;
        assert_eq!(got, Some([mean(n.div_ceil(100)), mean(n.div_ceil(1000)), times[0]]));
    }
}

mod sampler {
    use std::collections::VecDeque;
    use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
    use std::time::{Duration, Instant};

    use super::super::{Band, CornerOutput, Gauge, Panel, Place as OverlayPlace, Prepared, Row, Span, Tone, mark_shown, prepare_corner};
    use crate::hostmem::{Place, Pool};
    use super::{BUSY, COPIED, Ordering, PRESENTS, Size, TOGGLES, toggles};

    /// The panel's width in characters. The graph has a bar for each three
    /// pixels of it before scaling ([`GRAPH`] frames).
    const COLUMNS: u16 = 64;
    const GRAPH: usize = COLUMNS as usize * 4;
    /// How often the panel is made anew.
    const REFRESH: Duration = Duration::from_millis(250);
    /// The frames the rate and the time are of: the last second's.
    const RATE_OVER_MS: f32 = 1000.0;
    /// The frames the lows and the longest frame are of: the last minute's.
    const LOWS_OVER_MS: f32 = 60_000.0;
    /// The samples of the presents' count the presented rate is over (the
    /// last second's, at [`REFRESH`]).
    const PRESENT_SAMPLES: usize = 5;

    /// What the panel is made from, kept while it shows.
    pub(super) struct Sampler {
        /// The [`TOGGLES`] it was started at: shown again, it starts anew.
        toggles: u32,
        last: Instant,
        /// The last frames' times, milliseconds, oldest first.
        times: VecDeque<f32>,
        /// The times of the last [`LOWS_OVER_MS`] of frames, oldest first,
        /// and their sum.
        minute: VecDeque<f32>,
        minute_ms: f32,
        refreshed: Option<Instant>,
        /// The presents' count at the last refreshes, oldest first.
        presents: VecDeque<(Instant, u64)>,
    }

    impl Sampler {
        fn new(toggles: u32, now: Instant) -> Self {
            Self {
                toggles,
                last: now,
                times: VecDeque::with_capacity(GRAPH + 1),
                minute: VecDeque::new(),
                minute_ms: 0.0,
                refreshed: None,
                presents: VecDeque::with_capacity(PRESENT_SAMPLES + 1),
            }
        }

        pub(super) fn switch_session(&mut self, toggles: u32) {
            self.toggles = toggles;
            // Force refresh on the very next present without discarding samples.
            self.refreshed = Some(self.last.checked_sub(REFRESH).unwrap_or(self.last));
        }

        /// Copies into previously used buffers when the worker has returned them.
        fn copy_from(&mut self, from: &Self) {
            self.toggles = from.toggles;
            self.last = from.last;
            self.minute_ms = from.minute_ms;
            self.refreshed = from.refreshed;
            self.times.clone_from(&from.times);
            self.minute.clone_from(&from.minute);
            self.presents.clone_from(&from.presents);
        }
    }

    static SAMPLER: Mutex<Option<Sampler>> = Mutex::new(None);

    pub(super) fn lock() -> MutexGuard<'static, Option<Sampler>> {
        SAMPLER.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The latest work and last prepared upload for the current show of F9.
    /// Rasterization, memory queries, and D3D12 allocation all run outside
    /// this lock.
    #[derive(Default)]
    struct Work {
        session: u32,
        output: Option<CornerOutput>,
        pending: Option<Sampler>,
        spare: Option<Sampler>,
        drawn: Option<Prepared>,
        changed: bool,
    }

    static WORK: Mutex<Work> = Mutex::new(Work {
        session: 0,
        output: None,
        pending: None,
        spare: None,
        drawn: None,
        changed: false,
    });
    static WAKE: Condvar = Condvar::new();
    static WORKER: OnceLock<bool> = OnceLock::new();

    pub(in crate::overlay) fn off_present() -> bool {
        WORKER.get().copied().unwrap_or(false)
    }

    fn start_worker() -> bool {
        *WORKER.get_or_init(|| {
            match std::thread::Builder::new().name("larp-perf-overlay".into()).spawn(draw_panels) {
                Ok(_) => true,
                Err(error) => {
                    tracing::warn!(%error, "performance overlay: falling back to drawing on present");
                    false
                }
            }
        })
    }

    pub(in crate::overlay) fn drawn(output: CornerOutput) -> Option<Prepared> {
        let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
        if Size::of(work.session) == Size::Off {
            return None;
        }
        if work.output == Some(output) {
            return work.drawn.clone();
        }
        work.output = Some(output);
        let previous = work.drawn.take();
        work.changed = true;
        WAKE.notify_one();
        drop(work);
        drop(previous);
        None
    }

    pub(super) fn clear() {
        let previous = {
            let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *work)
        };
        drop(previous);
    }

    fn stage(sampler: &Sampler) {
        let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
        let new_session = work.session != sampler.toggles;
        work.session = sampler.toggles;
        let mut figures = work.pending.take().or_else(|| work.spare.take())
            .unwrap_or_else(|| Sampler::new(sampler.toggles, sampler.last));
        figures.copy_from(sampler);
        work.pending = Some(figures);
        work.changed = true;
        WAKE.notify_one();
        drop(work);
        if new_session {
            mark_shown(OverlayPlace::Corner);
        }
    }

    fn draw_panels() {
        let mut panel = None;
        loop {
            let (session, output, figures) = {
                let work = WORK.lock().unwrap_or_else(|e| e.into_inner());
                let mut work = WAKE.wait_while(work, |work| !work.changed).unwrap_or_else(|e| e.into_inner());
                work.changed = false;
                (work.session, work.output, work.pending.take())
            };
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if let Some(figures) = &figures {
                    panel = Some((session, figures.panel()));
                }
                let (made_for, panel) = panel.as_ref()?;
                if *made_for != session {
                    return None;
                }
                prepare_corner(panel, output?)
            }));
            let ready = result.unwrap_or_else(|_| {
                tracing::warn!("performance overlay: drawing panicked");
                None
            });
            let previous = {
                let mut work = WORK.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(figures) = figures
                    && work.spare.is_none()
                {
                    work.spare = Some(figures);
                }
                // A larger panel can fail to fit at the same output size.
                // Clear the previous upload even when preparation returns None.
                if work.session == session && work.output == output {
                    std::mem::replace(&mut work.drawn, ready)
                } else {
                    ready
                }
            };
            drop(previous);
        }
    }

    /// One of the title's frames reached the host's present (on either
    /// path).
    pub(crate) fn frame() {
        if Size::of(toggles()) == Size::Off {
            return;
        }
        let mut held = lock();
        let t = TOGGLES.load(Ordering::Acquire);
        if Size::of(t) == Size::Off {
            return;
        }
        let now = Instant::now();
        if held.as_ref().is_none_or(|s| s.toggles != t) {
            *held = Some(Sampler::new(t, now));
        }
        let s = held.as_mut().expect("made above");
        if s.refreshed.is_some() {
            let ms = now.duration_since(s.last).as_secs_f32() * 1000.0;
            s.times.push_back(ms);
            if s.times.len() > GRAPH {
                s.times.pop_front();
            }
            s.minute.push_back(ms);
            s.minute_ms += ms;
            while s.minute.len() > 1 && s.minute_ms - s.minute[0] >= LOWS_OVER_MS {
                s.minute_ms -= s.minute.pop_front().unwrap_or(0.0);
            }
        }
        s.last = now;
        if s.refreshed.is_some_and(|at| now.duration_since(at) < REFRESH) {
            return;
        }
        s.refreshed = Some(now);
        s.presents.push_back((now, PRESENTS.load(Ordering::Relaxed)));
        if s.presents.len() > PRESENT_SAMPLES {
            s.presents.pop_front();
        }
        if start_worker() {
            stage(s);
        } else {
            super::super::show_in_corner(s.panel());
        }
    }

    fn span(column: u16, text: impl Into<String>, tone: Tone) -> Span {
        Span {
            column,
            text: text.into(),
            tone,
        }
    }

    /// A span that ends at the panel's right edge.
    fn right(text: impl Into<String>, tone: Tone) -> Span {
        let text = text.into();
        span(COLUMNS.saturating_sub(text.chars().count() as u16), text, tone)
    }

    /// A row of a label at the left and its value at the right.
    fn line(label: &str, value: impl Into<String>, tone: Tone) -> Row {
        Row {
            band: Band::Plain,
            spans: vec![span(0, label, Tone::Dim), right(value, tone)],
        }
    }

    /// A frame time as the rate it makes and itself, in the columns every
    /// such row shares: "<rate> fps  <time> ms", the time with a decimal
    /// under 100 ms.
    fn rate_and_time(ms: f32) -> String {
        let time = if ms < 99.95 { format!("{ms:.1}") } else { format!("{ms:.0}") };
        format!("{:>3.0} fps {time:>6} ms", 1000.0 / ms.max(0.001))
    }

    fn gb(bytes: u64) -> f64 {
        bytes as f64 / f64::from(1u32 << 30)
    }

    fn vram_rows(used: u64, target: Option<u64>, budget: u64) -> [Row; 2] {
        let tone = if used > budget { Tone::Fixed } else { Tone::Value };
        let used = gb(used);
        let usage = match target.map(gb) {
            Some(target) => {
                // Keep both figures within four columns, even on cards over 99 GB.
                let precision = usize::from(used.max(target) < 99.95);
                format!("used {used:.precision$}  target {target:.precision$} GB")
            }
            None => format!("used {used:.1} GB"),
        };
        [line("VRAM", usage, tone), line("DXGI budget", format!("{:.1} GB", gb(budget)), Tone::Value)]
    }

    /// A size as the pools' rows give it: GB with a decimal from 1 GB on,
    /// else MB.
    fn size(bytes: u64) -> String {
        if bytes >= 1 << 30 { format!("{:.1} GB", gb(bytes)) } else { format!("{} MB", bytes >> 20) }
    }

    /// Pool colours are derived from the active OBSIDIAN palette so the
    /// performance HUD never falls back to obsidian's unrelated accent colours.
    fn colour(pool: Pool) -> [u8; 3] {
        let p = super::super::palette();
        match pool {
            Pool::Streamed => p.accent,
            Pool::Textures => super::super::blend(p.accent, p.warn, 0.42),
            Pool::Copies => p.ok,
            Pool::FedHeap => super::super::blend(p.accent, p.fg_muted, 0.35),
            Pool::Geometry => super::super::blend(p.accent, p.fg, 0.30),
            Pool::RayTracing => p.danger,
            Pool::Bind => super::super::blend(p.accent, p.ok, 0.45),
            Pool::FrameGen => super::super::blend(p.accent, p.fg_muted, 0.55),
            Pool::Sharpen => super::super::blend(p.ok, p.fg, 0.15),
            Pool::RayReconstruction => super::super::blend(p.accent, p.fg, 0.50),
            Pool::Upload => super::super::blend(p.accent, p.warn, 0.25),
            Pool::ReadBack => p.fg_muted,
            Pool::Diagnostics => p.fg_subtle,
            Pool::AliasPool => p.warn,
        }
    }

    /// A pool with less than this on the card has no row of its own.
    const ROW_LEAST: u64 = 64 << 20;

    /// The card's memory by the layer's pools, under the `VRAM` row: a bar
    /// of the pools and the free space of the layer's heaps stacked,
    /// largest first, and the memory no pool names after them, on a scale
    /// whose whole width is the larger of `budget` and `used` (or of what
    /// the pools hold), with a mark at the budget; then, largest first, a
    /// row for each of these of [`ROW_LEAST`] or more, its name in its
    /// colour and its size, with a bar of its share of the same scale
    /// under it; the smaller ones, whatever they are, in one row.
    fn memory(rows: &mut Vec<Row>, budget: u64, used: u64) {
        let free = super::super::free_rgb();
        let other = super::super::other_rgb();
        let unnamed_c = super::super::unnamed_rgb();
        let a = crate::hostmem::now();
        let mut parts: Vec<(&str, u64, [u8; 3])> =
            a.largest(Place::Card).into_iter().map(|(p, bytes)| (p.name(), bytes, colour(p))).collect();
        if a.free[Place::Card as usize] > 0 {
            parts.push(("heaps' free space", a.free[Place::Card as usize], free));
        }
        parts.sort_by_key(|&(_, bytes, _)| std::cmp::Reverse(bytes));
        let named = a.total(Place::Card);
        let unnamed = used.saturating_sub(named);
        let scale = budget.max(used).max(named).max(1);
        let share = |bytes: u64| (u128::from(bytes) * u128::from(u16::MAX) / u128::from(scale)) as u16;
        let meter = |parts: Vec<(u16, [u8; 3])>, mark: Option<u16>, thick: u8| Row {
            band: Band::Meter { parts, mark, thick },
            spans: Vec::new(),
        };
        let stacked = parts.iter().map(|&(_, bytes, c)| (share(bytes), c)).chain([(share(unnamed), unnamed_c)]).collect();
        rows.push(meter(stacked, Some(share(budget)), 4));
        if unnamed > 0 {
            let at = parts.iter().position(|p| p.1 < unnamed).unwrap_or(parts.len());
            parts.insert(at, ("named by no pool", unnamed, unnamed_c));
        }
        let small: u64 = parts.iter().filter(|p| p.1 < ROW_LEAST).map(|p| p.1).sum();
        parts.retain(|p| p.1 >= ROW_LEAST);
        if small > 0 {
            parts.push(("the smaller ones", small, other));
        }
        for (name, bytes, c) in parts {
            // The remainder's name in the panel's dim tone: its colour is
            // dimmer, as its bar's place is.
            let tone = if c == unnamed_c { Tone::Dim } else { Tone::Rgb(c) };
            let spans = vec![span(0, name, tone), right(size(bytes), Tone::Text)];
            rows.push(Row { band: Band::Plain, spans });
            rows.push(meter(vec![(share(bytes), c)], None, 2));
        }
    }

    impl Sampler {
        fn panel(&self) -> Panel {
            // The title's frames: the last second's rate, large, and its
            // frame time; after the rate, in brackets, what the swap chain
            // was given while frame generation runs.
            let each = crate::dlssfg::generated_each();
            let xess = crate::xefg::status().map(|(_, shown_each)| shown_each);
            let shown = match (self.presents.front(), self.presents.back()) {
                (Some(&(t0, c0)), Some(&(t1, c1))) if (each > 0 || xess.is_some()) && t1 > t0 => {
                    let rate = (c1 - c0) as f64 / t1.duration_since(t0).as_secs_f64();
                    Some(match xess {
                        Some(shown_each) => rate * f64::from(shown_each),
                        None => rate,
                    })
                }
                _ => None,
            };
            let (mut n, mut sum) = (0u32, 0.0f32);
            // At high frame rates the graph covers less than one second.
            for &ms in self.minute.iter().rev() {
                if sum >= RATE_OVER_MS {
                    break;
                }
                (n, sum) = (n + 1, sum + ms);
            }
            let mut head = Vec::new();
            if n > 0 {
                let rate = format!("{:.0}", n as f32 * 1000.0 / sum);
                let mut after = rate.chars().count() as u16 * 2 + 1;
                head.push(span(0, rate, Tone::Rgb(super::super::OBSIDIAN_HIGHLIGHT)));
                if let Some(shown) = shown {
                    let shown = format!("({shown:.0})");
                    let width = shown.chars().count() as u16;
                    head.push(span(after, shown, Tone::Rgb(super::super::ok_rgb())));
                    after += width + 1;
                }
                head.push(span(after, "fps", Tone::Dim));
                head.push(right(format!("{:.1} ms", sum / n as f32), Tone::Value));
            } else {
                head.push(span(0, "-", Tone::Dim));
                head.push(span(3, "fps", Tone::Dim));
            }
            let mut rows = vec![
                Row {
                    band: Band::Title,
                    spans: vec![span(0, "OBSIDIAN / PERFORMANCE", Tone::Rgb(super::super::OBSIDIAN_ACCENT))],
                },
                Row { band: Band::Head, spans: head },
            ];
            if let Some([rw, rh, ow, oh]) = crate::dlss::dispatch_sizes() {
                rows.push(line("Render", format!("{rw}x{rh} > {ow}x{oh}"), Tone::Value));
            }
            let cpu = super::cpu_percent();
            let [busy, copied] = [&BUSY, &COPIED].map(|v| f32::from_bits(v.load(Ordering::Relaxed)));
            let ram = super::ram_usage();
            let memory_groups = crate::host::host().and_then(|h| h.video_memory_groups());
            let mut gauges = Vec::with_capacity(4);
            let cpu_percent = cpu.map(|(_, pc, _)| pc);
            gauges.push(Gauge {
                label: "CPU".into(),
                percent: cpu_percent.map(|v| v.round().clamp(0.0, 100.0) as u8),
                percent_text: cpu_percent.map_or("--".into(), |v| format!("{v:.0}%")),
                value: cpu.map_or("system load".into(), |(own, pc, _)| format!("PC {pc:.0}% · app {own:.0}%")),
                tone: if cpu_percent.is_some_and(|v| v >= 90.0) { Tone::Fixed } else { Tone::Value },
            });
            gauges.push(Gauge {
                label: "GPU".into(),
                percent: (!busy.is_nan()).then_some(busy.round().clamp(0.0, 100.0) as u8),
                percent_text: if busy.is_nan() { "--".into() } else { format!("{busy:.0}%") },
                value: if busy.is_nan() { "busy share".into() } else { format!("{busy:.0}% busy") },
                tone: if busy >= 90.0 { Tone::Fixed } else { Tone::Value },
            });
            gauges.push(Gauge {
                label: "RAM".into(),
                percent: ram.map(|(pct, _, _)| pct.round().clamp(0.0, 100.0) as u8),
                percent_text: ram.map_or("--".into(), |(pct, _, _)| format!("{pct:.0}%")),
                value: ram.map_or("system memory".into(), |(_, used, total)| format!("{:.1}/{:.1} GB", gb(used), gb(total))),
                tone: if ram.is_some_and(|(pct, _, _)| pct >= 90.0) { Tone::Fixed } else { Tone::Value },
            });
            let vram = memory_groups.map(|g| (g[0][1], g[0][0]));
            gauges.push(Gauge {
                label: "VRAM".into(),
                percent: vram.filter(|(_, budget)| *budget > 0).map(|(used, budget)| (used as f64 * 100.0 / budget as f64).clamp(0.0, 100.0).round() as u8),
                percent_text: vram.filter(|(_, budget)| *budget > 0).map_or("--".into(), |(used, budget)| format!("{:.0}%", used as f64 * 100.0 / budget as f64)),
                value: vram.map_or("video memory".into(), |(used, budget)| format!("{:.1}/{:.1} GB", gb(used), gb(budget))),
                tone: if vram.is_some_and(|(used, budget)| budget > 0 && used as f64 / budget as f64 >= 0.9) { Tone::Fixed } else { Tone::Value },
            });
            let fps = if n > 0 {
                format!("{:.0}", (n as f32 * 1000.0 / sum).min(999.0))
            } else {
                "--".to_owned()
            };
            let frame_time = if n > 0 { format!("{:.1} ms", sum / n as f32) } else { "-- ms".into() };
            let generated_fps = shown.map_or_else(|| "Off".to_owned(), |value| format!("{value:.0} FPS"));
            let mut gauge_rows = Vec::with_capacity(gauges.len());
            for gauge in gauges {
                gauge_rows.push(Row { band: Band::Gauges(vec![gauge]), spans: Vec::new() });
            }

            if !super::details_expanded() {
                let mut compact = vec![
                    Row {
                        band: Band::Title,
                        spans: vec![
                            span(0, "OBSIDIAN / PERFORMANCE", Tone::Rgb(super::super::OBSIDIAN_ACCENT)),
                            right("LIVE", Tone::Dim),
                        ],
                    },
                    Row {
                        band: Band::Head,
                        spans: vec![
                            span(0, fps, Tone::Rgb(super::super::OBSIDIAN_HIGHLIGHT)),
                            span(7, "NATIVE FPS", Tone::Dim),
                            right(frame_time, Tone::Value),
                        ],
                    },
                    line("Generated FPS", generated_fps, Tone::Value),
                ];
                compact.extend(gauge_rows);
                return Panel { columns: COLUMNS, rows: compact };
            }

            rows.extend(gauge_rows);
            rows.push(line("Generated FPS", generated_fps, Tone::Value));
            // Recent FPS as a connected sparkline: dips below the recent
            // median are highlighted, and higher values rise on the graph.
            let rates: Vec<f32> = self.times.iter().map(|ms| 1000.0 / ms.max(0.1)).collect();
            let mut sorted = rates.clone();
            sorted.sort_by(f32::total_cmp);
            let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
            let top = rates.iter().copied().fold(60.0f32, f32::max);
            let history = rates
                .iter()
                .map(|&fps| {
                    let tone = if fps < median * 0.75 { Tone::Fixed } else { Tone::Value };
                    ((fps / top * 255.0).clamp(0.0, 255.0) as u8, tone)
                })
                .collect();
            rows.push(line("FPS history", "recent frames", Tone::Dim));
            rows.push(Row {
                band: Band::Line(history),
                spans: Vec::new(),
            });
            // The last minute's frames: the slowest hundredth and the
            // slowest thousandth of them, each as the mean of those
            // frames' times (at least one frame), and the longest.
            if let Some([one, tenth, longest]) = super::frame_lows(self.minute.iter().copied()) {
                rows.push(line("1% low", rate_and_time(one), Tone::Value));
                rows.push(line("0.1% low", rate_and_time(tenth), Tone::Value));
                rows.push(line("longest", rate_and_time(longest), Tone::Dim));
            } else {
                for label in ["1% low", "0.1% low", "longest"] {
                    rows.push(line(label, "-", Tone::Dim));
                }
            }
            // The card's last second, from the frame line.
            if !busy.is_nan() {
                rows.push(line("GPU", format!("{busy:.0}%  {copied:.0} MB/frame"), Tone::Value));
            }
            // The processors: this process's share of all of them, and the
            // whole PC's (near 100% the PC is the limit, not the card).
            if let Some((own, pc, busiest)) = cpu {
                let tone = if pc >= 90.0 { Tone::Fixed } else { Tone::Value };
                rows.push(line("CPU", format!("{own:.0}%  PC {pc:.0}%"), tone));
                if let Some(busiest) = busiest {
                    let tone = if busiest >= 90.0 { Tone::Fixed } else { Tone::Value };
                    rows.push(line("busiest thread", format!("{busiest:.0}%"), tone));
                } else {
                    rows.push(line("busiest thread", "-", Tone::Dim));
                }
            }
            // Memory: the process's private memory in the PC's physical
            // memory (`crate::host::private_resident`); the card's own memory in
            // use, the target the layer aims to stay under
            // (`crate::cardmem`) and the budget, then that memory by the
            // layer's pools ([`memory`]); and the PC's memory shared with
            // the card once it is used.
            rows.push(line("RAM", format!("{:.1} GB", gb(crate::host::private_resident())), Tone::Value));
            if let Some(g) = memory_groups {
                let target = crate::cardmem::figures().map(|f| f.target());
                rows.extend(vram_rows(g[0][1], target, g[0][0]));
                memory(&mut rows, g[0][0], g[0][1]);
                if g[1][1] >= 1 << 29 {
                    let tone = if g[1][1] > g[1][0] { Tone::Fixed } else { Tone::Value };
                    rows.push(line("shared", format!("{:.1} / {:.1} GB", gb(g[1][1]), gb(g[1][0])), tone));
                }
            }
            // Reflex 2 Frame Warp metrics (only shown in the expanded panel when enabled).
            if let Some(fw) = crate::framewarp::overlay_stats() {
                for (label, value, tone) in framewarp_rows(fw) {
                    rows.push(line(label, value, tone));
                }
            }
            // Host pipelines made and loaded so far; and, while any is being
            // made, those being made now and those queued behind them (the
            // queue's count holds both).
            let [made, loaded, making, waiting] = crate::pipeline::host_counts();
            rows.push(line("pipelines", format!("{}", made + loaded), Tone::Value));
            if waiting > 0 {
                rows.push(line("compiling", format!("{making} now, {} queued", waiting.saturating_sub(making)), Tone::Fixed));
            }
            Panel { columns: COLUMNS, rows }
        }
    }

    /// Formats 1–2 compact Reflex 2 Frame Warp rows guaranteed to fit in [`COLUMNS`] (30).
    fn framewarp_rows(fw: crate::framewarp::OverlayStats) -> Vec<(&'static str, String, Tone)> {
        let mut out = Vec::with_capacity(2);
        if fw.missing_dll {
            out.push(("frame warp", "no latewarp DLL".into(), Tone::Fixed));
            return out;
        }
        if !fw.trusted {
            out.push(("frame warp", "calibrating".into(), Tone::Dim));
            return out;
        }
        if fw.backend == 0 && fw.warped_frames == 0 {
            out.push(("frame warp", "Reflex 2 ready".into(), Tone::Dim));
            return out;
        }
        out.push(("frame warp", "Reflex 2".into(), Tone::Rgb(super::super::ok_rgb())));
        out.push(("input age", format!("{:.1} ms", fw.age_ms), Tone::Value));
        let gpu_ms = fw.gpu_us as f64 / 1000.0;
        out.push(("warp gpu", format!("{gpu_ms:.2} ms  {:.1} deg", fw.warp_deg), Tone::Value));
        out
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::framewarp::OverlayStats;

        #[test]
        fn vram_rows_distinguish_target_from_dxgi_budget() {
            let rows = vram_rows(10 << 30, Some(8 << 30), 9 << 30);
            assert_eq!(rows[0], line("VRAM", "used 10.0  target 8.0 GB", Tone::Fixed));
            assert_eq!(rows[1], line("DXGI budget", "9.0 GB", Tone::Value));
            let rows = vram_rows(9 << 30, Some(8 << 30), 9 << 30);
            assert_eq!(rows[0].spans[1].tone, Tone::Value);
            let rows = vram_rows(8 << 30, None, 9 << 30);
            assert_eq!(rows[0], line("VRAM", "used 8.0 GB", Tone::Value));
        }

        #[test]
        fn vram_rows_fit_columns() {
            for capacity in [96u64, 128, 192] {
                for row in vram_rows(capacity << 30, Some((capacity - 6) << 30), (capacity - 1) << 30) {
                    let value = &row.spans[1];
                    assert!(row.spans[0].text.len() < value.column as usize);
                    assert_eq!(value.column as usize + value.text.len(), COLUMNS as usize);
                }
            }
        }

        #[test]
        fn headline_uses_a_second_even_when_the_graph_holds_less() {
            let mut s = Sampler::new(Size::Simple as u32, Instant::now());
            // A 100 ms outlier immediately before the window must stay out.
            s.minute.push_back(100.0);
            s.minute.extend([10.0; 40]);
            s.minute.extend([5.0; 120]);
            s.times.extend([5.0; GRAPH]);
            let panel = s.panel();
            let head = &panel.rows.iter().find(|row| row.band == Band::Head).expect("headline row").spans;
            assert_eq!(head[0].text, "160");
            assert_eq!(head.last().unwrap().text, "6.2 ms");

            // At startup only the available intervals contribute.
            s.minute = VecDeque::from([20.0, 30.0]);
            s.times.clone_from(&s.minute);
            let panel = s.panel();
            let head = &panel.rows.iter().find(|row| row.band == Band::Head).expect("headline row").spans;
            assert_eq!(head[0].text, "40");
        }

        #[test]
        fn framewarp_overlay_rows_fit_columns() {
            let cases = [
                OverlayStats {
                    backend: 0,
                    missing_dll: true,
                    trusted: false,
                    gpu_us: 0,
                    age_ms: 0.0,
                    warp_deg: 0.0,
                    warped_frames: 0,
                },
                OverlayStats {
                    backend: 0,
                    missing_dll: false,
                    trusted: false,
                    gpu_us: 0,
                    age_ms: 0.0,
                    warp_deg: 0.0,
                    warped_frames: 0,
                },
                OverlayStats {
                    backend: 1,
                    missing_dll: false,
                    trusted: true,
                    gpu_us: 120,
                    age_ms: 21.6,
                    warp_deg: 1.4,
                    warped_frames: 100,
                },
            ];
            for stats in cases {
                for (label, value, _) in framewarp_rows(stats) {
                    assert!(
                        label.len() + 1 + value.len() <= COLUMNS as usize,
                        "row too wide: '{label}' + '{value}' > {COLUMNS}"
                    );
                }
            }
        }
    }
}
