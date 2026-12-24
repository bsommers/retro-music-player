//! A dark theme that nods to the Commodore 64 palette: the deep blue of the
//! start-up screen for surfaces, its light blue as the accent, and the
//! machine's cyan/green/yellow/red for status colours, all toned down so
//! long listening sessions stay easy on the eyes.

use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const BG: Color32 = Color32::from_rgb(0x15, 0x14, 0x2b);
pub const PANEL: Color32 = Color32::from_rgb(0x1d, 0x1b, 0x3a);
pub const PANEL_RAISED: Color32 = Color32::from_rgb(0x28, 0x25, 0x4f);
/// Resting fill of buttons and slider rails; visible on every panel colour.
pub const CONTROL: Color32 = Color32::from_rgb(0x38, 0x33, 0x6c);
pub const INSET: Color32 = Color32::from_rgb(0x0f, 0x0e, 0x20);
pub const BORDER: Color32 = Color32::from_rgb(0x3a, 0x35, 0x6e);
/// C64 light blue.
pub const ACCENT: Color32 = Color32::from_rgb(0x8b, 0x7f, 0xe8);
pub const ACCENT_DIM: Color32 = Color32::from_rgb(0x4a, 0x40, 0xa0);
pub const TEXT: Color32 = Color32::from_rgb(0xdc, 0xda, 0xf5);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8f, 0x8c, 0xb8);
pub const CYAN: Color32 = Color32::from_rgb(0x7a, 0xc8, 0xd2);
pub const GOOD: Color32 = Color32::from_rgb(0x8f, 0xd0, 0x7a);
pub const WARN: Color32 = Color32::from_rgb(0xd9, 0xc8, 0x6a);
pub const ERROR: Color32 = Color32::from_rgb(0xe0, 0x70, 0x6a);

pub fn apply(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.override_text_color = Some(TEXT);
    visuals.panel_fill = PANEL;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.extreme_bg_color = INSET;
    visuals.faint_bg_color = Color32::from_rgb(0x21, 0x1f, 0x42);
    visuals.hyperlink_color = CYAN;
    visuals.warn_fg_color = WARN;
    visuals.error_fg_color = ERROR;
    visuals.selection.bg_fill = ACCENT_DIM;
    visuals.selection.stroke = Stroke::new(1.0, TEXT);

    let radius = CornerRadius::same(4);
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = PANEL;
    w.noninteractive.weak_bg_fill = PANEL;
    w.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_DIM);
    w.noninteractive.corner_radius = radius;
    w.inactive.bg_fill = CONTROL;
    w.inactive.weak_bg_fill = CONTROL;
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    w.inactive.corner_radius = radius;
    w.hovered.bg_fill = ACCENT_DIM;
    w.hovered.weak_bg_fill = ACCENT_DIM;
    w.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    w.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    w.hovered.corner_radius = radius;
    w.active.bg_fill = ACCENT;
    w.active.weak_bg_fill = ACCENT;
    w.active.bg_stroke = Stroke::new(1.0, Color32::WHITE);
    w.active.fg_stroke = Stroke::new(2.0, Color32::WHITE);
    w.active.corner_radius = radius;
    w.open.bg_fill = CONTROL;
    w.open.weak_bg_fill = CONTROL;
    w.open.bg_stroke = Stroke::new(1.0, ACCENT);
    w.open.corner_radius = radius;
    // One look regardless of the system's light/dark setting.
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, visuals.clone());
    ctx.set_visuals_of(egui::Theme::Light, visuals);

    ctx.all_styles_mut(|style| {
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.spacing.interact_size.y = 24.0;
        style.spacing.slider_width = 120.0;
    });
}

/// Window icon: the classic rainbow stripes on a dark rounded tile,
/// drawn in code so no image asset has to ship.
pub fn icon() -> egui::IconData {
    const SIZE: usize = 64;
    let stripes = [ERROR, Color32::from_rgb(0xe0, 0xa0, 0x60), WARN, GOOD, CYAN, ACCENT];
    let mut rgba = Vec::with_capacity(SIZE * SIZE * 4);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (fx, fy) = (x as f32 + 0.5 - 32.0, y as f32 + 0.5 - 32.0);
            // Rounded-square mask.
            let (dx, dy) = ((fx.abs() - 20.0).max(0.0), (fy.abs() - 20.0).max(0.0));
            let inside = (dx * dx + dy * dy).sqrt() <= 10.0;
            let color = if !inside {
                Color32::TRANSPARENT
            } else if (12..52).contains(&x) && (17..47).contains(&y) {
                stripes[(y - 17) / 5]
            } else {
                PANEL_RAISED
            };
            rgba.extend_from_slice(&color.to_array());
        }
    }
    egui::IconData { rgba, width: SIZE as u32, height: SIZE as u32 }
}
