//! The debug window: registers, disassembly, memory, watches and breakpoints.
//!
//! Showing the window switches the debugger on (`Machine::set_debug_active`),
//! which puts the processors on their single-instruction path; closing it lets
//! the machine run at full speed again.
//!
//! Nothing here knows about any particular processor. Everything comes from
//! `Machine`'s debugger API — the registers a CPU reports, its own disassembler,
//! the address space it looks at — so a machine with a sub-CPU shows a chooser at
//! the top and the rest of the window follows whichever processor is picked. The
//! devices page covers the parts that are not processors at all, including
//! sub-CPUs emulated at the protocol level rather than instruction by
//! instruction (the PC-6001's i8049, the X1's sub CPU), whose state they report
//! through `Device::debug_state`.

use egui::{Color32, RichText, Ui};
use emu_core::debug::{Bp, BpKind, StepAction, StopReason};
use emu_core::Machine;

fn t(ja: bool, j: &'static str, e: &'static str) -> &'static str {
    if ja { j } else { e }
}

/// Why the machine is stopped, in the user's language. The frontends show this
/// in their status bar as well as the debug window.
pub fn stop_reason_text(m: &Machine, ja: bool) -> String {
    match m.debug().reason.as_ref() {
        None | Some(StopReason::User) => t(ja, "停止中", "stopped").into(),
        Some(StopReason::Step) => t(ja, "ステップ", "step").into(),
        Some(StopReason::StepLimit) => t(ja, "命令が多すぎるのでステップを打ち切りました", "step gave up: too many instructions").into(),
        Some(StopReason::Breakpoint { id, kind, addr, value, .. }) => {
            let what = match value {
                Some(v) => format!("{} {:04X} = {:02X}", kind.name(), addr, v),
                None => format!("{} {:04X}", kind.name(), addr),
            };
            format!("{} {} ({})", t(ja, "ブレークポイント", "breakpoint"), id, what)
        }
    }
}

/// What the debug window wants the frontend to do (it owns the files).
#[derive(Clone, PartialEq, Debug)]
pub enum DebugCmd {
    /// Write a snapshot of the machine to a file the user chooses.
    SaveState,
    /// Load a snapshot the user chooses.
    LoadState,
    /// The machine was let go: the frontend's own pause must come off too.
    Running,
    /// Reset the machine.
    Reset,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Page {
    Disasm,
    Memory,
    Watch,
    Breakpoints,
    Devices,
}

/// One watched place in memory.
#[derive(Clone)]
struct Watch {
    space: u32,
    addr: u32,
    /// 1 or 2 bytes
    size: u32,
    note: String,
}

/// The form at the bottom of the breakpoint page.
struct BpForm {
    kind: BpKind,
    addr: String,
    len: String,
    value: String,
    pass: String,
}

impl Default for BpForm {
    fn default() -> Self {
        BpForm { kind: BpKind::Exec, addr: String::new(), len: "1".into(), value: String::new(), pass: String::new() }
    }
}

pub struct Debugger {
    /// The window is shown — and the debugger therefore on.
    pub open: bool,
    was_open: bool,
    cpu: usize,
    page: Page,
    /// the disassembly follows the program counter
    follow: bool,
    top: u32,
    rows: usize,
    goto: String,
    /// register being edited: its name and the text typed so far
    editing: Option<(String, String)>,
    mem_space: Option<u32>,
    mem_addr: u32,
    mem_goto: String,
    /// the byte the hex editor's cursor is on, and the first of its two digits
    /// once one has been typed
    mem_cursor: Option<u32>,
    mem_hi: Option<u8>,
    watches: Vec<Watch>,
    watch_entry: String,
    bp_form: BpForm,
    device: usize,
    message: Option<String>,
    /// where each run control was drawn in the last frame (see [`Debugger::control`])
    controls: Vec<(&'static str, egui::Rect)>,
}

impl Default for Debugger {
    fn default() -> Self {
        Debugger {
            open: false,
            was_open: false,
            cpu: 0,
            page: Page::Disasm,
            follow: true,
            top: 0,
            rows: 16,
            goto: String::new(),
            editing: None,
            mem_space: None,
            mem_addr: 0,
            mem_goto: String::new(),
            mem_cursor: None,
            mem_hi: None,
            watches: vec![],
            watch_entry: String::new(),
            bp_form: BpForm::default(),
            device: 0,
            message: None,
            controls: vec![],
        }
    }
}

/// `1234`, `0x1234` or `1234h`, as the user feels like typing it.
fn parse_addr(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let s = s.to_ascii_lowercase();
    if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix('$')) {
        return u32::from_str_radix(h, 16).ok();
    }
    if let Some(h) = s.strip_suffix('h') {
        return u32::from_str_radix(h, 16).ok();
    }
    if let Some(d) = s.strip_prefix('#') {
        return d.parse().ok();
    }
    u32::from_str_radix(&s, 16).ok()
}

fn mono(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).monospace()
}

/// Height of the window's buttons and tabs: something a finger can hit.
const TOUCH_H: f32 = 34.0;
/// Padding inside them, for that height.
const TOUCH_PAD: egui::Vec2 = egui::vec2(10.0, 8.0);

/// The run controls, drawn as the icons Visual Studio and IntelliJ made
/// familiar (a dot for the current statement, an arrow for where the step goes).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Icon {
    Run,
    Break,
    Restart,
    StepInto,
    StepOver,
    StepOut,
    /// the same glyphs as the System panel's entries for them (💾, 📂)
    SaveState,
    LoadState,
}

const GREEN: Color32 = Color32::from_rgb(90, 200, 110);
const BLUE: Color32 = Color32::from_rgb(100, 165, 255);

/// A filled arrowhead with its point at `tip`, pointing along `dir`.
fn arrow_head(p: &egui::Painter, tip: egui::Pos2, dir: egui::Vec2, size: f32, c: Color32) {
    let d = dir.normalized();
    let n = egui::vec2(-d.y, d.x);
    let base = tip - d * size;
    p.add(egui::Shape::convex_polygon(vec![tip, base + n * size * 0.62, base - n * size * 0.62], c, egui::Stroke::NONE));
}

/// Points along a circle from angle `a0` to `a1` (screen angles: 0 right, a
/// quarter turn down).
fn arc(c: egui::Pos2, r: f32, a0: f32, a1: f32) -> Vec<egui::Pos2> {
    (0..=20).map(|i| a0 + (a1 - a0) * i as f32 / 20.0).map(|a| c + egui::vec2(a.cos(), a.sin()) * r).collect()
}

/// Draw `icon` in a square of side `s` around `c`.
fn draw_icon(p: &egui::Painter, icon: Icon, c: egui::Pos2, s: f32, ink: Color32) {
    use std::f32::consts::PI;
    let w = (s * 0.11).max(1.5);
    let head = s * 0.26;
    let dot = |p: &egui::Painter| p.circle_filled(c + egui::vec2(0.0, s * 0.33), s * 0.1, ink);
    let shaft = |p: &egui::Painter, from: egui::Pos2, to: egui::Pos2| {
        let d = (to - from).normalized();
        p.line_segment([from, to - d * head * 0.8], egui::Stroke::new(w, BLUE));
        arrow_head(p, to, d, head, BLUE);
    };
    match icon {
        Icon::Run => {
            let pts = vec![c + egui::vec2(-0.3 * s, -0.36 * s), c + egui::vec2(-0.3 * s, 0.36 * s), c + egui::vec2(0.38 * s, 0.0)];
            p.add(egui::Shape::convex_polygon(pts, GREEN, egui::Stroke::NONE));
        }
        Icon::Break => {
            for x in [-0.17, 0.17] {
                p.rect_filled(egui::Rect::from_center_size(c + egui::vec2(x * s, 0.0), egui::vec2(0.18 * s, 0.68 * s)), 1.0, BLUE);
            }
        }
        Icon::Restart => {
            // a circle going round clockwise, with the gap at the bottom
            let (a0, a1) = (0.8 * PI, 2.45 * PI);
            let pts = arc(c, s * 0.32, a0, a1);
            p.add(egui::Shape::line(pts, egui::Stroke::new(w, GREEN)));
            let end = c + egui::vec2(a1.cos(), a1.sin()) * s * 0.32;
            arrow_head(p, end + egui::vec2(-a1.sin(), a1.cos()) * head * 0.6, egui::vec2(-a1.sin(), a1.cos()), head, GREEN);
        }
        Icon::StepInto => {
            dot(p);
            shaft(p, c + egui::vec2(0.0, -0.4 * s), c + egui::vec2(0.0, 0.14 * s));
        }
        Icon::StepOut => {
            dot(p);
            shaft(p, c + egui::vec2(0.0, 0.14 * s), c + egui::vec2(0.0, -0.42 * s));
        }
        Icon::SaveState => crate::text_centred(p, c, "💾", egui::FontId::proportional(s * 0.95), ink),
        Icon::LoadState => crate::text_centred(p, c, "📂", egui::FontId::proportional(s * 0.95), ink),
        Icon::StepOver => {
            dot(p);
            // over the dot from left to right, coming down on the far side
            let (o, r) = (c + egui::vec2(0.0, 0.12 * s), s * 0.34);
            let (a0, a1) = (PI, 1.88 * PI);
            p.add(egui::Shape::line(arc(o, r, a0, a1), egui::Stroke::new(w, BLUE)));
            let end = o + egui::vec2(a1.cos(), a1.sin()) * r;
            let dir = egui::vec2(-a1.sin(), a1.cos());
            arrow_head(p, end + dir * head * 0.7, dir, head, BLUE);
        }
    }
}

/// A finger-sized button showing only `icon`; `tip` names it (and its key).
fn icon_button(ui: &mut Ui, icon: Icon, enabled: bool, tip: &str) -> egui::Response {
    ui.add_enabled_ui(enabled, |ui| {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(TOUCH_H + 8.0, TOUCH_H), egui::Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip));
        if ui.is_rect_visible(rect) {
            let v = ui.style().interact(&resp);
            let r = rect.expand(v.expansion);
            ui.painter().rect(r, v.corner_radius, v.weak_bg_fill, v.bg_stroke, egui::StrokeKind::Inside);
            draw_icon(ui.painter(), icon, r.center(), TOUCH_H * 0.62, v.text_color());
        }
        resp.on_hover_text(tip).on_disabled_hover_text(tip)
    })
    .inner
}

impl Debugger {
    /// `open`: show the window (and switch the debugger on) straight away.
    pub fn new(open: bool) -> Debugger {
        Debugger { open, ..Default::default() }
    }

    /// The processor the window is showing (a frontend's step shortcuts step this one).
    pub fn cpu(&self) -> usize {
        self.cpu
    }

    /// Where a control was drawn in the last frame: "run", "break", "reset",
    /// "step_into", "step_over", "step_out", "save_state" or "load_state". They
    /// are icons, with no text to
    /// find them by, so the front ends' tests (and anything else driving the
    /// window) look them up here.
    pub fn control(&self, name: &str) -> Option<egui::Rect> {
        self.controls.iter().find(|(n, _)| *n == name).map(|(_, r)| *r)
    }

    /// Draw the window if it is open, and keep the machine's debugger in step
    /// with it. Returns what the frontend has to do.
    pub fn show(&mut self, ctx: &egui::Context, m: &mut Machine, ja: bool) -> Vec<DebugCmd> {
        let mut cmds = vec![];
        if self.open != self.was_open {
            m.set_debug_active(self.open);
            if self.open {
                // stop at once, so the window opens on a machine standing still
                m.debug_break();
            } else {
                cmds.push(DebugCmd::Running);
            }
            self.was_open = self.open;
        }
        if !self.open {
            return cmds;
        }
        self.cpu = self.cpu.min(m.cpu_count().saturating_sub(1));
        let mut open = true;
        egui::Window::new(t(ja, "デバッガ", "Debugger"))
            .open(&mut open)
            .default_size([700.0, 460.0])
            .min_width(420.0)
            .constrain(true)
            .show(ctx, |ui| {
                self.contents(ui, m, ja, &mut cmds);
            });
        if !open {
            self.open = false;
        }
        cmds
    }

    fn contents(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool, cmds: &mut Vec<DebugCmd>) {
        self.toolbar(ui, m, ja, cmds);
        ui.separator();
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_min_width(176.0);
                ui.set_max_width(200.0);
                self.registers(ui, m, ja);
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = TOUCH_PAD;
                    ui.spacing_mut().interact_size.y = TOUCH_H;
                    for (page, label) in [
                        (Page::Disasm, t(ja, "逆アセンブル", "Disassembly")),
                        (Page::Memory, t(ja, "メモリ", "Memory")),
                        (Page::Watch, t(ja, "ウォッチ", "Watch")),
                        (Page::Breakpoints, t(ja, "ブレーク", "Breakpoints")),
                        (Page::Devices, t(ja, "デバイス", "Devices")),
                    ] {
                        if ui.selectable_label(self.page == page, label).clicked() {
                            self.page = page;
                        }
                    }
                });
                ui.separator();
                match self.page {
                    Page::Disasm => self.disasm_page(ui, m, ja),
                    Page::Memory => self.memory_page(ui, m, ja),
                    Page::Watch => self.watch_page(ui, m, ja),
                    Page::Breakpoints => self.breakpoint_page(ui, m, ja),
                    Page::Devices => self.device_page(ui, m, ja),
                }
            });
        });
        if let Some(msg) = &self.message {
            ui.separator();
            ui.label(RichText::new(msg).color(Color32::from_rgb(255, 180, 90)));
        }
    }

    // ------------------------------------------------------------------ toolbar

    fn toolbar(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool, cmds: &mut Vec<DebugCmd>) {
        let stopped = m.debug_stopped();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = TOUCH_PAD;
            ui.spacing_mut().interact_size.y = TOUCH_H;
            // the run controls as icons, in Visual Studio's order
            self.controls.clear();
            let r = icon_button(ui, Icon::Run, stopped, t(ja, "実行 (F5)", "Continue (F5)"));
            self.controls.push(("run", r.rect));
            if r.clicked() {
                m.debug_resume();
                cmds.push(DebugCmd::Running);
            }
            let r = icon_button(ui, Icon::Break, !stopped, t(ja, "停止 (F5)", "Break (F5)"));
            self.controls.push(("break", r.rect));
            if r.clicked() {
                m.debug_break();
            }
            let r = icon_button(ui, Icon::Restart, true, t(ja, "リセット", "Reset"));
            self.controls.push(("reset", r.rect));
            if r.clicked() {
                cmds.push(DebugCmd::Reset);
            }
            ui.separator();
            let steps = [
                (StepAction::Into, Icon::StepInto, "step_into", t(ja, "ステップイン: 1 命令実行 (F11)", "Step into: one instruction (F11)")),
                (StepAction::Over, Icon::StepOver, "step_over", t(ja, "ステップオーバー: CALL は最後まで実行 (F10)", "Step over: a call runs to its end (F10)")),
                (StepAction::Out, Icon::StepOut, "step_out", t(ja, "ステップアウト: 呼び出し元へ戻るまで実行 (Shift+F11)", "Step out: until this subroutine returns (Shift+F11)")),
            ];
            for (action, icon, name, tip) in steps {
                let r = icon_button(ui, icon, stopped, tip);
                self.controls.push((name, r.rect));
                if r.clicked() {
                    m.debug_step(self.cpu, action);
                    cmds.push(DebugCmd::Running);
                }
            }
            ui.separator();
            if m.cpu_count() > 1 {
                let name = m.cpu_name(self.cpu).unwrap_or("?").to_string();
                egui::ComboBox::from_id_salt("dbg_cpu").selected_text(name).show_ui(ui, |ui| {
                    for i in 0..m.cpu_count() {
                        let label = match m.cpu_view(i) {
                            Some(v) => format!("{} ({})", v.name, v.arch),
                            None => m.cpu_name(i).unwrap_or("?").to_string(),
                        };
                        if ui.selectable_label(self.cpu == i, label).clicked() {
                            self.cpu = i;
                            self.follow = true;
                        }
                    }
                });
                ui.separator();
            }
            // the machine's state: the System panel's icons for the same thing
            let r = icon_button(ui, Icon::SaveState, true, t(ja, "状態を保存", "Save state"));
            self.controls.push(("save_state", r.rect));
            if r.clicked() {
                cmds.push(DebugCmd::SaveState);
            }
            let r = icon_button(ui, Icon::LoadState, true, t(ja, "状態を読み込み", "Load state"));
            self.controls.push(("load_state", r.rect));
            if r.clicked() {
                cmds.push(DebugCmd::LoadState);
            }
        });
        ui.horizontal_wrapped(|ui| {
            let (colour, text) = if stopped {
                (Color32::from_rgb(255, 210, 90), stop_reason_text(m, ja))
            } else {
                (Color32::from_rgb(130, 220, 130), t(ja, "実行中", "running").to_string())
            };
            ui.label(RichText::new(text).color(colour));
            if let Some(v) = m.cpu_view(self.cpu) {
                ui.separator();
                ui.label(mono(format!("{} {:.3}MHz  {} cycles", v.arch, v.clock_hz / 1e6, v.cycles)));
                if v.halted {
                    ui.label(RichText::new("HALT").color(Color32::from_rgb(255, 150, 150)));
                }
            }
            ui.separator();
            let mut history = m.debug().keep_history;
            if ui.checkbox(&mut history, t(ja, "実行履歴", "PC history")).changed() {
                m.debug_mut().keep_history = history;
            }
        });
    }

    // ---------------------------------------------------------------- registers

    fn registers(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool) {
        let Some(view) = m.cpu_view(self.cpu) else {
            ui.label(t(ja, "この部品はデバッグできません", "this device cannot be debugged"));
            return;
        };
        let mut set: Option<(String, u32)> = None;
        // two registers to a row: a Z80 has eighteen of them, and the column has
        // to leave room for the stack below
        egui::ScrollArea::vertical().id_salt("dbg_regs").max_height(320.0).show(ui, |ui| {
            egui::Grid::new("dbg_reg_grid").num_columns(4).spacing([6.0, 2.0]).show(ui, |ui| {
                let flagged: Vec<&emu_core::Reg> = view.regs.iter().filter(|r| r.flags.is_some()).collect();
                let plain: Vec<&emu_core::Reg> = view.regs.iter().filter(|r| r.flags.is_none()).collect();
                for pair in plain.chunks(2) {
                    for r in pair {
                        ui.label(mono(r.name));
                        let digits = (r.bits as usize).div_ceil(4);
                        let text = format!("{:0width$X}", r.value, width = digits.max(1));
                        match &mut self.editing {
                            Some((name, buf)) if name == r.name => {
                                let resp = ui.add(egui::TextEdit::singleline(buf).font(egui::TextStyle::Monospace).desired_width(44.0));
                                resp.request_focus();
                                if resp.lost_focus() {
                                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                        if let Some(v) = parse_addr(buf) {
                                            set = Some((r.name.to_string(), v));
                                        }
                                    }
                                    self.editing = None;
                                }
                            }
                            _ => {
                                let b = egui::Button::new(mono(text)).frame(false).min_size(egui::vec2(44.0, 0.0));
                                if ui.add(b).on_hover_text(t(ja, "クリックで書き換え", "click to change")).clicked() {
                                    self.editing = Some((r.name.to_string(), format!("{:X}", r.value)));
                                }
                            }
                        }
                    }
                    ui.end_row();
                }
                // a flag register gets its bits as letters you can click
                for r in flagged {
                    let letters = r.flags.unwrap_or_default();
                    ui.label(mono(r.name));
                    ui.label(mono(format!("{:02X}", r.value)));
                    ui.scope(|ui| {
                        ui.spacing_mut().item_spacing.x = 1.0;
                        ui.horizontal(|ui| {
                            for (i, c) in letters.chars().enumerate() {
                                let bit = (letters.len() - 1 - i) as u32;
                                let on = r.value & (1 << bit) != 0;
                                let col = if on { ui.visuals().strong_text_color() } else { ui.visuals().weak_text_color() };
                                let label = RichText::new(c.to_string()).monospace().color(col);
                                if ui.add(egui::Button::new(label).frame(false)).on_hover_text(format!("bit {}", bit)).clicked() && c != '-' {
                                    set = Some((r.name.to_string(), r.value ^ (1 << bit)));
                                }
                            }
                        });
                    });
                    ui.end_row();
                }
            });
        });
        if let Some((name, v)) = set {
            m.set_cpu_reg(self.cpu, &name, v);
        }
        ui.separator();
        ui.label(RichText::new(t(ja, "スタック", "Stack")).strong());
        for (addr, v) in m.cpu_stack(self.cpu, 6) {
            ui.label(mono(format!("{:04X}  {:04X}", addr, v)));
        }
        if m.debug().keep_history {
            let h = m.cpu_history(self.cpu);
            if !h.is_empty() {
                ui.separator();
                ui.label(RichText::new(t(ja, "直前の PC", "Recent PCs")).strong());
                let tail: Vec<String> = h.iter().rev().take(8).map(|p| format!("{:04X}", p)).collect();
                ui.label(mono(tail.join(" ")));
            }
        }
    }

    // -------------------------------------------------------------- disassembly

    fn disasm_page(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool) {
        let Some(view) = m.cpu_view(self.cpu) else { return };
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.follow, t(ja, "PC を追う", "follow PC"));
            ui.label(t(ja, "アドレス", "address"));
            let resp = ui.add(egui::TextEdit::singleline(&mut self.goto).font(egui::TextStyle::Monospace).desired_width(60.0));
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some(a) = parse_addr(&self.goto) {
                    self.top = a;
                    self.follow = false;
                }
            }
            if ui.small_button("▲").clicked() {
                self.top = m.disasm_start(self.cpu, self.top, 1);
                self.follow = false;
            }
            if ui.small_button("▼").clicked() {
                let len = m.disasm(self.cpu, self.top, 1).first().map(|i| i.len.max(1)).unwrap_or(1);
                self.top = self.top.wrapping_add(len);
                self.follow = false;
            }
            if ui.small_button(t(ja, "PC へ", "to PC")).clicked() {
                self.follow = true;
            }
        });
        // keep the program counter on screen
        let pc = view.pc;
        if self.follow {
            let shown = m.disasm(self.cpu, self.top, self.rows);
            if !shown.iter().any(|i| i.addr == pc) {
                self.top = m.disasm_start(self.cpu, pc, 3);
            }
        }
        let bp_at: Vec<u32> = m.debug().bps.iter().filter(|b| b.kind == BpKind::Exec && b.enabled).map(|b| b.addr).collect();
        let mut action: Option<(u32, u8)> = None;
        let list = m.disasm(self.cpu, self.top, self.rows);
        let scroll = egui::ScrollArea::vertical().id_salt("dbg_dis").auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            for i in &list {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let has_bp = bp_at.contains(&i.addr);
                    let dot = if has_bp { RichText::new("●").color(Color32::from_rgb(230, 80, 70)) } else { RichText::new("○").color(ui.visuals().weak_text_color()) };
                    if ui.add(egui::Button::new(dot).frame(false)).on_hover_text(t(ja, "ブレークポイント", "breakpoint")).clicked() {
                        action = Some((i.addr, if has_bp { 1 } else { 0 }));
                    }
                    let here = i.addr == pc;
                    let addr = if here {
                        RichText::new(format!("▶{:04X}", i.addr)).monospace().strong().color(Color32::from_rgb(255, 230, 120))
                    } else {
                        RichText::new(format!(" {:04X}", i.addr)).monospace()
                    };
                    let resp = ui.label(addr);
                    ui.label(RichText::new(format!("{:<11}", i.hex())).monospace().color(ui.visuals().weak_text_color()));
                    let text = if here { RichText::new(&i.text).monospace().strong() } else { mono(&i.text) };
                    let resp = resp.union(ui.label(text));
                    resp.context_menu(|ui| {
                        if ui.button(t(ja, "ここまで実行", "Run to here")).clicked() {
                            action = Some((i.addr, 2));
                            ui.close();
                        }
                        if ui.button(t(ja, "PC をここにする", "Set PC here")).clicked() {
                            action = Some((i.addr, 3));
                            ui.close();
                        }
                        if let Some(target) = i.target {
                            if ui.button(format!("{} {:04X}", t(ja, "飛び先を見る", "Follow to"), target)).clicked() {
                                action = Some((target, 4));
                                ui.close();
                            }
                        }
                    });
                });
            }
        });
        // the wheel moves the window by instructions, since they have no fixed length
        let wheel = ui.input(|i| i.raw_scroll_delta.y);
        if wheel != 0.0 && scroll.inner_rect.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or_default()) {
            self.follow = false;
            if wheel > 0.0 {
                self.top = m.disasm_start(self.cpu, self.top, 3);
            } else {
                let step: u32 = list.iter().take(3).map(|i| i.len.max(1)).sum();
                self.top = self.top.wrapping_add(step.max(1));
            }
        }
        match action {
            Some((addr, 0)) => {
                m.debug_mut().add_bp(Bp { space: view.space, ..Bp::exec(addr) });
            }
            Some((addr, 1)) => {
                let ids: Vec<u32> = m.debug().bps.iter().filter(|b| b.kind == BpKind::Exec && b.addr == addr).map(|b| b.id).collect();
                for id in ids {
                    m.debug_mut().remove_bp(id);
                }
            }
            Some((addr, 2)) => m.debug_run_to(self.cpu, addr),
            Some((addr, 3)) => {
                let name = m.cpu_view(self.cpu).and_then(|v| v.regs.iter().find(|r| r.is_pc).map(|r| r.name)).unwrap_or("PC");
                m.set_cpu_reg(self.cpu, name, addr);
            }
            Some((addr, _)) => {
                self.top = addr;
                self.follow = false;
            }
            None => {}
        }
    }

    // -------------------------------------------------------------- memory dump

    /// The space the memory view is looking at, and its name.
    fn mem_space(&self, m: &Machine) -> (u32, String) {
        let id = self.mem_space.unwrap_or_else(|| m.cpu_view(self.cpu).map(|v| v.space).unwrap_or(0));
        let name = m.space_names().get(id as usize).cloned().unwrap_or_default();
        (id, name)
    }

    /// Rows of sixteen bytes in the hex dump.
    const MEM_ROWS: u32 = 16;

    /// Move the edit cursor by `delta` bytes, scrolling the dump if it would
    /// leave the screen.
    fn mem_move(&mut self, delta: i64, mask: u32) {
        let Some(cur) = self.mem_cursor else { return };
        let cur = (cur as i64).wrapping_add(delta) as u32 & mask;
        self.mem_cursor = Some(cur);
        self.mem_hi = None;
        let span = Self::MEM_ROWS * 16;
        let top = self.mem_addr & mask;
        if (cur.wrapping_sub(top) & mask) >= span {
            // off the top: the cursor's row becomes the first; off the bottom: the last
            let up = (top.wrapping_sub(cur) & mask) <= span;
            self.mem_addr = if up { cur & !0xF } else { (cur & !0xF).wrapping_sub(span - 16) & mask };
        }
    }

    fn memory_page(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool) {
        let spaces = m.space_names();
        let (space, _) = self.mem_space(m);
        ui.horizontal_wrapped(|ui| {
            let sel = spaces.get(space as usize).cloned().unwrap_or_default();
            egui::ComboBox::from_id_salt("dbg_mem_space").selected_text(sel).show_ui(ui, |ui| {
                if ui.selectable_label(self.mem_space.is_none(), t(ja, "CPU と同じ", "same as the CPU")).clicked() {
                    self.mem_space = None;
                }
                for (i, n) in spaces.iter().enumerate() {
                    if ui.selectable_label(self.mem_space == Some(i as u32), n).clicked() {
                        self.mem_space = Some(i as u32);
                    }
                }
            });
            ui.label(t(ja, "アドレス", "address"));
            let resp = ui.add(egui::TextEdit::singleline(&mut self.mem_goto).font(egui::TextStyle::Monospace).desired_width(60.0));
            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some(a) = parse_addr(&self.mem_goto) {
                    self.mem_addr = a & !0xF;
                }
            }
            if ui.small_button("◀").clicked() {
                self.mem_addr = self.mem_addr.wrapping_sub(0x80);
            }
            if ui.small_button("▶").clicked() {
                self.mem_addr = self.mem_addr.wrapping_add(0x80);
            }
            for (label, reg) in [("PC", true), ("SP", false)] {
                if ui.small_button(label).clicked() {
                    if let Some(v) = m.cpu_view(self.cpu) {
                        self.mem_addr = (if reg { v.pc } else { v.sp }) & !0xF;
                        self.mem_space = None;
                    }
                }
            }
        });
        let mask = m.space_mask(space);
        ui.label(RichText::new(m.page_desc(space, self.mem_addr)).weak());

        // The dump is painted a row at a time rather than built out of per-byte
        // widgets, so the byte being edited keeps its two columns and nothing in
        // the row moves. Typing goes to the cell under the cursor: the first hex
        // digit shows as `A_`, the second writes the byte and steps on.
        let rows = Self::MEM_ROWS;
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let (ch, row_h) = ui.fonts(|f| (f.glyph_width(&font, '0'), f.row_height(&font)));
        let digits = if mask > 0xFFFF { 6usize } else { 4 };
        // columns, in characters: address, two spaces, 16 bytes (an extra space
        // after the eighth), two spaces, the ASCII column
        let hex_x = |i: usize| digits + 2 + i * 3 + usize::from(i >= 8);
        let ascii_x = digits + 2 + 48 + 2;
        // a frame's events can finish more than one byte (typing faster than the
        // frames, or a paste), so they are collected rather than kept one at a time
        let mut pokes: Vec<(u32, u8)> = vec![];
        egui::ScrollArea::vertical().id_salt("dbg_mem").auto_shrink([false, false]).show(ui, |ui| {
            let size = egui::vec2((ascii_x + 16) as f32 * ch, rows as f32 * row_h);
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            let resp = resp.on_hover_text(t(
                ja,
                "バイトをクリックして 16 進で入力。矢印キーで移動、Esc で終了",
                "click a byte and type it in hex; arrow keys move, Esc leaves",
            ));
            let focus = resp.has_focus();

            // ---- the keys, while the dump has the keyboard
            if focus {
                ui.memory_mut(|mem| {
                    mem.set_focus_lock_filter(
                        resp.id,
                        egui::EventFilter { tab: true, horizontal_arrows: true, vertical_arrows: true, escape: true },
                    )
                });
                // tabbing in rather than clicking a byte: start at the top
                if self.mem_cursor.is_none() {
                    self.mem_cursor = Some(self.mem_addr & mask);
                }
                for ev in ui.input(|i| i.events.clone()) {
                    if self.mem_cursor.is_none() {
                        break; // Escape ended the edit
                    }
                    match ev {
                        egui::Event::Text(s) => {
                            for c in s.chars() {
                                let Some(n) = c.to_digit(16) else { continue };
                                // the cursor moves within this loop, so it is read again
                                let Some(cur) = self.mem_cursor else { break };
                                match self.mem_hi {
                                    None => self.mem_hi = Some(n as u8),
                                    Some(hi) => {
                                        pokes.push((cur, hi << 4 | n as u8));
                                        self.mem_move(1, mask);
                                    }
                                }
                            }
                        }
                        egui::Event::Key { key, pressed: true, modifiers, .. } => match key {
                            egui::Key::ArrowLeft => self.mem_move(-1, mask),
                            egui::Key::ArrowRight => self.mem_move(1, mask),
                            egui::Key::ArrowUp => self.mem_move(-16, mask),
                            egui::Key::ArrowDown => self.mem_move(16, mask),
                            egui::Key::PageUp => self.mem_move(-(rows as i64) * 16, mask),
                            egui::Key::PageDown => self.mem_move(rows as i64 * 16, mask),
                            egui::Key::Tab | egui::Key::Enter => {
                                self.mem_move(if modifiers.shift { -1 } else { 1 }, mask)
                            }
                            egui::Key::Backspace => {
                                if self.mem_hi.take().is_none() {
                                    self.mem_move(-1, mask);
                                }
                            }
                            egui::Key::Escape => {
                                self.mem_cursor = None;
                                self.mem_hi = None;
                                ui.memory_mut(|mem| mem.surrender_focus(resp.id));
                            }
                            _ => {}
                        },
                        _ => {}
                    }
                }
            } else {
                self.mem_hi = None;
            }

            // ---- the dump, a whole row of text at a time. Where each column
            // lands comes from the laid-out glyphs, not from an assumed character
            // width: the frontends add a CJK font to the monospace family, and a
            // row drifts out of its grid if the two disagree.
            let painter = ui.painter().clone();
            let text_col = ui.visuals().text_color();
            let sel = if focus { ui.visuals().selection.bg_fill } else { ui.visuals().widgets.inactive.bg_fill };
            let mut probe = None;
            for row in 0..rows {
                let base = self.mem_addr.wrapping_add(row * 16) & mask;
                let y = rect.top() + row as f32 * row_h;
                let mut hex = String::new();
                let mut ascii = String::new();
                for i in 0..16usize {
                    let a = base.wrapping_add(i as u32) & mask;
                    let v = m.peek_at(space, a);
                    if i > 0 {
                        hex.push(' ');
                    }
                    if i == 8 {
                        hex.push(' ');
                    }
                    match self.mem_hi.filter(|_| self.mem_cursor == Some(a)) {
                        Some(hi) => {
                            hex.push(b"0123456789ABCDEF"[hi as usize & 15] as char);
                            hex.push('_');
                        }
                        None => hex.push_str(&format!("{:02X}", v)),
                    }
                    ascii.push(if (0x20..0x7F).contains(&v) { v as char } else { '.' });
                }
                let line = format!("{:01$X}", base, digits) + "  " + &hex + "  " + &ascii;
                let galley = painter.layout_no_wrap(line, font.clone(), text_col);
                // the cell under the cursor, painted behind its digits
                if let Some(cur) = self.mem_cursor {
                    let off = (cur.wrapping_sub(base) & mask) as usize;
                    if off < 16 {
                        let glyphs = &galley.rows[0].row.glyphs;
                        for (from, n) in [(hex_x(off), 2usize), (ascii_x + off, 1)] {
                            if let (Some(a), Some(b)) = (glyphs.get(from), glyphs.get(from + n - 1)) {
                                let min = egui::pos2(rect.left() + a.pos.x - 1.0, y);
                                let max = egui::pos2(rect.left() + b.pos.x + b.advance_width + 1.0, y + row_h);
                                painter.rect_filled(egui::Rect::from_min_max(min, max), 2.0, sel);
                            }
                        }
                    }
                }
                probe.get_or_insert_with(|| galley.clone());
                painter.galley(egui::pos2(rect.left(), y), galley, text_col);
            }

            // ---- a click puts the cursor on a byte (either column)
            if let (true, Some(p), Some(g)) = (resp.clicked(), resp.interact_pointer_pos(), probe) {
                let row = ((p.y - rect.top()) / row_h).floor();
                let i = g.cursor_from_pos(egui::vec2(p.x - rect.left(), 0.0)).index;
                // the character the click landed on, back to the byte it shows
                let byte = if i >= ascii_x {
                    i - ascii_x
                } else {
                    // left of the bytes (the address) counts as the row's first one
                    let h = i.saturating_sub(digits + 2);
                    if h >= 25 { 8 + (h - 25) / 3 } else { h / 3 }
                };
                if let (Some(b), true) = (Some(byte).filter(|&b| b < 16), (0.0..rows as f32).contains(&row)) {
                    self.mem_cursor = Some(self.mem_addr.wrapping_add(row as u32 * 16 + b as u32) & mask);
                    self.mem_hi = None;
                    resp.request_focus();
                }
            }
        });
        for (a, v) in pokes {
            let (_, name) = self.mem_space(m);
            if !m.poke_at(space, a, v) && m.mem_write(&name, a, v).is_none() {
                self.message = Some(format!("{:04X}: {}", a, t(ja, "ここには書き込めません", "nothing here takes a write")));
            }
        }
    }

    // -------------------------------------------------------------- watches

    fn watch_page(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool) {
        let (space, _) = self.mem_space(m);
        ui.horizontal(|ui| {
            ui.label(t(ja, "追加", "add"));
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.watch_entry)
                    .font(egui::TextStyle::Monospace)
                    .desired_width(90.0)
                    .hint_text("E6C0 / E6C0:w"),
            );
            let add = (resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))) || ui.button("+").clicked();
            if add {
                let entry = self.watch_entry.trim().to_string();
                let (addr_part, size) = match entry.split_once(':') {
                    Some((a, s)) if s.eq_ignore_ascii_case("w") => (a, 2),
                    Some((a, _)) => (a, 1),
                    None => (entry.as_str(), 1),
                };
                if let Some(addr) = parse_addr(addr_part) {
                    self.watches.push(Watch { space, addr, size, note: String::new() });
                    self.watch_entry.clear();
                }
            }
            if !self.watches.is_empty() && ui.button(t(ja, "すべて消す", "Clear all")).clicked() {
                self.watches.clear();
            }
        });
        ui.label(RichText::new(t(ja, "w を付けると 2 バイト (リトルエンディアン) で読みます。", "add ':w' to read two bytes, little-endian.")).weak());
        ui.separator();
        if self.watches.is_empty() {
            ui.label(t(ja, "まだ何も見ていません。", "nothing watched yet."));
            return;
        }
        let names = m.space_names();
        let mut remove = None;
        let mut add_bp = None;
        egui::ScrollArea::vertical().id_salt("dbg_watch").auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("dbg_watch_grid").num_columns(5).spacing([8.0, 2.0]).show(ui, |ui| {
                for (i, w) in self.watches.iter_mut().enumerate() {
                    let mut v = m.peek_at(w.space, w.addr) as u32;
                    if w.size == 2 {
                        v |= (m.peek_at(w.space, w.addr.wrapping_add(1)) as u32) << 8;
                    }
                    let digits = (w.size * 2) as usize;
                    ui.label(mono(format!("{:04X}", w.addr)));
                    ui.label(RichText::new(format!("{:0width$X}h", v, width = digits)).monospace().strong());
                    ui.label(mono(format!("{:>6}", v)));
                    ui.add(egui::TextEdit::singleline(&mut w.note).desired_width(110.0).hint_text(t(ja, "メモ", "note")));
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(names.get(w.space as usize).map(|s| s.as_str()).unwrap_or("?")).weak());
                        if ui.small_button(t(ja, "変化で停止", "break on write")).clicked() {
                            add_bp = Some((w.space, w.addr, w.size));
                        }
                        if ui.small_button("✖").clicked() {
                            remove = Some(i);
                        }
                    });
                    ui.end_row();
                }
            });
        });
        if let Some((space, addr, size)) = add_bp {
            m.debug_mut().add_bp(Bp { len: size, ..Bp::new(BpKind::Write, space, addr) });
            self.page = Page::Breakpoints;
        }
        if let Some(i) = remove {
            self.watches.remove(i);
        }
    }

    // ------------------------------------------------------------ breakpoints

    fn breakpoint_page(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool) {
        let spaces = m.space_names();
        let iospaces = m.iospace_names();
        let mut remove: Option<u32> = None;
        let mut toggle: Option<u32> = None;
        egui::ScrollArea::vertical().id_salt("dbg_bps").max_height(220.0).auto_shrink([false, false]).show(ui, |ui| {
            if m.debug().bps.is_empty() {
                ui.label(t(ja, "ブレークポイントはありません。", "no breakpoints."));
            }
            egui::Grid::new("dbg_bp_grid").num_columns(5).spacing([8.0, 2.0]).show(ui, |ui| {
                for b in &m.debug().bps {
                    let mut on = b.enabled;
                    if ui.checkbox(&mut on, "").changed() {
                        toggle = Some(b.id);
                    }
                    ui.label(mono(b.text()));
                    let names = if b.kind.is_access() && matches!(b.kind, BpKind::IoRead | BpKind::IoWrite) { &iospaces } else { &spaces };
                    ui.label(RichText::new(names.get(b.space as usize).map(|s| s.as_str()).unwrap_or("")).weak());
                    ui.label(mono(format!("{} {}", b.hits, t(ja, "回", "hits"))));
                    if ui.small_button("✖").clicked() {
                        remove = Some(b.id);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(id) = toggle {
            if let Some(b) = m.debug_mut().bp_mut(id) {
                b.enabled = !b.enabled;
            }
            m.debug_mut().refresh();
        }
        if let Some(id) = remove {
            m.debug_mut().remove_bp(id);
        }
        ui.separator();
        ui.label(RichText::new(t(ja, "新しいブレークポイント", "New breakpoint")).strong());
        let f = &mut self.bp_form;
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("dbg_bp_kind").selected_text(f.kind.name()).width(70.0).show_ui(ui, |ui| {
                for k in BpKind::all() {
                    let label = match k {
                        BpKind::Exec => t(ja, "exec 実行", "exec"),
                        BpKind::Read => t(ja, "read 読み", "read"),
                        BpKind::Write => t(ja, "write 書き", "write"),
                        BpKind::IoRead => t(ja, "in 入力", "in"),
                        BpKind::IoWrite => t(ja, "out 出力", "out"),
                    };
                    if ui.selectable_label(f.kind == k, label).clicked() {
                        f.kind = k;
                    }
                }
            });
            ui.label(t(ja, "アドレス", "addr"));
            ui.add(egui::TextEdit::singleline(&mut f.addr).font(egui::TextStyle::Monospace).desired_width(52.0));
            ui.label(t(ja, "長さ", "len"));
            ui.add(egui::TextEdit::singleline(&mut f.len).font(egui::TextStyle::Monospace).desired_width(34.0));
            if f.kind != BpKind::Exec {
                ui.label(t(ja, "値", "= value"));
                ui.add(egui::TextEdit::singleline(&mut f.value).font(egui::TextStyle::Monospace).desired_width(34.0));
            }
            ui.label(t(ja, "何回目から", "after"));
            ui.add(egui::TextEdit::singleline(&mut f.pass).font(egui::TextStyle::Monospace).desired_width(34.0));
            if ui.button(t(ja, "追加", "Add")).clicked() {
                if let Some(addr) = parse_addr(&f.addr) {
                    let space = match f.kind {
                        BpKind::IoRead | BpKind::IoWrite => m.cpu_view(self.cpu).and_then(|v| v.iospace).unwrap_or(0),
                        _ => m.cpu_view(self.cpu).map(|v| v.space).unwrap_or(0),
                    };
                    let bp = Bp {
                        len: parse_addr(&f.len).unwrap_or(1).max(1),
                        value: parse_addr(&f.value).map(|v| v as u8),
                        pass: f.pass.trim().parse().unwrap_or(0),
                        ..Bp::new(f.kind, space, addr)
                    };
                    m.debug_mut().add_bp(bp);
                    f.addr.clear();
                } else {
                    self.message = Some(t(ja, "アドレスを 16 進で入れてください。", "type an address in hex.").into());
                }
            }
        });
    }

    // ---------------------------------------------------------------- devices

    fn device_page(&mut self, ui: &mut Ui, m: &mut Machine, ja: bool) {
        let devs = m.device_types();
        if devs.is_empty() {
            return;
        }
        self.device = self.device.min(devs.len() - 1);
        ui.label(
            RichText::new(t(
                ja,
                "プロセッサ以外の部品の状態です。命令単位で動かないサブ CPU もここに出ます。",
                "The parts that are not processors. A sub-CPU emulated at the protocol level shows up here too.",
            ))
            .weak(),
        );
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_min_width(130.0);
                ui.set_max_width(150.0);
                egui::ScrollArea::vertical().id_salt("dbg_devlist").max_height(260.0).show(ui, |ui| {
                    for (i, (name, ty)) in devs.iter().enumerate() {
                        if ui.selectable_label(self.device == i, name).on_hover_text(ty).clicked() {
                            self.device = i;
                        }
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.set_min_width(260.0);
                let (name, ty) = &devs[self.device];
                ui.label(RichText::new(format!("{} ({})", name, ty)).strong());
                let state = m.debug_state(name).unwrap_or_default();
                egui::ScrollArea::vertical().id_salt("dbg_devstate").auto_shrink([false, false]).show(ui, |ui| {
                    if state.is_empty() {
                        ui.label(t(ja, "この部品は状態を表示しません。", "this part reports no state."));
                    } else {
                        for line in state.lines() {
                            ui.label(mono(line));
                        }
                    }
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::parse_addr;

    #[test]
    fn addresses_can_be_typed_several_ways() {
        assert_eq!(parse_addr("1234"), Some(0x1234));
        assert_eq!(parse_addr("0x1234"), Some(0x1234));
        assert_eq!(parse_addr("$1234"), Some(0x1234));
        assert_eq!(parse_addr("1234h"), Some(0x1234));
        assert_eq!(parse_addr("ffff"), Some(0xFFFF));
        assert_eq!(parse_addr(" e6c0 "), Some(0xE6C0));
        assert_eq!(parse_addr("#4660"), Some(4660));
        assert_eq!(parse_addr(""), None);
        assert_eq!(parse_addr("xyz"), None);
    }
}

/// The debug window driven through a headless egui context: the rows it paints
/// are read back out of the frame's shapes, which is the only way to check that
/// editing a byte leaves the rest of its row where it was.
#[cfg(test)]
mod hex_editor {
    use super::*;
    use emu_modules::emu_core::{self, FileSystem, Machine, StdFs};
    use std::path::PathBuf;

    /// The stock definitions, with the built-in ROMs only (no user ROMs needed).
    struct BuiltinRoms(StdFs);

    impl FileSystem for BuiltinRoms {
        fn read(&self, path: &str) -> Result<Vec<u8>, String> {
            self.0.read(path)
        }
        fn read_rom(&self, _machine: &str, rom_dir: &str, file: &str) -> Result<Vec<u8>, String> {
            emu_modules::builtin_file(&format!("{}/{}", rom_dir, file)).map(|d| d.to_vec()).ok_or_else(|| format!("{}: not built in", file))
        }
    }

    fn machine() -> Machine {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fs = BuiltinRoms(StdFs::new(root.join("machines")));
        emu_core::build("pc8801fh_ipl.toml", &fs, &emu_modules::registry()).expect("machine builds")
    }

    /// Every piece of text the frame painted, with where it was painted.
    fn texts(out: &egui::FullOutput) -> Vec<(egui::Pos2, String)> {
        fn walk(s: &egui::Shape, v: &mut Vec<(egui::Pos2, String)>) {
            match s {
                egui::Shape::Text(t) => v.push((t.pos, t.galley.text().to_string())),
                egui::Shape::Vec(list) => list.iter().for_each(|s| walk(s, v)),
                _ => {}
            }
        }
        let mut v = vec![];
        for c in &out.shapes {
            walk(&c.shape, &mut v);
        }
        v
    }

    /// Where the topmost dump row was painted and the whole line of it: a
    /// four-digit address, two spaces, 16 bytes in 48 characters (whatever is
    /// being typed into them), two spaces and the 16 ASCII columns.
    const ROW_LEN: usize = 4 + 2 + 48 + 2 + 16;

    fn top_row(out: &egui::FullOutput) -> (egui::Pos2, String) {
        let mut rows: Vec<(egui::Pos2, String)> = texts(out)
            .into_iter()
            .filter(|(_, s)| s.len() == ROW_LEN && s[..4].chars().all(|c| c.is_ascii_hexdigit()) && &s[4..6] == "  ")
            .collect();
        rows.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
        rows.first().cloned().expect("the dump painted no rows")
    }

    /// The hex half of a row.
    fn hex(row: &str) -> &str {
        &row[6..6 + 48]
    }

    /// One frame of events, then a quiet one: egui's first pass over a window is
    /// a sizing pass whose shapes are thrown away, and the quiet frame also paints
    /// whatever the first one wrote to memory.
    fn frame(ctx: &egui::Context, dbg: &mut Debugger, m: &mut Machine, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut once = |events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0))),
                events,
                ..Default::default()
            };
            ctx.run(input, |ctx| {
                dbg.show(ctx, m, false);
            })
        };
        once(events);
        once(vec![])
    }

    fn click(p: egui::Pos2) -> Vec<egui::Event> {
        let button = egui::PointerButton::Primary;
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton { pos: p, button, pressed: true, modifiers: Default::default() },
            egui::Event::PointerButton { pos: p, button, pressed: false, modifiers: Default::default() },
        ]
    }

    fn typed(s: &str) -> Vec<egui::Event> {
        vec![egui::Event::Text(s.to_string())]
    }

    fn key(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]
    }

    #[test]
    fn a_byte_is_typed_in_hex_without_moving_the_rest_of_its_row() {
        let ctx = egui::Context::default();
        let mut m = machine();
        let mut dbg = Debugger::new(true);
        dbg.page = Page::Memory;
        dbg.mem_addr = 0xC000; // main RAM: all zeroes, and it takes writes
        let space = m.space_id("main").expect("a main space");

        let out = frame(&ctx, &mut dbg, &mut m, vec![]);
        let (at, row) = top_row(&out);
        assert!(row.starts_with("C000  00 00 00"), "{:?}", row);
        assert!(row.ends_with("  ................"), "{:?}", row);

        // click the first byte of the row
        frame(&ctx, &mut dbg, &mut m, click(at + egui::vec2(2.0, 2.0)));
        assert_eq!(dbg.mem_cursor, Some(0xC000), "the click did not put the cursor on the byte");
        frame(&ctx, &mut dbg, &mut m, vec![]); // the click asked for the keyboard

        // the first digit shows in place: the row keeps its length and its position
        let out = frame(&ctx, &mut dbg, &mut m, typed("A"));
        let (at_a, row_a) = top_row(&out);
        assert!(hex(&row_a).starts_with("A_ 00"), "half-typed byte: {:?}", row_a);
        assert_eq!(row_a.len(), row.len(), "the row changed length while a byte was being typed");
        assert_eq!(at_a, at, "the row moved while a byte was being typed");
        assert_eq!(m.peek_at(space, 0xC000), 0x00, "the byte was written before both digits");

        // the second writes it and steps to the next byte
        let out = frame(&ctx, &mut dbg, &mut m, typed("B"));
        assert_eq!(m.peek_at(space, 0xC000), 0xAB);
        assert_eq!(dbg.mem_cursor, Some(0xC001), "the cursor did not step on");
        let (at_b, row_b) = top_row(&out);
        assert!(hex(&row_b).starts_with("AB 00"), "after writing: {:?}", row_b);
        assert_eq!((at_b, row_b.len()), (at, row.len()));

        // the arrow keys walk the cursor
        frame(&ctx, &mut dbg, &mut m, key(egui::Key::ArrowRight));
        assert_eq!(dbg.mem_cursor, Some(0xC002));
        frame(&ctx, &mut dbg, &mut m, key(egui::Key::ArrowDown));
        assert_eq!(dbg.mem_cursor, Some(0xC012));
        frame(&ctx, &mut dbg, &mut m, key(egui::Key::ArrowLeft));
        assert_eq!(dbg.mem_cursor, Some(0xC011));

        // several digits in one frame's events: every byte they finish is written
        frame(&ctx, &mut dbg, &mut m, click(at + egui::vec2(2.0, 2.0)));
        frame(&ctx, &mut dbg, &mut m, vec![]);
        frame(&ctx, &mut dbg, &mut m, typed("414243"));
        let got: Vec<u8> = (0..4).map(|i| m.peek_at(space, 0xC000 + i)).collect();
        assert_eq!(got, vec![0x41, 0x42, 0x43, 0x00], "a frame wrote only one of the bytes typed into it");
        assert_eq!(dbg.mem_cursor, Some(0xC003));

        // ... and Escape leaves the editor
        frame(&ctx, &mut dbg, &mut m, key(egui::Key::Escape));
        assert_eq!(dbg.mem_cursor, None);
    }

    #[test]
    fn the_cursor_drags_the_view_along_with_it() {
        let ctx = egui::Context::default();
        let mut m = machine();
        let mut dbg = Debugger::new(true);
        dbg.page = Page::Memory;
        dbg.mem_addr = 0xC000;

        let out = frame(&ctx, &mut dbg, &mut m, vec![]);
        let (at, _) = top_row(&out);
        frame(&ctx, &mut dbg, &mut m, click(at + egui::vec2(2.0, 2.0)));
        frame(&ctx, &mut dbg, &mut m, vec![]);

        // up off the top of the dump
        frame(&ctx, &mut dbg, &mut m, key(egui::Key::ArrowUp));
        assert_eq!(dbg.mem_cursor, Some(0xBFF0));
        assert_eq!(dbg.mem_addr, 0xBFF0, "the dump did not follow the cursor up");

        // and down off the bottom (sixteen rows further on)
        for _ in 0..16 {
            frame(&ctx, &mut dbg, &mut m, key(egui::Key::ArrowDown));
        }
        assert_eq!(dbg.mem_cursor, Some(0xC0F0));
        assert_eq!(dbg.mem_addr, 0xC000, "the dump did not follow the cursor down");
    }
}
