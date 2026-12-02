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
//! * A key stays down at least [`MIN_HOLD`], and a press follows a release only
//!   after [`GAP`]: a quick tap would otherwise fall between two scans of the
//!   machine's keyboard.
//! * A key with `goto = "pad"` (and no page of that name) shows a gamepad instead
//!   of keys ([`crate::pad`]): its state is [`SoftKeyboard::pad`], which the front
//!   end sends as it sends a real pad's. A machine with `keyboard = "pad"` has the
//!   gamepad alone ([`KeyboardLayout::pad_only`]).

use crate::pad::{Geom, SoftPad};
use egui::{Color32, Event, FontId, Pos2, Rect, Sense, TouchPhase, Ui};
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

#[derive(Clone, Copy, PartialEq, Debug)]
enum Latch {
    /// down until the next ordinary key is released
    Once,
    /// down until tapped again
    Locked,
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
    /// a finger came onto a key since [`SoftKeyboard::take_touched`]
    touched: bool,
    /// the gamepad is shown instead of the keys (`goto = "pad"`)
    on_pad: bool,
    pad: SoftPad,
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
fn extent(layout: &KeyboardLayout) -> (f32, usize) {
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

    /// Draw the keyboard across the width of `ui`, at most `max_h` points high, and
    /// handle the touches on it. `layout_id` names the layout (the machine): a
    /// different one starts afresh. `cjk`: Japanese legends can be drawn (else
    /// `label_en` is used where a key has one). Returns key events: (host key,
    /// down).
    pub fn show(&mut self, ui: &mut Ui, layout: &KeyboardLayout, layout_id: &str, cjk: bool, max_h: f32) -> Vec<(String, bool)> {
        if self.id != layout_id {
            *self = SoftKeyboard { id: layout_id.to_string(), ..Default::default() };
        }
        if self.page >= layout.page.len() {
            self.page = 0;
        }
        if layout.pad_only {
            self.on_pad = true;
        }
        let (units, rows) = if layout.pad_only { PAD_ONLY_EXTENT } else { extent(layout) };
        let avail = ui.available_width();
        let mut unit = (avail / units).min(MAX_UNIT);
        // narrow keys (a phone held upright) are made taller, for a fingertip
        let mut key_h = unit.max(MIN_KEY_H);
        if key_h * rows as f32 > max_h {
            key_h = (max_h / rows as f32).max(16.0);
            unit = unit.min(key_h * 1.6);
        }
        let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, key_h * rows as f32), Sense::click_and_drag());
        let layer = ui.layer_id();
        let ctx = ui.ctx().clone();
        let ours = |p: Pos2| rect.contains(p) && ctx.layer_id_at(p).is_none_or(|l| l == layer);
        let events = ui.input(|i| i.events.clone());
        let now = ui.input(|i| i.time);

        // ---- the gamepad page, in the keys' place and at their height
        if self.on_pad {
            let g = Geom::new(rect, !layout.pad_only);
            let (back, held) = self.pad.input(&events, now, &g, ours);
            if back {
                self.on_pad = false;
                self.pad.reset();
            }
            if held {
                ui.ctx().request_repaint();
            }
            if ui.is_rect_visible(rect) && self.on_pad {
                self.pad.draw(ui, rect, &g);
            }
            // releases still queued from the keys
            let out = self.pump(now);
            if !self.queue.is_empty() {
                ui.ctx().request_repaint();
            }
            return out;
        }

        let keys = keys_of(layout, self.page);
        // a page narrower than the widest one is centred
        let page_w = keys.iter().map(|(_, x, _, w)| x + w).fold(0.0, f32::max);
        let origin = Pos2::new(rect.center().x - unit * page_w / 2.0, rect.top());
        let rects: Vec<Rect> = keys
            .iter()
            .map(|(_, x, r, w)| Rect::from_min_size(origin + egui::vec2(x * unit, *r as f32 * key_h), egui::vec2(w * unit, key_h)).shrink(1.5))
            .collect();
        let hit = |p: Pos2| rects.iter().position(|r| r.contains(p));

        // ---- input: touches (each finger on its own), or the mouse
        if self.input(&events, now, &keys, layout, hit, ours) {
            self.update(layout);
        }
        let out = self.pump(now);
        if !self.queue.is_empty() {
            ui.ctx().request_repaint();
        }

        // ---- drawing
        if ui.is_rect_visible(rect) {
            let v = ui.visuals();
            let plain_bg = v.widgets.inactive.weak_bg_fill;
            // function keys: between the letter keys and the background
            let func_bg = plain_bg.lerp_to_gamma(v.panel_fill, 0.45);
            let down_bg = v.selection.bg_fill;
            let text = v.widgets.inactive.text_color();
            let painter = ui.painter_at(rect);
            for ((k, _, _, _), r) in keys.iter().zip(&rects) {
                let latch = self.latched.get(&k.key).copied();
                let fill = if self.down.contains(&k.key) && k.goto.is_empty() {
                    match latch {
                        Some(Latch::Once) => Color32::from_rgb(150, 105, 30),
                        Some(Latch::Locked) => Color32::from_rgb(40, 120, 70),
                        None => down_bg,
                    }
                } else if k.label.chars().count() <= 1 {
                    plain_bg
                } else {
                    func_bg
                };
                painter.rect_filled(*r, 4.0, fill);
                // a legend too long for a narrow key is cut, not run into the next
                let kp = painter.with_clip_rect(r.intersect(rect));
                let label = if !cjk && !k.label_en.is_empty() { &k.label_en } else { &k.label };
                let label = &drawable(ui.ctx(), label);
                let lines: Vec<&str> = label.lines().collect();
                let n = lines.len().max(1) as f32;
                let shift = if r.width() < MIN_SHIFT_W { "" } else { k.shift.as_str() };
                let mut size = (key_h.min(r.width() * 1.2) * if shift.is_empty() { 0.42 } else { 0.36 } / n.sqrt()).clamp(8.0, 22.0);
                // smaller until the widest line fits the key
                let widest = |size: f32| {
                    lines.iter().map(|l| painter.layout_no_wrap(l.to_string(), FontId::proportional(size), text).size().x).fold(0.0, f32::max)
                };
                while widest(size) > r.width() - 2.0 && size > 6.0 {
                    size -= 1.0;
                }
                let c = if shift.is_empty() {
                    r.center()
                } else {
                    let small = FontId::proportional((size * 0.75).max(7.0));
                    kp.text(r.left_top() + egui::vec2(3.0, 1.0), egui::Align2::LEFT_TOP, shift, small, text.gamma_multiply(0.75));
                    egui::pos2(r.center().x + r.width() * 0.12, r.center().y + key_h * 0.12)
                };
                // each line centred
                let line_h = size * 1.15;
                for (i, l) in lines.iter().enumerate() {
                    let y = c.y + (i as f32 - (n - 1.0) / 2.0) * line_h;
                    kp.text(egui::pos2(c.x, y), egui::Align2::CENTER_CENTER, l, FontId::proportional(size), text);
                }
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
                    self.latched.insert(k.key.clone(), Latch::Locked);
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
                self.latched.retain(|_, l| *l == Latch::Locked);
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
                        Some(Latch::Locked) => self.latched.remove(&k.key),
                    };
                } else {
                    self.latched.remove(&k.key);
                }
            }
            _ => self.latched.retain(|_, l| *l == Latch::Locked),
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
