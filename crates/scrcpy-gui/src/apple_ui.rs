use eframe::egui::{
    self, pos2, vec2, Align2, Color32, FontData, FontDefinitions, FontFamily, FontId, Frame,
    Margin, Pos2, Rect, Response, Rounding, Sense, Shadow, Stroke, Ui,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy)]
pub struct ApplePalette {
    pub bg_canvas: Color32,
    pub surface: Color32,
    pub surface_hover: Color32,
    pub secondary_fill: Color32,
    pub segment_active: Color32,
    pub border: Color32,
    pub divider: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub accent_blue: Color32,
    pub accent_blue_hover: Color32,
    pub accent_green: Color32,
    pub accent_red: Color32,
    pub badge_tint: Color32,
    pub shadow: Shadow,
}

impl ApplePalette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self {
                bg_canvas: Color32::from_rgb(245, 245, 247),      // #F5F5F7
                surface: Color32::from_rgb(255, 255, 255),        // #FFFFFF
                surface_hover: Color32::from_rgb(248, 248, 250),
                secondary_fill: Color32::from_rgb(235, 235, 240), // #EBEBF0
                segment_active: Color32::from_rgb(255, 255, 255),
                border: Color32::from_rgba_unmultiplied(0, 0, 0, 18),
                divider: Color32::from_rgba_unmultiplied(60, 60, 67, 26),
                text_primary: Color32::from_rgb(29, 29, 31),      // #1D1D1F
                text_secondary: Color32::from_rgb(134, 134, 139), // #86868B
                accent_blue: Color32::from_rgb(0, 122, 255),      // #007AFF
                accent_blue_hover: Color32::from_rgb(0, 108, 230),
                accent_green: Color32::from_rgb(52, 199, 89),     // #34C759
                accent_red: Color32::from_rgb(255, 59, 48),       // #FF3B30
                badge_tint: Color32::from_rgba_unmultiplied(0, 122, 255, 22),
                shadow: Shadow {
                    offset: vec2(0.0, 2.0),
                    blur: 10.0,
                    spread: 0.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 10),
                },
            },
            ThemeMode::Dark => Self {
                bg_canvas: Color32::from_rgb(18, 18, 20),         // #121214
                surface: Color32::from_rgb(28, 28, 30),           // #1C1C1E
                surface_hover: Color32::from_rgb(38, 38, 42),
                secondary_fill: Color32::from_rgb(44, 44, 46),    // #2C2C2E
                segment_active: Color32::from_rgb(72, 72, 76),
                border: Color32::from_rgba_unmultiplied(255, 255, 255, 22),
                divider: Color32::from_rgba_unmultiplied(255, 255, 255, 20),
                text_primary: Color32::from_rgb(245, 245, 247),   // #F5F5F7
                text_secondary: Color32::from_rgb(152, 152, 157), // #98989D
                accent_blue: Color32::from_rgb(10, 132, 255),     // #0A84FF
                accent_blue_hover: Color32::from_rgb(36, 148, 255),
                accent_green: Color32::from_rgb(48, 209, 88),     // #30D158
                accent_red: Color32::from_rgb(255, 69, 58),       // #FF453A
                badge_tint: Color32::from_rgba_unmultiplied(10, 132, 255, 34),
                shadow: Shadow {
                    offset: vec2(0.0, 4.0),
                    blur: 14.0,
                    spread: 0.0,
                    color: Color32::from_rgba_unmultiplied(0, 0, 0, 55),
                },
            },
        }
    }
}

pub fn install_clean_fonts(ctx: &egui::Context) {
    let candidates = [
        "C:\\Windows\\Fonts\\segoeui.ttf",
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/Supplemental/Arial.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut defs = FontDefinitions::default();
            defs.font_data
                .insert("clean_sans".to_owned(), FontData::from_owned(bytes).into());
            if let Some(fam) = defs.families.get_mut(&FontFamily::Proportional) {
                fam.insert(0, "clean_sans".to_owned());
            }
            ctx.set_fonts(defs);
            break;
        }
    }
}

pub fn apply_visuals(ctx: &egui::Context, mode: ThemeMode) -> ApplePalette {
    let p = ApplePalette::for_mode(mode);
    let mut visuals = match mode {
        ThemeMode::Light => egui::Visuals::light(),
        ThemeMode::Dark => egui::Visuals::dark(),
    };
    visuals.panel_fill = p.bg_canvas;
    visuals.window_fill = p.surface;
    visuals.extreme_bg_color = p.secondary_fill;
    visuals.faint_bg_color = p.secondary_fill;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.bg_fill = p.secondary_fill;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.rounding = Rounding::same(8.0);
    visuals.widgets.hovered.bg_fill = p.surface_hover;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.rounding = Rounding::same(8.0);
    visuals.widgets.active.bg_fill = p.accent_blue;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.rounding = Rounding::same(8.0);
    visuals.selection.bg_fill = p.accent_blue.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent_blue);
    ctx.set_visuals(visuals);

    ctx.style_mut(|style| {
        style.interaction.selectable_labels = false;
        style.spacing.item_spacing = vec2(8.0, 8.0);
    });
    p
}

pub fn elevated_card(p: &ApplePalette) -> Frame {
    Frame::none()
        .fill(p.surface)
        .stroke(Stroke::new(1.0_f32, p.border))
        .rounding(Rounding::same(14.0))
        .shadow(p.shadow)
        .inner_margin(Margin::same(20.0))
}

/// Apple iOS/macOS style animated pill toggle switch.
pub fn ios_switch(ui: &mut Ui, on: &mut bool, p: &ApplePalette) -> Response {
    let desired_size = vec2(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }

    let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
    let bg = lerp_color(p.secondary_fill, p.accent_green, how_on);
    let radius = rect.height() * 0.5;
    ui.painter().rect_filled(rect, Rounding::same(radius), bg);

    let knob_r = radius - 2.0;
    let start_x = rect.left() + radius;
    let end_x = rect.right() - radius;
    let cx = start_x + (end_x - start_x) * how_on;
    let center = pos2(cx, rect.center().y);

    ui.painter().circle_filled(
        center + vec2(0.0, 1.0),
        knob_r,
        Color32::from_rgba_unmultiplied(0, 0, 0, 30),
    );
    ui.painter().circle_filled(center, knob_r, Color32::WHITE);
    response
}

/// Apple macOS System Settings style segmented control.
pub fn segmented_control<T: Copy + PartialEq>(
    ui: &mut Ui,
    current: &mut T,
    options: &[(T, &str)],
    p: &ApplePalette,
) {
    Frame::none()
        .fill(p.secondary_fill)
        .rounding(Rounding::same(8.0))
        .inner_margin(Margin::same(2.5))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(2.0, 0.0);
            ui.horizontal(|ui| {
                for (val, label) in options {
                    let active = *current == *val;
                    let font = FontId::proportional(12.5);
                    let galley = ui.painter().layout_no_wrap(
                        (*label).to_owned(),
                        font.clone(),
                        p.text_primary,
                    );
                    let size = vec2(galley.size().x + 20.0, 24.0);
                    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
                    if resp.clicked() {
                        *current = *val;
                    }
                    if active {
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(6.0),
                            p.segment_active,
                        );
                        ui.painter().rect_stroke(
                            rect,
                            Rounding::same(6.0),
                            Stroke::new(0.5_f32, p.border),
                        );
                    } else if resp.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            Rounding::same(6.0),
                            p.surface_hover.gamma_multiply(0.5),
                        );
                    }
                    let text_col = if active { p.text_primary } else { p.text_secondary };
                    ui.painter().text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        font,
                        text_col,
                    );
                }
            });
        });
}

/// Primary full-width Apple System Blue capsule button.
pub fn primary_action_button(ui: &mut Ui, label: &str, p: &ApplePalette) -> Response {
    let size = vec2(ui.available_width(), 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.is_pointer_button_down_on() {
        p.accent_blue.gamma_multiply(0.85)
    } else if resp.hovered() {
        p.accent_blue_hover
    } else {
        p.accent_blue
    };
    ui.painter().rect_filled(rect, Rounding::same(9.0), fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.5),
        Color32::WHITE,
    );
    resp
}

/// Subtle secondary full-width button.
pub fn secondary_action_button(ui: &mut Ui, label: &str, p: &ApplePalette) -> Response {
    let size = vec2(ui.available_width(), 32.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let fill = if resp.hovered() {
        p.surface_hover
    } else {
        p.secondary_fill
    };
    ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.5),
        p.text_primary,
    );
    resp
}

/// Compact pill button (e.g. "Connect" or "Refresh").
pub fn compact_button(ui: &mut Ui, label: &str, primary: bool, p: &ApplePalette) -> Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font.clone(), p.text_primary);
    let size = vec2(galley.size().x + 24.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let (fill, fg) = if primary {
        let f = if resp.hovered() {
            p.accent_blue_hover
        } else {
            p.accent_blue
        };
        (f, Color32::WHITE)
    } else {
        let f = if resp.hovered() {
            p.surface_hover
        } else {
            p.secondary_fill
        };
        (f, p.text_primary)
    };
    ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
    if !primary {
        ui.painter()
            .rect_stroke(rect, Rounding::same(8.0), Stroke::new(1.0_f32, p.border));
    }
    ui.painter()
        .text(rect.center(), Align2::CENTER_CENTER, label, font, fg);
    resp
}

/// Selectable device row with Apple radio check indicator.
pub fn device_row(
    ui: &mut Ui,
    title: &str,
    subtitle: &str,
    selected: bool,
    p: &ApplePalette,
) -> Response {
    let size = vec2(ui.available_width(), 44.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let bg = if selected {
        p.badge_tint
    } else if resp.hovered() {
        p.secondary_fill.gamma_multiply(0.6)
    } else {
        p.secondary_fill.gamma_multiply(0.35)
    };
    ui.painter().rect_filled(rect, Rounding::same(9.0), bg);
    if selected {
        ui.painter().rect_stroke(
            rect,
            Rounding::same(9.0),
            Stroke::new(1.0_f32, p.accent_blue.gamma_multiply(0.65)),
        );
    }

    // Radio circle
    let radio_c = pos2(rect.left() + 18.0, rect.center().y);
    if selected {
        ui.painter().circle_filled(radio_c, 7.5, p.accent_blue);
        ui.painter().circle_filled(radio_c, 3.0, Color32::WHITE);
    } else {
        ui.painter()
            .circle_stroke(radio_c, 7.0, Stroke::new(1.2_f32, p.text_secondary));
    }

    ui.painter().text(
        pos2(rect.left() + 34.0, rect.top() + 14.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(13.0),
        p.text_primary,
    );
    ui.painter().text(
        pos2(rect.left() + 34.0, rect.bottom() - 12.0),
        Align2::LEFT_CENTER,
        subtitle,
        FontId::proportional(11.0),
        p.text_secondary,
    );
    resp
}

/// Circular tinted SF-Symbol-like icon badge for USB Cable.
pub fn paint_usb_badge(ui: &mut Ui, p: &ApplePalette) {
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
    let c = rect.center();
    ui.painter().circle_filled(c, 17.0, p.badge_tint);
    let stroke = Stroke::new(1.7_f32, p.accent_blue);
    // Clean USB connector head + cord stem
    let head = Rect::from_center_size(c - vec2(0.0, 2.5), vec2(10.0, 9.0));
    ui.painter().rect_stroke(head, Rounding::same(2.0), stroke);
    ui.painter().line_segment(
        [pos2(c.x - 2.5, head.top() - 3.5), pos2(c.x - 2.5, head.top())],
        stroke,
    );
    ui.painter().line_segment(
        [pos2(c.x + 2.5, head.top() - 3.5), pos2(c.x + 2.5, head.top())],
        stroke,
    );
    ui.painter()
        .line_segment([pos2(c.x, head.bottom()), pos2(c.x, c.y + 8.5)], stroke);
}

/// Circular tinted SF-Symbol-like icon badge for Wi-Fi.
pub fn paint_wifi_badge(ui: &mut Ui, p: &ApplePalette) {
    let (rect, _) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::hover());
    let c = rect.center();
    ui.painter().circle_filled(c, 17.0, p.badge_tint);
    let base = pos2(c.x, c.y + 6.0);
    ui.painter().circle_filled(base, 2.0, p.accent_blue);
    draw_arc(ui.painter(), base, 6.0, -2.35, -0.79, Stroke::new(1.7_f32, p.accent_blue));
    draw_arc(ui.painter(), base, 10.5, -2.35, -0.79, Stroke::new(1.7_f32, p.accent_blue));
}

fn draw_arc(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    start_angle: f32,
    end_angle: f32,
    stroke: Stroke,
) {
    let steps = 16;
    let pts: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let t = i as f32 / steps as f32;
            let a = start_angle + (end_angle - start_angle) * t;
            pos2(center.x + radius * a.cos(), center.y + radius * a.sin())
        })
        .collect();
    painter.add(egui::Shape::line(pts, stroke));
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 * inv + b.r() as f32 * t) as u8,
        (a.g() as f32 * inv + b.g() as f32 * t) as u8,
        (a.b() as f32 * inv + b.b() as f32 * t) as u8,
        (a.a() as f32 * inv + b.a() as f32 * t) as u8,
    )
}
