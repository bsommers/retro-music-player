//! The Settings dialog: general options and the library source editor.
//!
//! The dialog edits a private copy of the configuration. Nothing changes
//! until "Save and apply", which validates the copy, activates it in the
//! running library, writes `libraries.json` and refreshes the UI.

use eframe::egui::{self, RichText};
use retro_audio::Interpolation;
use retro_library::{Config, LibrarySource, SourceKind};

use super::{widgets, Main, Notice};
use crate::player::{self, BUILTIN_SOUNDFONT};
use crate::theme;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Libraries,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FontMode {
    /// Downloaded font if there is one, else the built-in font.
    Automatic,
    Builtin,
    Custom,
}

/// The per-kind options of a source, for showing the relevant ones first.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Opt {
    StartPaths,
    SearchQuery,
    Packages,
    PlatformId,
    MaxPages,
    CollectionHint,
    ImportPath,
    MaxDownloadMb,
}

const ALL_OPTS: [Opt; 8] = [
    Opt::StartPaths,
    Opt::SearchQuery,
    Opt::Packages,
    Opt::PlatformId,
    Opt::MaxPages,
    Opt::CollectionHint,
    Opt::ImportPath,
    Opt::MaxDownloadMb,
];

fn relevant_opts(kind: SourceKind) -> &'static [Opt] {
    match kind {
        SourceKind::MidiDirectory => &[Opt::StartPaths],
        SourceKind::MidiAndModArchive => &[Opt::PlatformId, Opt::MaxPages, Opt::MaxDownloadMb],
        SourceKind::ArchivePackage => &[Opt::Packages, Opt::SearchQuery, Opt::MaxDownloadMb],
        SourceKind::TrackerArchive => &[Opt::SearchQuery, Opt::MaxPages],
        SourceKind::CuratedCollection => &[Opt::CollectionHint, Opt::ImportPath, Opt::MaxDownloadMb],
        SourceKind::LocalFolder => &[],
    }
}

pub(super) struct SettingsDialog {
    draft: Config,
    tab: Tab,
    selected: Option<usize>,
    /// Multi-line edit buffers for the selected source's list options.
    start_paths: String,
    packages: String,
    buffers_for: Option<usize>,
    font_mode: FontMode,
    custom_font: String,
    cache_dir: String,
    cache_usage: u64,
    errors: Vec<String>,
    message: Option<String>,
}

impl SettingsDialog {
    fn new(config: Config, cache_usage: u64) -> Self {
        let (font_mode, custom_font) = match config.settings.soundfont_path.as_deref() {
            None => (FontMode::Automatic, String::new()),
            Some(p) if p.trim().eq_ignore_ascii_case(BUILTIN_SOUNDFONT) => {
                (FontMode::Builtin, String::new())
            }
            Some(p) => (FontMode::Custom, p.to_string()),
        };
        SettingsDialog {
            cache_dir: config.settings.cache_dir.clone().unwrap_or_default(),
            selected: if config.libraries.is_empty() { None } else { Some(0) },
            draft: config,
            tab: Tab::General,
            start_paths: String::new(),
            packages: String::new(),
            buffers_for: None,
            font_mode,
            custom_font,
            cache_usage,
            errors: Vec::new(),
            message: None,
        }
    }

    /// The configuration the dialog currently describes.
    fn result(&self) -> Config {
        let mut config = self.draft.clone();
        config.settings.soundfont_path = match self.font_mode {
            FontMode::Automatic => None,
            FontMode::Builtin => Some(BUILTIN_SOUNDFONT.to_string()),
            FontMode::Custom => Some(self.custom_font.trim().to_string()),
        };
        let cache_dir = self.cache_dir.trim();
        config.settings.cache_dir = (!cache_dir.is_empty()).then(|| cache_dir.to_string());
        config
    }

    fn sync_buffers(&mut self) {
        if self.buffers_for == self.selected {
            return;
        }
        self.buffers_for = self.selected;
        match self.selected.and_then(|i| self.draft.libraries.get(i)) {
            Some(source) => {
                self.start_paths = source.options.start_paths.join("\n");
                self.packages = source.options.packages.join("\n");
            }
            None => {
                self.start_paths.clear();
                self.packages.clear();
            }
        }
    }

    fn unique_id(&self, base: &str) -> String {
        let taken = |id: &str| self.draft.libraries.iter().any(|s| s.id == id);
        if !taken(base) {
            return base.to_string();
        }
        (2..).map(|n| format!("{base}-{n}")).find(|id| !taken(id)).unwrap_or_else(|| base.to_string())
    }
}

enum DialogAction {
    Save,
    Cancel,
    ReloadFromDisk,
    DownloadFont,
    ClearCache,
}

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
}

fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).color(theme::TEXT_DIM));
}

fn section(ui: &mut egui::Ui, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).size(11.0).strong().color(theme::ACCENT));
    ui.add_space(2.0);
}

/// Edit an `Option<String>` as text; empty means `None`.
fn optional_text(ui: &mut egui::Ui, value: &mut Option<String>, hint: &str, width: f32) {
    let mut text = value.clone().unwrap_or_default();
    if ui.add(egui::TextEdit::singleline(&mut text).hint_text(hint).desired_width(width)).changed() {
        *value = if text.trim().is_empty() { None } else { Some(text) };
    }
}

/// Edit an optional number with a checkbox to switch it on.
fn optional_number<N: egui::emath::Numeric>(
    ui: &mut egui::Ui,
    value: &mut Option<N>,
    default: N,
    range: std::ops::RangeInclusive<N>,
    unset_label: &str,
) {
    let mut on = value.is_some();
    if ui.checkbox(&mut on, "").changed() {
        *value = on.then_some(default);
    }
    match value {
        Some(number) => {
            ui.add(egui::DragValue::new(number).range(range));
        }
        None => {
            ui.colored_label(theme::TEXT_DIM, unset_label);
        }
    }
}

impl Main {
    pub(super) fn open_settings(&mut self) {
        // Pending quick-control changes are part of what the dialog shows.
        self.persist_prefs();
        self.settings = Some(SettingsDialog::new(self.config.clone(), self.library.cache_usage()));
    }

    /// Open Settings on a named tab ("libraries", anything else = general).
    pub(super) fn open_settings_view(&mut self, view: &str) {
        self.open_settings();
        if let Some(dialog) = &mut self.settings {
            if view.eq_ignore_ascii_case("libraries") {
                dialog.tab = Tab::Libraries;
            }
        }
    }

    pub(super) fn settings_modal(&mut self, ui: &mut egui::Ui) {
        let Some(mut dialog) = self.settings.take() else {
            return;
        };
        let mut action: Option<DialogAction> = None;
        let max_height = (ui.ctx().content_rect().height() - 200.0).clamp(260.0, 520.0);

        let response = egui::Modal::new(egui::Id::unique("settings"))
            .frame(super::modal_frame(ui))
            .show(ui.ctx(), |ui| {
                ui.set_width(780.0);
                ui.horizontal(|ui| {
                    ui.heading("Settings");
                    ui.add_space(16.0);
                    ui.selectable_value(&mut dialog.tab, Tab::General, "General");
                    ui.selectable_value(&mut dialog.tab, Tab::Libraries, "Libraries");
                });
                ui.separator();

                egui::ScrollArea::vertical()
                    .id_salt("settings_scroll")
                    .max_height(max_height)
                    .min_scrolled_height(max_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| match dialog.tab {
                        Tab::General => self.general_tab(ui, &mut dialog, &mut action),
                        Tab::Libraries => libraries_tab(ui, &mut dialog),
                    });

                ui.separator();
                for error in &dialog.errors {
                    ui.colored_label(theme::ERROR, format!("\u{26a0} {error}"));
                }
                if let Some(message) = &dialog.message {
                    ui.colored_label(theme::GOOD, message);
                }
                ui.horizontal(|ui| {
                    if ui
                        .button(RichText::new("Save and apply").strong())
                        .on_hover_text("Validate, write libraries.json and reload without restarting")
                        .clicked()
                    {
                        action = Some(DialogAction::Save);
                    }
                    if ui.button("Cancel").clicked() {
                        action = Some(DialogAction::Cancel);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .button("Reload from disk")
                            .on_hover_text("Re-read libraries.json, e.g. after editing it by hand")
                            .clicked()
                        {
                            action = Some(DialogAction::ReloadFromDisk);
                        }
                        ui.add(
                            egui::Label::new(
                                RichText::new(self.config_path.display().to_string())
                                    .size(11.0)
                                    .color(theme::TEXT_DIM),
                            )
                            .truncate(),
                        );
                    });
                });
            });

        if response.should_close() && action.is_none() {
            action = Some(DialogAction::Cancel);
        }
        match action {
            Some(DialogAction::Cancel) => return,
            Some(DialogAction::Save) => match self.apply_config(dialog.result()) {
                Ok(()) => {
                    self.notice = Some(Notice::good("Settings saved and applied"));
                    return;
                }
                Err(errors) => {
                    dialog.errors = errors;
                    dialog.message = None;
                }
            },
            Some(DialogAction::ReloadFromDisk) => match Config::load(&self.config_path) {
                Ok(config) => match self.apply_config(config) {
                    Ok(()) => {
                        dialog = SettingsDialog {
                            tab: dialog.tab,
                            message: Some("Reloaded from disk and applied".to_string()),
                            ..SettingsDialog::new(self.config.clone(), self.library.cache_usage())
                        };
                    }
                    Err(errors) => {
                        dialog.errors = errors;
                        dialog.message = None;
                    }
                },
                Err(e) => {
                    dialog.errors = vec![e.to_string()];
                    dialog.message = None;
                }
            },
            Some(DialogAction::DownloadFont) => {
                // The download uses the active configuration's URL, so make
                // an edited URL active first.
                let wanted = dialog.draft.settings.soundfont_url.clone();
                if wanted != self.config.settings.soundfont_url {
                    let mut config = self.config.clone();
                    config.settings.soundfont_url = wanted;
                    if let Err(errors) = self.apply_config(config) {
                        dialog.errors = errors;
                        self.settings = Some(dialog);
                        return;
                    }
                }
                dialog.errors.clear();
                self.worker.fetch_soundfont();
            }
            Some(DialogAction::ClearCache) => {
                let freed = self.library.clear_file_cache();
                dialog.cache_usage = self.library.cache_usage();
                dialog.message = Some(format!("Freed {}", widgets::human_size(freed)));
            }
            None => {}
        }
        self.settings = Some(dialog);
    }

    fn general_tab(
        &self,
        ui: &mut egui::Ui,
        dialog: &mut SettingsDialog,
        action: &mut Option<DialogAction>,
    ) {
        let text_width = 470.0;

        section(ui, "MIDI SOUNDFONT");
        ui.horizontal(|ui| {
            field_label(ui, "In use now:");
            ui.label(&self.soundfont.label);
        });
        ui.radio_value(
            &mut dialog.font_mode,
            FontMode::Automatic,
            "Automatic: the downloaded General MIDI SoundFont if present, otherwise built-in",
        );
        ui.radio_value(
            &mut dialog.font_mode,
            FontMode::Builtin,
            "Always the built-in chip-style SoundFont (no files needed)",
        );
        ui.horizontal(|ui| {
            ui.radio_value(&mut dialog.font_mode, FontMode::Custom, "This .sf2 file:");
            ui.add_enabled_ui(dialog.font_mode == FontMode::Custom, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut dialog.custom_font)
                        .hint_text("/path/to/font.sf2")
                        .desired_width(text_width - 110.0),
                );
            });
            if ui.button("Browse\u{2026}").clicked() {
                let picked = rfd::FileDialog::new()
                    .set_title("Choose a SoundFont")
                    .add_filter("SoundFont 2", &["sf2", "SF2"])
                    .pick_file();
                if let Some(path) = picked {
                    dialog.custom_font = path.display().to_string();
                    dialog.font_mode = FontMode::Custom;
                }
            }
        });
        ui.horizontal(|ui| {
            field_label(ui, "Download from");
            ui.add(
                egui::TextEdit::singleline(&mut dialog.draft.settings.soundfont_url)
                    .desired_width(text_width - 40.0),
            );
        });
        ui.horizontal(|ui| {
            let fetching = self.jobs.get("soundfont-fetch");
            if ui
                .add_enabled(fetching.is_none(), egui::Button::new("Download GM SoundFont"))
                .on_hover_text("Fetch a full General MIDI SoundFont (about 30 MB) for richer MIDI")
                .clicked()
            {
                *action = Some(DialogAction::DownloadFont);
            }
            if let Some(progress) = fetching {
                match progress.fraction() {
                    Some(fraction) => {
                        ui.add(egui::ProgressBar::new(fraction).desired_width(200.0).show_percentage());
                    }
                    None => {
                        widgets::spinner(ui, 16.0);
                        ui.label(&progress.message);
                    }
                }
            } else if let Some(path) = self.library.soundfont().filter(|_| {
                self.config.settings.soundfont_path.is_none() || player::wants_builtin(&self.config)
            }) {
                ui.colored_label(theme::TEXT_DIM, format!("Downloaded: {}", path.display()));
            }
        });

        section(ui, "LOCAL LIBRARY");
        ui.horizontal(|ui| {
            field_label(ui, "Save tracks to");
            let before = dialog.draft.settings.local_library_path.clone();
            ui.add(
                egui::TextEdit::singleline(&mut dialog.draft.settings.local_library_path)
                    .desired_width(text_width - 60.0),
            );
            if ui.button("Browse\u{2026}").clicked() {
                if let Some(path) =
                    rfd::FileDialog::new().set_title("Local library folder").pick_folder()
                {
                    dialog.draft.settings.local_library_path = path.display().to_string();
                }
            }
            // Local-folder sources that pointed at the old location follow it.
            let after = dialog.draft.settings.local_library_path.clone();
            if after != before {
                for source in &mut dialog.draft.libraries {
                    if source.kind == SourceKind::LocalFolder && source.path.as_deref() == Some(&before)
                    {
                        source.path = Some(after.clone());
                    }
                }
            }
        });
        ui.colored_label(theme::TEXT_DIM, "The folder is created if it does not exist.");

        section(ui, "STREAM CACHE");
        ui.horizontal(|ui| {
            field_label(ui, "Size limit");
            ui.add(
                egui::DragValue::new(&mut dialog.draft.settings.cache_limit_mb)
                    .range(16..=1_048_576)
                    .speed(8)
                    .suffix(" MB"),
            );
            ui.add_space(12.0);
            field_label(ui, "In use:");
            ui.label(widgets::human_size(dialog.cache_usage));
            if ui
                .button("Clear cache")
                .on_hover_text("Delete streamed files; the catalog and saved tracks are kept")
                .clicked()
            {
                *action = Some(DialogAction::ClearCache);
            }
        });
        ui.horizontal(|ui| {
            field_label(ui, "Cache folder");
            ui.add(
                egui::TextEdit::singleline(&mut dialog.cache_dir)
                    .hint_text(self.config.cache_dir().display().to_string())
                    .desired_width(text_width - 60.0),
            );
            if ui.button("Browse\u{2026}").clicked() {
                if let Some(path) = rfd::FileDialog::new().set_title("Cache folder").pick_folder() {
                    dialog.cache_dir = path.display().to_string();
                }
            }
        });
        ui.colored_label(theme::TEXT_DIM, "Leave empty for the system default.");

        section(ui, "PLAYBACK DEFAULTS");
        let playback = &mut dialog.draft.settings.playback;
        ui.horizontal(|ui| {
            field_label(ui, "Volume");
            let mut percent = playback.volume * 100.0;
            if ui
                .add(egui::Slider::new(&mut percent, 0.0..=100.0).fixed_decimals(0).suffix("%"))
                .changed()
            {
                playback.volume = (percent / 100.0).clamp(0.0, 1.0);
            }
            ui.add_space(12.0);
            ui.checkbox(&mut playback.looping, "Loop tracks");
        });
        ui.horizontal(|ui| {
            field_label(ui, "Stereo separation");
            ui.add(egui::Slider::new(&mut playback.stereo_separation, 0..=200).suffix("%"));
            ui.add_space(12.0);
            field_label(ui, "Interpolation");
            let mut mode = player::parse_interpolation(&playback.interpolation);
            egui::ComboBox::from_id_salt("default_interpolation").selected_text(mode.label()).show_ui(
                ui,
                |ui| {
                    for option in Interpolation::ALL {
                        ui.selectable_value(&mut mode, option, option.label());
                    }
                },
            );
            playback.interpolation = player::interpolation_key(mode).to_string();
        });
        ui.add_space(8.0);
    }
}

fn libraries_tab(ui: &mut egui::Ui, dialog: &mut SettingsDialog) {
    dialog.sync_buffers();
    ui.horizontal_top(|ui| {
        // ---- list ------------------------------------------------------
        ui.vertical(|ui| {
            ui.set_width(250.0);
            let mut select = None;
            for (i, source) in dialog.draft.libraries.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut source.enabled, "").on_hover_text("Enabled");
                    let label = if source.name.trim().is_empty() { "(unnamed)" } else { &source.name };
                    let text = if source.enabled {
                        RichText::new(label)
                    } else {
                        RichText::new(label).color(theme::TEXT_DIM)
                    };
                    if ui
                        .add(egui::Button::selectable(dialog.selected == Some(i), text).truncate())
                        .clicked()
                    {
                        select = Some(i);
                    }
                });
            }
            if let Some(i) = select {
                dialog.selected = Some(i);
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("+ Add").on_hover_text("Add a library source").clicked() {
                    let id = dialog.unique_id("new-library");
                    let mut source = LibrarySource::new(id, "New library", SourceKind::LocalFolder);
                    source.path = Some(dialog.draft.settings.local_library_path.clone());
                    dialog.draft.libraries.push(source);
                    dialog.selected = Some(dialog.draft.libraries.len() - 1);
                }
                let has = dialog.selected.is_some_and(|i| i < dialog.draft.libraries.len());
                if ui.add_enabled(has, egui::Button::new("Remove")).clicked() {
                    if let Some(i) = dialog.selected {
                        dialog.draft.libraries.remove(i);
                        dialog.selected = if dialog.draft.libraries.is_empty() {
                            None
                        } else {
                            Some(i.min(dialog.draft.libraries.len() - 1))
                        };
                        dialog.buffers_for = None;
                    }
                }
                if let Some(i) = dialog.selected.filter(|_| has) {
                    if ui.add_enabled(i > 0, egui::Button::new("Up")).on_hover_text("Move up").clicked()
                    {
                        dialog.draft.libraries.swap(i, i - 1);
                        dialog.selected = Some(i - 1);
                        dialog.buffers_for = Some(i - 1);
                    }
                    let last = i + 1 >= dialog.draft.libraries.len();
                    if ui
                        .add_enabled(!last, egui::Button::new("Down"))
                        .on_hover_text("Move down")
                        .clicked()
                    {
                        dialog.draft.libraries.swap(i, i + 1);
                        dialog.selected = Some(i + 1);
                        dialog.buffers_for = Some(i + 1);
                    }
                }
            });
            ui.add_space(6.0);
            if ui
                .button("Restore the six defaults")
                .on_hover_text("Replace this list with the libraries the player ships with")
                .clicked()
            {
                dialog.draft.libraries = Config::default().libraries;
                dialog.selected = Some(0);
                dialog.buffers_for = None;
            }
        });

        ui.separator();

        // ---- editor ----------------------------------------------------
        ui.vertical(|ui| {
            dialog.sync_buffers();
            let Some(index) = dialog.selected.filter(|&i| i < dialog.draft.libraries.len()) else {
                ui.colored_label(theme::TEXT_DIM, "Select a library to edit it, or add one.");
                return;
            };
            let default_local = dialog.draft.settings.local_library_path.clone();
            let SettingsDialog { draft, start_paths, packages, .. } = dialog;
            let source = &mut draft.libraries[index];
            let width = 360.0;

            egui::Grid::new("source_editor").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                field_label(ui, "Name");
                ui.add(egui::TextEdit::singleline(&mut source.name).desired_width(width));
                ui.end_row();

                field_label(ui, "Id");
                ui.add(egui::TextEdit::singleline(&mut source.id).desired_width(width))
                    .on_hover_text("Unique key: lower-case letters, digits, '-' and '_'");
                ui.end_row();

                field_label(ui, "Kind");
                egui::ComboBox::from_id_salt("source_kind")
                    .selected_text(format!("{} ({})", source.kind.label(), source.kind.as_str()))
                    .width(width)
                    .show_ui(ui, |ui| {
                        for kind in SourceKind::ALL {
                            ui.selectable_value(
                                &mut source.kind,
                                kind,
                                format!("{} ({})", kind.label(), kind.as_str()),
                            );
                        }
                    });
                ui.end_row();

                field_label(ui, "Enabled");
                ui.checkbox(&mut source.enabled, "Show in the library list and searches");
                ui.end_row();

                if source.kind == SourceKind::LocalFolder {
                    field_label(ui, "Folder");
                    ui.horizontal(|ui| {
                        optional_text(ui, &mut source.path, &default_local, width - 80.0);
                        if ui.button("Browse\u{2026}").clicked() {
                            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                                source.path = Some(path.display().to_string());
                            }
                        }
                    });
                    ui.end_row();
                } else {
                    field_label(ui, "Base URL");
                    optional_text(ui, &mut source.base_url, "https://example.org", width);
                    ui.end_row();
                }

                field_label(ui, "Description");
                ui.add(
                    egui::TextEdit::multiline(&mut source.description)
                        .desired_rows(2)
                        .desired_width(width),
                );
                ui.end_row();
            });

            let relevant = relevant_opts(source.kind);
            if !relevant.is_empty() {
                section(ui, "OPTIONS FOR THIS KIND");
                egui::Grid::new("source_options").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                    for &opt in relevant {
                        option_row(ui, opt, source, start_paths, packages, width);
                    }
                });
            }
            ui.add_space(6.0);
            egui::CollapsingHeader::new("Other options").id_salt("other_options").show(ui, |ui| {
                ui.colored_label(
                    theme::TEXT_DIM,
                    "Stored in the file but not used by this kind of source.",
                );
                egui::Grid::new("source_other_options").num_columns(2).spacing([12.0, 6.0]).show(
                    ui,
                    |ui| {
                        if source.kind == SourceKind::LocalFolder {
                            field_label(ui, "Base URL");
                            optional_text(ui, &mut source.base_url, "", width);
                            ui.end_row();
                        } else {
                            field_label(ui, "Path");
                            optional_text(ui, &mut source.path, "", width);
                            ui.end_row();
                        }
                        for opt in ALL_OPTS {
                            if !relevant.contains(&opt) {
                                option_row(ui, opt, source, start_paths, packages, width);
                            }
                        }
                    },
                );
            });
        });
    });
}

fn option_row(
    ui: &mut egui::Ui,
    opt: Opt,
    source: &mut LibrarySource,
    start_paths: &mut String,
    packages: &mut String,
    width: f32,
) {
    let options = &mut source.options;
    match opt {
        Opt::StartPaths => {
            field_label(ui, "Start paths");
            if ui
                .add(
                    egui::TextEdit::multiline(start_paths)
                        .hint_text("/music/computer/commodore/commodore/")
                        .desired_rows(2)
                        .desired_width(width),
                )
                .on_hover_text("Listing pages to index, one per line, relative to the base URL")
                .changed()
            {
                options.start_paths = lines(start_paths);
            }
        }
        Opt::Packages => {
            field_label(ui, "Packages");
            if ui
                .add(
                    egui::TextEdit::multiline(packages)
                        .hint_text("mods/misc/C64_MID.lha")
                        .desired_rows(2)
                        .desired_width(width),
                )
                .on_hover_text("Archive packages (.lha / .zip) to index, one per line")
                .changed()
            {
                options.packages = lines(packages);
            }
        }
        Opt::SearchQuery => {
            field_label(ui, "Default search");
            optional_text(ui, &mut options.search_query, "c64", width);
        }
        Opt::CollectionHint => {
            field_label(ui, "Collection hint");
            optional_text(ui, &mut options.collection_hint, "tiny-music", width);
        }
        Opt::ImportPath => {
            field_label(ui, "Import into");
            ui.horizontal(|ui| {
                optional_text(
                    ui,
                    &mut options.import_path,
                    "~/Music/RetroTracks/Collection",
                    width - 80.0,
                );
                if ui.button("Browse\u{2026}").clicked() {
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        options.import_path = Some(path.display().to_string());
                    }
                }
            });
        }
        Opt::PlatformId => {
            field_label(ui, "Platform id");
            ui.horizontal(|ui| {
                optional_number(ui, &mut options.platform_id, 18, 0..=100_000, "all platforms");
            });
        }
        Opt::MaxPages => {
            field_label(ui, "Max pages");
            ui.horizontal(|ui| optional_number(ui, &mut options.max_pages, 3, 1..=500, "default"));
        }
        Opt::MaxDownloadMb => {
            field_label(ui, "Max download (MB)");
            ui.horizontal(|ui| {
                optional_number(ui, &mut options.max_download_mb, 64, 1..=1_048_576, "default");
            });
        }
    }
    ui.end_row();
}
