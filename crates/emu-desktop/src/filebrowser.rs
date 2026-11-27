//! A small in-window file browser (egui), used where no native file dialog is available
//! (Linux without a desktop portal, and later the web/Android frontends).

use std::path::{Path, PathBuf};

pub struct FileBrowser {
    pub open: bool,
    title: String,
    dir: PathBuf,
    entries: Vec<(String, bool)>,
    exts: Vec<String>,
    save: bool,
    name: String,
    error: Option<String>,
}

pub enum BrowserResult {
    None,
    Cancel,
    Chosen(PathBuf),
}

impl Default for FileBrowser {
    fn default() -> Self {
        FileBrowser {
            open: false,
            title: String::new(),
            dir: std::env::current_dir().unwrap_or_default(),
            entries: vec![],
            exts: vec![],
            save: false,
            name: String::new(),
            error: None,
        }
    }
}

impl FileBrowser {
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    pub fn start(&mut self, title: &str, start: Option<&Path>, exts: &[String], save: bool, default_name: &str) {
        self.open = true;
        self.title = title.to_string();
        self.exts = exts.iter().map(|e| e.to_lowercase()).collect();
        self.save = save;
        self.name = default_name.to_string();
        if let Some(d) = start.filter(|d| d.is_dir()) {
            self.dir = d.to_path_buf();
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        self.entries.clear();
        self.error = None;
        match std::fs::read_dir(&self.dir) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let name = e.file_name().to_string_lossy().to_string();
                    if name.starts_with('.') {
                        continue;
                    }
                    let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    let ok = is_dir
                        || self.exts.is_empty()
                        || Path::new(&name).extension().is_some_and(|x| self.exts.contains(&x.to_string_lossy().to_lowercase()));
                    if ok {
                        self.entries.push((name, is_dir));
                    }
                }
                self.entries.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.to_lowercase().cmp(&b.0.to_lowercase())));
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context, labels: &BrowserLabels) -> BrowserResult {
        if !self.open {
            return BrowserResult::None;
        }
        let mut result = BrowserResult::None;
        let mut open = true;
        egui::Window::new(&self.title).open(&mut open).collapsible(false).default_size([520.0, 420.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button(labels.up).clicked() {
                    if let Some(p) = self.dir.parent() {
                        self.dir = p.to_path_buf();
                        self.refresh();
                    }
                }
                ui.label(self.dir.to_string_lossy());
            });
            if !self.exts.is_empty() {
                ui.small(format!("*.{}", self.exts.join(", *.")));
            }
            ui.separator();
            let mut go: Option<PathBuf> = None;
            egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                if let Some(e) = &self.error {
                    ui.colored_label(egui::Color32::RED, e);
                }
                for (name, is_dir) in &self.entries {
                    let label = if *is_dir { format!("📁 {}", name) } else { name.clone() };
                    let r = ui.selectable_label(!*is_dir && self.name == *name, label);
                    if r.clicked() && !*is_dir {
                        self.name = name.clone();
                    }
                    if r.double_clicked() || (r.clicked() && *is_dir) {
                        go = Some(self.dir.join(name));
                    }
                }
            });
            if let Some(p) = go {
                if p.is_dir() {
                    self.dir = p;
                    self.refresh();
                } else {
                    result = BrowserResult::Chosen(p);
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.label(labels.file_name);
                ui.text_edit_singleline(&mut self.name);
            });
            ui.horizontal(|ui| {
                let ok = if self.save { labels.save } else { labels.open };
                if ui.add_enabled(!self.name.is_empty(), egui::Button::new(ok)).clicked() {
                    result = BrowserResult::Chosen(self.dir.join(&self.name));
                }
                if ui.button(labels.cancel).clicked() {
                    result = BrowserResult::Cancel;
                }
            });
        });
        if !open {
            result = BrowserResult::Cancel;
        }
        if !matches!(result, BrowserResult::None) {
            self.open = false;
        }
        result
    }
}

pub struct BrowserLabels {
    pub up: &'static str,
    pub file_name: &'static str,
    pub open: &'static str,
    pub save: &'static str,
    pub cancel: &'static str,
}
