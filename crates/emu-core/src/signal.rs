//! Signals: the single wiring abstraction of the framework.
//!
//! A signal is a named `u32` value. Interrupt lines, chip-select outputs, I/O latches,
//! DIP switches, PPI ports and derived expressions are all signals. Anything that
//! depends on a signal (a device input, a derived expression, a memory map rule, a clock
//! domain) registers as a listener and is notified when the value changes.

use std::collections::HashMap;

pub type SigId = u32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Listener {
    /// Device input `input` of device `dev`.
    Device { dev: u32, input: u32 },
    /// Derived signal index.
    Derived(u32),
    /// Memory map rule in a space.
    MapRule { space: u32, rule: u32 },
    /// Space-wide wait of a memory space.
    SpaceWait(u32),
    /// Wait of an I/O space.
    IoWait(u32),
    /// Clock domain whose frequency expression depends on the signal.
    Clock(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigKind {
    Wire,
    Latch,
    Switch,
    Derived,
    Output,
}

#[derive(Default)]
pub struct Signals {
    pub values: Vec<u32>,
    pub names: Vec<String>,
    pub kinds: Vec<SigKind>,
    pub reset_values: Vec<u32>,
    pub listeners: Vec<Vec<Listener>>,
    index: HashMap<String, SigId>,
}

impl Signals {
    pub fn find(&self, name: &str) -> Option<SigId> {
        self.index.get(name).copied()
    }

    pub fn get_or_create(&mut self, name: &str) -> SigId {
        if let Some(id) = self.find(name) {
            return id;
        }
        let id = self.values.len() as SigId;
        self.values.push(0);
        self.names.push(name.to_string());
        self.kinds.push(SigKind::Wire);
        self.reset_values.push(0);
        self.listeners.push(vec![]);
        self.index.insert(name.to_string(), id);
        id
    }

    pub fn create_anon(&mut self, hint: &str) -> SigId {
        let name = format!("~{}#{}", hint, self.values.len());
        self.get_or_create(&name)
    }

    pub fn set_kind(&mut self, id: SigId, kind: SigKind) {
        self.kinds[id as usize] = kind;
    }

    pub fn set_reset(&mut self, id: SigId, v: u32) {
        self.reset_values[id as usize] = v;
        self.values[id as usize] = v;
    }

    pub fn listen(&mut self, id: SigId, l: Listener) {
        let v = &mut self.listeners[id as usize];
        if !v.contains(&l) {
            v.push(l);
        }
    }

    #[inline]
    pub fn get(&self, id: SigId) -> u32 {
        self.values[id as usize]
    }

    pub fn name(&self, id: SigId) -> &str {
        &self.names[id as usize]
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
}
