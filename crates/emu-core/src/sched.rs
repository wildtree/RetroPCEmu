//! Event scheduler. Events are keyed by (device, tag): scheduling the same key again
//! replaces the pending event, which matches how chip timers behave.

use crate::time::Time;

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub time: Time,
    pub dev: u32,
    pub tag: u32,
}

#[derive(Default)]
pub struct Scheduler {
    events: Vec<Event>,
}

impl Scheduler {
    pub fn schedule(&mut self, dev: u32, tag: u32, time: Time) {
        if let Some(e) = self.events.iter_mut().find(|e| e.dev == dev && e.tag == tag) {
            e.time = time;
        } else {
            self.events.push(Event { time, dev, tag });
        }
    }

    pub fn cancel(&mut self, dev: u32, tag: u32) {
        self.events.retain(|e| !(e.dev == dev && e.tag == tag));
    }

    pub fn pending(&self, dev: u32, tag: u32) -> Option<Time> {
        self.events.iter().find(|e| e.dev == dev && e.tag == tag).map(|e| e.time)
    }

    /// Every pending event (for snapshots).
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn next_time(&self) -> Time {
        self.events.iter().map(|e| e.time).min().unwrap_or(Time::MAX)
    }

    /// Remove and return the earliest event due at or before `now`.
    pub fn pop_due(&mut self, now: Time) -> Option<Event> {
        let mut best: Option<usize> = None;
        for (i, e) in self.events.iter().enumerate() {
            if e.time <= now && best.is_none_or(|b| e.time < self.events[b].time) {
                best = Some(i);
            }
        }
        best.map(|i| self.events.swap_remove(i))
    }

    pub fn clear(&mut self) {
        self.events.clear();
    }
}
