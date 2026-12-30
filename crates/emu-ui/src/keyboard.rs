//! An on-screen keyboard for touch screens, drawn from a machine's layout file
//! ([`KeyboardLayout`]). It sends host keys (W3C codes), which the machine's
//! keymap turns into its own keys, exactly as for a hardware keyboard.
//!
//! * Several fingers at once: each holds its key (a cursor key and SPACE together).
//! * A finger sliding onto another key moves to it (handy for cursor keys).
//! * "sticky" keys (SHIFT, CTRL, GRPH): a tap holds the key down for the next
//!   key, a second tap locks it, a third lets go; held with another key, it is an
//!   ordinary key.
//! * "lock" keys (カナ, CAPS): each tap presses or releases the key.
//! * A reset of the machine ([`SoftKeyboard::reset`]) lets the sticky keys go. The
//!   lock keys stay as they are, as the switches they are on the real keyboard do,
//!   and so does a key with a finger on it.
//! * A key stays down at least [`MIN_HOLD`], and a press follows a release only
//!   after [`GAP`]: a quick tap would otherwise fall between two scans of the
//!   machine's keyboard.
//! * A key with `goto = "pad"` (and no page of that name) shows a gamepad instead
//!   of keys ([`crate::pad`]): its state is [`SoftKeyboard::pad`], which the front
//!   end sends as it sends a real pad's. A machine with `keyboard = "pad"` has the
//!   gamepad alone ([`KeyboardLayout::pad_only`]).
//! * Below the screen ([`SoftKeyboard::show`]), or split in two on each side of
//!   it ([`SoftKeyboard::show_split`]: a window wider than tall, where the screen
//!   leaves room at its sides). [`placement`] says which, and how wide the halves
//!   are; a key marked `split` starts a row's right half.
//! * A layout may have the whole keyboard besides (`[[wide.page]]`), shown where
//!   the window is wide enough for its keys ([`fitting`]).
//! * Keys with a lamp (`led`) show it as [`SoftKeyboard::lamps`] says.
//! * A key may be two rows tall (`h`) or L-shaped (`w2`: RETURN).

use crate::pad::{Geom, SoftPad};
use egui::{Color32, Event, FontId, Painter, Pos2, Rect, Sense, TouchPhase, Ui, Vec2};
use emu_core::config::{KeyboardLayout, SoftKeyCfg, PAD_PAGE};
use std::collections::{HashMap, HashSet, VecDeque};

/// Shortest time a key is held down (seconds).
pub const MIN_HOLD: f64 = 0.06;
/// Shortest time between a key's release and the next press.
pub const GAP: f64 = 0.05;
/// Largest key (points): a tablet's keyboard does not fill the whole width.
const MAX_UNIT: f32 = 64.0;
/// The gamepad alone takes the room of a keyboard this many keys wide and high.
const PAD_ONLY_EXTENT: (f32, usize) = (15.0, 5);
/// Keys are at least this tall when the height allows (points).
const MIN_KEY_H: f32 = 36.0;
/// Keys narrower than this show no shifted legend (points).
const MIN_SHIFT_W: f32 = 28.0;
/// The gamepad alone, split on each side of the screen: each half this many keys
/// wide (and [`PAD_ONLY_EXTENT`]'s rows high).
const PAD_ONLY_HALF: f32 = 6.0;
/// Narrowest key of a split keyboard (points): the screen is made smaller for
/// keys this wide, and when that leaves it smaller than with the keyboard below
/// it, the keyboard goes below.
pub const SPLIT_MIN_UNIT: f32 = 26.0;
/// A split keyboard's keys are at most this many times as tall as wide (they are
/// as tall as the height allows, up to this).
const SPLIT_KEY_ASPECT: f32 = 1.4;
/// A key at least this wide across a row's middle (the space bar) is cut in two
/// when the keyboard is split, a piece in each half.
const CUT_W: f32 = 3.0;
/// Narrowest key of a layout's `wide` keyboard (points): in a window with no room
/// for that, its ordinary pages are shown.
const WIDE_MIN_UNIT: f32 = 26.0;
/// A window lower than this has the ordinary pages too (a phone on its side).
const WIDE_MIN_ROOM: f32 = 500.0;
/// Keys narrower than this show no kana legend (points).
const MIN_KANA_W: f32 = 32.0;
/// A key's lines smaller than this are each as large as fit (points), not all alike.
const MIN_EVEN_TEXT: f32 = 10.0;
/// Margin around the keyboard in its panel (points, each side): the front ends
/// give their panels this much.
pub const MARGIN: f32 = 2.0;
/// The finger id the mouse uses.
pub(crate) const MOUSE: u64 = u64::MAX;
/// A touch starting this soon after a mouse press is the same finger (seconds).
pub(crate) const TOUCH_AFTER_MOUSE: f64 = 0.5;

/// This frame's pointer events as (finger, phase, position): each touch is a
/// finger of its own and the mouse one more, heard only while no finger is down
/// (a browser reports a touch as a mouse press as well).
pub(crate) fn finger_events(events: &[Event], touching: bool) -> Vec<(u64, TouchPhase, Pos2)> {
    let mut out = vec![];
    for e in events {
        out.push(match e {
            Event::Touch { device_id, id, phase, pos, .. } => (id.0 ^ device_id.0.rotate_left(32), *phase, *pos),
            Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, .. } if !touching => {
                (MOUSE, if *pressed { TouchPhase::Start } else { TouchPhase::End }, *pos)
            }
            Event::PointerMoved(pos) if !touching => (MOUSE, TouchPhase::Move, *pos),
            Event::PointerGone if !touching => (MOUSE, TouchPhase::Cancel, Pos2::ZERO),
            _ => continue,
        });
    }
    out
}

/// Where the keys go this frame.
#[derive(Clone, Copy)]
enum Arrange {
    /// across `rect`
    Whole { rect: Rect, unit: f32, key_h: f32 },
    /// split, the halves in `left` and `right`
    Split { left: Rect, right: Rect, unit: f32, key_h: f32 },
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Latch {
    /// down until the next ordinary key is released
    Once,
    /// down until tapped again
    Locked,
    /// the same for a "lock" key, a switch that a reset does not change
    Switch,
}

/// A finger on a key of the current page.
#[derive(Clone, Debug)]
struct Finger {
    page: usize,
    idx: usize,
    /// (sticky keys) another key was pressed while this one was held
    used: bool,
}

/// State of the on-screen keyboard; [`SoftKeyboard::show`] draws it and returns
/// the key events to send.
#[derive(Default)]
pub struct SoftKeyboard {
    /// which layout the state belongs to (a new one starts afresh)
    id: String,
    page: usize,
    fingers: HashMap<u64, Finger>,
    latched: HashMap<String, Latch>,
    /// keys down once the queue is sent
    down: HashSet<String>,
    queue: VecDeque<(String, bool)>,
    /// when each key sent went down
    sent_at: HashMap<String, f64>,
    /// no press is sent before this time
    gate: f64,
    /// when the mouse last pressed a key
    mouse_at: f64,
    /// the machine has forgotten its keys: press those still wanted again
    again: bool,
    /// a finger came onto a key since [`SoftKeyboard::take_touched`]
    touched: bool,
    /// the gamepad is shown instead of the keys (`goto = "pad"`)
    on_pad: bool,
    pad: SoftPad,
    /// the keyboard's lamps that are lit (a bit each, `led` of a key): the front end
    /// sets it before drawing
    pub lamps: u32,
}

/// Keys of a page in reading order, with their places in key widths:
/// (key, x, row, width).
fn keys_of(layout: &KeyboardLayout, page: usize) -> Vec<(SoftKeyCfg, f32, usize, f32)> {
    let mut out = vec![];
    let Some(p) = layout.page.get(page) else { return out };
    for (r, row) in p.rows.iter().enumerate() {
        let mut x = 0.0;
        for k in row {
            let k = k.full();
            x += k.gap;
            let w = k.w.unwrap_or(1.0);
            out.push((k, x, r, w));
            x += w;
        }
    }
    out
}

/// Width (in key widths) and rows of the largest page: every page is drawn with
/// the same key size, so the keyboard keeps its height when the page changes.
pub fn extent(layout: &KeyboardLayout) -> (f32, usize) {
    if layout.pad_only {
        return PAD_ONLY_EXTENT;
    }
    let mut w: f32 = 1.0;
    let mut rows = 1;
    for (i, p) in layout.page.iter().enumerate() {
        rows = rows.max(p.rows.len());
        for (_, x, _, kw) in keys_of(layout, i) {
            w = w.max(x + kw);
        }
    }
    (w, rows)
}

/// A piece of a key in the keyboard split in two: (the key's index in
/// [`keys_of`], half (0 left, 1 right), x in its half, width), in key widths.
/// A key is one piece, or two when it is cut (the space bar).
type Piece = (usize, usize, f32, f32);

/// Keys that start the right half of their rows unless a key is marked `split`:
/// the usual place to split a keyboard (6 | 7, T | Y, G | H, B | N). Host keys
/// are positions, so this holds for any layout of that shape.
const RIGHT_HALF_KEYS: [&str; 4] = ["Digit7", "KeyY", "KeyH", "KeyN"];
/// A cut key's pieces are at least this wide (key widths).
const MIN_PIECE: f32 = 1.0;

/// The keys of a page split in two halves, row by row. A row's right half starts
/// at its key marked `split`, or else at one of [`RIGHT_HALF_KEYS`]; those rows
/// give the page its split line (their mean; the page's middle without any).
/// Another row is split on that line: a wide key across it ([`CUT_W`], the space
/// bar) is cut in two there, a piece in each half; or else the row is split
/// between the two keys nearest the line, a gap between keys counting as nearer
/// (a block of keys such as the ten-key pad stays whole). The left half keeps
/// the keys' places; the right half is moved left by as much as the row whose
/// right half starts furthest left, so the halves keep the keyboard's stagger
/// and the ten-key pad its columns. Returns the pieces and the halves' widths.
fn split_page(keys: &[(SoftKeyCfg, f32, usize, f32)]) -> (Vec<Piece>, f32, f32) {
    let rows = keys.iter().map(|k| k.2 + 1).max().unwrap_or(0);
    let page_w = keys.iter().map(|(_, x, _, w)| x + w).fold(0.0, f32::max);
    let row_keys = |r: usize| -> Vec<usize> { (0..keys.len()).filter(|&i| keys[i].2 == r).collect() };
    // rows split by a marked key or a usual one: where their right halves start
    let fixed: Vec<Option<f32>> = (0..rows)
        .map(|r| {
            let row = row_keys(r);
            let marked = row.iter().find(|&&i| keys[i].0.split);
            let usual = || row.iter().find(|&&i| keys[i].0.goto.is_empty() && RIGHT_HALF_KEYS.contains(&keys[i].0.key.as_str()));
            marked.or_else(usual).map(|&i| keys[i].1)
        })
        .collect();
    // another row: split on `line`, where its right half starts and the key cut there
    let cut_row = |r: usize, line: f32| -> (f32, Option<usize>) {
        let row = row_keys(r);
        let Some(&last) = row.last() else { return (f32::INFINITY, None) };
        if let Some(at) = fixed[r] {
            return (at, None);
        }
        let wide = row
            .iter()
            .filter(|&&i| keys[i].3 >= CUT_W && keys[i].1 < line && keys[i].1 + keys[i].3 > line)
            .min_by(|&&a, &&b| (keys[a].1 + keys[a].3 / 2.0 - line).abs().total_cmp(&(keys[b].1 + keys[b].3 / 2.0 - line).abs()));
        if let Some(&i) = wide {
            let (x, w) = (keys[i].1, keys[i].3);
            return (line.clamp(x + MIN_PIECE, x + w - MIN_PIECE), Some(i));
        }
        // before a key (the middle of the gap before it), or after the last; a
        // gap is nearer by twice its width
        let end = keys[last].1 + keys[last].3;
        let mut best = (end, (end - line).abs());
        let mut prev_end = 0.0;
        for &i in &row {
            let gap = keys[i].1 - prev_end;
            let cost = ((prev_end + keys[i].1) / 2.0 - line).abs() - 2.0 * gap;
            if cost < best.1 {
                best = (keys[i].1, cost);
            }
            prev_end = keys[i].1 + keys[i].3;
        }
        (best.0, None)
    };
    let starts: Vec<f32> = fixed.iter().flatten().copied().collect();
    let line = if !starts.is_empty() {
        starts.iter().sum::<f32>() / starts.len() as f32
    } else {
        // no row says: split each on the page's middle, and then all on where most
        // of them split (a block of keys keeps its columns)
        let mut at: Vec<f32> = (0..rows)
            .map(|r| cut_row(r, page_w / 2.0))
            .filter(|c| c.1.is_none() && c.0 > 0.0 && c.0 < page_w)
            .map(|c| c.0)
            .collect();
        at.sort_by(f32::total_cmp);
        at.get(at.len() / 2).copied().unwrap_or(page_w / 2.0)
    };
    let cuts: Vec<(f32, Option<usize>)> = (0..rows).map(|r| cut_row(r, line)).collect();
    // the right half moves left by its furthest-left start (rows with keys there)
    let shift = (0..rows)
        .filter(|&r| keys.iter().any(|(_, x, kr, w)| *kr == r && x + w > cuts[r].0))
        .map(|r| cuts[r].0)
        .fold(f32::INFINITY, f32::min);
    let shift = if shift.is_finite() { shift } else { 0.0 };
    let mut out = vec![];
    for (i, (_, x, r, w)) in keys.iter().enumerate() {
        let (at, cut) = cuts[*r];
        if cut == Some(i) {
            out.push((i, 0, *x, at - x));
            out.push((i, 1, at - shift, x + w - at));
        } else if *x < at {
            out.push((i, 0, *x, *w));
        } else {
            out.push((i, 1, x - shift, *w));
        }
    }
    let width = |half: usize| out.iter().filter(|p| p.1 == half).map(|p| p.2 + p.3).fold(0.0, f32::max);
    let (lw, rw) = (width(0), width(1));
    (out, lw, rw)
}

/// The halves' widths (in key widths, the widest of every page) and the rows of
/// the keyboard split in two.
pub fn split_extent(layout: &KeyboardLayout) -> (f32, f32, usize) {
    if layout.pad_only {
        return (PAD_ONLY_HALF, PAD_ONLY_HALF, PAD_ONLY_EXTENT.1);
    }
    let (mut lw, mut rw): (f32, f32) = (1.0, 1.0);
    let mut rows = 1;
    for (i, p) in layout.page.iter().enumerate() {
        rows = rows.max(p.rows.len());
        let (_, l, r) = split_page(&keys_of(layout, i));
        lw = lw.max(l);
        rw = rw.max(r);
    }
    (lw, rw, rows)
}

/// Key width and height for a keyboard `units` keys wide and `rows` high across
/// `avail_w`, at most `max_h` high: square keys (or taller, for a fingertip) up to
/// [`MAX_UNIT`], flatter when the height runs short.
fn below_size(units: f32, rows: usize, avail_w: f32, max_h: f32) -> (f32, f32) {
    let mut unit = (avail_w / units).min(MAX_UNIT);
    // narrow keys (a phone held upright) are made taller, for a fingertip
    let mut key_h = unit.max(MIN_KEY_H);
    if key_h * rows as f32 > max_h {
        key_h = (max_h / rows as f32).max(16.0);
        unit = unit.min(key_h * 1.6);
    }
    (unit, key_h)
}

/// Where the keyboard goes: [`KbdPlace`] is the user's choice, this what it
/// comes to in a given window.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Placement {
    /// below the screen
    Below,
    /// split in two on each side of the screen: the left and right panels'
    /// widths (points, [`MARGIN`]s included)
    Split(f32, f32),
}

/// The user's choice of where the keyboard goes.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum KbdPlace {
    /// split when the window is wider than tall and that leaves the screen at
    /// least as large as with the keyboard below
    #[default]
    Auto,
    Below,
    /// split whenever the screen keeps some room (else below)
    Split,
}

impl KbdPlace {
    pub fn parse(s: &str) -> Option<KbdPlace> {
        Some(match s {
            "auto" => KbdPlace::Auto,
            "below" => KbdPlace::Below,
            "split" => KbdPlace::Split,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            KbdPlace::Auto => "auto",
            KbdPlace::Below => "below",
            KbdPlace::Split => "split",
        }
    }
}

/// Where the keyboard goes in `room` (the window less the bars: the room the
/// screen and the keyboard share), for a machine's screen `aspect` wide to 1
/// high. Below the screen it may be up to `below_h` high ([`SoftKeyboard::show`]'s
/// `max_h`). Split, its keys are as wide as the room the screen leaves at its
/// sides when it fills the height, but no narrower than [`SPLIT_MIN_UNIT`] (the
/// screen gets smaller) nor wider than [`MAX_UNIT`].
pub fn placement(layout: &KeyboardLayout, room: Vec2, aspect: f32, below_h: f32, want: KbdPlace) -> Placement {
    let below = Placement::Below;
    if want == KbdPlace::Below || room.x <= 0.0 || room.y <= 0.0 {
        return below;
    }
    let aspect = if aspect > 0.0 { aspect } else { 4.0 / 3.0 };
    let margins = 2.0 * MARGIN;
    // the screen's height with the keyboard below it
    let (units, rows) = extent(layout);
    let (_, key_h) = below_size(units, rows, room.x - margins, below_h);
    let screen_below = (room.y - key_h * rows as f32 - margins).min(room.x / aspect);
    // split: keys filling the sides of a screen as high as the room
    let (lw, rw, srows) = split_extent(layout);
    let unit = ((room.x - room.y * aspect - 2.0 * margins) / (lw + rw)).clamp(SPLIT_MIN_UNIT, MAX_UNIT);
    let (wl, wr) = (lw * unit + margins, rw * unit + margins);
    let screen_w = room.x - wl - wr;
    let screen_split = (screen_w / aspect).min(room.y);
    // rows no flatter than a key below the screen may be
    let rows_fit = (room.y - margins) / srows as f32 >= 16.0;
    let split = match want {
        KbdPlace::Split => rows_fit && screen_w >= room.x * 0.2,
        _ => rows_fit && room.x > room.y && screen_w > 0.0 && screen_split >= screen_below,
    };
    if split {
        Placement::Split(wl, wr)
    } else {
        below
    }
}

/// The layout to show in `room` (as for [`placement`]) and its place there: the
/// whole keyboard (`wide`) below the screen, unless it is to be split, when its keys
/// come out large enough; else the layout itself.
pub fn fitting(layout: &KeyboardLayout, room: Vec2, aspect: f32, below_h: f32, want: KbdPlace) -> (&KeyboardLayout, Placement) {
    if let Some(w) = layout.wide.as_deref().filter(|_| want != KbdPlace::Split && room.y >= WIDE_MIN_ROOM) {
        let (units, rows) = extent(w);
        if below_size(units, rows, room.x - 2.0 * MARGIN, below_h).0 >= WIDE_MIN_UNIT {
            return (w, Placement::Below);
        }
    }
    (layout, placement(layout, room, aspect, below_h, want))
}

/// `s` with the characters the font lacks replaced by ones it has (egui's own
/// fonts, used when no Japanese font was found, have no ← or ･).
fn drawable(ctx: &egui::Context, s: &str) -> String {
    let font = FontId::proportional(14.0);
    if ctx.fonts(|f| f.has_glyphs(&font, s)) {
        return s.to_string();
    }
    s.chars()
        .map(|c| match c {
            '←' => '⬅',
            '↑' => '⬆',
            '→' => '➡',
            '↓' => '⬇',
            '･' | '・' => '.',
            c => c,
        })
        .collect()
}

impl SoftKeyboard {
    /// Let go of every key at once (the window lost focus, the keyboard was
    /// hidden): the events to send, releases only.
    pub fn release_all(&mut self) -> Vec<(String, bool)> {
        self.pad.reset();
        self.fingers.clear();
        self.latched.clear();
        self.queue.clear();
        self.down.clear();
        // what the machine was told is down (a queued release may not have gone yet)
        let mut v: Vec<String> = self.sent_at.drain().map(|(c, _)| c).collect();
        v.sort();
        v.into_iter().map(|c| (c, false)).collect()
    }

    /// The machine was reset, and forgot every key held down: the sticky keys that
    /// were tapped are let go. Lock keys and the keys under a finger are pressed
    /// again when the keyboard is next shown.
    pub fn reset(&mut self) {
        self.latched.retain(|_, l| *l == Latch::Switch);
        // a sticky key under a finger comes up with it, instead of staying down
        for f in self.fingers.values_mut() {
            f.used = true;
        }
        self.queue.clear();
        self.down.clear();
        self.sent_at.clear();
        self.again = true;
    }

    /// Whether a finger (or the mouse) came onto a key since the last call: the
    /// moment for a haptic tick.
    pub fn take_touched(&mut self) -> bool {
        std::mem::take(&mut self.touched) | std::mem::take(&mut self.pad.touched)
    }

    /// The gamepad page's state (`host::PAD_*` bits): what to send as a pad on
    /// joystick 1, or 0 while the keys are shown.
    pub fn pad(&self) -> u32 {
        if self.on_pad { self.pad.state } else { 0 }
    }

    /// Start afresh for another layout (machine, or the whole keyboard and the pages
    /// of one); keep the page in range. Returns the releases of what was still down.
    fn prepare(&mut self, layout: &KeyboardLayout, layout_id: &str) -> Vec<(String, bool)> {
        let id = format!("{}/{}", layout_id, layout.page.first().map_or("", |p| &p.name));
        let mut ups = vec![];
        if self.id != id {
            ups = self.release_all();
            *self = SoftKeyboard { id, lamps: self.lamps, ..Default::default() };
        }
        if self.page >= layout.page.len() {
            self.page = 0;
        }
        if layout.pad_only {
            self.on_pad = true;
        }
        ups
    }

    /// Draw the keyboard across the width of `ui`, at most `max_h` points high, and
    /// handle the touches on it. `layout_id` names the layout (the machine): a
    /// different one starts afresh. `cjk`: Japanese legends can be drawn (else
    /// `label_en` is used where a key has one). Returns key events: (host key,
    /// down).
    pub fn show(&mut self, ui: &mut Ui, layout: &KeyboardLayout, layout_id: &str, cjk: bool, max_h: f32) -> Vec<(String, bool)> {
        let mut out = self.prepare(layout, layout_id);
        let (units, rows) = extent(layout);
        let avail = ui.available_width();
        let (unit, key_h) = below_size(units, rows, avail, max_h);
        // (not in the keyboard's focus order: the physical keys stay the machine's)
        let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, key_h * rows as f32), Sense::CLICK | Sense::DRAG);
        let painter = ui.painter_at(rect);
        out.extend(self.run(ui, &painter, layout, cjk, Arrange::Whole { rect, unit, key_h }));
        out
    }

    /// Draw the keyboard split in two, its left half in `left` and its right half
    /// in `right` (the rooms on each side of the screen, as [`placement`] gave
    /// them, less the [`MARGIN`]s), and handle the touches on it; as
    /// [`SoftKeyboard::show`] otherwise. The halves stand at the bottom of their
    /// rooms, at their outer edges. `ui`: one on the layer of both rooms (it
    /// draws outside its own rectangle).
    pub fn show_split(&mut self, ui: &mut Ui, left: Rect, right: Rect, layout: &KeyboardLayout, layout_id: &str, cjk: bool) -> Vec<(String, bool)> {
        let mut out = self.prepare(layout, layout_id);
        let (lw, rw, rows) = split_extent(layout);
        let unit = (left.width() / lw).min(right.width() / rw).min(MAX_UNIT).max(1.0);
        let key_h = (left.height().min(right.height()) / rows as f32).min((unit * SPLIT_KEY_ASPECT).max(MIN_KEY_H));
        let h = key_h * rows as f32;
        let left = Rect::from_min_max(Pos2::new(left.left(), left.bottom() - h), left.right_bottom());
        let right = Rect::from_min_max(Pos2::new(right.left(), right.bottom() - h), right.right_bottom());
        let painter = ui.ctx().layer_painter(ui.layer_id()).with_clip_rect(left.union(right));
        out.extend(self.run(ui, &painter, layout, cjk, Arrange::Split { left, right, unit, key_h }));
        out
    }

    /// The keyboard (or its gamepad page) placed as `arr` says: input, then drawing
    /// with `painter`.
    fn run(&mut self, ui: &Ui, painter: &Painter, layout: &KeyboardLayout, cjk: bool, arr: Arrange) -> Vec<(String, bool)> {
        let areas: Vec<Rect> = match arr {
            Arrange::Whole { rect, .. } => vec![rect],
            Arrange::Split { left, right, .. } => vec![left, right],
        };
        let layer = ui.layer_id();
        let ctx = ui.ctx().clone();
        let ours = |p: Pos2| areas.iter().any(|a| a.contains(p)) && ctx.layer_id_at(p).is_none_or(|l| l == layer);
        let events = ui.input(|i| i.events.clone());
        let now = ui.input(|i| i.time);
        if std::mem::take(&mut self.again) {
            self.update(layout);
        }

        // ---- the gamepad page, in the keys' place and at their height
        if self.on_pad {
            let g = match arr {
                Arrange::Whole { rect, .. } => Geom::new(rect, !layout.pad_only),
                Arrange::Split { left, right, .. } => Geom::split(left, right, !layout.pad_only),
            };
            let (back, held) = self.pad.input(&events, now, &g, ours);
            if back {
                self.on_pad = false;
                self.pad.reset();
            }
            if held {
                ui.ctx().request_repaint();
            }
            if self.on_pad {
                self.pad.draw(painter, ui.visuals(), &g);
            }
            // releases still queued from the keys
            let out = self.pump(now);
            if !self.queue.is_empty() {
                ui.ctx().request_repaint();
            }
            return out;
        }

        let keys = keys_of(layout, self.page);
        let height = |i: usize| match keys[i].0.w2 {
            Some(_) => 1.0,
            None => keys[i].0.h.unwrap_or(1.0),
        };
        // each key's rectangle (a cut key has two): (key, rectangle)
        let placed: Vec<(usize, Rect)> = match arr {
            Arrange::Whole { rect, unit, key_h } => {
                // a page narrower than the widest one is centred
                let page_w = keys.iter().map(|(_, x, _, w)| x + w).fold(0.0, f32::max);
                let origin = Pos2::new(rect.center().x - unit * page_w / 2.0, rect.top());
                keys.iter()
                    .enumerate()
                    .map(|(i, (_, x, r, w))| (i, Rect::from_min_size(origin + egui::vec2(x * unit, *r as f32 * key_h), egui::vec2(w * unit, height(i) * key_h))))
                    .collect()
            }
            Arrange::Split { left, right, unit, key_h } => {
                // each half against its outer edge
                let (pieces, _, page_rw) = split_page(&keys);
                pieces
                    .iter()
                    .map(|&(i, half, x, w)| {
                        let x0 = if half == 0 { left.left() } else { right.right() - page_rw * unit };
                        let top = if half == 0 { left.top() } else { right.top() };
                        (i, Rect::from_min_size(Pos2::new(x0 + x * unit, top + keys[i].2 as f32 * key_h), egui::vec2(w * unit, height(i) * key_h)))
                    })
                    .collect()
            }
        };
        let (unit, key_h) = match arr {
            Arrange::Whole { unit, key_h, .. } | Arrange::Split { unit, key_h, .. } => (unit, key_h),
        };
        // an L-shaped key's part in the row below (up to the part above, no gap)
        let foot = |i: usize, r: Rect| -> Option<Rect> {
            let w2 = keys[i].0.w2? * unit;
            Some(Rect::from_min_max(egui::pos2(r.right() - w2 + 1.5, r.bottom() + 1.5), egui::pos2(r.right() - 1.5, r.bottom() + key_h - 1.5)))
        };
        let placed: Vec<(usize, Rect, Option<Rect>)> = placed.into_iter().map(|(i, r)| (i, r.shrink(1.5), foot(i, r))).collect();
        let hit = |p: Pos2| placed.iter().find(|(_, r, l)| r.contains(p) || l.is_some_and(|l| l.contains(p))).map(|(i, _, _)| *i);

        // ---- input: touches (each finger on its own), or the mouse
        if self.input(&events, now, &keys, layout, hit, ours) {
            self.update(layout);
        }
        let out = self.pump(now);
        if !self.queue.is_empty() {
            ui.ctx().request_repaint();
        }

        // ---- drawing
        let v = ui.visuals();
        let plain_bg = v.widgets.inactive.weak_bg_fill;
        // function keys: between the letter keys and the background
        let func_bg = plain_bg.lerp_to_gamma(v.panel_fill, 0.45);
        let down_bg = v.selection.bg_fill;
        let text = v.widgets.inactive.text_color();
        for (i, r, foot) in &placed {
            let k = &keys[*i].0;
            let latch = self.latched.get(&k.key).copied();
            let fill = if self.down.contains(&k.key) && k.goto.is_empty() {
                match latch {
                    Some(Latch::Once) => Color32::from_rgb(150, 105, 30),
                    Some(Latch::Locked | Latch::Switch) => Color32::from_rgb(40, 120, 70),
                    None => down_bg,
                }
            } else if k.label.chars().count() <= 1 {
                plain_bg
            } else {
                func_bg
            };
            painter.rect_filled(*r, 4.0, fill);
            // the legend of an L-shaped key goes in its wider part
            let mut r = r;
            if let Some(l) = foot {
                painter.rect_filled(*l, 4.0, fill);
                // the part the two have in common, over the seam and its round corners
                let x = r.left().max(l.left());
                painter.rect_filled(Rect::from_min_max(egui::pos2(x, r.center().y), egui::pos2(r.right(), l.center().y)), 0.0, fill);
                if l.width() > r.width() {
                    r = l;
                }
            }
            // a legend too long for a narrow key is cut, not run into the next
            let kp = painter.with_clip_rect(*r);
            let label = if !cjk && !k.label_en.is_empty() { &k.label_en } else { &k.label };
            // (a key with nothing but a SHIFT legend, PC-98's _, keeps it when narrow)
            let label = if label.is_empty() && r.width() < MIN_SHIFT_W { &k.shift } else { label };
            let label = &drawable(ui.ctx(), label);
            let lines: Vec<&str> = label.lines().collect();
            let n = lines.len().max(1) as f32;
            let shift = if r.width() < MIN_SHIFT_W { "" } else { k.shift.as_str() };
            let mut size = (key_h.min(r.width() * 1.2) * if shift.is_empty() && k.led.is_none() { 0.42 } else { 0.36 } / n.sqrt()).clamp(8.0, 22.0);
            // smaller until the line fits the key
            let fit = |line: &str, mut size: f32| {
                while size > 6.0 && painter.layout_no_wrap(line.to_string(), FontId::proportional(size), text).size().x > r.width() - 2.0 {
                    size -= 1.0;
                }
                size
            };
            // the lines the same size, unless a long one would make all of them tiny
            let base = size;
            size = lines.iter().map(|l| fit(l, base)).fold(base, f32::min);
            let even = size >= MIN_EVEN_TEXT;
            if !even {
                size = base.min(MIN_EVEN_TEXT + 1.0);
            }
            let small = FontId::proportional((size * 0.75).max(7.0));
            // (with kana: the legends down the left side, the kana in the lower right)
            let kana = if cjk && r.width() >= MIN_KANA_W { k.kana.as_str() } else { "" };
            let side = if kana.is_empty() { 0.12 } else { -0.2 };
            kp.text(r.right_bottom() - egui::vec2(3.0, 1.0), egui::Align2::RIGHT_BOTTOM, kana, small.clone(), text.gamma_multiply(0.75));
            if !kana.is_empty() {
                kp.text(r.right_top() + egui::vec2(-3.0, 1.0), egui::Align2::RIGHT_TOP, &k.kana_shift, small.clone(), text.gamma_multiply(0.75));
            }
            let c = if !shift.is_empty() {
                kp.text(r.left_top() + egui::vec2(3.0, 1.0), egui::Align2::LEFT_TOP, shift, small, text.gamma_multiply(0.75));
                egui::pos2(r.center().x + r.width() * side, r.center().y + key_h * 0.12)
            } else if !kana.is_empty() {
                egui::pos2(r.center().x + r.width() * side, r.center().y - key_h * 0.08)
            } else {
                r.center()
            };
            // (the legend clear of the lamp)
            let c = c + egui::vec2(0.0, if k.led.is_some() { 3.0 } else { 0.0 });
            if let Some(bit) = k.led {
                let lit = self.lamps >> bit & 1 != 0;
                let at = egui::pos2(r.center().x, r.top() + 4.0);
                painter.circle_filled(at, 2.0, if lit { Color32::from_rgb(255, 80, 60) } else { text.gamma_multiply(0.25) });
            }
            // each line centred
            let line_h = size * 1.15;
            for (i, l) in lines.iter().enumerate() {
                let y = c.y + (i as f32 - (n - 1.0) / 2.0) * line_h;
                let size = if even { size } else { fit(l, size) };
                kp.text(egui::pos2(c.x, y), egui::Align2::CENTER_CENTER, l, FontId::proportional(size), text);
            }
        }
        out
    }

    /// Handle this frame's pointer events. `hit`: the key under a point; `ours`:
    /// a press there is the keyboard's (no window over it). Whether the fingers
    /// changed.
    fn input(
        &mut self,
        events: &[Event],
        now: f64,
        keys: &[(SoftKeyCfg, f32, usize, f32)],
        layout: &KeyboardLayout,
        hit: impl Fn(Pos2) -> Option<usize>,
        ours: impl Fn(Pos2) -> bool,
    ) -> bool {
        let touching = events.iter().any(|e| matches!(e, Event::Touch { .. })) || self.fingers.keys().any(|&f| f != MOUSE);
        let mut changed = false;
        for (finger, phase, pos) in finger_events(events, touching) {
            match phase {
                TouchPhase::Start => {
                    // A browser sends a pointer press for a finger before the touch
                    // itself, and the page handles it at once, as the mouse's: the
                    // touch takes that key over (or the touch's release would leave
                    // the mouse's key down).
                    if finger != MOUSE && self.fingers.contains_key(&MOUSE) && now - self.mouse_at < TOUCH_AFTER_MOUSE {
                        let f = self.fingers.remove(&MOUSE).unwrap();
                        self.fingers.insert(finger, f);
                        continue;
                    }
                    if let Some(i) = hit(pos).filter(|_| ours(pos)) {
                        if finger == MOUSE {
                            self.mouse_at = now;
                        }
                        self.press(finger, i, keys);
                        self.touched = true;
                        changed = true;
                    }
                }
                TouchPhase::Move => {
                    // an ordinary key follows the finger onto another ordinary key
                    let Some(f) = self.fingers.get(&finger).cloned() else { continue };
                    let plain = |k: &SoftKeyCfg| k.mode.is_empty() && k.goto.is_empty();
                    if let Some(i) = hit(pos) {
                        if i != f.idx && f.page == self.page && plain(&keys[f.idx].0) && plain(&keys[i].0) {
                            self.fingers.insert(finger, Finger { page: self.page, idx: i, used: false });
                            self.touched = true;
                            changed = true;
                        }
                    }
                }
                TouchPhase::End | TouchPhase::Cancel => {
                    if let Some(f) = self.fingers.remove(&finger) {
                        self.lift(f, layout);
                        changed = true;
                    }
                }
            }
        }
        changed
    }

    fn press(&mut self, finger: u64, idx: usize, keys: &[(SoftKeyCfg, f32, usize, f32)]) {
        let k = &keys[idx].0;
        match k.mode.as_str() {
            "lock" => {
                if self.latched.remove(&k.key).is_none() {
                    self.latched.insert(k.key.clone(), Latch::Switch);
                }
            }
            "sticky" => {}
            _ if k.goto.is_empty() => {
                // a sticky key held meanwhile is being used as an ordinary modifier
                for f in self.fingers.values_mut() {
                    f.used = true;
                }
            }
            _ => {}
        }
        self.fingers.insert(finger, Finger { page: self.page, idx, used: false });
    }

    fn lift(&mut self, f: Finger, layout: &KeyboardLayout) {
        let Some((k, _, _, _)) = keys_of(layout, f.page).into_iter().nth(f.idx) else { return };
        if !k.goto.is_empty() {
            if let Some(p) = layout.page.iter().position(|p| p.name == k.goto) {
                self.page = p;
            } else if k.goto == PAD_PAGE {
                self.on_pad = true;
                // a modifier tapped for the next key has no next key on the pad
                self.latched.retain(|_, l| *l != Latch::Once);
            }
            return;
        }
        match k.mode.as_str() {
            "lock" => {}
            "sticky" => {
                if !f.used {
                    match self.latched.get(&k.key) {
                        None => self.latched.insert(k.key.clone(), Latch::Once),
                        Some(Latch::Once) => self.latched.insert(k.key.clone(), Latch::Locked),
                        Some(Latch::Locked | Latch::Switch) => self.latched.remove(&k.key),
                    };
                } else {
                    self.latched.remove(&k.key);
                }
            }
            _ => self.latched.retain(|_, l| *l != Latch::Once),
        }
    }

    /// Queue what changed between the keys wanted down and those down.
    fn update(&mut self, layout: &KeyboardLayout) {
        let mut want: HashSet<String> = self.latched.keys().cloned().collect();
        for f in self.fingers.values() {
            if let Some((k, _, _, _)) = keys_of(layout, f.page).into_iter().nth(f.idx) {
                if k.goto.is_empty() && k.mode != "lock" {
                    want.insert(k.key);
                }
            }
        }
        let modifier = |c: &str| {
            layout.page.iter().flat_map(|p| p.rows.iter().flatten()).any(|k| {
                let k = k.full();
                k.key == c && !k.mode.is_empty()
            })
        };
        // releases of ordinary keys, then of modifiers; presses of modifiers first
        let mut ups: Vec<String> = self.down.difference(&want).cloned().collect();
        ups.sort_by_key(|c| (modifier(c), c.clone()));
        let mut downs: Vec<String> = want.difference(&self.down).cloned().collect();
        downs.sort_by_key(|c| (!modifier(c), c.clone()));
        for c in ups {
            self.down.remove(&c);
            self.queue.push_back((c, false));
        }
        for c in downs {
            self.down.insert(c.clone());
            self.queue.push_back((c, true));
        }
    }

    /// The queued events that are due at `now`.
    fn pump(&mut self, now: f64) -> Vec<(String, bool)> {
        let mut out = vec![];
        while let Some((c, d)) = self.queue.front() {
            if !*d && self.sent_at.get(c).is_some_and(|t| now < t + MIN_HOLD) {
                break;
            }
            if *d && now < self.gate {
                break;
            }
            let (c, d) = self.queue.pop_front().unwrap();
            if d {
                self.sent_at.insert(c.clone(), now);
            } else {
                self.sent_at.remove(&c);
                self.gate = now + GAP;
            }
            out.push((c, d));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: &str = r#"
[[page]]
name = "main"
rows = [
  ["A", "B", { label = "SHIFT", key = "ShiftLeft", mode = "sticky" }],
  [{ label = "カナ", key = "KanaMode", mode = "lock" }, { label = "10", goto = "ten" }],
]
[[page]]
name = "ten"
rows = [[{ label = "1", key = "Numpad1" }, { label = "ABC", goto = "main" }]]
"#;

    fn kb() -> (SoftKeyboard, KeyboardLayout) {
        (SoftKeyboard::default(), KeyboardLayout::parse(LAYOUT).unwrap())
    }

    /// Tap key `i` of the current page with finger `f`.
    fn tap(s: &mut SoftKeyboard, l: &KeyboardLayout, f: u64, i: usize) {
        let keys = keys_of(l, s.page);
        s.press(f, i, &keys);
        s.update(l);
        let fi = s.fingers.remove(&f).unwrap();
        s.lift(fi, l);
        s.update(l);
    }

    fn drain(s: &mut SoftKeyboard) -> Vec<(String, bool)> {
        let mut out = vec![];
        let mut t = 0.0;
        while !s.queue.is_empty() {
            out.extend(s.pump(t));
            t += 0.01;
        }
        out
    }

    fn ev(v: &[(&str, bool)]) -> Vec<(String, bool)> {
        v.iter().map(|(c, d)| (c.to_string(), *d)).collect()
    }

    #[test]
    fn sticky_shift_covers_the_next_key() {
        let (mut s, l) = kb();
        tap(&mut s, &l, 1, 2); // SHIFT: latched
        tap(&mut s, &l, 1, 0); // A
        tap(&mut s, &l, 1, 1); // B: no SHIFT any more
        assert_eq!(
            drain(&mut s),
            ev(&[("ShiftLeft", true), ("KeyA", true), ("KeyA", false), ("ShiftLeft", false), ("KeyB", true), ("KeyB", false)])
        );
    }

    #[test]
    fn sticky_twice_locks() {
        let (mut s, l) = kb();
        tap(&mut s, &l, 1, 2);
        tap(&mut s, &l, 1, 2);
        tap(&mut s, &l, 1, 0);
        tap(&mut s, &l, 1, 1);
        assert!(s.down.contains("ShiftLeft"));
        tap(&mut s, &l, 1, 2);
        assert!(!s.down.contains("ShiftLeft"));
    }

    #[test]
    fn held_modifier_is_an_ordinary_key() {
        let (mut s, l) = kb();
        let keys = keys_of(&l, 0);
        s.press(1, 2, &keys); // SHIFT held by one finger
        s.update(&l);
        tap(&mut s, &l, 2, 0); // A with another
        let f = s.fingers.remove(&1).unwrap();
        s.lift(f, &l);
        s.update(&l);
        assert!(s.latched.is_empty() && s.down.is_empty());
        assert_eq!(drain(&mut s), ev(&[("ShiftLeft", true), ("KeyA", true), ("KeyA", false), ("ShiftLeft", false)]));
    }

    #[test]
    fn lock_key_toggles_and_pages_switch() {
        let (mut s, l) = kb();
        tap(&mut s, &l, 1, 3); // カナ on
        tap(&mut s, &l, 1, 0);
        assert!(s.down.contains("KanaMode"), "a lock key stays down across other keys");
        tap(&mut s, &l, 1, 4); // to the ten-key page
        assert_eq!(s.page, 1);
        tap(&mut s, &l, 1, 0);
        tap(&mut s, &l, 1, 1); // back
        assert_eq!(s.page, 0);
        tap(&mut s, &l, 1, 3); // カナ off
        let got = drain(&mut s);
        assert_eq!(
            got,
            ev(&[("KanaMode", true), ("KeyA", true), ("KeyA", false), ("Numpad1", true), ("Numpad1", false), ("KanaMode", false)])
        );
    }

    #[test]
    fn the_pad_key_shows_the_gamepad_and_drops_a_tapped_modifier() {
        let l = KeyboardLayout::parse(
            r#"
[[page]]
name = "main"
rows = [["A", { label = "SHIFT", key = "ShiftLeft", mode = "sticky" }, { label = "CAPS", key = "CapsLock", mode = "lock" }, { label = "PAD", goto = "pad" }]]
"#,
        )
        .unwrap();
        let mut s = SoftKeyboard::default();
        tap(&mut s, &l, 1, 2); // CAPS locked
        tap(&mut s, &l, 1, 1); // SHIFT for the next key
        tap(&mut s, &l, 1, 3); // the pad instead
        assert!(s.on_pad);
        assert_eq!(s.pad(), 0);
        assert_eq!(drain(&mut s), ev(&[("CapsLock", true), ("ShiftLeft", true), ("ShiftLeft", false)]));
        assert!(s.down.contains("CapsLock"), "a lock stays as it was");
        // the pad's state is what the page gives out, and nothing once it is let go of
        s.pad.state = emu_core::host::PAD_UP;
        assert_eq!(s.pad(), emu_core::host::PAD_UP);
        s.release_all();
        assert_eq!(s.pad(), 0);
    }

    #[test]
    fn a_pad_only_keyboard_is_the_pad_from_the_start() {
        let l = KeyboardLayout::pad_only();
        let mut s = SoftKeyboard::default();
        let ctx = egui::Context::default();
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                assert!(s.show(ui, &l, "pad", false, 400.0).is_empty());
            });
        });
        assert!(s.on_pad, "no key to get there: it starts on the pad");
    }

    #[test]
    fn quick_taps_are_held_and_spaced() {
        let (mut s, l) = kb();
        tap(&mut s, &l, 1, 0);
        tap(&mut s, &l, 1, 1);
        let mut times = vec![];
        let mut t = 0.0;
        while !s.queue.is_empty() {
            for e in s.pump(t) {
                times.push((e, t));
            }
            t += 0.001;
        }
        let at = |c: &str, d: bool| times.iter().find(|((k, x), _)| k == c && *x == d).unwrap().1;
        assert!(at("KeyA", false) - at("KeyA", true) >= MIN_HOLD - 1e-9);
        assert!(at("KeyB", true) - at("KeyA", false) >= GAP - 1e-9);
    }

    /// One frame of events at time `t` (key A at x < 10, B beyond).
    fn frame(s: &mut SoftKeyboard, l: &KeyboardLayout, t: f64, events: &[Event]) {
        let keys = keys_of(l, s.page);
        let hit = |p: Pos2| Some(if p.x < 10.0 { 0 } else { 1 });
        if s.input(events, t, &keys, l, hit, |_| true) {
            s.update(l);
        }
    }

    fn button(pressed: bool) -> Event {
        Event::PointerButton { pos: Pos2::new(5.0, 5.0), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() }
    }

    fn touch(phase: TouchPhase) -> Event {
        Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(7), phase, pos: Pos2::new(5.0, 5.0), force: None }
    }

    #[test]
    fn a_browser_tap_lets_go() {
        // pointerdown (handled at once), touchstart, pointerup (at once), touchend
        let (mut s, l) = kb();
        frame(&mut s, &l, 0.0, &[button(true)]);
        frame(&mut s, &l, 0.01, &[button(true), touch(TouchPhase::Start)]);
        frame(&mut s, &l, 0.10, &[button(false)]);
        frame(&mut s, &l, 0.11, &[button(false), Event::PointerGone, touch(TouchPhase::End)]);
        assert!(s.fingers.is_empty() && s.down.is_empty());
        assert!(s.take_touched() && !s.take_touched(), "one tap, one tick");
        assert_eq!(drain(&mut s), ev(&[("KeyA", true), ("KeyA", false)]));
    }

    #[test]
    fn the_mouse_presses_and_lets_go() {
        let (mut s, l) = kb();
        frame(&mut s, &l, 0.0, &[button(true)]);
        assert!(s.down.contains("KeyA"));
        frame(&mut s, &l, 0.5, &[Event::PointerMoved(Pos2::new(20.0, 5.0))]);
        frame(&mut s, &l, 1.0, &[button(false)]);
        assert!(s.fingers.is_empty() && s.down.is_empty());
        assert_eq!(drain(&mut s), ev(&[("KeyA", true), ("KeyA", false), ("KeyB", true), ("KeyB", false)]));
    }

    /// Every bundled layout, by file name.
    const BUNDLED: [(&str, &str); 14] = [
        ("fm7", include_str!("../../../machines/fm7_keyboard.toml")),
        ("generic", include_str!("../../../machines/generic_keyboard.toml")),
        ("msx", include_str!("../../../machines/msx_keyboard.toml")),
        ("mz700", include_str!("../../../machines/mz700_keyboard.toml")),
        ("p6", include_str!("../../../machines/p6_keyboard.toml")),
        ("pc6001", include_str!("../../../machines/pc6001_keyboard.toml")),
        ("pc8001", include_str!("../../../machines/pc8001_keyboard.toml")),
        ("pc8001mk2", include_str!("../../../machines/pc8001mk2_keyboard.toml")),
        ("pc88", include_str!("../../../machines/pc88_keyboard.toml")),
        ("pc98", include_str!("../../../machines/pc98_keyboard.toml")),
        ("pc98vf", include_str!("../../../machines/pc98vf_keyboard.toml")),
        ("x1", include_str!("../../../machines/x1_keyboard.toml")),
        ("x1turbo", include_str!("../../../machines/x1turbo_keyboard.toml")),
        ("x68000", include_str!("../../../machines/x68000_keyboard.toml")),
    ];

    /// Split in two, every bundled layout's pages keep each key whole (the space
    /// bar alone cut, into pieces no narrower than a key), the keys of a half
    /// clear of each other, the letters split as a split keyboard's are, and the
    /// ten-key pad whole and in its columns.
    #[test]
    fn bundled_layouts_split_where_a_split_keyboard_does() {
        for (name, text) in BUNDLED {
            let l = KeyboardLayout::parse(text).unwrap();
            let (lw, rw, _) = split_extent(&l);
            let (whole, _) = extent(&l);
            assert!(lw + rw <= whole + 2.0 && (lw - rw).abs() <= 2.5, "{}: halves {} | {} of {}", name, lw, rw, whole);
            for (pi, page) in l.page.iter().enumerate() {
                let keys = keys_of(&l, pi);
                let (pieces, _, _) = split_page(&keys);
                let at = |k: &str| -> Vec<(usize, f32)> { pieces.iter().filter(|p| keys[p.0].0.key == k).map(|p| (p.1, p.2)).collect() };
                for (i, (k, _, _, w)) in keys.iter().enumerate() {
                    let mine: Vec<&Piece> = pieces.iter().filter(|p| p.0 == i).collect();
                    match mine.len() {
                        1 => assert_eq!(mine[0].3, *w),
                        2 => {
                            assert!(*w >= CUT_W && mine[0].1 != mine[1].1, "{} {}: '{}' cut", name, page.name, k.label);
                            assert!(mine.iter().all(|p| p.3 >= MIN_PIECE) && (mine[0].3 + mine[1].3 - w).abs() < 1e-4);
                        }
                        _ => panic!("{} {}: '{}' in {} pieces", name, page.name, k.label, mine.len()),
                    }
                }
                for (a, pa) in pieces.iter().enumerate() {
                    assert!(pa.2 >= 0.0, "{} {}: '{}' left of its half", name, page.name, keys[pa.0].0.label);
                    for pb in &pieces[a + 1..] {
                        let same = pa.1 == pb.1 && keys[pa.0].2 == keys[pb.0].2;
                        assert!(!same || pa.2 + pa.3 <= pb.2 + 1e-4 || pb.2 + pb.3 <= pa.2 + 1e-4, "{} {}: '{}' and '{}' overlap", name, page.name, keys[pa.0].0.label, keys[pb.0].0.label);
                    }
                }
                for (k, half) in [("Digit6", 0), ("KeyT", 0), ("KeyG", 0), ("KeyB", 0), ("Digit7", 1), ("KeyY", 1), ("KeyH", 1), ("KeyN", 1)] {
                    assert!(at(k).iter().all(|p| p.0 == half), "{} {}: {} goes {}", name, page.name, k, if half == 0 { "right" } else { "left" });
                }
                let col = |ks: &[&str]| -> Vec<(usize, f32)> { ks.iter().flat_map(|k| at(k)).collect() };
                for column in [["Numpad7", "Numpad4", "Numpad1"], ["Numpad8", "Numpad5", "Numpad2"]] {
                    let c = col(&column);
                    assert!(c.windows(2).all(|w| w[0] == w[1]), "{} {}: ten-key column {:?} at {:?}", name, page.name, column, c);
                    assert!(c.iter().all(|p| p.0 == 1), "{} {}: the ten-key pad is not on the right", name, page.name);
                }
            }
        }
    }

    #[test]
    fn a_marked_key_starts_the_right_half_and_the_space_bar_is_cut() {
        let l = KeyboardLayout::parse(
            r#"
[[page]]
name = "main"
rows = [
  ["Q", "W", "E", { label = "R", key = "KeyR", split = true }, "T", "Y"],
  ["A", "S", "D", "F", "G"],
  [{ label = "", key = "Space", w = 6 }],
]
"#,
        )
        .unwrap();
        let keys = keys_of(&l, 0);
        let (pieces, lw, rw) = split_page(&keys);
        let half = |label: &str| pieces.iter().find(|p| keys[p.0].0.label == label).unwrap().1;
        assert_eq!((half("E"), half("R")), (0, 1));
        // the other rows split on the marked one's line
        assert_eq!((half("D"), half("F")), (0, 1));
        let space: Vec<&Piece> = pieces.iter().filter(|p| keys[p.0].0.key == "Space").collect();
        assert_eq!(space.iter().map(|p| (p.1, p.2, p.3)).collect::<Vec<_>>(), vec![(0, 0.0, 3.0), (1, 0.0, 3.0)]);
        assert_eq!((lw, rw), (3.0, 3.0));
    }

    #[test]
    fn landscape_phones_split_the_keyboard_and_upright_ones_do_not() {
        let l = KeyboardLayout::parse(BUNDLED.iter().find(|b| b.0 == "pc88").unwrap().1).unwrap();
        let split = |w: f32, h: f32, want: KbdPlace| placement(&l, Vec2::new(w, h), 4.0 / 3.0, h * 0.5, want);
        // a phone on its side: the screen gets the middle, keys at least the minimum
        match split(812.0, 330.0, KbdPlace::Auto) {
            Placement::Split(wl, wr) => {
                let (lw, rw, _) = split_extent(&l);
                assert!((wl - 2.0 * MARGIN) / lw >= SPLIT_MIN_UNIT - 1e-3 && (wr - 2.0 * MARGIN) / rw >= SPLIT_MIN_UNIT - 1e-3);
                assert!(812.0 - wl - wr >= 300.0, "room for the screen");
            }
            p => panic!("{:?}", p),
        }
        // upright, or asked for below: below
        assert_eq!(split(375.0, 700.0, KbdPlace::Auto), Placement::Below);
        assert_eq!(split(812.0, 330.0, KbdPlace::Below), Placement::Below);
        // a window too narrow for the halves and a screen: below, even when asked
        assert_eq!(split(420.0, 400.0, KbdPlace::Split), Placement::Below);
        // a desktop window: the keys no wider than the largest key
        match split(1900.0, 1000.0, KbdPlace::Auto) {
            Placement::Split(wl, _) => assert!(wl <= split_extent(&l).0 * MAX_UNIT + 2.0 * MARGIN + 1e-3),
            p => panic!("{:?}", p),
        }
    }

    /// The X68000's whole keyboard where there is room for it, else its two pages;
    /// a key locked down is let go when one takes the other's place.
    #[test]
    fn a_wide_window_shows_the_whole_keyboard() {
        let l = KeyboardLayout::parse(BUNDLED.iter().find(|b| b.0 == "x68000").unwrap().1).unwrap();
        let wide = |w: f32, h: f32, want: KbdPlace| std::ptr::eq(fitting(&l, Vec2::new(w, h), 4.0 / 3.0, h * 0.5, want).0, l.wide.as_deref().unwrap());
        assert!(wide(960.0, 700.0, KbdPlace::Below) && wide(768.0, 940.0, KbdPlace::Auto) && wide(1024.0, 720.0, KbdPlace::Auto));
        assert!(!wide(1024.0, 720.0, KbdPlace::Split), "asked to split");
        assert!(!wide(390.0, 700.0, KbdPlace::Auto), "a phone");
        assert!(!wide(844.0, 330.0, KbdPlace::Below) && !wide(844.0, 330.0, KbdPlace::Auto), "on its side");
        let w = l.wide.as_deref().unwrap();
        let keys = keys_of(w, 0);
        let mut s = SoftKeyboard::default();
        assert!(s.prepare(w, "x").is_empty());
        let shift = keys.iter().position(|k| k.0.key == "ShiftLeft").unwrap();
        tap(&mut s, w, 1, shift);
        s.pump(0.0);
        assert_eq!(s.prepare(&l, "x"), ev(&[("ShiftLeft", false)]));
        assert!(s.prepare(&l, "x").is_empty());
    }

    /// No two keys of a bundled layout overlap, on the whole keyboards or the
    /// pages: tall keys are counted in both rows, L-shaped ones part by part.
    #[test]
    fn no_keys_overlap() {
        // (row, left, right) of the parts of a key
        let parts = |(k, x, r, w): &(SoftKeyCfg, f32, usize, f32)| match k.w2 {
            Some(w2) => vec![(*r, *x, x + w), (r + 1, x + w - w2, x + w)],
            None => (0..k.h.unwrap_or(1.0) as usize).map(|i| (r + i, *x, x + w)).collect(),
        };
        for (name, text) in BUNDLED {
            let l = KeyboardLayout::parse(text).unwrap();
            assert_eq!(l.wide.is_some(), name != "generic", "{}: the whole keyboard", name);
            for l in std::iter::once(&l).chain(l.wide.as_deref()) {
                for page in 0..l.page.len() {
                    let keys = keys_of(l, page);
                    for (i, a) in keys.iter().enumerate() {
                        assert!(parts(a).iter().all(|p| p.0 < l.page[page].rows.len() && p.1 >= -1e-4), "{}: '{}' sticks out", name, a.0.label);
                        for b in &keys[i + 1..] {
                            let clear = parts(a).iter().all(|p| parts(b).iter().all(|q| p.0 != q.0 || p.2 <= q.1 + 1e-4 || q.2 <= p.1 + 1e-4));
                            assert!(clear, "{} {}: '{}' and '{}' overlap", name, l.page[page].name, a.0.label, b.0.label);
                        }
                    }
                }
            }
        }
    }

    /// An L-shaped key is pressed in either of its parts, and not in the corner it
    /// leaves out.
    #[test]
    fn an_l_shaped_key_is_pressed_in_both_rows() {
        let l = KeyboardLayout::parse(
            r#"
[[page]]
name = "main"
rows = [
  ["Q", { label = "RETURN", key = "Enter", w = 1, w2 = 2, gap = 2 }],
  ["A"],
]
"#,
        )
        .unwrap();
        let (unit, key_h) = (MAX_UNIT, below_size(4.0, 2, 1024.0, 300.0).1);
        // where the keys start: centred in the panel
        let x0 = (1024.0 - 4.0 * unit) / 2.0;
        let mut s = SoftKeyboard::default();
        let mut t = 0.0;
        let mut press = |x: f32, row: f32| {
            let ctx = egui::Context::default();
            let pos = Pos2::new(x0 + x * unit, (row + 0.5) * key_h);
            let mut out = vec![];
            for events in [vec![], vec![Event::PointerMoved(pos), Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() }]] {
                t += 1.0;
                let input = egui::RawInput { time: Some(t), events, screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 300.0))), ..Default::default() };
                let _ = ctx.run(input, |ctx| {
                    egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| out.extend(s.show(ui, &l, "l", false, 300.0)));
                });
            }
            let hit = out.iter().any(|(k, d)| *d && k == "Enter");
            s.release_all();
            s.fingers.clear();
            hit
        };
        assert!(press(3.5, 0.0), "the upper part");
        assert!(press(3.5, 1.0) && press(2.5, 1.0), "the lower part");
        assert!(!press(2.5, 0.0), "the corner");
    }

    #[test]
    fn a_reset_lets_the_sticky_keys_go() {
        let (mut s, l) = kb();
        tap(&mut s, &l, 1, 3); // カナ on: a switch
        tap(&mut s, &l, 1, 2); // SHIFT, twice: locked
        tap(&mut s, &l, 1, 2);
        s.press(2, 0, &keys_of(&l, 0)); // a finger on A
        s.update(&l);
        assert_eq!(drain(&mut s).len(), 3);
        s.reset();
        assert!(s.down.is_empty() && s.again);
        s.update(&l);
        assert_eq!(drain(&mut s), ev(&[("KanaMode", true), ("KeyA", true)]));
        // for the next key only: gone too, with nothing left to send
        let (mut s, l) = kb();
        tap(&mut s, &l, 1, 2);
        drain(&mut s);
        s.reset();
        s.update(&l);
        assert!(s.latched.is_empty() && s.queue.is_empty());
        // SHIFT under a finger is not latched when that leaves
        s.press(1, 2, &keys_of(&l, 0));
        s.reset();
        let f = s.fingers.remove(&1).unwrap();
        s.lift(f, &l);
        assert!(s.latched.is_empty());
    }

    #[test]
    fn release_all_lets_go() {
        let (mut s, l) = kb();
        tap(&mut s, &l, 1, 3);
        tap(&mut s, &l, 1, 2);
        assert_eq!(s.pump(0.0).len(), 2);
        let mut v = s.release_all();
        v.sort();
        assert_eq!(v, ev(&[("KanaMode", false), ("ShiftLeft", false)]));
    }
}

