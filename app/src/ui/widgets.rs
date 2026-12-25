//! Small custom-painted widgets and text formatting helpers.

use std::time::{SystemTime, UNIX_EPOCH};

use eframe::egui::{self, pos2, vec2, Color32, Rect, Sense, Stroke};

use crate::theme;

/// `m:ss`, or `h:mm:ss` from one hour up.
pub fn format_time(seconds: f64) -> String {
    let total = if seconds.is_finite() && seconds > 0.0 { seconds as u64 } else { 0 };
    let (h, m, s) = (total / 3600, (total / 60) % 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

/// "just now", "5 min ago", "3 h ago", "12 days ago" for a Unix timestamp.
pub fn ago(timestamp: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let age = now.saturating_sub(timestamp);
    match age {
        0..=89 => "just now".to_string(),
        90..=5399 => format!("{} min ago", age / 60),
        5400..=129_599 => format!("{} h ago", age / 3600),
        _ => format!("{} days ago", age / 86_400),
    }
}

/// Oscilloscope trace of the most recent output samples.
pub fn scope(ui: &mut egui::Ui, samples: &[f32], size: egui::Vec2, active: bool) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme::INSET);
    let mid = rect.center().y;
    painter.line_segment(
        [pos2(rect.left() + 4.0, mid), pos2(rect.right() - 4.0, mid)],
        Stroke::new(1.0, theme::BORDER),
    );
    if samples.len() < 2 || !active {
        return;
    }
    // One point per two pixels is plenty and keeps the path short.
    let points = ((rect.width() / 2.0) as usize).clamp(2, samples.len());
    let half = rect.height() * 0.5 - 3.0;
    let line: Vec<egui::Pos2> = (0..points)
        .map(|i| {
            let t = i as f32 / (points - 1) as f32;
            let sample = samples[((t * (samples.len() - 1) as f32) as usize).min(samples.len() - 1)];
            pos2(
                rect.left() + 4.0 + t * (rect.width() - 8.0),
                mid - sample.clamp(-1.0, 1.0) * half,
            )
        })
        .collect();
    painter.add(egui::Shape::line(line, Stroke::new(1.5, theme::CYAN)));
}

fn level_color(level: f32) -> Color32 {
    if level > 0.9 {
        theme::ERROR
    } else if level > 0.7 {
        theme::WARN
    } else {
        theme::GOOD
    }
}

/// A row of vertical bars, one per channel.
pub fn channel_meters(ui: &mut egui::Ui, levels: &[f32], size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 4.0, theme::INSET);
    if levels.is_empty() {
        return;
    }
    let inner = rect.shrink(4.0);
    let gap = if levels.len() > 32 { 1.0 } else { 2.0 };
    let width = ((inner.width() + gap) / levels.len() as f32 - gap).clamp(1.0, 14.0);
    for (i, &level) in levels.iter().enumerate() {
        let x = inner.left() + i as f32 * (width + gap);
        if x + width > inner.right() + 0.5 {
            break;
        }
        let level = level.clamp(0.0, 1.0);
        let slot = Rect::from_min_size(pos2(x, inner.top()), vec2(width, inner.height()));
        painter.rect_filled(slot, 1.0, theme::PANEL);
        if level > 0.0 {
            let height = (inner.height() * level.sqrt()).max(1.0);
            let bar =
                Rect::from_min_size(pos2(x, inner.bottom() - height), vec2(width, height));
            // Brighter as the channel gets louder.
            let color = theme::ACCENT_DIM.lerp_to_gamma(theme::CYAN, level.sqrt());
            painter.rect_filled(bar, 1.0, color);
        }
    }
}

/// Horizontal stereo peak meter (two thin bars).
pub fn peak_meter(ui: &mut egui::Ui, peak: [f32; 2], size: egui::Vec2) {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter_at(rect);
    let bar_height = (rect.height() - 2.0) / 2.0;
    for (i, &level) in peak.iter().enumerate() {
        let top = rect.top() + i as f32 * (bar_height + 2.0);
        let slot = Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), bar_height));
        painter.rect_filled(slot, 1.0, theme::INSET);
        let level = level.clamp(0.0, 1.0);
        if level > 0.0 {
            let bar = Rect::from_min_size(slot.min, vec2(rect.width() * level.sqrt(), bar_height));
            painter.rect_filled(bar, 1.0, level_color(level));
        }
    }
}

/// A busy indicator. Unlike `egui::Spinner` it asks for repaints at a fixed
/// modest rate, so a hidden or occluded window (where vsync does not pace
/// frames) cannot spin a CPU core while a job runs.
pub fn spinner(ui: &mut egui::Ui, size: f32) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(50));
        let time = ui.input(|i| i.time);
        let radius = size * 0.5 - 1.5;
        let start = time * std::f64::consts::TAU * 0.9;
        let points: Vec<egui::Pos2> = (0..=16)
            .map(|i| {
                let angle = (start + i as f64 / 16.0 * std::f64::consts::TAU * 0.7) as f32;
                rect.center() + radius * vec2(angle.cos(), angle.sin())
            })
            .collect();
        ui.painter().add(egui::Shape::line(points, Stroke::new(2.0, theme::ACCENT)));
    }
    response
}

/// Transport symbols, painted as shapes so they never depend on a font
/// having the glyph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Previous,
    Play,
    Pause,
    Stop,
    Next,
}

fn paint_icon(painter: &egui::Painter, icon: Icon, center: egui::Pos2, color: Color32) {
    let triangle = |tip_x: f32, base_x: f32| {
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(base_x, center.y - 6.0),
                pos2(tip_x, center.y),
                pos2(base_x, center.y + 6.0),
            ],
            color,
            Stroke::NONE,
        ));
    };
    let bar = |left: f32, width: f32| {
        painter.rect_filled(
            Rect::from_min_size(pos2(left, center.y - 6.0), vec2(width, 12.0)),
            0.0,
            color,
        );
    };
    match icon {
        Icon::Play => triangle(center.x + 6.0, center.x - 4.0),
        Icon::Pause => {
            bar(center.x - 5.5, 4.0);
            bar(center.x + 1.5, 4.0);
        }
        Icon::Stop => bar(center.x - 6.0, 12.0),
        Icon::Next => {
            triangle(center.x + 3.5, center.x - 6.5);
            bar(center.x + 4.0, 2.5);
        }
        Icon::Previous => {
            triangle(center.x - 3.5, center.x + 6.5);
            bar(center.x - 6.5, 2.5);
        }
    }
}

/// A transport button showing a painted [`Icon`]. Returns true when clicked.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tip: &str, enabled: bool) -> bool {
    let response = ui.add_enabled(enabled, egui::Button::new("").min_size(vec2(34.0, 28.0)));
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, tip));
    if ui.is_rect_visible(response.rect) {
        let color = if enabled {
            ui.style().interact(&response).fg_stroke.color
        } else {
            theme::TEXT_DIM.gamma_multiply(0.45)
        };
        paint_icon(ui.painter(), icon, response.rect.center(), color);
    }
    response.on_hover_text(tip).clicked()
}

/// A small rounded tag, used for format names and status badges.
pub fn badge(ui: &mut egui::Ui, text: &str, color: Color32) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        egui::FontId::proportional(11.0),
        color,
    );
    let size = galley.size() + vec2(10.0, 4.0);
    let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, 3.0, color.gamma_multiply(0.18));
        ui.painter().galley(rect.min + vec2(5.0, 2.0), galley, color);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_time_and_size() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(75.9), "1:15");
        assert_eq!(format_time(3723.0), "1:02:03");
        assert_eq!(format_time(f64::NAN), "0:00");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(2048), "2 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }
}

#[cfg(test)]
mod glyph_tests {
    use eframe::egui;

    /// Every `\u{..}` escape in the UI sources must have a glyph in the fonts
    /// the app ships, or it renders as a hollow box.
    #[test]
    fn ui_glyphs_are_in_the_bundled_fonts() {
        let sources = [
            include_str!("browser.rs"),
            include_str!("mod.rs"),
            include_str!("settings.rs"),
            include_str!("sidebar.rs"),
            include_str!("transport.rs"),
        ];
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let mut output = ctx.run_ui(egui::RawInput::default(), |_| {});
        output.textures_delta.clear();
        let font = egui::FontId::proportional(14.0);
        let mut missing = Vec::new();
        for source in sources {
            for part in source.split("\\u{").skip(1) {
                let hex = part.split('}').next().unwrap_or("");
                let Some(c) = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) else {
                    continue;
                };
                if !ctx.fonts_mut(|f| f.has_glyph(&font, c)) {
                    missing.push(format!("U+{:04X}", c as u32));
                }
            }
        }
        missing.sort();
        missing.dedup();
        assert!(missing.is_empty(), "no glyph for {missing:?}");
    }
}
