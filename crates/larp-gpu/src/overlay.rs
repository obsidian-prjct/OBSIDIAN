//! Panels of text the layer draws over the frame it presents: the settings
//! menu (`larp_hle::settings`) in the middle, the performance panel
//! ([`perf`]) in the top-centred floating position, and the pipelines' progress
//! (`crate::pipeline`) in the middle of the top, each shown and hidden on
//! its own.
//! Drawn on the host side, at the output size, after the title's frame is
//! copied into the swap chain's buffer.
//!
//! A panel is opaque. It is drawn into pixels on the processor once per
//! change of its content, into an upload buffer of its own, and each
//! present while it shows copies that buffer into the back buffer
//! (`CopyTextureRegion`), on either path a picture reaches the swap chain
//! by (`Host::present`, and frame generation's own presents). With none
//! shown, the present reads one flag and nothing else is done; nothing runs
//! on the recording threads. The performance panel is rasterized and
//! uploaded by its own worker, so a present only records the copy.

mod font;
pub mod perf;

use std::sync::{Mutex, OnceLock};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

/// The colour of a span of text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Heading,
    Text,
    Dim,
    /// A value as it stands.
    Value,
    /// A value fixed elsewhere (by the environment).
    Fixed,
    /// "Takes effect at once".
    Now,
    /// "Takes effect at the next start".
    Later,
    /// A colour of its own (the performance panel's memory pools).
    Rgb([u8; 3]),
}

/// What a row is, which sets its height and its background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Band {
    Plain,
    /// The panel's title row.
    Title,
    /// The row the cursor is on.
    Selected,
    /// A menu row with an inline track between two grid columns. The mark
    /// is in 65,535ths of the track.
    Slider { selected: bool, start: u16, end: u16, mark: u16 },
    /// A thin row with a line across.
    Rule,
    /// A bar graph across the row, oldest bar first, the newest against
    /// the right margin: each bar's height (255 the row's) and colour.
    /// Its spans are not drawn.
    Bars(Vec<(u8, Tone)>),
    /// A connected frame-time history line, oldest left to newest right.
    Line(Vec<(u8, Tone)>),
    /// Four circular system-use gauges with a percentage and a value below.
    Gauges(Vec<Gauge>),
    /// A row of two lines' height whose first span is drawn at twice the
    /// size (each of its characters takes two columns); the other spans
    /// stand on its baseline.
    Head,
    /// A thin bar across the row, `thick` pixels high before scaling, a
    /// pixel below the row's top: a dim track, the parts laid on it from
    /// the left (each's length in 65,535ths of the track, and its colour),
    /// and a light mark across the row's height at `mark` (the same
    /// scale). The row is three pixels higher than the bar. Its spans are
    /// not drawn.
    Meter { parts: Vec<(u16, [u8; 3])>, mark: Option<u16>, thick: u8 },
}

/// Text at a column of the panel's grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Span {
    pub column: u16,
    pub text: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gauge {
    pub label: String,
    pub percent: Option<u8>,
    pub percent_text: String,
    pub value: String,
    pub tone: Tone,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub band: Band,
    pub spans: Vec<Span>,
}

/// A panel: rows of spans on a grid `columns` characters wide (what is
/// past the edge is cut).
#[derive(Debug, Clone, PartialEq)]
pub struct Panel {
    pub columns: u16,
    pub rows: Vec<Row>,
}

/// A place a panel is drawn at, each with a panel of its own: the middle
/// of the output (the menu's, [`show`]), its top-centred floating position
/// ([`show_in_corner`]) and the top-right floating position ([`show_at_top`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Middle = 0,
    Corner = 1,
    Top = 2,
}

const PLACES: [Place; 3] = [Place::Middle, Place::Corner, Place::Top];

/// A place's panel: whether it shows, and the panel with its number (one
/// more at each show, over all places).
struct Slot {
    shown: AtomicBool,
    panel: Mutex<Option<(u64, Panel)>>,
}

static SLOTS: [Slot; 3] = [const { Slot { shown: AtomicBool::new(false), panel: Mutex::new(None) } }; 3];
/// Whether any panel shows: the one thing the present reads while none does.
static SHOWN: AtomicBool = AtomicBool::new(false);
/// Held while a place's flag and [`SHOWN`] change together, so that one
/// place hiding does not clear [`SHOWN`] while the other is being shown.
static CHANGING: Mutex<()> = Mutex::new(());
static NUMBER: AtomicU64 = AtomicU64::new(0);

fn put(place: Place, panel: Panel) {
    let slot = &SLOTS[place as usize];
    let number = NUMBER.fetch_add(1, Ordering::Relaxed) + 1;
    *slot.panel.lock().unwrap_or_else(|e| e.into_inner()) = Some((number, panel));
    mark_shown(place);
}

fn mark_shown(place: Place) {
    let slot = &SLOTS[place as usize];
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    slot.shown.store(true, Ordering::Release);
    SHOWN.store(true, Ordering::Release);
}

fn take_away(place: Place) {
    let _changing = CHANGING.lock().unwrap_or_else(|e| e.into_inner());
    SLOTS[place as usize].shown.store(false, Ordering::Release);
    SHOWN.store(SLOTS.iter().any(|s| s.shown.load(Ordering::Acquire)), Ordering::Release);
}

/// Shows `panel` in the middle from the next present on, in place of the
/// one shown there.
pub fn show(panel: Panel) {
    put(Place::Middle, panel);
}

/// Shows no panel in the middle from the next present on.
pub fn hide() {
    take_away(Place::Middle);
}

/// Shows `panel` in the top-centred floating position from the next present on, in place
/// of the one shown there.
pub(crate) fn show_in_corner(panel: Panel) {
    put(Place::Corner, panel);
}

/// Shows no panel in the corner from the next present on.
pub(crate) fn hide_corner() {
    take_away(Place::Corner);
}

/// F9 size relative to the monitor's text scale. The default is reduced
/// slightly so the expanded performance panel stays out of the game's way.
static PANEL_PERCENT: AtomicU32 = AtomicU32::new(85);

/// Resize the F9 panel on its next drawing, within 75% to 200%.
pub fn ask_panel_scale(percent: u32) {
    PANEL_PERCENT.store(percent.clamp(75, 200), Ordering::Relaxed);
}

/// The requested F9 size before fitting the panel to the output.
pub fn panel_scale() -> u32 {
    PANEL_PERCENT.load(Ordering::Relaxed)
}

/// Shows `panel` at the top-right from the next present on, in place of
/// the one shown there.
pub(crate) fn show_at_top(panel: Panel) {
    put(Place::Top, panel);
}

/// Shows no panel at the top from the next present on.
pub(crate) fn hide_top() {
    take_away(Place::Top);
}

/// Whether a panel is to be drawn.
pub(crate) fn shown() -> bool {
    SHOWN.load(Ordering::Acquire)
}

#[derive(Default)]
struct PipelineOverlayState {
    panel: Option<Panel>,
    panel_at: Option<std::time::Instant>,
    started_at: Option<std::time::Instant>,
    started_done: u64,
    last_loaded: u64,
    idle_since: Option<std::time::Instant>,
    initializing: bool,
    initialization_done: bool,
    loading_seen: bool,
    initialization_progress: u8,
    pipeline_progress: u8,
    initialization_counts: Option<(u64, u64)>,
    game_loading_at: Option<std::time::Instant>,
}

static PIPELINE_OVERLAY: Mutex<PipelineOverlayState> = Mutex::new(PipelineOverlayState {
    panel: None,
    panel_at: None,
    started_at: None,
    started_done: 0,
    last_loaded: 0,
    idle_since: None,
    initializing: false,
    initialization_done: false,
    loading_seen: false,
    initialization_progress: 0,
    pipeline_progress: 80,
    initialization_counts: None,
    game_loading_at: None,
});

/// Keep short gaps between preparation batches from removing the HUD.
const PIPELINE_IDLE_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

/// Called when the first startup pipeline is created.
pub fn pipeline_initialization_started() {
    let now = std::time::Instant::now();
    let [made, loaded, _, _] = crate::pipeline::host_counts();
    let mut state = PIPELINE_OVERLAY.lock().unwrap_or_else(|e| e.into_inner());
    *state = PipelineOverlayState {
        started_at: Some(now),
        started_done: made.saturating_add(loaded),
        last_loaded: loaded,
        initializing: true,
        initialization_done: false,
        initialization_progress: 0,
        ..PipelineOverlayState::default()
    };
}

/// Called when the title's render phases are built; the remaining 20% is
/// weighted to the real host-pipeline queue and its completion counters.
pub fn pipeline_initialization_completed() {
    let now = std::time::Instant::now();
    let [made, loaded, making, waiting] = crate::pipeline::host_counts();
    let mut state = PIPELINE_OVERLAY.lock().unwrap_or_else(|e| e.into_inner());
    let done = made.saturating_add(loaded).saturating_sub(state.started_done);
    let pending = making.saturating_add(waiting);
    state.initialization_counts = Some((done, done.saturating_add(pending)));
    state.initialization_progress = 80;
    state.pipeline_progress = 80;
    state.initializing = false;
    state.initialization_done = true;
    state.started_at = Some(now);
    state.started_done = made.saturating_add(loaded);
    state.last_loaded = loaded;
    state.idle_since = None;
}

/// Called after the title's render-phase barrier and all host pipelines are ready.
pub fn pipeline_game_loading_started() {
    let now = std::time::Instant::now();
    let [made, loaded, _, _] = crate::pipeline::host_counts();
    let mut state = PIPELINE_OVERLAY.lock().unwrap_or_else(|e| e.into_inner());
    if state.started_at.is_none() {
        state.started_at = Some(now);
        state.started_done = made.saturating_add(loaded);
        state.last_loaded = loaded;
    }
    state.initializing = false;
    state.initialization_done = true;
    state.pipeline_progress = 100;
    state.game_loading_at = Some(now);
    state.idle_since = None;
}

/// Called on the title's first real in-game simulation tick.
pub fn pipeline_game_started() {
    let mut state = PIPELINE_OVERLAY.lock().unwrap_or_else(|e| e.into_inner());
    *state = PipelineOverlayState::default();
    drop(state);
    hide_top();
}

/// The sole owner of the compact top-right pipeline HUD. Cache reads take
/// visual priority over fresh compilation when both happen in the same phase.
fn update_pipeline_overlay() {
    let [made, loaded, making, waiting] = crate::pipeline::host_counts();
    let now = std::time::Instant::now();
    let done = made.saturating_add(loaded);
    let pending = making.saturating_add(waiting);

    let mut state = PIPELINE_OVERLAY.lock().unwrap_or_else(|e| e.into_inner());
    if state.started_at.is_none() {
        if pending == 0 {
            drop(state);
            hide_top();
            return;
        }
        state.started_at = Some(now);
        state.started_done = done;
        state.last_loaded = loaded;
    }

    let game_loading_at = state.game_loading_at;
    if pending == 0 && game_loading_at.is_none() && !state.initializing {
        let idle_since = *state.idle_since.get_or_insert(now);
        if now.duration_since(idle_since) >= PIPELINE_IDLE_GRACE {
            *state = PipelineOverlayState::default();
            drop(state);
            hide_top();
            return;
        }
    } else {
        state.idle_since = None;
    }

    if loaded > state.last_loaded {
        state.last_loaded = loaded;
        state.loading_seen = true;
    }

    let completed_since_start = done.saturating_sub(state.started_done);
    let total = completed_since_start.saturating_add(pending);
    let progress_total = total.max(1);
    if state.initializing {
        let stage_progress = (completed_since_start.saturating_mul(80) / progress_total).min(79) as u8;
        state.initialization_progress = state.initialization_progress.max(stage_progress);
    }
    if state.initialization_done && game_loading_at.is_none() {
        let candidate = (80 + (completed_since_start.saturating_mul(20) / progress_total).min(19)) as u8;
        state.pipeline_progress = state.pipeline_progress.max(candidate.min(99));
    }
    let percent = if state.initializing {
        u64::from(state.initialization_progress)
    } else if game_loading_at.is_some() {
        100
    } else if state.initialization_done {
        u64::from(state.pipeline_progress)
    } else {
        (completed_since_start.saturating_mul(100) / progress_total).min(99)
    };
    let elapsed = now.duration_since(state.started_at.unwrap_or(now)).as_secs_f64();
    let eta = if state.initializing {
        "Estimating".to_owned()
    } else if let Some(started) = game_loading_at {
        let seconds = now.duration_since(started).as_secs();
        format!("ELAPSED {:02}:{:02}", seconds / 60, seconds % 60)
    } else if pending == 0 {
        "READY".to_owned()
    } else if elapsed >= 1.0 && completed_since_start > 0 {
        let rate = completed_since_start as f64 / elapsed;
        let seconds = (pending as f64 / rate).ceil().clamp(1.0, 86_400.0) as u64;
        if seconds >= 60 {
            format!("~{}m {}s", seconds / 60, seconds % 60)
        } else {
            format!("~{seconds}s")
        }
    } else {
        "Estimating".to_owned()
    };

    // Phase is monotonic for one startup session: once cache loading is
    // observed, do not flip back to COMPILING between cache batches.
    let phase = if state.initializing {
        "INITIALIZING"
    } else if game_loading_at.is_some() {
        "GAME LOADING"
    } else if pending == 0 {
        "READY"
    } else if state.loading_seen {
        "LOADING"
    } else {
        "COMPILING"
    };
    let phase_tone = if state.initializing || (pending > 0 && !state.loading_seen) {
        Tone::Rgb(OBSIDIAN_HIGHLIGHT)
    } else {
        Tone::Now
    };

    // Compact portrait card: progress is communicated by the percentage and
    // matching real counters, not by the former horizontal meter strip.
    let mut rows = vec![
        Row { band: Band::Title, spans: vec![Span { column: 0, text: "OBSIDIAN".into(), tone: Tone::Value }] },
        Row { band: Band::Head, spans: vec![Span { column: 0, text: format!("{percent}%"), tone: Tone::Rgb(OBSIDIAN_HIGHLIGHT) }] },
        Row { band: Band::Plain, spans: vec![Span { column: 0, text: phase.into(), tone: phase_tone }] },
        Row { band: Band::Plain, spans: vec![Span { column: 0, text: format!("STAGE {percent}/100"), tone: Tone::Text }] },
        Row { band: Band::Plain, spans: vec![Span { column: 0, text: {
            let (init_done, init_total) = state.initialization_counts.unwrap_or((completed_since_start, total));
            format!("INIT {init_done}/{init_total}")
        }, tone: Tone::Text }] },
        Row { band: Band::Plain, spans: vec![Span { column: 0, text: if state.initialization_done { format!("PIPE {completed_since_start}/{total}") } else { "PIPE --".into() }, tone: Tone::Text }] },
        Row { band: Band::Plain, spans: vec![Span { column: 0, text: if game_loading_at.is_some() { eta.clone() } else { format!("ETA {eta}") }, tone: Tone::Dim }] },
        Row { band: Band::Plain, spans: vec![Span { column: 0, text: "GAME 30-90s".into(), tone: Tone::Dim }] },
    ];
    let panel = Panel { columns: 20, rows };

    let changed = state.panel.as_ref() != Some(&panel);
    let redraw_due = state.panel_at.is_none_or(|at| now.duration_since(at).as_millis() >= 250);
    let redraw = changed && redraw_due;
    if redraw {
        state.panel = Some(panel.clone());
        state.panel_at = Some(now);
    }
    drop(state);
    if redraw {
        show_at_top(panel);
    }
}

/// A cell of the grid before scaling: the smoothed glyph (10 x 18) and a
/// pixel of space on either side and below it.
const CELL_W: u32 = 12;
const GLYPH_H: u32 = 18;
/// Rows' heights before scaling, and the panel's margin.
const ROW_H: u32 = 26;
const TITLE_H: u32 = 34;
const RULE_H: u32 = 12;
const MARGIN: u32 = 20;

/// How a panel is drawn: the scale of its pixels, and its spacing before
/// scaling.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Look {
    /// Pixels of the picture for one before scaling; need not be whole.
    scale: f32,
    /// Around the rows, and between the panel's sides and its text.
    margin: u32,
    /// A plain row's height.
    row: u32,
    /// A line around the panel.
    border: bool,
}

impl Look {
    /// The settings menu's, at a whole scale.
    fn menu(scale: u32) -> Look {
        Look { scale: scale as f32, margin: MARGIN, row: ROW_H, border: true }
    }

    /// The floating performance island: compact, with enough breathing room for the UI font.
    fn corner(scale: f32) -> Look {
        Look { scale, margin: 20, row: 26, border: true }
    }

    /// A length before scaling, in the picture's pixels.
    fn px(&self, v: u32) -> u32 {
        (v as f32 * self.scale).round() as u32
    }
}

/// Theme palette for all in-game overlays (F9 performance HUD, F10 settings
/// menu, and pipeline compilation banner). Uses OBSIDIAN's violet design
/// tokens by default and remains overridable via `LARP_OVERLAY_THEME`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OverlayPalette {
    bg: [u8; 3],
    bg_elevated: [u8; 3],
    surface: [u8; 3],
    surface_hover: [u8; 3],
    border: [u8; 3],
    border_strong: [u8; 3],
    fg: [u8; 3],
    fg_muted: [u8; 3],
    fg_subtle: [u8; 3],
    accent: [u8; 3],
    ok: [u8; 3],
    warn: [u8; 3],
    danger: [u8; 3],
}

/// Fixed OBSIDIAN brand colours used by the in-game HUD and pipeline banner.
pub(crate) const OBSIDIAN_ACCENT: [u8; 3] = [0x89, 0x57, 0xe5];
pub(crate) const OBSIDIAN_HIGHLIGHT: [u8; 3] = [0xb1, 0x8a, 0xff];
pub(crate) const OBSIDIAN_MUTED: [u8; 3] = [0xb9, 0xa8, 0xd4];

fn blend(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round().clamp(0.0, 255.0) as u8)
}

fn parse_hex_rgb(value: &str) -> Option<[u8; 3]> {
    let hex = value.trim().strip_prefix('#').unwrap_or(value.trim());
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some([r, g, b])
}

impl OverlayPalette {
    const EMBER: Self = Self {
        bg: [0x0c, 0x0b, 0x0a],
        bg_elevated: [0x14, 0x12, 0x10],
        surface: [0x1c, 0x19, 0x17],
        surface_hover: [0x26, 0x22, 0x1f],
        border: [0x2a, 0x25, 0x22],
        border_strong: [0x43, 0x3b, 0x35],
        fg: [0xf5, 0xf2, 0xee],
        fg_muted: [0xa8, 0x9f, 0x96],
        fg_subtle: [0x73, 0x6a, 0x62],
        accent: [0xf9, 0x73, 0x16],
        ok: [0x4a, 0xde, 0x80],
        warn: [0xfb, 0xbf, 0x24],
        danger: [0xf8, 0x71, 0x71],
    };

    const OBSIDIAN: Self = Self {
        bg: [0x0b, 0x09, 0x12],
        bg_elevated: [0x17, 0x11, 0x24],
        surface: [0x25, 0x1a, 0x38],
        surface_hover: [0x30, 0x22, 0x48],
        border: [0x43, 0x32, 0x5c],
        border_strong: [0x6f, 0x50, 0xa0],
        fg: [0xf4, 0xee, 0xff],
        fg_muted: [0xb9, 0xa8, 0xd4],
        fg_subtle: [0x8a, 0x77, 0x9f],
        accent: [0x89, 0x57, 0xe5],
        ok: [0x9d, 0xd9, 0xb5],
        warn: [0xe3, 0xc2, 0x86],
        danger: [0xe0, 0x8c, 0xa0],
    };

    const PAPER: Self = Self {
        bg: [0xf7, 0xf6, 0xf3],
        bg_elevated: [0xfd, 0xfd, 0xfc],
        surface: [0xef, 0xed, 0xe8],
        surface_hover: [0xe5, 0xe2, 0xdb],
        border: [0xde, 0xdb, 0xd4],
        border_strong: [0xb5, 0xb0, 0xa6],
        fg: [0x14, 0x14, 0x13],
        fg_muted: [0x52, 0x50, 0x4c],
        fg_subtle: [0x82, 0x7f, 0x78],
        accent: [0x14, 0x14, 0x13],
        ok: [0x3f, 0x6b, 0x4b],
        warn: [0x8f, 0x6c, 0x2e],
        danger: [0x94, 0x3d, 0x3d],
    };

    const ZINC: Self = Self {
        bg: [0x18, 0x18, 0x1b],
        bg_elevated: [0x1f, 0x1f, 0x23],
        surface: [0x27, 0x27, 0x2c],
        surface_hover: [0x31, 0x31, 0x38],
        border: [0x32, 0x32, 0x3a],
        border_strong: [0x4d, 0x4d, 0x59],
        fg: [0xf4, 0xf4, 0xf6],
        fg_muted: [0xa1, 0xa1, 0xaa],
        fg_subtle: [0x71, 0x71, 0x7a],
        accent: [0xf4, 0xf4, 0xf6],
        ok: [0x7e, 0xa6, 0x8d],
        warn: [0xc2, 0xa4, 0x6e],
        danger: [0xc2, 0x78, 0x7c],
    };

    const CHALK: Self = Self {
        bg: [0xe6, 0xe6, 0xe4],
        bg_elevated: [0xf0, 0xf0, 0xee],
        surface: [0xdc, 0xdc, 0xd9],
        surface_hover: [0xd0, 0xd0, 0xcc],
        border: [0xc4, 0xc4, 0xc0],
        border_strong: [0x92, 0x92, 0x8d],
        fg: [0x17, 0x17, 0x17],
        fg_muted: [0x4a, 0x4a, 0x48],
        fg_subtle: [0x72, 0x72, 0x6f],
        accent: [0x1a, 0x1a, 0x1a],
        ok: [0x38, 0x61, 0x44],
        warn: [0x87, 0x64, 0x28],
        danger: [0x8c, 0x38, 0x38],
    };

    const INK: Self = Self {
        bg: [0x00, 0x00, 0x00],
        bg_elevated: [0x08, 0x08, 0x08],
        surface: [0x11, 0x11, 0x11],
        surface_hover: [0x1d, 0x1d, 0x1d],
        border: [0x2c, 0x2c, 0x2c],
        border_strong: [0x68, 0x68, 0x68],
        fg: [0xff, 0xff, 0xff],
        fg_muted: [0xc2, 0xc2, 0xc2],
        fg_subtle: [0x80, 0x80, 0x80],
        accent: [0xff, 0xff, 0xff],
        ok: [0xff, 0xff, 0xff],
        warn: [0xb8, 0xb8, 0xb8],
        danger: [0xff, 0xff, 0xff],
    };

    fn from_preset(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "ember" => Some(Self::EMBER),
            "obsidian" => Some(Self::OBSIDIAN),
            "paper" => Some(Self::PAPER),
            "zinc" => Some(Self::ZINC),
            "chalk" => Some(Self::CHALK),
            "ink" => Some(Self::INK),
            _ => None,
        }
    }

    fn parse(spec: &str) -> Self {
        let mut p = Self::OBSIDIAN;
        for part in spec.split(';').map(str::trim).filter(|s| !s.is_empty()) {
            if let Some((key, val)) = part.split_once('=') {
                if key.eq_ignore_ascii_case("preset") {
                    if let Some(preset) = Self::from_preset(val) {
                        p = preset;
                    }
                    continue;
                }
                let Some(rgb) = parse_hex_rgb(val) else { continue };
                match key.trim().to_ascii_lowercase().as_str() {
                    "bg" => p.bg = rgb,
                    "bg-elevated" => p.bg_elevated = rgb,
                    "surface" => p.surface = rgb,
                    "surface-hover" => p.surface_hover = rgb,
                    "border" => p.border = rgb,
                    "border-strong" => p.border_strong = rgb,
                    "fg" => p.fg = rgb,
                    "fg-muted" => p.fg_muted = rgb,
                    "fg-subtle" => p.fg_subtle = rgb,
                    "accent" => p.accent = rgb,
                    "ok" => p.ok = rgb,
                    "warn" => p.warn = rgb,
                    "danger" => p.danger = rgb,
                    _ => {}
                }
            } else if let Some(preset) = Self::from_preset(part) {
                p = preset;
            }
        }
        p
    }

    fn selected_band(&self) -> [u8; 3] {
        blend(self.surface, self.accent, 0.20)
    }

    fn text(&self) -> [u8; 3] {
        blend(self.fg, self.fg_muted, 0.12)
    }
}

fn palette() -> &'static OverlayPalette {
    static PALETTE: OnceLock<OverlayPalette> = OnceLock::new();
    PALETTE.get_or_init(|| {
        std::env::var("LARP_OVERLAY_THEME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(|s| OverlayPalette::parse(&s))
            .unwrap_or(OverlayPalette::OBSIDIAN)
    })
}

pub(crate) fn accent_rgb() -> [u8; 3] {
    palette().accent
}

pub(crate) fn ok_rgb() -> [u8; 3] {
    palette().ok
}

pub(crate) fn free_rgb() -> [u8; 3] {
    palette().border_strong
}

pub(crate) fn other_rgb() -> [u8; 3] {
    palette().fg_subtle
}

pub(crate) fn unnamed_rgb() -> [u8; 3] {
    palette().surface_hover
}

fn tone(t: Tone) -> [u8; 3] {
    let p = palette();
    match t {
        Tone::Heading => p.fg,
        Tone::Text => p.text(),
        Tone::Dim => p.fg_muted,
        Tone::Value => p.accent,
        Tone::Fixed => p.warn,
        Tone::Now => p.ok,
        Tone::Later => p.warn,
        Tone::Rgb(colour) => colour,
    }
}

fn row_height(band: &Band, look: &Look) -> u32 {
    match band {
        Band::Title => TITLE_H,
        Band::Rule => RULE_H,
        Band::Bars(_) | Band::Line(_) | Band::Head => 2 * look.row,
        Band::Gauges(_) => 96,
        Band::Meter { thick, .. } => u32::from(*thick) + 3,
        Band::Plain | Band::Selected | Band::Slider { .. } => look.row,
    }
}

/// Where the first row starts before scaling: a title row against the
/// border, any other a margin below it.
fn top(panel: &Panel, look: &Look) -> u32 {
    if panel.rows.first().is_some_and(|r| r.band == Band::Title) { 1 } else { look.margin }
}

/// The panel's size in pixels before scaling.
fn size(panel: &Panel, look: &Look) -> (u32, u32) {
    let width = 2 * look.margin + u32::from(panel.columns) * CELL_W;
    let height = top(panel, look) + look.margin + panel.rows.iter().map(|r| row_height(&r.band, look)).sum::<u32>();
    (width, height)
}

/// The largest whole scale at which the menu's panel fits the output, from
/// one for each 1080 rows of it; 0 if it does not fit at 1.
fn scale(panel: &Panel, width: u32, height: u32) -> u32 {
    let (w, h) = size(panel, &Look::menu(1));
    let mut s = (height / 1080).max(1);
    while s > 0 && (w * s > width || h * s > height) {
        s -= 1;
    }
    s
}

/// The pointer's fractional column on the settings slider row. During a
/// drag keep tracking horizontally even if the pointer leaves the row.
/// The cursor is normalized to the client area, which may stretch the output.
pub fn menu_slider_column(output: (u32, u32), cursor: [f32; 2], dragging: bool) -> Option<f32> {
    let slot = &SLOTS[Place::Middle as usize];
    if !slot.shown.load(Ordering::Acquire) {
        return None;
    }
    let guard = slot.panel.lock().unwrap_or_else(|e| e.into_inner());
    slider_column(&guard.as_ref()?.1, output, cursor, dragging)
}

fn slider_column(panel: &Panel, (width, height): (u32, u32), [x, y]: [f32; 2], dragging: bool) -> Option<f32> {
    let s = scale(panel, width, height);
    if s == 0 {
        return None;
    }
    let look = Look::menu(s);
    let (w, h) = size(panel, &look);
    let local = |v: f32, output, extent| (v * output as f32 - ((output - extent * s) / 2) as f32) / s as f32;
    let y = local(y, height, h);
    let mut at = top(panel, &look);
    for row in &panel.rows {
        let bottom = at + row_height(&row.band, &look);
        if matches!(row.band, Band::Slider { .. }) && (dragging || (at as f32..bottom as f32).contains(&y)) {
            return Some((local(x, width, w) - look.margin as f32) / CELL_W as f32);
        }
        at = bottom;
    }
    None
}

/// A panel drawn: `width` x `height` pixels, RGB, rows top to bottom.
pub(crate) struct Picture {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 3]>,
}

/// Draws `panel` as `look` has it. An edge is its place before scaling
/// times the look's scale, rounded to a pixel. A glyph's pixels are laid
/// over the picture by how much of each of the picture's they cover, so
/// text keeps its shape at a scale that is not whole; at a whole scale
/// every pixel is covered wholly or not at all.
fn raster(panel: &Panel, look: Look) -> Picture {
    let p = palette();
    let (w, h) = size(panel, &look);
    let px = |v: u32| look.px(v);
    let (width, height) = (px(w).max(1), px(h).max(1));
    let one = px(1).max(1);
    let mut pixels = vec![p.bg; (width * height) as usize];
    // A restrained vertical sheen gives the opaque card a layered finish.
    // Keep this CPU-side raster pass; the present path remains a texture copy.
    for y in 0..height {
        let t = 0.10 + 0.12 * (1.0 - y as f32 / height.max(1) as f32);
        let shade = blend(p.bg, p.surface, t);
        let start = (y * width) as usize;
        pixels[start..start + width as usize].fill(shade);
    }
    let mut fill = |x0: u32, y0: u32, x1: u32, y1: u32, colour: [u8; 3]| {
        let (x0, x1) = (x0.min(width), x1.min(width));
        for y in y0..y1.min(height) {
            let row = (y * width) as usize;
            if x0 < x1 {
                pixels[row + x0 as usize..row + x1 as usize].fill(colour);
            }
        }
    };
    if look.border {
        fill(0, 0, width, one, p.border);
        fill(0, height - one, width, height, p.border);
        fill(0, 0, one, height, p.border);
        fill(width - one, 0, width, height, p.border);
    }
    let mut y = top(panel, &look);
    // Text, drawn once the bands are down: column, top before scaling, the
    // glyphs' size (1, or 2 for a head row's first span), text, colour.
    let mut texts: Vec<(u32, u32, u32, &str, [u8; 3])> = Vec::new();
    let mut gauge_texts: Vec<font::Text<'_>> = Vec::new();
    for row in &panel.rows {
        let rh = row_height(&row.band, &look);
        let (y0, y1) = (px(y), px(y + rh));
        match &row.band {
            Band::Title => {
                fill(one, y0, width - one, y1, p.bg_elevated);
                fill(one, y1.saturating_sub(one), width - one, y1, p.border);
            }
            Band::Selected | Band::Slider { selected: true, .. } => {
                let left = px(look.margin / 2);
                let right = width.saturating_sub(left);
                fill(left, y0, right, y1, p.selected_band());
                fill(left, y0, left + px(3).max(1), y1, p.accent);
            }
            Band::Rule => {
                let line = px(y + rh / 2);
                fill(px(look.margin), line, width - px(look.margin), line + one, p.border);
            }
            Band::Bars(bars) => {
                // A baseline, and the bars standing on it in slots of three
                // (two of bar, one of gap) before scaling.
                let (left, right) = (look.margin, w - look.margin);
                let base = y + rh - 1;
                fill(px(left), px(base), px(right), y1, p.border);
                let shown = bars.len().min(((right - left) / 3) as usize);
                let mut x = right - shown as u32 * 3;
                for &(tall, tone_of) in &bars[bars.len() - shown..] {
                    let bar = (u32::from(tall) * (rh - 2) / 255).max(u32::from(tall > 0));
                    fill(px(x), px(base - bar), px(x + 2), px(base), tone(tone_of));
                    x += 3;
                }
                y += rh;
                continue;
            }
            Band::Line(points) => {
                let (left, right) = (look.margin + 2, w - look.margin - 2);
                let top_y = y + 5;
                let bottom_y = y + rh - 5;
                // Subtle horizontal guides keep the chart readable without
                // turning it back into a bar histogram.
                for fraction in [0u32, 1, 2] {
                    let gy = top_y + (bottom_y - top_y) * fraction / 2;
                    fill(px(left), px(gy), px(right), px(gy + 1), p.border);
                }
                if points.len() > 1 {
                    let shown = points.len().min((right - left + 1) as usize);
                    let points = &points[points.len() - shown..];
                    let coord = |i: usize, value: u8| {
                        let x = left + (i as u32 * (right - left)) / (shown - 1) as u32;
                        let yy = bottom_y - (u32::from(value) * (bottom_y - top_y) / 255);
                        (x as i32, yy as i32)
                    };
                    for i in 1..points.len() {
                        let ((mut x0, mut y0), (x1, y1)) =
                            (coord(i - 1, points[i - 1].0), coord(i, points[i].0));
                        let dx = (x1 - x0).abs();
                        let sx = if x0 < x1 { 1 } else { -1 };
                        let dy = -(y1 - y0).abs();
                        let sy = if y0 < y1 { 1 } else { -1 };
                        let mut error = dx + dy;
                        let colour = tone(points[i].1);
                        loop {
                            fill(px(x0.max(0) as u32), px(y0.max(0) as u32),
                                 px(x0.max(0) as u32 + 2), px(y0.max(0) as u32 + 2), colour);
                            if x0 == x1 && y0 == y1 { break; }
                            let twice = 2 * error;
                            if twice >= dy { error += dy; x0 += sx; }
                            if twice <= dx { error += dx; y0 += sy; }
                        }
                    }
                }
                y += rh;
                continue;
            }
            Band::Gauges(gauges) => {
                let left = look.margin;
                let usable = w.saturating_sub(2 * look.margin);
                let slot = usable / gauges.len().max(1) as u32;
                for (i, gauge) in gauges.iter().enumerate() {
                    let center_x = px(left + i as u32 * slot + slot / 2);
                    let center_y = px(y + rh / 2 - 2);
                    let radius = px(29).max(5) as i32;
                    let thickness = px(5).max(2) as i32;
                    let inner = radius - thickness;
                    let progress = gauge.percent.map_or(0.0, |v| f32::from(v.min(100)) / 100.0);
                    for dy in -radius..=radius {
                        for dx in -radius..=radius {
                            let distance = dx * dx + dy * dy;
                            if distance < inner * inner || distance > radius * radius {
                                continue;
                            }
                            let angle = ((dy as f32).atan2(dx as f32) + std::f32::consts::FRAC_PI_2)
                                .rem_euclid(std::f32::consts::TAU);
                            let colour = if gauge.percent.is_some() && angle / std::f32::consts::TAU <= progress {
                                OBSIDIAN_HIGHLIGHT
                            } else {
                                p.border_strong
                            };
                            let x = (center_x as i32 + dx).max(0) as u32;
                            let yy = (center_y as i32 + dy).max(0) as u32;
                            fill(x, yy, x + 1, yy + 1, colour);
                        }
                    }
                    let label = &gauge.label;
                    let percent = &gauge.percent_text;
                    let value = &gauge.value;
                    let label_x = center_x.saturating_sub(px(label.chars().count() as u32 * 6) / 2);
                    let percent_x = center_x.saturating_sub(px(percent.chars().count() as u32 * 7) / 2);
                    let value_x = center_x.saturating_sub(px(value.chars().count() as u32 * 5) / 2);
                    gauge_texts.push(font::Text { x: label_x, y: px(y + 1), height: px(13), text: label, colour: p.fg_muted, bold: true });
                    gauge_texts.push(font::Text { x: percent_x, y: center_y.saturating_sub(px(8)), height: px(16), text: percent, colour: p.fg, bold: true });
                    gauge_texts.push(font::Text { x: value_x, y: px(y + rh - 17), height: px(12), text: value, colour: p.fg_muted, bold: false });
                }
                y += rh;
                continue;
            }
            Band::Meter { parts, mark, thick } => {
                let (left, right) = (px(look.margin), px(w - look.margin));
                let (top, bottom) = (px(y + 1), px(y + 1 + u32::from(*thick)));
                let bottom = bottom.max(top + 1);
                fill(left, top, right, bottom, p.surface);
                let along = |at: u64| left + (at * u64::from(right - left) / u64::from(u16::MAX)) as u32;
                let mut at = 0u64;
                for &(len, colour) in parts {
                    let next = (at + u64::from(len)).min(u64::from(u16::MAX));
                    fill(along(at), top, along(next), bottom, colour);
                    at = next;
                }
                if let Some(mark) = mark {
                    let x = along(u64::from(*mark)).min(right - one);
                    fill(x, y0, x + one, y1, p.fg);
                }
                y += rh;
                continue;
            }
            Band::Plain | Band::Head | Band::Slider { selected: false, .. } => {}
        }
        if let Band::Slider { start, end, mark, .. } = row.band {
            let edge = |col| px(look.margin + u32::from(col) * CELL_W);
            let (left, right) = (edge(start), edge(end));
            let mid = y + rh / 2;
            fill(left, px(mid - 2), right, px(mid + 2), p.border_strong);
            let x = left + (u64::from(right.saturating_sub(left)) * u64::from(mark) / u64::from(u16::MAX)) as u32;
            fill(left, px(mid - 2), x, px(mid + 2), p.accent);
            fill(x.saturating_sub(px(3)), px(mid - 8), x + px(3), px(mid + 8), p.fg);
        }
        // Glyphs sit in the middle of their row. In a head row the first
        // span's are twice the size and the others stand on its baseline (a
        // glyph's is 14 of its 18 rows down).
        let head = row.band == Band::Head;
        let first = y + rh.saturating_sub(GLYPH_H * if head { 2 } else { 1 }) / 2;
        for (n, span) in row.spans.iter().enumerate() {
            let (big, at) = match (head, n) {
                (true, 0) => (2, first),
                (true, _) => (1, first + 14),
                (false, _) => (1, first),
            };
            texts.push((u32::from(span.column), at, big, span.text.as_str(), tone(span.tone)));
        }
        y += rh;
    }
    let mut native_text: Vec<_> = texts.iter().map(|(column, top, big, text, colour)| {
        font::Text {
            x: px(look.margin + *column * CELL_W + *big),
            y: px(*top),
            height: px(GLYPH_H * *big),
            text,
            colour: *colour,
            bold: *big > 1 || text.starts_with("OBSIDIAN"),
        }
    }).collect();
    native_text.extend(gauge_texts);
    if !font::draw_text(&mut pixels, width, height, &native_text) {
    for (column, top, big, text, colour) in texts {
        for (i, c) in text.chars().enumerate() {
            let column = column + i as u32 * big;
            if column + big > u32::from(panel.columns) {
                break;
            }
            if c == ' ' {
                continue;
            }
            let glyph = font::glyph(c);
            let left = look.margin + column * CELL_W + big;
            // The picture's pixels for one of the glyph's.
            let k = look.scale * big as f32;
            let (x0, y0) = (px(left), px(top));
            // Sampling below uses the rounded origin. Rounding the far
            // edge separately can lose the final partial column or row.
            let x1 = (x0 + (glyph[0].len() as f32 * k).ceil() as u32).min(width);
            let y1 = (y0 + (GLYPH_H as f32 * k).ceil() as u32).min(height);
            for y in y0..y1 {
                let (v0, v1) = ((y - y0) as f32 / k, (y + 1 - y0) as f32 / k);
                for x in x0..x1 {
                    let (u0, u1) = ((x - x0) as f32 / k, (x + 1 - x0) as f32 / k);
                    let mut cover = 0.0f32;
                    for gy in (v0 as usize)..glyph.len().min(v1.ceil() as usize) {
                        let tall = v1.min(gy as f32 + 1.0) - v0.max(gy as f32);
                        for gx in (u0 as usize)..glyph[gy].len().min(u1.ceil() as usize) {
                            if glyph[gy][gx] {
                                cover += tall * (u1.min(gx as f32 + 1.0) - u0.max(gx as f32));
                            }
                        }
                    }
                    let cover = (cover / ((u1 - u0) * (v1 - v0))).clamp(0.0, 1.0);
                    if cover > 0.0 {
                        let at = (y * width + x) as usize;
                        let under = pixels[at];
                        pixels[at] = std::array::from_fn(|n| {
                            (f32::from(under[n]) + (f32::from(colour[n]) - f32::from(under[n])) * cover).round() as u8
                        });
                    }
                }
            }
        }
    }
    }
    Picture {
        width,
        height,
        pixels,
    }
}

/// How a back buffer's texel is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Texel {
    Rgba8,
    Bgra8,
    Rgb10a2,
    /// Four half floats; the colours are made linear.
    Rgba16f,
}

impl Texel {
    pub(crate) fn bytes(self) -> usize {
        if self == Texel::Rgba16f { 8 } else { 4 }
    }
}

/// An f32 in [0, 1] as an IEEE half (normal values and zero only).
fn half(v: f32) -> u16 {
    if v <= 0.0 {
        return 0;
    }
    let bits = v.to_bits();
    let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
    if exp <= 0 {
        return 0;
    }
    ((exp as u16) << 10) | ((bits >> 13) & 0x3FF) as u16
}

/// Writes `picture` into `to`, rows `pitch` bytes apart, as `texel`s.
/// The colours are display values: stored as they are in the eight- and
/// ten-bit formats (which the title's frame fills with display values),
/// made linear for the float one.
///
/// # Safety
/// `to` must be writable for `pitch * picture.height` bytes, and `pitch`
/// at least `picture.width * texel.bytes()`.
pub(crate) unsafe fn encode(picture: &Picture, texel: Texel, to: *mut u8, pitch: usize) {
    let pq = (texel == Texel::Rgb10a2 && crate::hdr::hdr_active()).then(crate::hdr::paper_white);
    let mut pq_cache: std::collections::HashMap<[u8; 3], u32> = std::collections::HashMap::new();
    let linear = |v: u8| {
        let c = f32::from(v) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    for y in 0..picture.height as usize {
        let row = &picture.pixels[y * picture.width as usize..(y + 1) * picture.width as usize];
        // SAFETY: inside the caller's rows.
        let out = unsafe { to.add(y * pitch) };
        for (x, &[r, g, b]) in row.iter().enumerate() {
            // SAFETY: as above; `x` is below the width.
            unsafe {
                match texel {
                    Texel::Rgba8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([r, g, b, 255]),
                    Texel::Bgra8 => out
                        .add(4 * x)
                        .cast::<[u8; 4]>()
                        .write_unaligned([b, g, r, 255]),
                    Texel::Rgb10a2 => {
                        let ten = |v: u8| u32::from(v) * 1023 / 255;
                        let v = match pq {
                            Some(white) => *pq_cache
                                .entry([r, g, b])
                                .or_insert_with(|| crate::hdr::pq_word([r, g, b], white)),
                            None => ten(r) | ten(g) << 10 | ten(b) << 20 | 3 << 30,
                        };
                        out.add(4 * x).cast::<u32>().write_unaligned(v);
                    }
                    Texel::Rgba16f => {
                        let v = [half(linear(r)), half(linear(g)), half(linear(b)), half(1.0)];
                        out.add(8 * x).cast::<[u16; 4]>().write_unaligned(v);
                    }
                }
            }
        }
    }
}

/// Snapshot the new panel under the same lock as its generation. Fitting,
/// rasterizing and uploading all happen after releasing the lock.
fn changed_panel(place: Place, drawn: u64) -> Option<(u64, Panel)> {
    let panel = SLOTS[place as usize].panel.lock().unwrap_or_else(|e| e.into_inner());
    let (number, panel) = panel.as_ref()?;
    (*number != drawn).then(|| (*number, panel.clone()))
}

pub(crate) use copy::record;
use copy::{Output as CornerOutput, Prepared, prepare_corner};

/// The copy of the drawn panel into the back buffer (D3D12).
mod copy {
    use std::sync::Mutex;

    use windows::Win32::Graphics::Direct3D12::*;
    use windows::Win32::Graphics::Dxgi::Common::*;

    use super::{Look, PLACES, Panel, Picture, Place, SLOTS, Texel, changed_panel, encode, perf, raster, scale, size};

    /// A place's drawn panel: an upload buffer laid out as a texture of the
    /// back buffer's format, for one output, and the number of the panel in
    /// it. A changed panel is drawn into a new buffer; the one before lives
    /// on with the lists that copy from it.
    struct Drawn {
        output: Output,
        panel: Option<Prepared>,
        number: u64,
    }

    /// Both drawing paths key their uploads by the same snapshot. A size
    /// change also prevents the worker from publishing an old F9 upload.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub(super) struct Output {
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        panel_percent: Option<u32>,
    }

    impl Output {
        fn new(place: Place, width: u32, height: u32, format: DXGI_FORMAT) -> Self {
            Self { width, height, format, panel_percent: (place == Place::Corner).then(super::panel_scale) }
        }
    }

    #[derive(Clone)]
    pub(super) struct Prepared {
        buffer: ID3D12Resource,
        footprint: D3D12_PLACED_SUBRESOURCE_FOOTPRINT,
        inset: u32,
        radius: u32,
    }

    /// Clear space around the floating island, before scaling.
    const CORNER_INSET: u32 = 28;

    /// Account for monitor DPI and stretching the back buffer into the
    /// window. Keep the original eighths at 100%. Sixteenths give exact
    /// 75% and 125% steps at 96 DPI.
    fn scale_for(dpi: u32, client_height: u32, back_height: u32, percent: u32) -> f32 {
        const AT_96_DPI: f32 = 0.75;
        let stretch = if client_height > 0 { back_height as f32 / client_height as f32 } else { 1.0 };
        let asked = percent as f32 / 100.0;
        let steps = if percent == 100 { 8.0 } else { 16.0 };
        ((dpi as f32 / 96.0 * AT_96_DPI * stretch * asked * steps).round() / steps).clamp(0.5, 4.0)
    }

    static DRAWN: [Mutex<Option<Drawn>>; 3] = [const { Mutex::new(None) }; 3];

    fn texel(format: DXGI_FORMAT) -> Option<Texel> {
        Some(match format {
            DXGI_FORMAT_R8G8B8A8_UNORM => Texel::Rgba8,
            DXGI_FORMAT_B8G8R8A8_UNORM => Texel::Bgra8,
            DXGI_FORMAT_R10G10B10A2_UNORM => Texel::Rgb10a2,
            DXGI_FORMAT_R16G16B16A16_FLOAT => Texel::Rgba16f,
            _ => return None,
        })
    }

    fn corner_look(panel: &Panel, output: Output) -> Option<Look> {
        let (dpi, client_height) = crate::host::shown_dpi().unwrap_or((96, output.height));
        fit_corner(panel, output, dpi, client_height)
    }

    fn fit_corner(panel: &Panel, output: Output, dpi: u32, client_height: u32) -> Option<Look> {
        let Output { width, height, panel_percent, .. } = output;
        let at = |percent| scale_for(dpi, client_height, height, percent);
        let mut look = Look::corner(at(panel_percent.unwrap_or(100)));
        // The expanded F9 diagnostics panel is intentionally half-size in
        // both dimensions; the compact rail and pipeline HUD keep their scale.
        if panel_percent.is_some() && panel.columns >= 64 {
            look.scale *= 0.5;
        }
        let (w, h) = size(panel, &look);
        let fits = |look: Look| {
            look.px(w + 2 * CORNER_INSET) <= width && look.px(h + 2 * CORNER_INSET) <= height
        };
        if fits(look) {
            return Some(look);
        }

        // Only F9 can shrink. Try smaller presets first, then take smaller
        // steps for tall panels on small outputs at high desktop DPI.
        let requested = panel_percent?;
        for percent in [150, 125, 100, 75] {
            if percent < requested {
                look = Look::corner(at(percent));
                if fits(look) {
                    return Some(look);
                }
            }
        }
        while look.scale > 0.5 {
            look.scale -= 1.0 / 16.0;
            if fits(look) {
                return Some(look);
            }
        }
        None
    }

    fn prepare(
        host: &crate::host::Host,
        picture: &Picture,
        format: DXGI_FORMAT,
        texel: Texel,
        inset: u32,
        radius: u32,
    ) -> Option<Prepared> {
        let pitch = (u64::from(picture.width) * texel.bytes() as u64)
            .next_multiple_of(u64::from(D3D12_TEXTURE_DATA_PITCH_ALIGNMENT));
        let (buffer, data) = host.upload_buffer(crate::hostmem::Pool::Upload, pitch * u64::from(picture.height))?;
        let footprint = D3D12_PLACED_SUBRESOURCE_FOOTPRINT {
            Offset: 0,
            Footprint: D3D12_SUBRESOURCE_FOOTPRINT {
                Format: format,
                Width: picture.width,
                Height: picture.height,
                Depth: 1,
                RowPitch: pitch as u32,
            },
        };
        // SAFETY: the new mapped buffer holds pitch bytes for each row.
        unsafe { encode(picture, texel, data, pitch as usize) };
        Some(Prepared { buffer, footprint, inset, radius: radius.min(picture.width / 2).min(picture.height.saturating_sub(1) / 2) })
    }

    pub(super) fn prepare_corner(panel: &Panel, output: Output) -> Option<Prepared> {
        let host = crate::host::host()?;
        let format = output.format;
        let look = corner_look(panel, output)?;
        let picture = raster(panel, look);
        prepare(host, &picture, format, texel(format)?, look.px(CORNER_INSET), look.px(18))
    }

    /// Records into `list` the copies of the panels shown into `back` (in
    /// the copy-destination state, `width` x `height` of `format`), drawing
    /// a panel first if it changed. Returns the buffers copied from, which
    /// the caller keeps until the list has run; `None` if nothing was
    /// recorded.
    pub(crate) fn record(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        width: u32,
        height: u32,
        _cursor: Option<[f32; 2]>,
    ) -> Option<Vec<ID3D12Resource>> {
        super::update_pipeline_overlay();
        let texel = texel(format)?;
        let buffers: Vec<ID3D12Resource> = PLACES
            .iter()
            .filter(|&&place| SLOTS[place as usize].shown.load(std::sync::atomic::Ordering::Acquire))
            .filter_map(|&place| record_one(host, list, back, format, texel, width, height, place))
            .collect();
        (!buffers.is_empty()).then_some(buffers)
    }

    /// [`record`] for the panel at `place`.
    #[allow(clippy::too_many_arguments)]
    fn record_one(
        host: &crate::host::Host,
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        format: DXGI_FORMAT,
        texel: Texel,
        width: u32,
        height: u32,
        place: Place,
    ) -> Option<ID3D12Resource> {
        let output = Output::new(place, width, height, format);
        if place == Place::Corner && perf::off_present() {
            let ready = perf::drawn(output)?;
            return record_prepared(list, back, width, height, place, &ready);
        }
        let mut drawn = DRAWN[place as usize].lock().unwrap_or_else(|e| e.into_inner());
        if drawn.as_ref().is_some_and(|d| d.output != output) {
            *drawn = None;
        }
        let d = drawn.get_or_insert_with(|| Drawn { output, panel: None, number: 0 });
        let look_of = |panel: &Panel| match place {
            Place::Middle => {
                let s = scale(panel, width, height);
                (s > 0).then(|| Look::menu(s))
            }
            Place::Corner => corner_look(panel, output),
            Place::Top => {
                // Fit using the actual top-HUD rhythm. Previously the fit
                // check used the smaller F9 rhythm, then enlarged every row
                // afterwards, which could clip the panel on short outputs.
                let (dpi, client_height) = crate::host::shown_dpi().unwrap_or((96, output.height));
                let mut look = Look::corner(scale_for(dpi, client_height, output.height, 100));
                look.margin = 36;
                look.row = 48;
                let fits = |candidate: Look| {
                    let (w, h) = size(panel, &candidate);
                    candidate.px(w + 2 * CORNER_INSET) <= output.width
                        && candidate.px(h + 2 * CORNER_INSET) <= output.height
                };
                if fits(look) {
                    Some(look)
                } else {
                    let mut fitted = None;
                    while look.scale > 0.5 {
                        look.scale -= 1.0 / 16.0;
                        if fits(look) {
                            fitted = Some(look);
                            break;
                        }
                    }
                    fitted
                }
            },
        };
        if let Some((number, panel)) = changed_panel(place, d.number) {
            // Prepare the replacement before swapping it in. If allocation or
            // upload preparation fails, keep drawing the last valid panel
            // instead of blanking the HUD for a frame (or longer).
            let look = look_of(&panel)?;
            let picture = raster(&panel, look);
            let inset = if place == Place::Middle { 0 } else { look.px(CORNER_INSET) };
            let radius = if matches!(place, Place::Corner | Place::Top) { look.px(18) } else { 0 };
            let prepared = prepare(host, &picture, format, texel, inset, radius)?;
            d.panel = Some(prepared);
            d.number = number;
        }
        record_prepared(list, back, width, height, place, d.panel.as_ref()?)
    }

    fn record_prepared(
        list: &ID3D12GraphicsCommandList,
        back: &ID3D12Resource,
        width: u32,
        height: u32,
        place: Place,
        panel: &Prepared,
    ) -> Option<ID3D12Resource> {
        let Prepared { buffer, footprint, inset, radius } = panel;
        let inset = *inset;
        let f = footprint.Footprint;
        if f.Width + inset > width || f.Height + inset > height {
            return None;
        }
        let (x, y) = match place {
            Place::Middle => ((width - f.Width) / 2, (height - f.Height) / 2),
            Place::Corner if perf::expanded() => (inset, inset),
            Place::Corner => ((width - f.Width) / 2, inset),
            Place::Top => (width - f.Width - inset, inset),
        };
        let from = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: a borrowed pointer the location never releases.
            pResource: unsafe { std::mem::transmute_copy(buffer) },
            Type: D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { PlacedFootprint: *footprint },
        };
        let to = D3D12_TEXTURE_COPY_LOCATION {
            // SAFETY: as above.
            pResource: unsafe { std::mem::transmute_copy(back) },
            Type: D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
            Anonymous: D3D12_TEXTURE_COPY_LOCATION_0 { SubresourceIndex: 0 },
        };
        // SAFETY: an open list; the back buffer is a copy destination and
        // holds the copied rows at (x, y); the caller keeps the buffer until
        // the list has run. The rounded island is copied a row at a time so
        // its corners leave the game's pixels untouched (no alpha blend).
        if *radius > 0 {
            let r = *radius;
            let inset_for = |edge: u32| {
                let dy = r.saturating_sub(edge) as f32;
                (r as f32 - (r as f32 * r as f32 - dy * dy).max(0.0).sqrt()).round() as u32
            };
            // Only the curved top and bottom need narrow copies. The entire
            // middle is one copy, keeping the per-present command count low.
            for row in 0..r {
                let left = inset_for(row).min(f.Width / 2);
                let source = D3D12_BOX { left, top: row, front: 0, right: f.Width - left, bottom: row + 1, back: 1 };
                unsafe { list.CopyTextureRegion(&to, x + left, y + row, 0, &from, Some(&source as *const D3D12_BOX)) };
            }
            let middle = D3D12_BOX { left: 0, top: r, front: 0, right: f.Width, bottom: f.Height - r, back: 1 };
            unsafe { list.CopyTextureRegion(&to, x, y + r, 0, &from, Some(&middle as *const D3D12_BOX)) };
            for row in 0..r {
                let source_row = f.Height - r + row;
                let left = inset_for(r - 1 - row).min(f.Width / 2);
                let source = D3D12_BOX { left, top: source_row, front: 0, right: f.Width - left, bottom: source_row + 1, back: 1 };
                unsafe { list.CopyTextureRegion(&to, x + left, y + source_row, 0, &from, Some(&source as *const D3D12_BOX)) };
            }
        } else {
            unsafe { list.CopyTextureRegion(&to, x, y, 0, &from, None) };
        }
        Some(buffer.clone())
    }

    #[cfg(test)]
    mod panel_scale_tests {
        use super::super::{Band, Row, Span, Tone, ask_panel_scale, panel_scale};
        use super::*;

        #[test]
        fn panel_scale_preserves_default_rounding_and_accounts_for_desktop_scale() {
            for (percent, expected) in [(75, 0.5625), (100, 0.75), (125, 0.9375), (150, 1.125), (200, 1.5)] {
                assert_eq!(scale_for(96, 1080, 1080, percent), expected);
            }
            assert_eq!(scale_for(120, 1080, 1080, 100), 1.0);
            assert_eq!(scale_for(144, 2160, 2160, 200), 2.25);
            assert_eq!(scale_for(144, 2160, 1080, 200), 1.125);
            assert_eq!(scale_for(96, 2160, 720, 75), 0.5);
            assert_eq!(scale_for(96, 0, 720, 100), 0.75);
        }

        #[test]
        fn only_f9_uploads_are_invalidated_by_a_panel_scale_change() {
            let output = |place| Output::new(place, 1920, 1080, DXGI_FORMAT_R8G8B8A8_UNORM);
            let original = PLACES.map(output);
            assert_eq!(panel_scale(), 85);
            for (asked, kept) in [(50, 75), (75, 75), (85, 85), (125, 125), (200, 200), (900, 200), (100, 100)] {
                ask_panel_scale(asked);
                let [menu, corner, banner] = PLACES.map(output);
                assert_eq!(corner.panel_percent, Some(kept));
                assert_eq!(corner == original[1], kept == 85);
                assert_eq!(menu, original[0]);
                assert_eq!(banner, original[2]);
            }
        }

        #[test]
        fn large_panels_fit_both_axes_down_to_the_glyph_floor() {
            let row = Row { spans: vec![Span { column: 0, text: "x".repeat(30), tone: Tone::Text }], band: Band::Plain };
            let panel = Panel { columns: 30, rows: vec![row; 40] };
            let fit = |width, height, dpi, panel_percent| {
                let output = Output { width, height, format: DXGI_FORMAT_R8G8B8A8_UNORM, panel_percent };
                fit_corner(&panel, output, dpi, height)
            };
            for scale in [0.5, 0.5625, 0.75, 0.9375, 1.125, 1.5] {
                let look = Look::corner(scale);
                let (w, h) = size(&panel, &look);
                let width = look.px(w + 2 * CORNER_INSET);
                let height = look.px(h + 2 * CORNER_INSET);
                assert_eq!(fit(width, 2160, 96, Some(200)), Some(look));
                assert_eq!(fit(3840, height, 96, Some(200)), Some(look));
            }
            // Even 75% at 200% desktop DPI would exceed a 720p output.
            for percent in [75, 100, 200] {
                let look = fit(1280, 720, 192, Some(percent)).unwrap();
                let picture = raster(&panel, look);
                // The taller OBSIDIAN HUD may need one extra sixteenth
                // of reduction at 200% DPI to fit both axes.
                assert!((0.5..=0.75).contains(&look.scale));
                assert!(picture.width + 2 * look.px(CORNER_INSET) <= 1280);
                assert!(picture.height + 2 * look.px(CORNER_INSET) <= 720);
            }
            assert!(fit(1280, 720, 192, None).is_none());
            assert!(fit(640, 360, 96, Some(200)).is_none());
        }
    }
}

#[cfg(test)]
mod theme_tests {
    use super::*;

    #[test]
    fn small_f9_glyphs_are_visible_at_fractional_scale() {
        let look = Look::corner(0.5625); // 75% at 96 DPI.
        let mut panel = Panel { columns: 5, rows: vec![Row { band: Band::Plain, spans: vec![] }] };
        let blank = raster(&panel, look);
        panel.rows[0].spans.push(Span { column: 2, text: "H".into(), tone: Tone::Text });
        let image = raster(&panel, look);

        // Windows normally renders this text with the embedded Carbon Block
        // font through GDI. Its glyph metrics differ from the bitmap fallback,
        // so checking one bitmap-font column is not portable across renderers.
        // Compare the full image instead: the glyph must visibly change pixels.
        assert!(image.pixels.iter().zip(&blank.pixels).any(|(drawn, empty)| drawn != empty));
    }

    #[test]
    fn slider_hit_testing_follows_the_rendered_grid() {
        let panel = Panel {
            columns: 76,
            rows: vec![
                Row { band: Band::Title, spans: vec![] },
                Row { band: Band::Rule, spans: vec![] },
                Row {
                    band: Band::Slider { selected: true, start: 34, end: 57, mark: u16::MAX },
                    spans: vec![],
                },
            ],
        };
        for (width, height) in [(1280, 720), (1920, 1080), (3840, 2160), (3440, 1440)] {
            let output = (width, height);
            let s = scale(&panel, width, height);
            let image = raster(&panel, Look::menu(s));
            let x = (MARGIN + 57 * CELL_W) * s;
            let y = (1 + TITLE_H + RULE_H + ROW_H / 2) * s;
            assert_eq!(image.pixels[(y * image.width + x) as usize], palette().fg);
            let u = ((width - image.width) / 2 + x) as f32 / width as f32;
            let v = ((height - image.height) / 2 + y) as f32 / height as f32;
            let column = slider_column(&panel, output, [u, v], false).unwrap();
            assert!((column - 57.0).abs() < 0.001);
            assert_eq!(slider_column(&panel, output, [u, 0.0], false), None);
            assert_eq!(slider_column(&panel, output, [u, 0.0], true), Some(column));
        }
        assert_eq!(slider_column(&panel, (800, 600), [0.5; 2], true), None);
    }

    #[test]
    fn overlay_palette_parses_presets_and_token_overrides() {
        assert_eq!(OverlayPalette::parse("ember"), OverlayPalette::EMBER);
        assert_eq!(OverlayPalette::parse("paper"), OverlayPalette::PAPER);
        assert_eq!(OverlayPalette::parse("ink"), OverlayPalette::INK);
        assert_eq!(OverlayPalette::parse("unknown"), OverlayPalette::OBSIDIAN);

        let custom = OverlayPalette::parse("obsidian;accent=#ff5500;bg=#101010;ok=#00ff88");
        assert_eq!(custom.bg, [0x10, 0x10, 0x10]);
        assert_eq!(custom.accent, [0xff, 0x55, 0x00]);
        assert_eq!(custom.ok, [0x00, 0xff, 0x88]);
        assert_eq!(custom.fg, OverlayPalette::OBSIDIAN.fg);
    }
}
