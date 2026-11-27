//! Device type registry: maps the `type = "..."` string in a machine definition to a
//! factory. Device crates expose a `register(&mut Registry)` function.

use crate::build::BuildCtx;
use crate::device::Device;
use std::collections::BTreeMap;

pub type Factory = fn(&mut BuildCtx) -> Result<Box<dyn Device>, String>;

#[derive(Default)]
pub struct Registry {
    types: BTreeMap<String, (Factory, &'static str)>,
}

impl Registry {
    pub fn new() -> Registry {
        Registry::default()
    }
    pub fn add(&mut self, name: &str, desc: &'static str, f: Factory) {
        self.types.insert(name.to_string(), (f, desc));
    }
    pub fn get(&self, name: &str) -> Option<Factory> {
        self.types.get(name).map(|t| t.0)
    }
    pub fn list(&self) -> impl Iterator<Item = (&str, &str)> {
        self.types.iter().map(|(k, v)| (k.as_str(), v.1))
    }
}
