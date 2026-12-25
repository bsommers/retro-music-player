//! Search bar and the track table.

use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use retro_library::{FormatFilter, Track, TrackFormat};

use super::{widgets, Main, Notice};
use crate::theme;

const ROW_HEIGHT: f32 = 24.0;

enum RowAction {
    Select(usize),
    Play(usize),
    Save(usize),
    Open(usize),
}

fn format_color(format: TrackFormat) -> egui::Color32 {
    match format {
        TrackFormat::Mid => theme::WARN,
        TrackFormat::Mod => theme::CYAN,
        TrackFormat::Xm => theme::GOOD,
        TrackFormat::It => theme::ACCENT,
        TrackFormat::S3m => egui::Color32::from_rgb(0xd8, 0x9a, 0xc8),
        TrackFormat::Ahx => egui::Color32::from_rgb(0xe0, 0xa0, 0x60),
        TrackFormat::Other => theme::TEXT_DIM,
    }
}

fn same_track(a: &Track, b: &Track) -> bool {
    a.id == b.id && a.source_id == b.source_id
}

fn cell_text(ui: &mut egui::Ui, text: impl Into<egui::WidgetText>) {
    ui.add(egui::Label::new(text).selectable(false).truncate());
}

impl Main {
    pub(super) fn search_bar(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        ui.horizontal(|ui| {
            let width = (ui.available_width() - 470.0).clamp(160.0, 460.0);
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .hint_text("\u{1f50d} Search title, game, author or file name")
                    .desired_width(width),
            );
            if std::mem::take(&mut self.focus_search) {
                response.request_focus();
            }
            changed |= response.changed();
            let submitted =
                response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if !self.query.is_empty() && ui.small_button("\u{00d7}").on_hover_text("Clear").clicked() {
                self.query.clear();
                changed = true;
            }

            ui.add_space(4.0);
            for filter in FormatFilter::ALL {
                if ui.selectable_label(self.filter == filter, filter.label()).clicked()
                    && self.filter != filter
                {
                    self.filter = filter;
                    changed = true;
                }
            }

            // Sites that can be searched beyond what is already indexed.
            let remote: Vec<String> = self
                .sources
                .iter()
                .filter(|e| e.remote_search && e.status.source.enabled)
                .filter(|e| match &self.selected_source {
                    Some(id) => &e.status.source.id == id,
                    None => true,
                })
                .map(|e| e.status.source.id.clone())
                .collect();
            if !remote.is_empty() {
                ui.add_space(4.0);
                let query = self.query.trim().to_string();
                let searching = self.jobs.keys().any(|k| k.starts_with("search:"));
                let button = ui
                    .add_enabled(
                        !query.is_empty() && !searching,
                        egui::Button::new("Search online"),
                    )
                    .on_hover_text(
                        "Ask the site itself for this query and add the results to the catalog",
                    )
                    .on_disabled_hover_text("Type a query first");
                let enter = submitted && !query.is_empty() && !searching;
                if button.clicked() || enter {
                    for id in &remote {
                        self.worker.search_remote(id, &query);
                    }
                    self.notice = Some(Notice::info(format!("Searching online for \"{query}\"")));
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let count = if self.rows_truncated {
                    format!("first {} tracks", self.rows.len())
                } else if self.rows.len() == 1 {
                    "1 track".to_string()
                } else {
                    format!("{} tracks", self.rows.len())
                };
                ui.colored_label(theme::TEXT_DIM, count);
            });
        });
        if changed {
            self.reload_rows();
        }
    }

    pub(super) fn track_table(&mut self, ui: &mut egui::Ui) {
        if self.rows.is_empty() {
            self.empty_state(ui);
            return;
        }
        let mut action: Option<RowAction> = None;
        let playing = self.now_playing.clone();
        let loading_ticket = self.loading.is_some();
        let queued = self.playlist.current().cloned();
        let saving: Vec<String> =
            self.jobs.keys().filter(|k| k.starts_with("save:")).cloned().collect();
        let opening: Vec<String> =
            self.jobs.keys().filter(|k| k.starts_with("expand:")).cloned().collect();

        let header_text = |ui: &mut egui::Ui, text: &str| {
            ui.label(RichText::new(text).size(11.0).color(theme::TEXT_DIM).strong());
        };
        TableBuilder::new(ui)
            .striped(true)
            .sense(egui::Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(22.0))
            .column(Column::remainder().at_least(160.0).clip(true))
            .column(Column::initial(210.0).at_least(80.0).clip(true).resizable(true))
            .column(Column::initial(130.0).at_least(60.0).clip(true).resizable(true))
            .column(Column::exact(52.0))
            .column(Column::exact(64.0))
            .column(Column::initial(150.0).at_least(60.0).clip(true).resizable(true))
            .column(Column::exact(64.0))
            .header(22.0, |mut header| {
                header.col(|_| {});
                header.col(|ui| header_text(ui, "TITLE"));
                header.col(|ui| header_text(ui, "GAME / COLLECTION"));
                header.col(|ui| header_text(ui, "AUTHOR"));
                header.col(|ui| header_text(ui, "FORMAT"));
                header.col(|ui| header_text(ui, "SIZE"));
                header.col(|ui| header_text(ui, "LIBRARY"));
                header.col(|_| {});
            })
            .body(|body| {
                body.rows(ROW_HEIGHT, self.rows.len(), |mut row| {
                    let index = row.index();
                    let track = &self.rows[index];
                    let is_playing = playing.as_ref().is_some_and(|p| same_track(p, track));
                    let is_loading = loading_ticket
                        && queued.as_ref().is_some_and(|q| same_track(q, track));
                    row.set_selected(self.selected_row == Some(index));

                    row.col(|ui| {
                        if is_loading {
                            widgets::spinner(ui, 12.0);
                        } else if is_playing {
                            ui.colored_label(theme::ACCENT, "\u{25b6}");
                        }
                    });
                    row.col(|ui| {
                        let mut text = RichText::new(&track.title);
                        if is_playing {
                            text = text.color(theme::ACCENT).strong();
                        }
                        if track.is_archive {
                            text = text.italics();
                        }
                        cell_text(ui, text);
                    });
                    row.col(|ui| cell_text(ui, RichText::new(&track.collection).color(theme::TEXT_DIM)));
                    row.col(|ui| cell_text(ui, RichText::new(&track.author).color(theme::TEXT_DIM)));
                    row.col(|ui| {
                        if track.is_archive {
                            widgets::badge(ui, "ALBUM", theme::TEXT_DIM);
                        } else {
                            widgets::badge(ui, track.format.label(), format_color(track.format));
                        }
                    });
                    row.col(|ui| {
                        if let Some(size) = track.size {
                            cell_text(
                                ui,
                                RichText::new(widgets::human_size(size)).color(theme::TEXT_DIM),
                            );
                        }
                    });
                    row.col(|ui| {
                        cell_text(
                            ui,
                            RichText::new(self.source_name(&track.source_id)).color(theme::TEXT_DIM),
                        );
                    });
                    row.col(|ui| {
                        let key = format!("{}/{}", track.source_id, track.id);
                        if track.is_archive {
                            if opening.iter().any(|k| k.ends_with(&key)) {
                                widgets::spinner(ui, 12.0);
                            } else if ui
                                .small_button("Open")
                                .on_hover_text("Download this album and list its tracks")
                                .clicked()
                            {
                                action = Some(RowAction::Open(index));
                            }
                        } else if track.is_local() {
                            ui.colored_label(theme::TEXT_DIM, "\u{2714} local")
                                .on_hover_text("Already on this computer");
                        } else if saving.iter().any(|k| k.ends_with(&key)) {
                            widgets::spinner(ui, 12.0);
                        } else if ui
                            .small_button("Save")
                            .on_hover_text("Download into your local library folder")
                            .clicked()
                        {
                            action = Some(RowAction::Save(index));
                        }
                    });

                    let response = row.response();
                    if response.double_clicked() {
                        action = Some(RowAction::Play(index));
                    } else if response.clicked() && action.is_none() {
                        action = Some(RowAction::Select(index));
                    }
                    response.context_menu(|ui| {
                        if ui.button(if track.is_archive { "Open and play" } else { "Play" }).clicked() {
                            action = Some(RowAction::Play(index));
                            ui.close();
                        }
                        if !track.is_local() && !track.is_archive && ui.button("Save to library").clicked() {
                            action = Some(RowAction::Save(index));
                            ui.close();
                        }
                        if !track.download_url.is_empty() && ui.button("Copy download URL").clicked() {
                            ui.ctx().copy_text(track.download_url.clone());
                            ui.close();
                        }
                        if let Some(path) = &track.local_path {
                            if ui.button("Copy file path").clicked() {
                                ui.ctx().copy_text(path.display().to_string());
                                ui.close();
                            }
                        }
                    });
                });
            });

        match action {
            Some(RowAction::Select(index)) => self.selected_row = Some(index),
            Some(RowAction::Play(index)) => {
                self.selected_row = Some(index);
                self.play_row(index);
            }
            Some(RowAction::Save(index)) => {
                if let Some(track) = self.rows.get(index).cloned() {
                    self.worker.save(track);
                }
            }
            Some(RowAction::Open(index)) => {
                if let Some(track) = self.rows.get(index).cloned() {
                    self.worker.expand(track, None);
                }
            }
            None => {}
        }
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.add_space(ui.available_height() * 0.28);
        ui.vertical_centered(|ui| {
            let indexing = !self.busy_sources.is_empty();
            let nothing_indexed = self.sources.iter().all(|e| e.status.state.track_count == 0);
            if indexing && nothing_indexed {
                widgets::spinner(ui, 22.0);
                ui.add_space(6.0);
                ui.label("Indexing your libraries\u{2026}");
            } else if !self.query.trim().is_empty() || self.filter != FormatFilter::All {
                ui.label(RichText::new("No tracks match").size(18.0));
                ui.colored_label(
                    theme::TEXT_DIM,
                    "Try fewer words, another format filter, or \"Search online\".",
                );
            } else if nothing_indexed {
                ui.label(RichText::new("Nothing indexed yet").size(18.0));
                ui.colored_label(
                    theme::TEXT_DIM,
                    "Refresh a library on the left, or drop music files onto this window.",
                );
            } else {
                ui.label(RichText::new("This library is empty").size(18.0));
                ui.colored_label(theme::TEXT_DIM, "Refresh it from the list on the left.");
            }
        });
    }
}
