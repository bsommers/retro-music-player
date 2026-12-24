//! Left panel: the configured library sources.

use eframe::egui::{self, RichText};
use retro_library::SourceKind;

use super::{widgets, Main};
use crate::theme;

enum SidebarAction {
    Select(Option<String>),
    Refresh(String),
    Import(String),
    Toggle(String, bool),
}

impl Main {
    pub(super) fn sidebar(&mut self, ui: &mut egui::Ui) {
        let mut action: Option<SidebarAction> = None;

        ui.horizontal(|ui| {
            ui.label(RichText::new("LIBRARIES").size(11.0).color(theme::TEXT_DIM).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .small_button("\u{27f3} All")
                    .on_hover_text("Refresh every enabled library (large collections excluded)")
                    .clicked()
                {
                    let ids: Vec<String> = self
                        .sources
                        .iter()
                        .filter(|e| e.status.source.enabled && !e.status.source.is_heavy())
                        .map(|e| e.status.source.id.clone())
                        .collect();
                    for id in ids {
                        self.refresh_source(&id);
                    }
                }
            });
        });
        ui.add_space(2.0);

        // Buttons pinned to the bottom; the list scrolls above them.
        egui::Panel::bottom("sidebar_actions")
            .frame(egui::Frame::new().inner_margin(egui::Margin { left: 0, right: 0, top: 8, bottom: 0 }))
            .show_separator_line(false)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("Open file\u{2026}").on_hover_text("Play files from disk").clicked() {
                        self.open_file_dialog();
                    }
                    if ui.button("\u{2699} Settings").clicked() {
                        self.open_settings();
                    }
                });
            });

        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            let total: u64 = self
                .sources
                .iter()
                .filter(|e| e.status.source.enabled)
                .map(|e| e.status.state.track_count)
                .sum();
            let all_selected = self.selected_source.is_none();
            if source_row(ui, all_selected, "All libraries", &total.to_string(), true).clicked() {
                action = Some(SidebarAction::Select(None));
            }
            ui.add_space(4.0);

            for entry in &self.sources {
                let source = &entry.status.source;
                let state = &entry.status.state;
                let selected = self.selected_source.as_deref() == Some(source.id.as_str());
                let busy = self.busy_sources.contains(&source.id);

                let count = if source.enabled { state.track_count.to_string() } else { "off".into() };
                let row = source_row(ui, selected, &source.name, &count, source.enabled);
                if row.clicked() {
                    action = Some(SidebarAction::Select(Some(source.id.clone())));
                }
                let row = row.on_hover_text(if source.description.is_empty() {
                    source.kind.label().to_string()
                } else {
                    format!("{}\n{}", source.kind.label(), source.description)
                });
                row.context_menu(|ui| {
                    let label = if source.enabled { "Disable" } else { "Enable" };
                    if ui.button(label).clicked() {
                        action = Some(SidebarAction::Toggle(source.id.clone(), !source.enabled));
                        ui.close();
                    }
                    if ui.button("Refresh").clicked() {
                        action = Some(SidebarAction::Refresh(source.id.clone()));
                        ui.close();
                    }
                });

                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    let mut enabled = source.enabled;
                    if ui
                        .checkbox(&mut enabled, "")
                        .on_hover_text("Include this library in searches")
                        .changed()
                    {
                        action = Some(SidebarAction::Toggle(source.id.clone(), enabled));
                    }
                    if busy {
                        widgets::spinner(ui, 12.0);
                        ui.label(RichText::new("working\u{2026}").size(11.0).color(theme::TEXT_DIM));
                    } else if let Some(error) = &state.last_error {
                        let text = if state.track_count > 0 { "cached" } else { "error" };
                        let color = if state.track_count > 0 { theme::WARN } else { theme::ERROR };
                        widgets::badge(ui, text, color).on_hover_text(error);
                    } else if let Some(at) = state.fetched_at {
                        ui.label(
                            RichText::new(widgets::ago(at)).size(11.0).color(theme::TEXT_DIM),
                        );
                    } else if source.is_heavy() {
                        ui.label(
                            RichText::new("not imported").size(11.0).color(theme::TEXT_DIM),
                        );
                    } else {
                        ui.label(RichText::new("not indexed").size(11.0).color(theme::TEXT_DIM));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_enabled_ui(!busy && source.enabled, |ui| {
                            if source.is_heavy() {
                                if ui
                                    .small_button("Import\u{2026}")
                                    .on_hover_text(
                                        "Download the whole collection (large) into your local \
                                         library",
                                    )
                                    .clicked()
                                {
                                    action = Some(SidebarAction::Import(source.id.clone()));
                                }
                                if state.track_count > 0
                                    && ui
                                        .small_button("\u{27f3}")
                                        .on_hover_text("Re-scan the imported files")
                                        .clicked()
                                {
                                    action = Some(SidebarAction::Refresh(source.id.clone()));
                                }
                            } else if ui
                                .small_button("\u{27f3}")
                                .on_hover_text(match source.kind {
                                    SourceKind::LocalFolder => "Re-scan the folder",
                                    _ => "Re-index from the site",
                                })
                                .clicked()
                            {
                                action = Some(SidebarAction::Refresh(source.id.clone()));
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        });

        match action {
            Some(SidebarAction::Select(id)) => {
                self.selected_source = id;
                self.reload_rows();
            }
            Some(SidebarAction::Refresh(id)) => self.refresh_source(&id),
            Some(SidebarAction::Import(id)) => self.confirm_import = Some(id),
            Some(SidebarAction::Toggle(id, enabled)) => self.set_source_enabled(&id, enabled),
            None => {}
        }
    }
}

/// A full-width selectable row with a right-aligned count.
fn source_row(
    ui: &mut egui::Ui,
    selected: bool,
    name: &str,
    count: &str,
    enabled: bool,
) -> egui::Response {
    let height = 26.0;
    let (rect, response) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            theme::ACCENT_DIM
        } else if response.hovered() {
            theme::PANEL_RAISED
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        let text_color = if !enabled {
            theme::TEXT_DIM
        } else if selected {
            egui::Color32::WHITE
        } else {
            theme::TEXT
        };
        let count_galley = ui.painter().layout_no_wrap(
            count.to_string(),
            egui::FontId::proportional(11.5),
            if selected { text_color } else { theme::TEXT_DIM },
        );
        let count_width = count_galley.size().x;
        ui.painter().galley(
            egui::pos2(rect.right() - 8.0 - count_width, rect.center().y - count_galley.size().y / 2.0),
            count_galley,
            text_color,
        );
        let name_rect = egui::Rect::from_min_max(
            rect.min + egui::vec2(8.0, 0.0),
            egui::pos2(rect.right() - 16.0 - count_width, rect.bottom()),
        );
        let mut job = egui::text::LayoutJob::simple_singleline(
            name.to_string(),
            egui::FontId::proportional(13.5),
            text_color,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(name_rect.width());
        let galley = ui.painter().layout_job(job);
        ui.painter().galley(
            egui::pos2(name_rect.left(), rect.center().y - galley.size().y / 2.0),
            galley,
            text_color,
        );
    }
    response
}
