//! The touch-friendly parts of the user interface, shared by the desktop and web
//! front ends: a toolbar of large icon buttons, each opening a panel of large
//! buttons under it (sized for a finger on a 3.5" 640x480 screen or a phone).
//!
//! The front ends keep their own panel pages and actions; this crate draws the
//! pieces and places the panel.

use egui::{Context, Rect, Response, Ui};

mod debugger;
mod keyboard;
mod mouse;
mod pad;
pub use debugger::{stop_reason_text, DebugCmd, Debugger};
pub use keyboard::{fitting, placement, KbdPlace, Placement, SoftKeyboard, MARGIN as KBD_MARGIN};
pub use mouse::{MouseClick, MouseClicks};

/// Shown under the version in the About dialogs.
pub const COPYRIGHT: &str = "Copyright © 2026 wildtree with Claude Code";

const LICENSE: &str = include_str!("../../../LICENSE");
/// Made by tools/make_notices.py.
const NOTICES: &str = include_str!("../../../THIRD-PARTY-NOTICES.txt");

/// The license texts, folded up, for the About dialogs: emu's own, and those of the parts
/// by others, which have to go wherever the program goes.
pub fn licenses(ui: &mut Ui, ja: bool) {
    static LINES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    ui.label(if ja { "MIT ライセンスです (ROM・ディスク・テープのイメージは含みません)。" } else { "Under the MIT License (ROM, disk and tape images are not part of it)." });
    let title = if ja { "ライセンスと第三者の表示" } else { "License and third-party notices" };
    egui::CollapsingHeader::new(title).id_salt("licenses").show(ui, |ui| {
        let lines = LINES.get_or_init(|| LICENSE.lines().chain(["", ""]).chain(NOTICES.lines()).collect());
        let font = egui::FontId::monospace(11.0);
        let h = ui.fonts(|f| f.row_height(&font));
        // only the rows in view are laid out: there are thousands
        egui::ScrollArea::both().id_salt("license_text").max_height(260.0).auto_shrink([false, true]).show_rows(ui, h, lines.len(), |ui, rows| {
            for l in &lines[rows] {
                ui.add(egui::Label::new(egui::RichText::new(*l).font(font.clone())).extend());
            }
        });
    });
}

/// Height of the toolbar buttons (points).
pub const TOOL_H: f32 = 52.0;
/// Height of a button in a panel.
pub const ROW_H: f32 = 44.0;
/// Widest a panel gets.
pub const PANEL_W: f32 = 380.0;

/// Width of each of `n` toolbar buttons sharing `avail` points (a phone held
/// upright gives them about 45 points each: still a finger's width).
pub fn tool_width(avail: f32, n: usize) -> f32 {
    let n = n.max(1) as f32;
    ((avail - 4.0 * (n - 1.0)) / n).clamp(40.0, 96.0)
}

/// The label size at which every toolbar label fits a button `w` points wide:
/// smaller on narrow buttons, `None` when only the icons fit. Decided for the
/// whole bar, so the buttons look alike.
pub fn label_size(ui: &Ui, w: f32, labels: &[&str]) -> Option<f32> {
    [12.5, 10.5].into_iter().find(|&size| {
        labels.iter().all(|l| ui.painter().layout_no_wrap(l.to_string(), egui::FontId::proportional(size), egui::Color32::WHITE).size().x <= w - 4.0)
    })
}

/// A toolbar button: an icon above a short label (in `size`, from
/// [`label_size`]), both centred; without a size the icon stands alone, larger,
/// with the label as a tooltip.
/// `sel`: chosen in the keyboard menu (outlined, as a focused button is).
pub fn tool_button(ui: &mut Ui, w: f32, icon: &str, label: &str, size: Option<f32>, on: bool, sel: bool) -> Response {
    // not in the keyboard's focus order: the toolbar has its Alt shortcuts, and
    // Tab / the arrow keys stay within the open panel
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, TOOL_H), egui::Sense::CLICK);
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact_selectable(&resp, on);
        let r = rect.expand(v.expansion);
        ui.painter().rect(r, v.corner_radius, v.weak_bg_fill, v.bg_stroke, egui::StrokeKind::Inside);
        if sel {
            ui.painter().rect_stroke(r, v.corner_radius, egui::Stroke::new(2.0_f32, ui.visuals().strong_text_color()), egui::StrokeKind::Inside);
        }
        let p = ui.painter();
        let color = v.text_color();
        match size {
            Some(size) => {
                p.text(egui::pos2(r.center().x, r.top() + TOOL_H * 0.36), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(22.0), color);
                p.text(egui::pos2(r.center().x, r.bottom() - 10.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(size), color);
            }
            None => {
                p.text(r.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(26.0), color);
            }
        }
    }
    if size.is_none() { resp.on_hover_text(label) } else { resp }
}

/// The sound switch at the start of the status bar: 🔊, or a red 🔇 while
/// muted. `tip` names what a click does. (Never in the keyboard's focus order: a
/// Tab for the machine would end there, and every key after it.)
pub fn mute_button(ui: &mut Ui, muted: bool, tip: &str) -> Response {
    let icon = if muted { "🔇" } else { "🔊" };
    let mut text = egui::RichText::new(icon).size(16.0);
    if muted {
        text = text.color(egui::Color32::from_rgb(255, 110, 90));
    }
    ui.add(egui::Button::new(text).frame(false).min_size(egui::vec2(28.0, 0.0)).sense(egui::Sense::CLICK)).on_hover_text(tip)
}

/// What a panel row shows at its right edge.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mark {
    None,
    /// ▶: the row opens a page
    Sub,
    /// ✔ when true: the current choice, or a setting that is on
    Check(bool),
}

/// Draw `text` with the middle of its glyphs (not of its line box, which
/// leaves room below for descenders) at `at`: a capital or a symbol then sits in
/// the middle of whatever it labels.
pub fn text_centred(p: &egui::Painter, at: egui::Pos2, text: &str, font: egui::FontId, color: egui::Color32) {
    let g = p.layout_no_wrap(text.to_string(), font, color);
    let b = g.mesh_bounds;
    let pos = if b.is_finite() && b.width() > 0.0 { at - b.center().to_vec2() } else { at - g.size() / 2.0 };
    p.galley(pos, g, color);
}

/// A full-width panel row. The label is centred in the row whatever is beside
/// it: the icon sits in a column of its own at the left, the mark in one at the
/// right, so the labels of every row line up on the same centre and the icons
/// and marks in their columns. A label too long for the room left is cut with …
pub fn row(ui: &mut Ui, icon: &str, text: &str, mark: Mark) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::click());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), text));
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact(&resp);
        let p = ui.painter();
        let r = rect.expand(v.expansion);
        p.rect(r, v.corner_radius, v.weak_bg_fill, v.bg_stroke, egui::StrokeKind::Inside);
        let color = v.text_color();
        // the side columns: square, as wide as the row is high
        let side = ROW_H;
        if !icon.is_empty() {
            text_centred(p, egui::pos2(r.left() + side * 0.5, r.center().y), icon, egui::FontId::proportional(23.0), color);
        }
        let mark = match mark {
            Mark::Sub => "▶",
            Mark::Check(true) => "✔",
            _ => "",
        };
        if !mark.is_empty() {
            text_centred(p, egui::pos2(r.right() - side * 0.5, r.center().y), mark, egui::FontId::proportional(15.0), color);
        }
        let mut job = egui::text::LayoutJob::single_section(text.to_string(), egui::TextFormat::simple(egui::FontId::proportional(16.0), color));
        job.wrap = egui::text::TextWrapping { max_width: (r.width() - 2.0 * side).max(16.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
        let g = p.layout_job(job);
        p.galley(r.center() - g.size() / 2.0, g, color);
    }
    resp
}

/// A panel row that does something.
pub fn item(ui: &mut Ui, icon: &str, text: &str) -> Response {
    row(ui, icon, text, Mark::None)
}

/// A panel row that opens a page (▶).
pub fn sub(ui: &mut Ui, icon: &str, text: &str) -> Response {
    row(ui, icon, text, Mark::Sub)
}

/// What was chosen in [`reset_row`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ResetRow {
    Reset,
    /// open the page of the keys to hold ([`boot_key_rows`])
    Keys,
}

/// The row of the system menu that resets the machine. Where the machine has boot
/// keys, its right half opens the page to choose one: no row more for them.
pub fn reset_row(ui: &mut Ui, m: Option<&emu_core::Machine>, ja: bool) -> Option<ResetRow> {
    let reset = if ja { "リセット" } else { "Reset" };
    if m.is_none_or(|m| m.boot_keys().is_empty()) {
        return item(ui, "🔄", reset).clicked().then_some(ResetRow::Reset);
    }
    let mut hit = None;
    ui.columns(2, |c| {
        if item(&mut c[0], "🔄", reset).clicked() {
            hit = Some(ResetRow::Reset);
        }
        if sub(&mut c[1], "⌨", if ja { "押しながら" } else { "Holding" }).clicked() {
            hit = Some(ResetRow::Keys);
        }
    });
    hit
}

/// The machine's boot keys, a row each: the one chosen, to reset the machine with.
pub fn boot_key_rows(ui: &mut Ui, m: &emu_core::Machine, ja: bool) -> Option<usize> {
    let mut hit = None;
    for (i, b) in m.boot_keys().iter().enumerate() {
        if item(ui, "🔄", &text_of(ja, &b.label_ja, &b.label)).clicked() {
            hit = Some(i);
        }
    }
    hit
}

/// What was chosen in [`switch_rows`].
#[derive(Clone, PartialEq, Debug)]
pub enum SwitchRow {
    /// open the page of a group of switches
    Group(String),
    /// open the page with this switch's choices
    Choice(String),
    /// edit the bits of a switch without named choices
    Bits(String),
}

fn text_of(ja: bool, label_ja: &str, label: &str) -> String {
    if ja && !label_ja.is_empty() { label_ja } else { label }.to_string()
}

/// The machine's switches with their settings, a row each: those on the page of
/// `group`, or (`None`) those of the settings menu itself, followed by a row for each
/// group with a page.
pub fn switch_rows(ui: &mut Ui, m: &emu_core::Machine, group: Option<&str>, ja: bool) -> Option<SwitchRow> {
    let mut hit = None;
    let mut any_reset = false;
    for sw in m.switches() {
        let page = m.switch_groups().iter().find(|g| g.name == sw.group);
        if page.map(|g| g.name.as_str()) != group {
            continue;
        }
        let cur = m.switch_value(&sw.name).unwrap_or(0);
        let mut label = text_of(ja, &sw.label_ja, &sw.label);
        if sw.reset {
            any_reset = true;
            label.push_str(" ※");
        }
        if sw.choices.is_empty() {
            if item(ui, "⚙", &format!("{} = {:#04X}…", label, cur)).clicked() {
                hit = Some(SwitchRow::Bits(sw.name.clone()));
            }
        } else {
            let now = match sw.choices.iter().position(|c| c.1 == cur) {
                Some(k) => text_of(ja, sw.choices_ja.get(k).map_or("", |s| s), &sw.choices[k].0),
                None => cur.to_string(),
            };
            if sub(ui, "⚙", &format!("{}: {}", label, now)).clicked() {
                hit = Some(SwitchRow::Choice(sw.name.clone()));
            }
        }
    }
    if group.is_none() {
        for g in m.switch_groups() {
            if sub(ui, "⚙", &text_of(ja, &g.label_ja, &g.label)).clicked() {
                hit = Some(SwitchRow::Group(g.name.clone()));
            }
        }
    }
    if any_reset {
        ui.small(if ja { "※ 変更するとリセットされます" } else { "※ changing resets the machine" });
    }
    hit
}

/// A panel row for a choice or an on/off setting, ✔ when it is the current one
/// (or on).
pub fn pick_icon(ui: &mut Ui, icon: &str, on: bool, text: &str) -> Response {
    row(ui, icon, text, Mark::Check(on))
}

/// A panel row without an icon. Text ending in "▶" opens a page: the mark goes
/// to its column.
pub fn big(ui: &mut Ui, text: impl Into<String>) -> Response {
    let text = text.into();
    match text.strip_suffix('▶') {
        Some(t) => row(ui, "", t.trim_end(), Mark::Sub),
        None => row(ui, "", &text, Mark::None),
    }
}

/// A choice in a panel, marked when it is the current one.
pub fn pick(ui: &mut Ui, on: bool, text: &str) -> Response {
    row(ui, "", text, Mark::Check(on))
}

/// The icon for a kind of media.
pub fn media_icon(kind: emu_core::MediaKind) -> &'static str {
    match kind {
        emu_core::MediaKind::Floppy => "💾",
        emu_core::MediaKind::Tape => "📼",
        emu_core::MediaKind::QuickDisk => "💿",
        emu_core::MediaKind::HardDisk => "🖴",
        emu_core::MediaKind::Other => "🔌",
    }
}

/// A row of equal buttons (e.g. tape controls, sizes); returns the index tapped.
pub fn button_row(ui: &mut Ui, items: &[(&str, bool)], text_size: f32) -> Option<usize> {
    let mut hit = None;
    ui.columns(items.len().max(1), |c| {
        for (i, (label, on)) in items.iter().enumerate() {
            let w = c[i].available_width();
            if c[i].add_sized([w, ROW_H], egui::Button::new(egui::RichText::new(*label).size(text_size)).selected(*on)).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

/// The first row of a page: a "back" button (when `back` names it) and the page's
/// name, side by side to save height. True when "back" was tapped.
pub fn header(ui: &mut Ui, back: Option<&str>, title: &str) -> bool {
    let mut tapped = false;
    ui.horizontal(|ui| {
        ui.set_min_height(ROW_H);
        if let Some(b) = back {
            if ui.add_sized([104.0, ROW_H], egui::Button::new(egui::RichText::new(format!("◀ {}", b)).size(16.0))).clicked() {
                tapped = true;
            }
            ui.add_space(4.0);
        }
        ui.add(egui::Label::new(egui::RichText::new(title).size(17.0).strong()).truncate());
    });
    tapped
}

/// The menu key (beside the right Ctrl): see [`is_menu_key`].
pub const MENU_KEY: &str = "ContextMenu";

/// A bar across the top (`top`) or bottom of the window. Normally a panel that
/// takes its room from the screen; with `over` it is drawn on top of the screen
/// instead (the bars called up in the full screen without bars), so the screen
/// keeps its size.
pub fn bar<R>(ctx: &Context, id: &'static str, top: bool, over: bool, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    if !over {
        let panel = if top { egui::TopBottomPanel::top(id) } else { egui::TopBottomPanel::bottom(id) };
        return panel.show(ctx, add);
    }
    let frame = egui::Frame::side_top_panel(&ctx.style());
    let m = frame.total_margin();
    let w = ctx.screen_rect().width() - m.left - m.right;
    let anchor = if top { egui::Align2::LEFT_TOP } else { egui::Align2::LEFT_BOTTOM };
    egui::Area::new(egui::Id::new(("bar", id))).order(egui::Order::Middle).movable(false).sense(egui::Sense::CLICK).anchor(anchor, egui::Vec2::ZERO).show(ctx, |ui| {
        frame
            .show(ui, |ui| {
                ui.set_width(w);
                add(ui)
            })
            .inner
    })
}

/// A short message near the bottom of the screen, for when the status bar
/// (where messages normally go) is hidden.
pub fn toast(ctx: &Context, msg: &str) {
    egui::Area::new(egui::Id::new("toast")).order(egui::Order::Foreground).interactable(false).anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -24.0)).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.label(msg);
        });
    });
}

/// The number of toolbar buttons (System, Media, Settings, View, Keys, Pause,
/// Full, Help), which the keyboard menu steps through.
pub const TOOLS: usize = 8;

/// The key that starts (and ends) working the menu from the keyboard: the menu
/// key, or Ctrl+F10 for keyboards without one (F10 is the usual key for a menu
/// bar; with Ctrl it stays clear of the PC-88's f10). No machine uses these, and
/// Ctrl alone does nothing on any of them, so it may reach the machine.
pub fn is_menu_key(code: &str, key: &str, ctrl: bool) -> bool {
    // (by its key too: some browsers give the menu key no code)
    code == MENU_KEY || key == MENU_KEY || (ctrl && code == "F10")
}

/// A key while the keyboard menu has a toolbar button selected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolKey {
    /// to the button on the left (-1) or right (+1), round the ends
    Move(isize),
    /// open its panel, or do what the button does
    Activate,
    /// open its panel (nothing on the buttons without one)
    Open,
    /// leave the menu
    Leave,
}

pub fn tool_key(code: &str) -> Option<ToolKey> {
    Some(match code {
        "ArrowLeft" => ToolKey::Move(-1),
        "ArrowRight" => ToolKey::Move(1),
        "Enter" | "NumpadEnter" | "Space" => ToolKey::Activate,
        "ArrowDown" => ToolKey::Open,
        "Escape" => ToolKey::Leave,
        _ => return None,
    })
}

/// In the full screen without bars: the mouse resting at the top or bottom edge
/// of the window calls the bars up, and they stay while it is over them (or while
/// a panel is open).
#[derive(Default)]
pub struct EdgeHover {
    since: Option<f64>,
    shown: bool,
    /// where the bars (and the panel) were drawn last
    rects: Vec<Rect>,
}

impl EdgeHover {
    /// How near the edge (points) and how long (seconds) the mouse rests.
    const EDGE: f32 = 3.0;
    const DWELL: f64 = 0.5;

    /// Whether the bars are up this frame. `active`: the bars are hidden;
    /// `keep`: a panel is open.
    pub fn update(&mut self, ctx: &Context, active: bool, keep: bool) -> bool {
        if !active {
            *self = Self::default();
            return false;
        }
        let (pos, down, now) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.any_down(), i.time));
        if self.shown {
            let over = pos.is_some_and(|p| self.rects.iter().any(|r| r.contains(p)));
            if !over && !keep {
                self.shown = false;
            }
        } else {
            let screen = ctx.screen_rect();
            // a finger on a touch screen holds the button down: only a resting mouse counts
            let at_edge = !down && pos.is_some_and(|p| p.y <= screen.top() + Self::EDGE || p.y >= screen.bottom() - Self::EDGE);
            if !at_edge {
                self.since = None;
            } else {
                let t = *self.since.get_or_insert(now);
                if now - t >= Self::DWELL {
                    self.shown = true;
                    self.since = None;
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(Self::DWELL - (now - t)));
                }
            }
        }
        self.shown
    }

    /// Where the bars and the panel were drawn this frame (none when hidden).
    pub fn set_rects(&mut self, rects: Vec<Rect>) {
        self.rects = rects;
    }
}

/// The keyboard's focus is on something other than a button: the drag of a
/// panel's scroll area, which takes the focus first. Another Tab moves it on.
pub fn focus_off_button(ctx: &Context) -> bool {
    ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)).is_some_and(|r| !r.sense.senses_click())
}

/// While the machine has the keyboard, Tab is the machine's: call this on the
/// frame's events before egui sees them. With nothing in focus egui would give the
/// focus to the first widget it finds (one of the debug window's, say), which
/// takes every later key away from the machine. A widget already in focus (a text
/// field) keeps its Tab.
pub fn keep_tab_from_widgets(ctx: &Context, events: &mut Vec<egui::Event>) {
    if ctx.memory(|m| m.focused()).is_none() {
        events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Tab, .. }));
    }
}

/// What [`show_panel`] reports.
pub struct Shown {
    /// where the panel was drawn
    pub rect: Rect,
    /// a tap (or click) landed outside both the panel and the toolbar: close it
    pub tapped_outside: bool,
}

/// Show a panel under the toolbar (`bar`), starting at `x` (the left of the
/// button that opened it) and kept on screen. `page` names the page shown: each
/// page lays itself out afresh, so it never keeps the size of the one before,
/// and it takes the whole height below the toolbar when its contents need it
/// (scrolling, with a bar always drawn, when even that is not enough).
pub fn show_panel(ctx: &Context, bar: Rect, x: f32, page: &str, contents: impl FnOnce(&mut Ui)) -> Shown {
    let screen = ctx.screen_rect();
    let w = (screen.width() - 16.0).min(PANEL_W);
    let top = bar.bottom() + 4.0;
    // may cover the status bar, to show as much as fits
    let max_h = (screen.bottom() - top - 8.0).max(120.0);
    let x = x.min(screen.right() - w - 8.0).max(screen.left() + 8.0);
    // an area starts at a default size (600x400) and then keeps the size it had,
    // so it is told the room it really has, every frame (an interactable area
    // senses clicks, and by default takes the keyboard's focus too: the focus
    // belongs to the panel's buttons)
    let area = egui::Area::new(egui::Id::new(("panel", page))).order(egui::Order::Foreground).sense(egui::Sense::CLICK).fixed_pos(egui::pos2(x, top)).default_size([w, max_h]).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_width(w);
            ui.set_max_height(max_h - 16.0);
            // a bar that is always drawn shows a finger there is more below
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::vertical().id_salt(("panel", page)).max_height(max_h - 32.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                contents(ui);
            });
        });
    });
    let rect = area.response.rect;
    let tapped_outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p) && !bar.contains(p)));
    Shown { rect, tapped_outside }
}

/// Apply the interface size (1.0, 1.25, 1.5) chosen by the user.
pub fn apply_zoom(ctx: &Context, zoom: f32) {
    if (ctx.zoom_factor() - zoom).abs() > 0.001 {
        ctx.set_zoom_factor(zoom);
    }
}

/// The interface sizes offered, with Japanese and English names.
pub const ZOOMS: [(f32, &str, &str); 3] = [(1.0, "標準", "Normal"), (1.25, "大きめ", "Large"), (1.5, "特大", "Huge")];

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{vec2, Event, Modifiers, PointerButton, Pos2};

    fn texts(s: &egui::Shape, clip: Rect, out: &mut Vec<(Pos2, String)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, clip, out)),
            egui::Shape::Text(t) if clip.intersects(s.visual_bounding_rect()) => out.push((t.pos, t.galley.text().to_string())),
            _ => {}
        }
    }

    /// The license texts unfold in an About window, and the wheel goes through them.
    #[test]
    fn license_texts_unfold_and_scroll() {
        let ctx = Context::default();
        let mut time = 0.0;
        let mut frame = |events: Vec<Event>| -> Vec<(Pos2, String)> {
            time += 1.0 / 60.0;
            let raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1024.0, 768.0))), time: Some(time), events, ..Default::default() };
            let out = ctx.run(raw, |ctx| {
                egui::Window::new("About").collapsible(false).max_height(700.0).constrain(true).show(ctx, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        ui.label(COPYRIGHT);
                        licenses(ui, false);
                        ui.label("the end");
                    });
                });
            });
            let mut v = vec![];
            out.shapes.iter().for_each(|s| texts(&s.shape, s.clip_rect, &mut v));
            v
        };
        let find = |v: &[(Pos2, String)], s: &str| v.iter().find(|(_, t)| t.starts_with(s)).map(|(p, _)| *p);
        (0..3).for_each(|_| drop(frame(vec![])));
        let v = frame(vec![]);
        assert!(find(&v, "MIT License").is_none());
        let at = find(&v, "License and").unwrap() + vec2(20.0, 5.0);
        let button = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        frame(vec![Event::PointerMoved(at)]);
        frame(vec![button(true)]);
        frame(vec![button(false)]);
        (0..60).for_each(|_| drop(frame(vec![])));
        let v = frame(vec![]);
        let top = find(&v, "MIT License").expect("unfolded");
        assert!(find(&v, "the end").unwrap().y > top.y + 150.0);
        // a part of the text only
        assert!(v.len() < 60, "{} texts", v.len());
        frame(vec![Event::PointerMoved(top + vec2(60.0, 80.0))]);
        frame(vec![Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: vec2(0.0, -900.0), modifiers: Modifiers::NONE }]);
        (0..60).for_each(|_| drop(frame(vec![])));
        let v = frame(vec![]);
        assert!(find(&v, "MIT License").is_none(), "not scrolled: {:?}", v);
        assert!(v.iter().any(|(_, t)| NOTICES.contains(t.as_str()) && t.len() > 60), "{:?}", v);
    }
}
