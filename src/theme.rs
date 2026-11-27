//! 主题色板与通用视觉元素。
//!
//! 所有面板都显式使用 Palette 填充，避免透明 Frame 落到窗口清除色上。

use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, Stroke, Visuals};

pub const ACCENT: Color32 = Color32::from_rgb(0xF6, 0x82, 0x1F);
pub const SUCCESS: Color32 = Color32::from_rgb(0x2E, 0xB8, 0x5C);

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg: Color32,
    pub panel: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub border: Color32,
    pub input: Color32,
    /// 复选框、输入框等控件边框，需比卡片边框更明显。
    pub control_border: Color32,
    /// 放在橙色按钮上的文字颜色。
    pub on_accent: Color32,
    pub success: Color32,
    pub warn: Color32,
    pub danger: Color32,
}

pub fn palette(dark: bool) -> Palette {
    if dark {
        Palette {
            dark,
            bg: Color32::from_rgb(0x17, 0x19, 0x1C),
            panel: Color32::from_rgb(0x20, 0x23, 0x28),
            sidebar: Color32::from_rgb(0x1D, 0x20, 0x24),
            card: Color32::from_rgb(0x22, 0x25, 0x2A),
            text: Color32::from_rgb(0xE6, 0xE8, 0xEB),
            muted: Color32::from_rgb(0x9A, 0xA0, 0xA6),
            border: Color32::from_rgb(0x2C, 0x30, 0x36),
            input: Color32::from_rgb(0x1B, 0x1E, 0x22),
            control_border: Color32::from_rgb(0x5A, 0x63, 0x70),
            on_accent: Color32::from_rgb(0x14, 0x16, 0x18),
            success: Color32::from_rgb(0x4A, 0xDE, 0x80),
            warn: Color32::from_rgb(0xFB, 0xBF, 0x24),
            danger: Color32::from_rgb(0xF8, 0x71, 0x71),
        }
    } else {
        Palette {
            dark,
            bg: Color32::from_rgb(0xF2, 0xF3, 0xF6),
            panel: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            sidebar: Color32::from_rgb(0xEA, 0xED, 0xF1),
            card: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            text: Color32::from_rgb(0x1B, 0x1F, 0x24),
            muted: Color32::from_rgb(0x5E, 0x66, 0x73),
            border: Color32::from_rgb(0xD8, 0xDD, 0xE4),
            input: Color32::from_rgb(0xF6, 0xF7, 0xF9),
            control_border: Color32::from_rgb(0x9A, 0xA5, 0xB1),
            on_accent: Color32::from_rgb(0x1B, 0x14, 0x08),
            success: Color32::from_rgb(0x15, 0x80, 0x3D),
            warn: Color32::from_rgb(0x92, 0x40, 0x0E),
            danger: Color32::from_rgb(0xB4, 0x1B, 0x18),
        }
    }
}

pub fn apply(ctx: &egui::Context, dark: bool) {
    let p = palette(dark);
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    v.dark_mode = dark;
    v.override_text_color = Some(p.text);
    v.panel_fill = p.bg;
    v.window_fill = p.bg;
    v.extreme_bg_color = p.input;
    v.faint_bg_color = if dark {
        Color32::from_rgb(0x1F, 0x22, 0x27)
    } else {
        Color32::from_rgb(0xFA, 0xFB, 0xFC)
    };
    v.window_stroke = Stroke::new(1.0_f32, p.border);
    v.window_corner_radius = CornerRadius::same(12);
    v.menu_corner_radius = CornerRadius::same(8);
    v.selection.bg_fill = ACCENT.gamma_multiply(if dark { 0.35 } else { 0.22 });
    v.selection.stroke = Stroke::new(1.0_f32, if dark { ACCENT } else { accent_text(false) });
    v.hyperlink_color = if dark {
        Color32::from_rgb(0xF8, 0xA0, 0x4C)
    } else {
        Color32::from_rgb(0xB2, 0x50, 0x00)
    };
    v.widgets.noninteractive.bg_fill = p.panel;
    v.widgets.noninteractive.weak_bg_fill = p.panel;
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.muted);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.border);
    v.widgets.noninteractive.corner_radius = CornerRadius::same(10);
    v.widgets.inactive.bg_fill = if dark {
        Color32::from_rgb(0x30, 0x35, 0x3C)
    } else {
        Color32::from_rgb(0xE9, 0xEC, 0xF0)
    };
    v.widgets.inactive.weak_bg_fill = v.widgets.inactive.bg_fill;
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.inactive.bg_stroke = Stroke::new(1.4_f32, p.control_border);
    v.widgets.inactive.corner_radius = CornerRadius::same(8);
    v.widgets.hovered.bg_fill = if dark {
        Color32::from_rgb(0x34, 0x39, 0x40)
    } else {
        Color32::from_rgb(0xDD, 0xE3, 0xEA)
    };
    v.widgets.hovered.weak_bg_fill = v.widgets.hovered.bg_fill;
    v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.hovered.bg_stroke = Stroke::new(1.6_f32, p.control_border);
    v.widgets.hovered.corner_radius = CornerRadius::same(8);
    v.widgets.active.bg_fill = if dark {
        Color32::from_rgb(0x3C, 0x42, 0x4A)
    } else {
        Color32::from_rgb(0xD2, 0xD9, 0xE1)
    };
    v.widgets.active.weak_bg_fill = v.widgets.active.bg_fill;
    v.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.active.bg_stroke = Stroke::new(1.6_f32, p.control_border);
    v.widgets.active.corner_radius = CornerRadius::same(8);
    v.widgets.open.bg_fill = v.widgets.hovered.bg_fill;
    v.widgets.open.weak_bg_fill = v.widgets.hovered.weak_bg_fill;
    v.widgets.open.fg_stroke = Stroke::new(1.0_f32, p.text);
    v.widgets.open.bg_stroke = Stroke::new(1.4_f32, p.control_border);
    v.text_edit_bg_color = Some(p.input);

    let mut style = (*ctx.style()).clone();
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.interact_size.y = 28.0;
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(20.0));
    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(14.0));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(12.0));
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        egui::FontId::new(12.5, egui::FontFamily::Monospace),
    );
    style.visuals.override_text_color = Some(p.text);
    ctx.set_style(style);
    // 主题切换发生在帧中途，当前帧的部分控件仍持有旧 Style；请求下一帧，避免残留一帧的错色。
    ctx.request_repaint();
}

/// 高对比度复选框：自绘 18px 方框，避免 egui 默认 Checkbox 在深色卡片上只剩一圈暗边。
pub fn checkbox(ui: &mut egui::Ui, checked: &mut bool, label: &str) -> egui::Response {
    let p = palette(ui.ctx().style().visuals.dark_mode);
    let enabled = ui.is_enabled();
    let font = egui::FontId::proportional(14.0);
    let galley = if label.is_empty() {
        None
    } else {
        Some(
            ui.painter()
                .layout_no_wrap(label.to_owned(), font.clone(), p.text),
        )
    };
    let gap = if galley.is_some() { 7.0 } else { 0.0 };
    let text_w = galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let height = 22.0;
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(18.0 + gap + text_w, height),
        egui::Sense::click(),
    );
    if response.clicked() && enabled {
        *checked = !*checked;
    }
    let visuals = if !enabled {
        p.muted.gamma_multiply(0.7)
    } else if response.hovered() {
        ACCENT
    } else {
        p.control_border
    };
    let box_rect = egui::Rect::from_min_size(
        egui::pos2(rect.min.x, rect.center().y - 9.0),
        egui::vec2(18.0, 18.0),
    );
    let fill = if *checked { ACCENT } else { p.input };
    if *checked && enabled {
        ui.painter()
            .rect_filled(box_rect, CornerRadius::same(4), fill);
        let stroke = Stroke::new(2.0_f32, p.on_accent);
        let c = box_rect.center();
        ui.painter().line_segment(
            [
                egui::pos2(box_rect.left() + 4.0, c.y),
                egui::pos2(c.x - 1.0, box_rect.bottom() - 4.0),
            ],
            stroke,
        );
        ui.painter().line_segment(
            [
                egui::pos2(c.x - 1.0, box_rect.bottom() - 4.0),
                egui::pos2(box_rect.right() - 3.0, box_rect.top() + 4.0),
            ],
            stroke,
        );
    } else {
        ui.painter()
            .rect_filled(box_rect, CornerRadius::same(4), fill);
    }
    ui.painter().rect_stroke(
        box_rect,
        CornerRadius::same(4),
        Stroke::new(if response.hovered() { 2.0 } else { 1.6_f32 }, visuals),
        egui::StrokeKind::Inside,
    );
    if let Some(g) = galley {
        ui.painter().galley(
            egui::pos2(rect.min.x + 18.0 + gap, rect.center().y - g.size().y / 2.0),
            g,
            p.text,
        );
    }
    response
}

pub fn success(dark: bool) -> Color32 {
    palette(dark).success
}

pub fn warn(dark: bool) -> Color32 {
    palette(dark).warn
}

pub fn danger(dark: bool) -> Color32 {
    palette(dark).danger
}

pub fn muted_color(ctx: &egui::Context) -> Color32 {
    palette(ctx.style().visuals.dark_mode).muted
}

pub fn card(dark: bool) -> Frame {
    let p = palette(dark);
    Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0_f32, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

pub fn panel_frame(dark: bool) -> Frame {
    let p = palette(dark);
    Frame::new()
        .fill(p.panel)
        .inner_margin(Margin::symmetric(18, 10))
}

pub fn accent_text(dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(0xF8, 0xA0, 0x4C)
    } else {
        Color32::from_rgb(0xB2, 0x45, 0x00)
    }
}

pub fn pill(ui: &mut egui::Ui, text: &str, color: Color32) {
    let p = palette(ui.ctx().style().visuals.dark_mode);
    let color = if color == ACCENT {
        accent_text(p.dark)
    } else {
        color
    };
    let galley =
        ui.painter()
            .layout_no_wrap(text.to_owned(), egui::FontId::proportional(12.0), color);
    let pad = egui::vec2(8.0, 4.0);
    let (rect, _) = ui.allocate_exact_size(galley.size() + pad * 2.0, egui::Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::same(20), color.gamma_multiply(0.14));
    ui.painter().galley(rect.min + pad, galley, color);
    let _ = p;
}
