//! Handing the host's mouse over to the machine: a double click on its screen.

use egui::{Context, Pos2, Rect};

/// Two clicks this close in time and place are a double click (Windows' own time;
/// egui's 0.3 s is short for something nothing else hangs on).
const DELAY: f64 = 0.5;
const DISTANCE: f32 = 12.0;

/// What a click on the screen means for the mouse.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MouseClick {
    /// a single one: only say how the mouse is handed over
    Hint,
    /// the second of a double click: the machine takes the mouse
    Capture,
}

/// Watches the clicks on the screen of a machine with a mouse. A single click takes
/// nothing, so that a click meant for the window alone does not lose the pointer.
#[derive(Default)]
pub struct MouseClicks {
    /// the button went down on the screen
    pressed: bool,
    /// the last click on the screen
    last: Option<(f64, Pos2)>,
}

impl MouseClicks {
    /// Once a frame. `free`: the screen can take clicks (no panel is open, nothing
    /// lies over it, and the machine does not have the mouse yet).
    pub fn update(&mut self, ctx: &Context, screen: Rect, free: bool) -> Option<MouseClick> {
        ctx.input(|i| {
            let pos = i.pointer.interact_pos();
            if i.pointer.primary_pressed() {
                // (a press that closes a panel does not count, though its release
                // finds the panel gone)
                self.pressed = free && pos.is_some_and(|p| screen.contains(p));
                if !self.pressed {
                    self.last = None;
                }
            }
            if !i.pointer.primary_clicked() || !std::mem::take(&mut self.pressed) || !free {
                return None;
            }
            let pos = pos?;
            match self.last.take() {
                Some((t, p)) if i.time - t <= DELAY && p.distance(pos) <= DISTANCE => Some(MouseClick::Capture),
                _ => {
                    self.last = Some((i.time, pos));
                    Some(MouseClick::Hint)
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Event, Modifiers, PointerButton, RawInput};

    struct Rig {
        ctx: Context,
        clicks: MouseClicks,
    }

    impl Rig {
        fn new() -> Rig {
            Rig { ctx: Context::default(), clicks: MouseClicks::default() }
        }

        fn frame(&mut self, time: f64, pos: Pos2, pressed: bool, free: bool) -> Option<MouseClick> {
            let screen = Rect::from_min_size(pos2(0.0, 50.0), vec2(640.0, 400.0));
            let button = Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
            let input = RawInput { time: Some(time), events: vec![Event::PointerMoved(pos), button], ..Default::default() };
            let mut r = None;
            let _ = self.ctx.run(input, |ctx| r = self.clicks.update(ctx, screen, free));
            r
        }

        /// A click at `time`, 0.05 s long.
        fn click(&mut self, time: f64, pos: Pos2) -> Option<MouseClick> {
            assert_eq!(self.frame(time, pos, true, true), None);
            self.frame(time + 0.05, pos, false, true)
        }
    }

    const P: Pos2 = pos2(100.0, 100.0);

    #[test]
    fn a_double_click_captures_and_a_single_one_does_not() {
        let mut r = Rig::new();
        assert_eq!(r.click(1.0, P), Some(MouseClick::Hint));
        assert_eq!(r.click(1.3, P + vec2(3.0, 0.0)), Some(MouseClick::Capture));
        // the next click starts over
        assert_eq!(r.click(1.5, P), Some(MouseClick::Hint));
    }

    #[test]
    fn clicks_far_apart_do_not_capture() {
        let mut r = Rig::new();
        assert_eq!(r.click(1.0, P), Some(MouseClick::Hint));
        assert_eq!(r.click(2.0, P), Some(MouseClick::Hint), "too late");
        assert_eq!(r.click(2.2, P + vec2(200.0, 0.0)), Some(MouseClick::Hint), "elsewhere");
    }

    #[test]
    fn clicks_off_the_screen_or_that_close_a_panel_do_not_count() {
        let mut r = Rig::new();
        assert_eq!(r.click(1.0, pos2(100.0, 45.0)), None, "the toolbar");
        assert_eq!(r.click(1.2, pos2(100.0, 52.0)), Some(MouseClick::Hint));
        // the press closes a panel; its release finds the screen free
        assert_eq!(r.frame(5.0, P, true, false), None);
        assert_eq!(r.frame(5.05, P, false, true), None);
        assert_eq!(r.click(5.2, P), Some(MouseClick::Hint));
    }
}
