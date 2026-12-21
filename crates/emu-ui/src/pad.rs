//! The soft keyboard's gamepad page: a direction pad and buttons for touch
//! screens. It gives a host pad state (the `host::PAD_*` bits), which the front
//! end sends the way it sends a real pad's: to joystick 1, or as the keys the
//! machine's `[[gamepad]]` assignment names, whichever the gamepad setting says.
//!
//! * The thumb on the direction pad keeps it wherever it slides, even off the
//!   pad, and the direction follows: straight within 30° of an axis, diagonal
//!   between. A small dead zone in the middle is no direction at all.
//! * A finger on a button can roll onto the other one; sliding off lets go.
//! * Every finger is its own, so the direction and both buttons can be held at
//!   once; the mouse is one more finger.
//! * A button stays down at least [`MIN_HOLD`], as a soft key does, so that a
//!   quick tap is not lost between two reads of the joystick.

use crate::keyboard::{finger_events, MIN_HOLD, MOUSE, TOUCH_AFTER_MOUSE};
use crate::text_centred;
use egui::{Event, FontId, Painter, Pos2, Rect, Stroke, TouchPhase, Vec2, Visuals};
use emu_core::host::{PAD_B0, PAD_DOWN, PAD_LEFT, PAD_RIGHT, PAD_UP};
use std::collections::HashMap;

/// The buttons, in drawing order: (state bit, legend). A and B are a pad's first
/// two buttons (a joystick's triggers 1 and 2), SELECT and START its seventh and
/// eighth, as the gamepad settings number them.
pub(crate) const BUTTONS: [(u32, &str); 4] = [(PAD_B0, "A"), (PAD_B0 << 1, "B"), (PAD_B0 << 6, "SELECT"), (PAD_B0 << 7, "START")];
/// Direction pad: no direction closer to the middle than this (of its radius).
const DEAD: f32 = 0.22;
/// cos 60°: a direction counts while the finger is within 60° of it, so each
/// diagonal gets the 30° between two of them.
const AXIS: f32 = 0.5;

/// What a finger is holding, and where it is now.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Grip {
    /// the direction pad (it keeps the finger wherever it goes)
    Dpad(Pos2),
    /// a button, or none once the finger slid off it
    Button(Option<usize>),
    /// the key back to the keyboard
    Back,
}

/// Where the pad's parts are drawn in a rectangle.
pub(crate) struct Geom {
    pub dpad: Pos2,
    pub r: f32,
    /// the buttons' rectangles, in [`BUTTONS`] order (A and B are round)
    pub buttons: [Rect; 4],
    /// the key back to the keyboard (none when the pad is all there is)
    pub back: Option<Rect>,
}

impl Geom {
    /// `back`: there is a keyboard to go back to.
    pub fn new(rect: Rect, back: bool) -> Geom {
        let (w, h) = (rect.width(), rect.height());
        let m = (h * 0.06).max(4.0);
        // the pad's radius: most of the height, but no more than a fifth of the
        // width, so a phone held upright keeps room between it and the buttons
        let r = (h * 0.5 - m).min(w * 0.18).max(16.0);
        let rb = r * 0.42;
        let a = Pos2::new(rect.right() - m - rb, rect.center().y - rb * 0.55);
        let b = Pos2::new(a.x - rb * 2.3, rect.center().y + rb * 0.55);
        let round = |c: Pos2| Rect::from_center_size(c, Vec2::splat(rb * 2.0));
        let pill = Vec2::new(rb * 1.35, rb * 0.62);
        let y = rect.bottom() - m - pill.y / 2.0;
        let mid = rect.center().x;
        Geom {
            dpad: Pos2::new(rect.left() + m + r, rect.center().y),
            r,
            buttons: [
                round(a),
                round(b),
                Rect::from_center_size(Pos2::new(mid - pill.x * 0.58, y), pill),
                Rect::from_center_size(Pos2::new(mid + pill.x * 0.58, y), pill),
            ],
            back: back.then(|| Rect::from_center_size(Pos2::new(mid, rect.top() + m + rb * 0.45), Vec2::new(rb * 1.6, rb * 0.9))),
        }
    }

    /// The pad split in two, as a game console's: the direction pad in the middle
    /// of `left`, A and B in the middle of `right`, SELECT and START below them and
    /// the key back to the keyboard above them.
    pub fn split(left: Rect, right: Rect, back: bool) -> Geom {
        let m = (left.height().min(left.width()) * 0.06).max(4.0);
        let r = (left.width().min(left.height()) * 0.5 - m).max(16.0);
        // A at the right, B to its left and a little lower (4.3 radii across)
        let rb = ((right.width() - 2.0 * m) / 4.3).min(right.height() * 0.17).max(8.0);
        let c = right.center();
        let a = Pos2::new(c.x + rb * 1.15, c.y - rb * 0.55);
        let b = Pos2::new(c.x - rb * 1.15, c.y + rb * 0.55);
        let round = |c: Pos2| Rect::from_center_size(c, Vec2::splat(rb * 2.0));
        let pill = Vec2::new(rb * 1.35, rb * 0.62);
        let y = right.bottom() - m - pill.y / 2.0;
        Geom {
            dpad: left.center(),
            r,
            buttons: [
                round(a),
                round(b),
                Rect::from_center_size(Pos2::new(c.x - pill.x * 0.58, y), pill),
                Rect::from_center_size(Pos2::new(c.x + pill.x * 0.58, y), pill),
            ],
            back: back.then(|| Rect::from_center_size(Pos2::new(c.x, right.top() + m + rb * 0.45), Vec2::new(rb * 1.6, rb * 0.9))),
        }
    }

    /// The direction bits for a finger at `p`.
    pub fn direction(&self, p: Pos2) -> u32 {
        let v = p - self.dpad;
        let len = v.length();
        if len < self.r * DEAD {
            return 0;
        }
        let (x, y) = (v.x / len, v.y / len);
        let mut d = 0;
        if x > AXIS {
            d |= PAD_RIGHT;
        }
        if x < -AXIS {
            d |= PAD_LEFT;
        }
        if y < -AXIS {
            d |= PAD_UP;
        }
        if y > AXIS {
            d |= PAD_DOWN;
        }
        d
    }

    /// The button under `p` (a little larger than drawn: fingers are blunt).
    pub fn button_at(&self, p: Pos2) -> Option<usize> {
        self.buttons.iter().enumerate().find_map(|(i, r)| {
            let hit = if i < 2 { p.distance(r.center()) <= r.width() * 0.5 * 1.15 } else { r.expand(r.height() * 0.25).contains(p) };
            hit.then_some(i)
        })
    }

    /// What a finger coming down at `p` takes hold of.
    fn grip_at(&self, p: Pos2) -> Option<Grip> {
        if self.back.is_some_and(|b| b.contains(p)) {
            Some(Grip::Back)
        } else if let Some(i) = self.button_at(p) {
            Some(Grip::Button(Some(i)))
        } else if p.distance(self.dpad) <= self.r * 1.15 {
            Some(Grip::Dpad(p))
        } else {
            None
        }
    }
}

/// State of the gamepad page.
#[derive(Default)]
pub(crate) struct SoftPad {
    fingers: HashMap<u64, Grip>,
    /// the state given out (the bits wanted, and those kept for [`MIN_HOLD`])
    pub state: u32,
    /// when each bit of `state` went down
    since: HashMap<u32, f64>,
    /// when the mouse last came down on the pad
    mouse_at: f64,
    /// a finger came onto a part of the pad (for a haptic tick)
    pub touched: bool,
}

impl SoftPad {
    /// Let go of everything.
    pub fn reset(&mut self) {
        self.fingers.clear();
        self.since.clear();
        self.state = 0;
    }

    /// Handle this frame's pointer events and work out the state. `ours`: a press
    /// at that point is the pad's (no window over it). Returns whether the key back
    /// to the keyboard was let go of, and whether a bit is being held only for
    /// [`MIN_HOLD`] (the caller asks for another frame to let it go).
    pub fn input(&mut self, events: &[Event], now: f64, g: &Geom, ours: impl Fn(Pos2) -> bool) -> (bool, bool) {
        let touching = events.iter().any(|e| matches!(e, Event::Touch { .. })) || self.fingers.keys().any(|&f| f != MOUSE);
        let mut back = false;
        for (finger, phase, pos) in finger_events(events, touching) {
            match phase {
                TouchPhase::Start => {
                    // a browser sends a pointer press for a finger before the touch
                    // itself: the touch takes over what that press took hold of
                    if finger != MOUSE && self.fingers.contains_key(&MOUSE) && now - self.mouse_at < TOUCH_AFTER_MOUSE {
                        let grip = self.fingers.remove(&MOUSE).unwrap();
                        self.fingers.insert(finger, grip);
                        continue;
                    }
                    if let Some(grip) = g.grip_at(pos).filter(|_| ours(pos)) {
                        if finger == MOUSE {
                            self.mouse_at = now;
                        }
                        self.fingers.insert(finger, grip);
                        self.touched = true;
                    }
                }
                TouchPhase::Move => match self.fingers.get_mut(&finger) {
                    Some(Grip::Dpad(p)) => *p = pos,
                    Some(Grip::Button(b)) => {
                        let now_on = g.button_at(pos);
                        if now_on.is_some() && now_on != *b {
                            self.touched = true;
                        }
                        *b = now_on;
                    }
                    _ => {}
                },
                TouchPhase::End | TouchPhase::Cancel => {
                    if self.fingers.remove(&finger) == Some(Grip::Back) && phase == TouchPhase::End {
                        back = true;
                    }
                }
            }
            // after every event, not once a frame: a finger that comes down and
            // up within one frame still presses its button
            self.settle(g, now);
        }
        let held = self.settle(g, now);
        (back, held)
    }

    /// The state from the fingers, keeping a bit that went down less than
    /// [`MIN_HOLD`] ago. Whether such a bit is being kept.
    fn settle(&mut self, g: &Geom, now: f64) -> bool {
        let mut want = 0;
        for grip in self.fingers.values() {
            want |= match *grip {
                Grip::Dpad(p) => g.direction(p),
                Grip::Button(Some(i)) => BUTTONS[i].0,
                _ => 0,
            };
        }
        for bit in (0..32).map(|n| 1u32 << n).filter(|b| want & b != 0 && self.state & b == 0) {
            self.since.insert(bit, now);
        }
        let kept = self.since.iter().filter(|(b, t)| want & **b == 0 && now < **t + MIN_HOLD).fold(0, |s, (b, _)| s | b);
        self.state = want | kept;
        self.since.retain(|b, _| self.state & b != 0);
        kept != 0
    }

    /// Draw the pad with `p` (clipped to the pad's room).
    pub fn draw(&self, p: &Painter, v: &Visuals, g: &Geom) {
        let plain = v.widgets.inactive.weak_bg_fill;
        let func = plain.lerp_to_gamma(v.panel_fill, 0.45);
        let down = v.selection.bg_fill;
        let text = v.widgets.inactive.text_color();

        // ---- the direction pad: a cross on a disc, the arms held lit
        p.circle_filled(g.dpad, g.r, func);
        let arm = g.r * 0.62;
        let dirs = self.state & (PAD_UP | PAD_DOWN | PAD_LEFT | PAD_RIGHT);
        let arms = [(PAD_UP, Vec2::new(0.0, -1.0)), (PAD_DOWN, Vec2::new(0.0, 1.0)), (PAD_LEFT, Vec2::new(-1.0, 0.0)), (PAD_RIGHT, Vec2::new(1.0, 0.0))];
        p.rect_filled(Rect::from_center_size(g.dpad, Vec2::new(arm, g.r * 1.8)), 4.0, plain);
        p.rect_filled(Rect::from_center_size(g.dpad, Vec2::new(g.r * 1.8, arm)), 4.0, plain);
        for (bit, dir) in arms {
            let c = g.dpad + dir * g.r * 0.5;
            if dirs & bit != 0 {
                let size = if dir.x == 0.0 { Vec2::new(arm, g.r * 0.8) } else { Vec2::new(g.r * 0.8, arm) };
                p.rect_filled(Rect::from_center_size(c, size), 4.0, down);
            }
            // a triangle pointing outwards
            let tip = g.dpad + dir * g.r * 0.78;
            let side = Vec2::new(-dir.y, dir.x) * arm * 0.22;
            let base = tip - dir * arm * 0.3;
            p.add(egui::Shape::convex_polygon(vec![tip, base + side, base - side], text.gamma_multiply(0.8), Stroke::NONE));
        }

        // ---- the buttons
        for (i, (bit, label)) in BUTTONS.iter().enumerate() {
            let r = g.buttons[i];
            let fill = if self.state & bit != 0 { down } else if i < 2 { plain } else { func };
            // each legend by the middle of its glyphs: a line box's centre puts
            // a capital above the middle of the button
            if i < 2 {
                p.circle_filled(r.center(), r.width() * 0.5, fill);
                text_centred(&p, r.center(), label, FontId::proportional(r.width() * 0.42), text);
            } else {
                p.rect_filled(r, r.height() * 0.5, fill);
                let size = (r.height() * 0.5).min(r.width() / label.len() as f32 * 1.5).clamp(7.0, 16.0);
                text_centred(&p, r.center(), label, FontId::proportional(size), text);
            }
        }

        // ---- the key back to the keyboard
        if let Some(back) = g.back {
            let held = self.fingers.values().any(|g| *g == Grip::Back);
            p.rect_filled(back, 4.0, if held { down } else { func });
            text_centred(&p, back.center(), "⌨", FontId::proportional(back.height() * 0.62), text);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn geom() -> Geom {
        Geom::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 240.0)), true)
    }

    fn touch(id: u64, phase: TouchPhase, pos: Pos2) -> Event {
        Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(id), phase, pos, force: None }
    }

    /// From a phone held upright (the keyboard's panel about 360 x 220) to a
    /// desktop window: the parts stay inside the panel and clear of each other.
    #[test]
    fn the_parts_never_overlap() {
        for w in (300..=1600).step_by(20) {
            for h in (120..=420).step_by(20) {
                if (w as f32) < h as f32 * 1.2 {
                    continue; // the panel is always wider than tall
                }
                let rect = Rect::from_min_size(Pos2::ZERO, Vec2::new(w as f32, h as f32));
                let g = Geom::new(rect, true);
                assert!(Geom::new(rect, false).back.is_none());
                let back = g.back.unwrap();
                let at = format!("{}x{}", w, h);
                let circle = |i: usize| (g.buttons[i].center(), g.buttons[i].width() * 0.5);
                let (a, b) = (circle(0), circle(1));
                let rects = [g.buttons[2], g.buttons[3], back];
                // inside the panel
                for (c, r) in [(g.dpad, g.r), a, b] {
                    assert!(rect.expand(0.5).contains_rect(Rect::from_center_size(c, Vec2::splat(r * 2.0))), "{}: a round part sticks out", at);
                }
                for r in rects {
                    assert!(rect.expand(0.5).contains_rect(r), "{}: a key sticks out", at);
                }
                // clear of each other
                let apart = |(c1, r1): (Pos2, f32), (c2, r2): (Pos2, f32)| c1.distance(c2) > r1 + r2;
                assert!(apart((g.dpad, g.r), a) && apart((g.dpad, g.r), b) && apart(a, b), "{}: round parts touch", at);
                for r in rects {
                    for (c, rad) in [(g.dpad, g.r), a, b] {
                        assert!(r.distance_to_pos(c) > rad, "{}: a key runs into a round part", at);
                    }
                }
                assert!(!g.buttons[2].intersects(g.buttons[3]) && !g.buttons[2].intersects(back) && !g.buttons[3].intersects(back), "{}: keys overlap", at);
            }
        }
    }

    /// The pad split on each side of the screen (each half from a phone's to a
    /// desktop window's): the parts stay in their halves and clear of each other.
    #[test]
    fn the_split_parts_never_overlap() {
        for w in (100..=420).step_by(20) {
            for h in (140..=900).step_by(20) {
                let left = Rect::from_min_size(Pos2::ZERO, Vec2::new(w as f32, h as f32));
                let right = Rect::from_min_size(Pos2::new(1000.0, 0.0), Vec2::new(w as f32, h as f32));
                let g = Geom::split(left, right, true);
                let at = format!("{}x{}", w, h);
                let back = g.back.unwrap();
                let circle = |i: usize| (g.buttons[i].center(), g.buttons[i].width() * 0.5);
                let (a, b) = (circle(0), circle(1));
                let rects = [g.buttons[2], g.buttons[3], back];
                let inside = |rect: Rect, c: Pos2, r: f32| rect.expand(0.5).contains_rect(Rect::from_center_size(c, Vec2::splat(r * 2.0)));
                assert!(inside(left, g.dpad, g.r), "{}: the direction pad sticks out", at);
                assert!(inside(right, a.0, a.1) && inside(right, b.0, b.1), "{}: a button sticks out", at);
                for r in rects {
                    assert!(right.expand(0.5).contains_rect(r), "{}: a key sticks out", at);
                    for (c, rad) in [a, b] {
                        assert!(r.distance_to_pos(c) > rad, "{}: a key runs into a button", at);
                    }
                }
                assert!(a.0.distance(b.0) > a.1 + b.1, "{}: A and B touch", at);
                assert!(!g.buttons[2].intersects(g.buttons[3]) && !g.buttons[2].intersects(back) && !g.buttons[3].intersects(back), "{}: keys overlap", at);
            }
        }
    }

    #[test]
    fn the_direction_follows_the_thumb_with_narrow_diagonals() {
        let g = geom();
        let at = |dx: f32, dy: f32| g.direction(g.dpad + Vec2::new(dx, dy) * g.r * 0.8);
        assert_eq!(at(0.0, -1.0), PAD_UP);
        assert_eq!(at(1.0, 0.0), PAD_RIGHT);
        assert_eq!(at(1.0, 1.0), PAD_RIGHT | PAD_DOWN, "45°: diagonal");
        // 20° off the axis is still straight; 40° is a diagonal
        let deg = |a: f32| at(a.to_radians().cos(), -a.to_radians().sin());
        assert_eq!(deg(20.0), PAD_RIGHT);
        assert_eq!(deg(40.0), PAD_RIGHT | PAD_UP);
        assert_eq!(deg(160.0), PAD_LEFT);
        // the middle is no direction
        assert_eq!(g.direction(g.dpad + Vec2::new(g.r * 0.1, 0.0)), 0);
    }

    #[test]
    fn a_thumb_and_two_fingers_hold_everything_at_once() {
        let g = geom();
        let mut s = SoftPad::default();
        let ours = |_| true;
        let a = g.buttons[0].center();
        let b = g.buttons[1].center();
        let right = g.dpad + Vec2::new(g.r * 0.7, 0.0);
        s.input(&[touch(1, TouchPhase::Start, right), touch(2, TouchPhase::Start, a), touch(3, TouchPhase::Start, b)], 0.0, &g, ours);
        assert_eq!(s.state, PAD_RIGHT | PAD_B0 | (PAD_B0 << 1));
        // the thumb slides up, off the pad itself: it still steers
        s.input(&[touch(1, TouchPhase::Move, g.dpad + Vec2::new(0.0, -g.r * 2.0))], 0.1, &g, ours);
        assert_eq!(s.state & (PAD_UP | PAD_RIGHT), PAD_UP);
        // B's finger rolls onto A: only A
        s.input(&[touch(3, TouchPhase::Move, a)], 0.2, &g, ours);
        assert_eq!(s.state & (PAD_B0 | PAD_B0 << 1), PAD_B0);
        // everything up
        let ends = [touch(1, TouchPhase::End, a), touch(2, TouchPhase::End, a), touch(3, TouchPhase::End, a)];
        s.input(&ends, 0.3, &g, ours);
        assert_eq!(s.state, 0);
    }

    #[test]
    fn a_quick_tap_is_held_long_enough_to_be_seen() {
        let g = geom();
        let mut s = SoftPad::default();
        let a = g.buttons[0].center();
        s.input(&[touch(1, TouchPhase::Start, a), touch(1, TouchPhase::End, a)], 1.0, &g, |_| true);
        assert_eq!(s.state, PAD_B0, "a tap within one frame still presses A");
        let (_, held) = s.input(&[], 1.0 + MIN_HOLD / 2.0, &g, |_| true);
        assert!(held && s.state == PAD_B0);
        s.input(&[], 1.0 + MIN_HOLD, &g, |_| true);
        assert_eq!(s.state, 0);
    }

    #[test]
    fn the_back_key_is_let_go_of_to_leave() {
        let g = geom();
        let mut s = SoftPad::default();
        let c = g.back.unwrap().center();
        let (back, _) = s.input(&[touch(1, TouchPhase::Start, c)], 0.0, &g, |_| true);
        assert!(!back, "not while it is held");
        let (back, _) = s.input(&[touch(1, TouchPhase::End, c)], 0.1, &g, |_| true);
        assert!(back);
        // nowhere near anything: nothing happens
        s.input(&[touch(2, TouchPhase::Start, Pos2::new(400.0, 120.0))], 0.2, &g, |_| true);
        assert!(s.fingers.is_empty() && s.state == 0);
        // the pad alone has no way back: its place is nothing
        let alone = Geom::new(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 240.0)), false);
        let (back, _) = s.input(&[touch(3, TouchPhase::Start, c), touch(3, TouchPhase::End, c)], 0.3, &alone, |_| true);
        assert!(!back && s.state == 0);
    }
}
