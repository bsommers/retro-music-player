//! Bottom panel: now-playing line, transport buttons, seek bar and the
//! live indicators (order/pattern/row, channels, meters, scope).

use eframe::egui::{self, RichText};
use retro_audio::{Interpolation, PlayState};

use super::widgets::{self, Icon};
use super::Main;
use crate::theme;

impl Main {
    pub(super) fn transport(&mut self, ui: &mut egui::Ui) {
        let info = self.status.info.clone();
        let position = self.status.position.clone();
        let loaded = info.is_some();
        let playing = self.status.state == PlayState::Playing;

        // ---- now playing -------------------------------------------------
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 330.0).max(200.0));
                let (title, subtitle) = match (&info, &self.now_playing) {
                    (Some(info), track) => {
                        let title = if !info.title.trim().is_empty() {
                            info.title.trim().to_string()
                        } else {
                            track.as_ref().map(|t| t.title.clone()).unwrap_or_else(|| "Untitled".into())
                        };
                        let mut parts: Vec<String> = Vec::new();
                        if let Some(track) = track {
                            if !track.collection.is_empty() {
                                parts.push(track.collection.clone());
                            }
                        }
                        if !info.artist.trim().is_empty() {
                            parts.push(info.artist.trim().to_string());
                        }
                        parts.push(info.format.clone());
                        if info.format.contains("MIDI") {
                            parts.push(format!("SoundFont: {}", self.soundfont.label));
                        }
                        (title, parts.join("  \u{00b7}  "))
                    }
                    (None, _) => match &self.loading {
                        Some(title) => (title.clone(), "Opening\u{2026}".to_string()),
                        None => {
                            ("Nothing playing".to_string(), "Pick a track from the list".to_string())
                        }
                    },
                };
                ui.add(
                    egui::Label::new(RichText::new(title).size(17.0).strong().color(if loaded {
                        egui::Color32::WHITE
                    } else {
                        theme::TEXT_DIM
                    }))
                    .truncate(),
                );
                ui.add(
                    egui::Label::new(RichText::new(subtitle).size(12.0).color(theme::TEXT_DIM))
                        .truncate(),
                );
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                widgets::scope(ui, &self.status.scope, egui::vec2(200.0, 40.0), playing);
                widgets::channel_meters(ui, &position.channel_levels, egui::vec2(112.0, 40.0));
            });
        });

        // ---- transport + seek ------------------------------------------
        ui.horizontal(|ui| {
            if widgets::icon_button(
                ui,
                Icon::Previous,
                "Previous / restart",
                loaded || self.playlist.has_prev(),
            ) {
                self.previous_track();
            }
            let (icon, tip) =
                if playing { (Icon::Pause, "Pause (Space)") } else { (Icon::Play, "Play (Space)") };
            if widgets::icon_button(ui, icon, tip, true) {
                self.toggle_play();
            }
            if widgets::icon_button(ui, Icon::Stop, "Stop", loaded) {
                self.engine.stop();
                self.seek_hold = None;
            }
            if widgets::icon_button(ui, Icon::Next, "Next", self.playlist.has_next()) {
                self.next_track();
            }

            let duration = info.as_ref().map(|i| i.duration_secs).unwrap_or(0.0);
            let mut shown = self.shown_position();
            ui.add_space(4.0);
            ui.label(RichText::new(widgets::format_time(shown)).monospace());

            let right_side = 330.0;
            let seek_width = (ui.available_width() - right_side - 60.0).max(120.0);
            let seekable = loaded && duration > 0.0;
            ui.spacing_mut().slider_width = seek_width;
            let slider = ui.add_enabled(
                seekable,
                egui::Slider::new(&mut shown, 0.0..=duration.max(0.001))
                    .show_value(false)
                    .trailing_fill(true),
            );
            // Seek once, when the drag ends, rather than on every frame of
            // it: re-seeking a MIDI file means replaying its controllers.
            if slider.dragged() {
                self.seek_drag = Some(shown);
            } else if slider.drag_stopped() {
                self.seek_drag = None;
                self.seek_to(shown);
            } else if slider.changed() {
                self.seek_to(shown);
            }
            ui.label(
                RichText::new(if duration > 0.0 {
                    widgets::format_time(duration)
                } else {
                    "--:--".to_string()
                })
                .monospace()
                .color(theme::TEXT_DIM),
            );

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().slider_width = 110.0;
                let mut percent = self.volume * 100.0;
                let volume = ui
                    .add(
                        egui::Slider::new(&mut percent, 0.0..=100.0)
                            .show_value(false)
                            .trailing_fill(true),
                    )
                    .on_hover_text(format!("Volume {percent:.0}%"));
                if volume.changed() {
                    self.volume = (percent / 100.0).clamp(0.0, 1.0);
                    self.engine.set_volume(self.volume);
                    self.mark_prefs_dirty();
                }
                ui.label(if self.volume <= 0.0 { "\u{1f507}" } else { "\u{1f50a}" });
                widgets::peak_meter(ui, self.status.peak, egui::vec2(56.0, 12.0));
                if ui
                    .selectable_label(self.looping, "\u{1f501} Loop")
                    .on_hover_text("Repeat the current track")
                    .clicked()
                {
                    self.looping = !self.looping;
                    self.engine.set_looping(self.looping);
                    self.mark_prefs_dirty();
                }
            });
        });

        // ---- indicators + sound controls -------------------------------
        ui.horizontal(|ui| {
            ui.set_min_height(24.0);
            let mut parts: Vec<String> = Vec::new();
            if let Some(info) = &info {
                if info.subsongs.len() > 1 {
                    parts.push(format!("Subsong {}/{}", position.subsong + 1, info.subsongs.len()));
                }
                if let Some((order, orders)) = position.order {
                    parts.push(format!("Order {:02}/{:02}", order + 1, orders));
                }
                if let Some(pattern) = position.pattern {
                    parts.push(format!("Pattern {pattern:02}"));
                }
                if let Some((row, rows)) = position.row {
                    parts.push(format!("Row {row:02}/{rows:02}"));
                }
                parts.push(format!("Channels {}/{}", position.active_channels, info.channels));
            }
            let indicator = if parts.is_empty() {
                "Order --/--  \u{00b7}  Pattern --  \u{00b7}  Row --/--  \u{00b7}  Channels -/-"
                    .to_string()
            } else {
                parts.join("  \u{00b7}  ")
            };
            ui.label(RichText::new(indicator).monospace().size(12.0).color(if loaded {
                theme::CYAN
            } else {
                theme::TEXT_DIM
            }));

            if let Some(info) = info.as_ref().filter(|i| i.subsongs.len() > 1) {
                let current = position.subsong.min(info.subsongs.len() - 1);
                let label = |i: usize| {
                    let name = info.subsongs[i].trim();
                    if name.is_empty() {
                        format!("Subsong {}", i + 1)
                    } else {
                        format!("{}: {name}", i + 1)
                    }
                };
                let mut chosen = current;
                egui::ComboBox::from_id_salt("subsong")
                    .selected_text(label(current))
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for i in 0..info.subsongs.len() {
                            ui.selectable_value(&mut chosen, i, label(i));
                        }
                    });
                if chosen != current {
                    self.engine.select_subsong(chosen);
                    self.seek_hold = None;
                }
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut mode = self.interpolation;
                egui::ComboBox::from_id_salt("interpolation")
                    .selected_text(mode.label())
                    .width(120.0)
                    .show_ui(ui, |ui| {
                        for option in Interpolation::ALL {
                            ui.selectable_value(&mut mode, option, option.label());
                        }
                    })
                    .response
                    .on_hover_text("Resampling filter for tracker modules");
                if mode != self.interpolation {
                    self.interpolation = mode;
                    self.engine.set_interpolation(mode);
                    self.mark_prefs_dirty();
                }
                ui.colored_label(theme::TEXT_DIM, "Filter");
                ui.add_space(6.0);

                ui.spacing_mut().slider_width = 110.0;
                let mut separation = self.separation;
                let slider = ui
                    .add(egui::Slider::new(&mut separation, 0..=200).suffix("%"))
                    .on_hover_text("Stereo separation: 0% mono, 100% as authored, 200% extra wide");
                if slider.changed() {
                    self.separation = separation;
                    self.engine.set_stereo_separation(separation);
                    self.mark_prefs_dirty();
                }
                if slider.double_clicked() {
                    self.separation = 100;
                    self.engine.set_stereo_separation(100);
                    self.mark_prefs_dirty();
                }
                ui.colored_label(theme::TEXT_DIM, "Stereo");
            });
        });
    }
}
