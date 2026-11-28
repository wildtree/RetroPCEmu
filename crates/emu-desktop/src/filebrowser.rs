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
                        || Path::new(&name)
                            .extension()
                            .is_some_and(|x| self.exts.contains(&x.to_string_lossy().to_lowercase()));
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
        // Fit the dialog into the window: only the file list shrinks (and scrolls),
        // so the file name and the Open/Cancel buttons always stay reachable.
        let screen = ctx.screen_rect();
        let max_h = (screen.height() - 16.0).max(120.0);
        let row = ctx.style().spacing.interact_size.y + ctx.style().spacing.item_spacing.y;
        // title bar, path row, filter line, two separators, name row, button row, margins
        let fixed = 6.0 * row + 48.0;
        let list_h = (max_h - fixed).clamp(row * 2.0, 280.0);
        egui::Window::new(&self.title)
            .open(&mut open)
            .collapsible(false)
            .default_width(520.0_f32.min(screen.width() - 16.0))
            .max_height(max_h)
            .constrain(true)
            .pivot(egui::Align2::CENTER_CENTER)
            .default_pos(screen.center())
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button(labels.up).clicked() {
                        if let Some(p) = self.dir.parent() {
                            self.dir = p.to_path_buf();
                            self.refresh();
                        }
                    }
                    // one line: a long path must not push the buttons down
                    ui.add(egui::Label::new(self.dir.to_string_lossy()).truncate());
                });
                if !self.exts.is_empty() {
                    ui.small(format!("*.{}", self.exts.join(", *.")));
                }
                ui.separator();
                let mut go: Option<PathBuf> = None;
                egui::ScrollArea::vertical().max_height(list_h).show(ui, |ui| {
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

#[cfg(test)]
mod tests {
    use super::*;

    const LABELS: BrowserLabels = BrowserLabels { up: "Up", file_name: "File name", open: "Open", save: "Save", cancel: "Cancel" };

    /// Where a text is drawn and the clip rectangle it is drawn with.
    fn find_text(shapes: &[egui::epaint::ClippedShape], want: &str) -> Option<(egui::Rect, egui::Rect)> {
        fn walk(s: &egui::Shape, clip: egui::Rect, want: &str) -> Option<(egui::Rect, egui::Rect)> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == want => Some((t.galley.rect.translate(t.pos.to_vec2()), clip)),
                egui::Shape::Vec(v) => v.iter().find_map(|x| walk(x, clip, want)),
                _ => None,
            }
        }
        shapes.iter().find_map(|c| walk(&c.shape, c.clip_rect, want))
    }

    #[test]
    fn buttons_stay_on_screen_in_short_windows() {
        let dir = std::env::temp_dir().join(format!("emu-fb-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..60 {
            std::fs::write(dir.join(format!("disk{:02}.d88", i)), b"").unwrap();
        }
        for (w, h) in [(640.0, 340.0), (800.0, 480.0), (480.0, 272.0), (1280.0, 900.0)] {
            let ctx = egui::Context::default();
            let mut fb = FileBrowser::default();
            fb.start("Drive 1 — Open", Some(&dir), &["d88".to_string()], false, "");
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w, h));
            let mut out = None;
            // a few frames: windows settle their size after the first one
            for _ in 0..4 {
                let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                out = Some(ctx.run(input, |ctx| {
                    fb.show(ctx, &LABELS);
                }));
            }
            let out = out.unwrap();
            for label in ["Cancel", "Open", "File name"] {
                let (r, clip) = find_text(&out.shapes, label).unwrap_or_else(|| panic!("{} not drawn at {}x{}", label, w, h));
                assert!(screen.contains_rect(r), "{} off screen at {}x{}: {:?}", label, w, h, r);
                assert!(clip.contains_rect(r), "{} clipped at {}x{}: {:?} / {:?}", label, w, h, r, clip);
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
