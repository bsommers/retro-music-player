//! The egui front end.
//!
//! [`RetroApp`] is either showing the "config is broken" recovery screen or
//! the player proper ([`Main`]). `Main` owns the engine, the library handle
//! and the worker; each sub-module adds the drawing code for one region of
//! the window as `impl Main` methods.

mod browser;
mod settings;
mod sidebar;
mod transport;
mod widgets;

use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use eframe::egui;
use retro_audio::{Engine, Interpolation, PlayState, Status};
use retro_library::{
    Config, FormatFilter, Library, Progress, SourceKind, SourceStatus, Track, TrackFormat,
};

use crate::player::{self, LoadedSoundFont};
use crate::playlist::Playlist;
use crate::startup::{self, Session, StartupError};
use crate::worker::{Event, Worker};
use crate::{theme, APP_NAME};

/// Sample rate of the silent fallback engine.
const NULL_SAMPLE_RATE: u32 = 48_000;
/// Remote catalogs are re-indexed automatically at most this often.
const AUTO_REFRESH_AGE_SECS: u64 = 24 * 60 * 60;
/// Quick-control changes are written to the config after this much quiet.
const PREFS_DEBOUNCE: Duration = Duration::from_millis(1200);
/// Arrow keys seek by this many seconds.
const SEEK_STEP_SECS: f64 = 5.0;
/// "Previous" restarts the track instead when further in than this.
const RESTART_THRESHOLD_SECS: f64 = 3.0;
/// Source id given to files opened directly (not part of any library).
const FILES_SOURCE: &str = "files";

/// Open the player window and run until it is closed.
pub fn run(
    config_path: PathBuf,
    play: Option<PathBuf>,
    screenshot: Option<PathBuf>,
) -> Result<(), String> {
    let viewport = egui::ViewportBuilder::default()
        .with_title(APP_NAME)
        .with_app_id("retro-music-player")
        .with_inner_size([1180.0, 760.0])
        .with_min_inner_size([880.0, 560.0])
        .with_icon(theme::icon())
        .with_drag_and_drop(true);
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        APP_NAME,
        options,
        Box::new(move |cc| Ok(Box::new(RetroApp::new(cc, config_path, play, screenshot)))),
    )
    .map_err(|e| e.to_string())
}

pub struct RetroApp {
    config_path: PathBuf,
    phase: Phase,
    screenshot: Option<Screenshot>,
}

/// State of a `--screenshot` run: wait, capture one frame, save, quit.
struct Screenshot {
    path: PathBuf,
    started: Instant,
    prepared: bool,
    requested: bool,
    /// Set by the capture callback once the file is written (or failed).
    done: Arc<std::sync::atomic::AtomicBool>,
}

/// How long `--screenshot` lets the window settle before capturing.
const SCREENSHOT_DELAY: Duration = Duration::from_secs(6);

enum Phase {
    /// Start-up failed. For a broken config the user chooses between
    /// fixing it by hand (Retry) and resetting it with a backup.
    Failed { error: String, broken_config: bool, pending_play: Option<PathBuf> },
    Ready(Box<Main>),
}

impl RetroApp {
    fn new(
        cc: &eframe::CreationContext<'_>,
        config_path: PathBuf,
        play: Option<PathBuf>,
        screenshot: Option<PathBuf>,
    ) -> Self {
        theme::apply(&cc.egui_ctx);
        let phase = Self::start(&cc.egui_ctx, startup::open_session(&config_path), play, None);
        let screenshot = screenshot.map(|path| Screenshot {
            path,
            started: Instant::now(),
            prepared: false,
            requested: false,
            done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        });
        RetroApp { config_path, phase, screenshot }
    }

    fn drive_screenshot(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        let Some(shot) = &mut self.screenshot else {
            return;
        };
        if shot.done.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // Undocumented aid for documentation shots: RMP_SCREENSHOT_VIEW=settings
        // or =libraries opens that tab of the Settings dialog first.
        if !shot.prepared {
            shot.prepared = true;
            if let (Phase::Ready(main), Ok(view)) =
                (&mut self.phase, std::env::var("RMP_SCREENSHOT_VIEW"))
            {
                main.open_settings_view(&view);
            }
        }
        if !shot.requested && shot.started.elapsed() >= SCREENSHOT_DELAY {
            shot.requested = true;
            let (path, done, wake) = (shot.path.clone(), shot.done.clone(), ctx.clone());
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |image| {
                    let [width, height] = image.resolution();
                    let rgba: Vec<u8> =
                        image.pixels().iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
                    match crate::snapshot::write_png(&path, width as u32, height as u32, &rgba) {
                        Ok(()) => println!("wrote {}", path.display()),
                        Err(e) => eprintln!("error: cannot write {}: {e}", path.display()),
                    }
                    done.store(true, Ordering::Relaxed);
                    wake.request_repaint();
                }),
            ));
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }

    fn start(
        ctx: &egui::Context,
        session: Result<Session, StartupError>,
        play: Option<PathBuf>,
        notice: Option<Notice>,
    ) -> Phase {
        match session {
            Ok(session) => {
                let mut main = Main::new(ctx, session);
                if let Some(notice) = notice {
                    main.notice = Some(notice);
                }
                if let Some(path) = play {
                    main.open_files(vec![path]);
                }
                Phase::Ready(Box::new(main))
            }
            Err(e) => Phase::Failed {
                broken_config: matches!(e, StartupError::BrokenConfig(_)),
                error: e.to_string(),
                pending_play: play,
            },
        }
    }

    fn failed_ui(&mut self, ui: &mut egui::Ui) {
        let Phase::Failed { error, broken_config, pending_play } = &mut self.phase else {
            return;
        };
        let ctx = ui.ctx().clone();
        let mut next: Option<Phase> = None;
        egui::CentralPanel::default().show(ui, |ui| {
            ui.add_space(48.0);
            ui.vertical_centered(|ui| {
                ui.set_max_width(640.0);
                ui.heading(if *broken_config {
                    "The configuration file could not be loaded"
                } else {
                    "Retro Music Player could not start"
                });
                ui.add_space(8.0);
                ui.label(egui::RichText::new(self.config_path.display().to_string()).monospace());
                ui.add_space(8.0);
                egui::Frame::new().fill(theme::INSET).inner_margin(12).corner_radius(4).show(
                    ui,
                    |ui| {
                        ui.colored_label(theme::ERROR, error.as_str());
                    },
                );
                ui.add_space(12.0);
                if *broken_config {
                    ui.label(
                        "Your file has not been changed. Fix it in a text editor and retry, or \
                         start over with the default libraries; the current file is kept next \
                         to it as a .bak backup.",
                    );
                }
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if ui.button("Retry").clicked() {
                        next = Some(Self::start(
                            &ctx,
                            startup::open_session(&self.config_path),
                            pending_play.take(),
                            None,
                        ));
                    }
                    if *broken_config && ui.button("Reset to defaults (keep a backup)").clicked() {
                        next = Some(match startup::reset_and_open(&self.config_path) {
                            Ok((session, backup)) => {
                                let notice = backup.map(|path| {
                                    Notice::good(format!(
                                        "Configuration reset. The previous file is at {}",
                                        path.display()
                                    ))
                                });
                                Self::start(&ctx, Ok(session), pending_play.take(), notice)
                            }
                            Err(e) => Self::start(&ctx, Err(e), pending_play.take(), None),
                        });
                    }
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
        });
        if let Some(phase) = next {
            self.phase = phase;
        }
    }
}

impl eframe::App for RetroApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Phase::Ready(main) = &mut self.phase {
            main.logic(ctx);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.drive_screenshot(&ui.ctx().clone());
        match &mut self.phase {
            Phase::Failed { .. } => self.failed_ui(ui),
            Phase::Ready(main) => main.ui(ui),
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if let Phase::Ready(main) = &mut self.phase {
            main.persist_prefs();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    Info,
    Good,
    Warn,
    Error,
}

/// The one-line message in the status bar.
#[derive(Clone)]
struct Notice {
    text: String,
    kind: NoticeKind,
}

impl Notice {
    fn info(text: impl Into<String>) -> Self {
        Notice { text: text.into(), kind: NoticeKind::Info }
    }
    fn good(text: impl Into<String>) -> Self {
        Notice { text: text.into(), kind: NoticeKind::Good }
    }
    fn warn(text: impl Into<String>) -> Self {
        Notice { text: text.into(), kind: NoticeKind::Warn }
    }
    fn error(text: impl Into<String>) -> Self {
        Notice { text: text.into(), kind: NoticeKind::Error }
    }
}

/// A configured source as the sidebar shows it.
struct SourceEntry {
    status: SourceStatus,
    remote_search: bool,
}

struct Main {
    config_path: PathBuf,
    config: Config,
    library: Arc<Library>,
    worker: Worker,

    engine: Engine,
    /// Why there is no sound (no device at start-up, or device lost).
    audio_problem: Option<String>,
    status: Status,
    last_pump: Instant,

    soundfont: LoadedSoundFont,

    sources: Vec<SourceEntry>,
    /// `None` = all enabled sources.
    selected_source: Option<String>,
    query: String,
    filter: FormatFilter,
    rows: Vec<Track>,
    rows_truncated: bool,
    selected_row: Option<usize>,
    focus_search: bool,

    playlist: Playlist<Track>,
    now_playing: Option<Track>,
    /// Incremented for every play request; stale results are dropped.
    ticket: u64,
    /// Title of the track being fetched/opened, if any.
    loading: Option<String>,
    /// Whether a failed load should skip to the next queue entry.
    skip_on_failure: bool,
    /// Slider value while the user drags the seek bar.
    seek_drag: Option<f64>,
    /// Target shown briefly after a seek, until the engine catches up.
    seek_hold: Option<(f64, Instant)>,

    volume: f32,
    looping: bool,
    separation: u32,
    interpolation: Interpolation,
    prefs_dirty: Option<Instant>,

    /// Running jobs and their latest progress, keyed by job name.
    jobs: BTreeMap<String, Progress>,
    busy_sources: HashSet<String>,
    notice: Option<Notice>,

    settings: Option<settings::SettingsDialog>,
    /// Source id awaiting confirmation of a collection import.
    confirm_import: Option<String>,
}

impl Main {
    fn new(ctx: &egui::Context, session: Session) -> Self {
        let Session { config_path, config, library } = session;
        let (engine, audio_problem) = open_engine();
        let wake_ctx = ctx.clone();
        let worker = Worker::new(library.clone(), move || wake_ctx.request_repaint());
        let playback = config.settings.playback.clone();
        let mut main = Main {
            config_path,
            library,
            worker,
            engine,
            audio_problem,
            status: Status::default(),
            last_pump: Instant::now(),
            soundfont: LoadedSoundFont::builtin(),
            sources: Vec::new(),
            selected_source: None,
            query: String::new(),
            filter: FormatFilter::All,
            rows: Vec::new(),
            rows_truncated: false,
            selected_row: None,
            focus_search: false,
            playlist: Playlist::new(),
            now_playing: None,
            ticket: 0,
            loading: None,
            skip_on_failure: false,
            seek_drag: None,
            seek_hold: None,
            volume: playback.volume.clamp(0.0, 1.0),
            looping: playback.looping,
            separation: playback.stereo_separation.min(200),
            interpolation: player::parse_interpolation(&playback.interpolation),
            prefs_dirty: None,
            jobs: BTreeMap::new(),
            busy_sources: HashSet::new(),
            notice: None,
            settings: None,
            confirm_import: None,
            config,
        };
        main.apply_engine_settings();
        main.reload_sources();
        main.reload_rows();
        main.reload_soundfont();
        main.auto_refresh();
        main
    }

    // ---- state helpers -------------------------------------------------

    fn apply_engine_settings(&self) {
        self.engine.set_volume(self.volume);
        self.engine.set_looping(self.looping);
        self.engine.set_stereo_separation(self.separation);
        self.engine.set_interpolation(self.interpolation);
    }

    fn reload_sources(&mut self) {
        match self.library.sources() {
            Ok(list) => {
                self.sources = list
                    .into_iter()
                    .map(|status| SourceEntry {
                        remote_search: self.library.has_remote_search(&status.source.id),
                        status,
                    })
                    .collect();
            }
            Err(e) => self.notice = Some(Notice::error(format!("Cannot read the catalog: {e}"))),
        }
        if let Some(id) = &self.selected_source {
            if !self.sources.iter().any(|s| &s.status.source.id == id) {
                self.selected_source = None;
            }
        }
    }

    fn reload_rows(&mut self) {
        let result =
            self.library.search_in(self.selected_source.as_deref(), &self.query, self.filter);
        match result {
            Ok(rows) => {
                self.rows_truncated = rows.len() >= retro_library::library::MAX_SEARCH_RESULTS;
                self.rows = rows;
            }
            Err(e) => {
                self.rows.clear();
                self.rows_truncated = false;
                self.notice = Some(Notice::error(format!("Search failed: {e}")));
            }
        }
        self.selected_row = None;
    }

    fn reload_soundfont(&mut self) {
        self.worker.load_soundfont(player::soundfont_path(&self.config, &self.library));
    }

    fn source_name<'a>(&'a self, id: &'a str) -> &'a str {
        if id == FILES_SOURCE {
            return "Opened file";
        }
        self.sources
            .iter()
            .find(|s| s.status.source.id == id)
            .map(|s| s.status.source.name.as_str())
            .unwrap_or(id)
    }

    /// On start-up, index what is cheap and out of date. Curated bundles
    /// are never fetched unprompted.
    fn auto_refresh(&mut self) {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let due: Vec<String> = self
            .sources
            .iter()
            .filter(|entry| {
                let source = &entry.status.source;
                if !source.enabled || source.is_heavy() {
                    return false;
                }
                if source.kind == SourceKind::LocalFolder {
                    return true;
                }
                match entry.status.state.fetched_at {
                    Some(at) => now.saturating_sub(at) > AUTO_REFRESH_AGE_SECS,
                    None => true,
                }
            })
            .map(|entry| entry.status.source.id.clone())
            .collect();
        for id in due {
            self.refresh_source(&id);
        }
    }

    fn refresh_source(&mut self, id: &str) {
        if self.busy_sources.insert(id.to_string()) {
            self.worker.refresh(id);
        }
    }

    fn refresh_local_sources(&mut self) {
        let ids: Vec<String> = self
            .sources
            .iter()
            .filter(|e| e.status.source.enabled && e.status.source.kind == SourceKind::LocalFolder)
            .map(|e| e.status.source.id.clone())
            .collect();
        for id in ids {
            self.refresh_source(&id);
        }
    }

    // ---- playback ------------------------------------------------------

    fn start_current(&mut self, skip_on_failure: bool) {
        let Some(track) = self.playlist.current().cloned() else {
            return;
        };
        self.ticket += 1;
        self.skip_on_failure = skip_on_failure;
        self.loading = Some(track.title.clone());
        if track.is_archive {
            self.worker.expand(track, Some(self.ticket));
        } else {
            self.worker.play(
                self.ticket,
                track,
                self.soundfont.font.clone(),
                self.engine.sample_rate(),
            );
        }
    }

    /// Queue `tracks` and start the one at `index`.
    fn play_tracks(&mut self, tracks: Vec<Track>, index: usize) {
        self.playlist.set(tracks, index);
        self.start_current(false);
    }

    fn play_row(&mut self, row: usize) {
        let Some(track) = self.rows.get(row).cloned() else {
            return;
        };
        if track.is_archive {
            // An album: open it, then play its first track.
            self.play_tracks(vec![track], 0);
            return;
        }
        // Queue everything playable in the current view so Next/Previous
        // and auto-advance follow the list the user is looking at.
        let mut index = 0;
        let mut queue = Vec::with_capacity(self.rows.len());
        for (i, candidate) in self.rows.iter().enumerate() {
            if candidate.is_archive {
                continue;
            }
            if i == row {
                index = queue.len();
            }
            queue.push(candidate.clone());
        }
        self.play_tracks(queue, index);
    }

    fn open_files(&mut self, paths: Vec<PathBuf>) {
        let mut files: Vec<PathBuf> = Vec::new();
        for path in paths {
            if path.is_dir() {
                files.extend(playable_files_in(&path));
            } else {
                files.push(path);
            }
        }
        // With several files, keep the ones that look like music; a single
        // file is always tried so odd names still get a chance.
        if files.len() > 1 {
            files.retain(|p| player::is_playable_path(p));
        }
        let tracks: Vec<Track> = files.iter().map(|p| file_track(p)).collect();
        if tracks.is_empty() {
            self.notice = Some(Notice::warn("No playable files were found in what you opened"));
            return;
        }
        self.play_tracks(tracks, 0);
    }

    fn open_file_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .set_title("Open music files")
            .add_filter("MIDI and tracker modules", &player::all_extensions())
            .add_filter("All files", &["*"])
            .pick_files();
        if let Some(paths) = picked {
            self.open_files(paths);
        }
    }

    fn toggle_play(&mut self) {
        match self.status.state {
            PlayState::Playing => self.engine.pause(),
            PlayState::Paused => self.engine.play(),
            PlayState::Stopped => {
                if self.status.info.is_some() {
                    self.engine.play();
                } else if self.playlist.current().is_some() {
                    self.start_current(false);
                } else if let Some(row) = self.selected_row.or((!self.rows.is_empty()).then_some(0))
                {
                    self.play_row(row);
                }
            }
        }
    }

    fn next_track(&mut self) {
        if self.playlist.advance().is_some() {
            self.start_current(true);
        }
    }

    fn previous_track(&mut self) {
        if self.status.position.seconds > RESTART_THRESHOLD_SECS || !self.playlist.has_prev() {
            self.seek_to(0.0);
        } else if self.playlist.back().is_some() {
            self.start_current(false);
        }
    }

    fn seek_to(&mut self, seconds: f64) {
        let duration = self.status.info.as_ref().map(|i| i.duration_secs).unwrap_or(0.0);
        let target = if duration > 0.0 { seconds.clamp(0.0, duration) } else { seconds.max(0.0) };
        self.engine.seek(target);
        self.seek_hold = Some((target, Instant::now()));
    }

    /// The position the UI should show right now.
    fn shown_position(&self) -> f64 {
        if let Some(drag) = self.seek_drag {
            return drag;
        }
        match self.seek_hold {
            Some((target, _)) => target,
            None => self.status.position.seconds,
        }
    }

    fn retry_audio(&mut self) {
        match Engine::new() {
            Ok(engine) => {
                self.engine = engine;
                self.audio_problem = None;
                self.apply_engine_settings();
                self.now_playing = None;
                self.notice = Some(Notice::good(format!(
                    "Audio output: {}",
                    self.engine.device_name()
                )));
                // The old engine took its decoder with it; reopen the track.
                if self.playlist.current().is_some() {
                    self.start_current(false);
                }
            }
            Err(e) => self.audio_problem = Some(e.to_string()),
        }
    }

    // ---- preferences and config ---------------------------------------

    fn mark_prefs_dirty(&mut self) {
        let playback = &mut self.config.settings.playback;
        playback.volume = self.volume;
        playback.looping = self.looping;
        playback.stereo_separation = self.separation;
        playback.interpolation = player::interpolation_key(self.interpolation).to_string();
        self.prefs_dirty = Some(Instant::now());
    }

    /// Write quick-control changes to `libraries.json`.
    fn persist_prefs(&mut self) {
        if self.prefs_dirty.take().is_none() {
            return;
        }
        let saved = self
            .config
            .save(&self.config_path)
            .and_then(|()| self.library.reload(self.config.clone()));
        if let Err(e) = saved {
            self.notice = Some(Notice::error(format!("Could not save preferences: {e}")));
        }
    }

    /// Validate, activate and save a new configuration, then bring every
    /// part of the UI in line with it. On error nothing changes.
    fn apply_config(&mut self, new: Config) -> Result<(), Vec<String>> {
        new.validate().map_err(|errors| errors.iter().map(|e| e.to_string()).collect::<Vec<_>>())?;
        // Activate first: this is what can still fail (directories, cache).
        self.library.reload(new.clone()).map_err(|e| vec![e.to_string()])?;
        if let Err(e) = new.save(&self.config_path) {
            // Keep the running state and the file in agreement.
            let _ = self.library.reload(self.config.clone());
            return Err(vec![e.to_string()]);
        }
        let font_changed = self.config.settings.soundfont_path != new.settings.soundfont_path;
        let previously_enabled: HashSet<String> =
            self.config.libraries.iter().filter(|s| s.enabled).map(|s| s.id.clone()).collect();
        self.config = new;
        self.prefs_dirty = None;

        let playback = self.config.settings.playback.clone();
        self.volume = playback.volume.clamp(0.0, 1.0);
        self.looping = playback.looping;
        self.separation = playback.stereo_separation.min(200);
        self.interpolation = player::parse_interpolation(&playback.interpolation);
        self.apply_engine_settings();

        self.reload_sources();
        self.reload_rows();
        if font_changed {
            self.reload_soundfont();
        }
        // Index sources that were just added or switched on.
        let fresh: Vec<String> = self
            .sources
            .iter()
            .filter(|e| {
                let s = &e.status.source;
                s.enabled
                    && !s.is_heavy()
                    && (!previously_enabled.contains(&s.id) || s.kind == SourceKind::LocalFolder)
            })
            .map(|e| e.status.source.id.clone())
            .collect();
        for id in fresh {
            self.refresh_source(&id);
        }
        Ok(())
    }

    fn set_source_enabled(&mut self, id: &str, enabled: bool) {
        let mut config = self.config.clone();
        if let Some(source) = config.libraries.iter_mut().find(|s| s.id == id) {
            source.enabled = enabled;
        }
        if let Err(errors) = self.apply_config(config) {
            self.notice = Some(Notice::error(errors.join("; ")));
        }
    }

    // ---- per-frame -----------------------------------------------------

    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Progress { job, progress } => {
                self.jobs.insert(job, progress);
            }
            Event::Finished { job } => {
                self.jobs.remove(&job);
            }
            Event::Refreshed { source_id, result } => {
                self.busy_sources.remove(&source_id);
                let name = self.source_name(&source_id).to_string();
                self.notice = Some(match result {
                    Ok(outcome) if outcome.stale => Notice::warn(format!(
                        "{name}: showing the cached catalog ({})",
                        outcome.error.unwrap_or_else(|| "site unreachable".into())
                    )),
                    Ok(outcome) => {
                        Notice::info(format!("{name}: {} tracks indexed", outcome.tracks.len()))
                    }
                    Err(e) => Notice::error(format!("{name}: {e}")),
                });
                self.reload_sources();
                self.reload_rows();
            }
            Event::RemoteSearched { source_id, query, result } => {
                let name = self.source_name(&source_id).to_string();
                self.notice = Some(match result {
                    Ok(outcome) if outcome.stale => Notice::warn(format!(
                        "{name}: offline, showing cached matches for \"{query}\""
                    )),
                    Ok(outcome) => Notice::info(format!(
                        "{name}: {} results for \"{query}\"",
                        outcome.tracks.len()
                    )),
                    Err(e) => Notice::error(format!("{name}: {e}")),
                });
                self.reload_sources();
                self.reload_rows();
            }
            Event::Imported { source_id, result } => {
                self.busy_sources.remove(&source_id);
                let name = self.source_name(&source_id).to_string();
                self.notice = Some(match result {
                    Ok(outcome) => {
                        Notice::good(format!("{name}: imported {} tracks", outcome.tracks.len()))
                    }
                    Err(e) => Notice::error(format!("{name}: {e}")),
                });
                self.reload_sources();
                self.reload_rows();
            }
            Event::Expanded { archive, play, result } => {
                let current = play == Some(self.ticket);
                match result {
                    Ok(members) => {
                        self.notice = Some(Notice::info(format!(
                            "{}: {} tracks",
                            if archive.collection.is_empty() {
                                &archive.title
                            } else {
                                &archive.collection
                            },
                            members.len()
                        )));
                        self.reload_sources();
                        self.reload_rows();
                        if current {
                            self.play_tracks(members, 0);
                        }
                    }
                    Err(e) => {
                        if current {
                            self.loading = None;
                        }
                        self.notice =
                            Some(Notice::error(format!("Cannot open {}: {e}", archive.title)));
                    }
                }
            }
            Event::Playable { ticket, title, result } => {
                if ticket != self.ticket {
                    return;
                }
                self.loading = None;
                let failure = match result {
                    Ok(ready) => match self.engine.load(ready.decoder) {
                        Ok(()) => {
                            self.engine.play();
                            self.seek_hold = None;
                            self.now_playing = Some(ready.track);
                            None
                        }
                        Err(e) => Some(e.to_string()),
                    },
                    Err(e) => Some(e),
                };
                if let Some(message) = failure {
                    self.notice = Some(Notice::error(format!("Cannot play {title}: {message}")));
                    if self.skip_on_failure && self.playlist.advance().is_some() {
                        self.start_current(true);
                    }
                }
            }
            Event::Saved { track, result } => {
                self.notice = Some(match result {
                    Ok(path) => Notice::good(format!("Saved {} to {}", track.title, path.display())),
                    Err(e) => Notice::error(format!("Cannot save {}: {e}", track.title)),
                });
                self.refresh_local_sources();
            }
            Event::SoundFontFetched { result } => match result {
                Ok(path) => {
                    self.notice =
                        Some(Notice::good(format!("SoundFont downloaded to {}", path.display())));
                    self.reload_soundfont();
                }
                Err(e) => {
                    self.notice = Some(Notice::error(format!("SoundFont download failed: {e}")))
                }
            },
            Event::SoundFontLoaded { loaded } => {
                if let Some(warning) = &loaded.warning {
                    self.notice = Some(Notice::warn(warning.clone()));
                }
                self.soundfont = loaded;
            }
        }
    }

    /// Everything that must keep happening even while the window is
    /// hidden: job results, end-of-track advance, debounced saves.
    fn logic(&mut self, ctx: &egui::Context) {
        for event in self.worker.poll() {
            self.handle_event(event);
        }

        if self.engine.is_null() {
            // Nothing pulls audio from the silent engine, so advance it by
            // wall-clock time to keep transport and the queue working.
            let elapsed = self.last_pump.elapsed().as_secs_f64().min(0.25);
            self.last_pump = Instant::now();
            let frames = (elapsed * self.engine.sample_rate() as f64) as usize;
            if frames > 0 {
                self.engine.pump(frames);
            }
        }

        self.status = self.engine.status();
        if let Some(error) = self.status.error.take() {
            if self.audio_problem.is_none() {
                self.audio_problem = Some(format!("Audio device lost: {error}"));
            }
        }
        if self.engine.take_finished() {
            if self.playlist.has_next() {
                self.next_track();
            } else {
                self.notice = Some(Notice::info("End of queue"));
            }
        }
        if let Some((target, at)) = self.seek_hold {
            let caught_up = (self.status.position.seconds - target).abs() < 0.5;
            if at.elapsed() > Duration::from_millis(400)
                || (caught_up && at.elapsed() > Duration::from_millis(60))
            {
                self.seek_hold = None;
            }
        }
        if self.prefs_dirty.is_some_and(|at| at.elapsed() >= PREFS_DEBOUNCE) {
            self.persist_prefs();
        }

        // Keep animating only while something is moving.
        let playing = self.status.state == PlayState::Playing;
        if playing || self.seek_hold.is_some() {
            ctx.request_repaint_after(Duration::from_millis(33));
        } else if !self.jobs.is_empty() || self.loading.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        } else if self.prefs_dirty.is_some() {
            ctx.request_repaint_after(PREFS_DEBOUNCE);
        }
    }

    fn shortcuts(&mut self, ui: &mut egui::Ui) {
        use egui::{Key, Modifiers};
        let (find, prefs, open) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::COMMAND, Key::F),
                i.consume_key(Modifiers::COMMAND, Key::Comma),
                i.consume_key(Modifiers::COMMAND, Key::O),
            )
        });
        if find {
            self.focus_search = true;
        }
        if prefs && self.settings.is_none() {
            self.open_settings();
        }
        if open && self.settings.is_none() {
            self.open_file_dialog();
        }
        // Plain keys belong to whichever text field has focus.
        if self.settings.is_some() || self.confirm_import.is_some() || ui.ctx().egui_wants_keyboard_input() {
            return;
        }
        let (space, left, right) = ui.input_mut(|i| {
            (
                i.consume_key(Modifiers::NONE, Key::Space),
                i.consume_key(Modifiers::NONE, Key::ArrowLeft),
                i.consume_key(Modifiers::NONE, Key::ArrowRight),
            )
        });
        if space {
            self.toggle_play();
        }
        if self.status.info.is_some() {
            if left {
                self.seek_to(self.shown_position() - SEEK_STEP_SECS);
            }
            if right {
                self.seek_to(self.shown_position() + SEEK_STEP_SECS);
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        self.shortcuts(ui);

        let dropped: Vec<PathBuf> =
            ui.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !dropped.is_empty() && self.settings.is_none() {
            self.open_files(dropped);
        }

        let panel = |fill| egui::Frame::new().fill(fill).inner_margin(egui::Margin::symmetric(12, 8));
        egui::Panel::bottom("status_bar")
            .frame(egui::Frame::new().fill(theme::BG).inner_margin(egui::Margin::symmetric(12, 4)))
            .show_separator_line(false)
            .show(ui, |ui| self.status_bar(ui));
        egui::Panel::bottom("transport")
            .frame(panel(theme::PANEL_RAISED))
            .show_separator_line(false)
            .show(ui, |ui| self.transport(ui));
        egui::Panel::left("sources")
            .frame(panel(theme::BG))
            .resizable(true)
            .default_size(270.0)
            .size_range(220.0..=420.0)
            .show_separator_line(false)
            .show(ui, |ui| self.sidebar(ui));
        egui::Panel::top("search")
            .frame(panel(theme::PANEL))
            .show_separator_line(false)
            .show(ui, |ui| self.search_bar(ui));
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::PANEL).inner_margin(egui::Margin {
                left: 12,
                right: 4,
                top: 0,
                bottom: 4,
            }))
            .show(ui, |ui| self.track_table(ui));

        self.hover_drop_hint(ui);
        self.settings_modal(ui);
        self.import_modal(ui);
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.set_min_height(20.0);
            if let Some(problem) = self.audio_problem.clone() {
                ui.colored_label(theme::WARN, format!("\u{26a0} No sound: {problem}"));
                if ui.small_button("Retry audio").clicked() {
                    self.retry_audio();
                }
                ui.separator();
            }
            // The most informative running job wins the progress slot.
            let job = self
                .jobs
                .values()
                .max_by_key(|p| (p.total.is_some(), p.done))
                .cloned();
            if let Some(progress) = job {
                widgets::spinner(ui, 14.0);
                let extra = if self.jobs.len() > 1 {
                    format!("  (+{} more)", self.jobs.len() - 1)
                } else {
                    String::new()
                };
                match progress.fraction() {
                    Some(fraction) => {
                        ui.add(
                            egui::ProgressBar::new(fraction)
                                .desired_width(140.0)
                                .desired_height(10.0),
                        );
                        ui.label(format!(
                            "{}  {} / {}{extra}",
                            progress.message,
                            widgets::human_size(progress.done),
                            widgets::human_size(progress.total.unwrap_or(0)),
                        ));
                    }
                    None => {
                        ui.label(format!("{}{extra}", progress.message));
                    }
                }
            } else if let Some(title) = &self.loading {
                widgets::spinner(ui, 14.0);
                ui.label(format!("Opening {title}"));
            } else if let Some(notice) = &self.notice {
                let color = match notice.kind {
                    NoticeKind::Info => theme::TEXT_DIM,
                    NoticeKind::Good => theme::GOOD,
                    NoticeKind::Warn => theme::WARN,
                    NoticeKind::Error => theme::ERROR,
                };
                ui.add(
                    egui::Label::new(egui::RichText::new(&notice.text).color(color)).truncate(),
                )
                .on_hover_text(&notice.text);
            } else {
                ui.colored_label(theme::TEXT_DIM, "Double-click a track to play. Drop files here to open them.");
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let device = if self.engine.is_null() {
                    "no audio device".to_string()
                } else {
                    format!("{} \u{00b7} {} Hz", self.engine.device_name(), self.engine.sample_rate())
                };
                ui.colored_label(theme::TEXT_DIM, device);
            });
        });
    }

    fn hover_drop_hint(&self, ui: &mut egui::Ui) {
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        if !hovering {
            return;
        }
        let rect = ui.ctx().content_rect();
        let painter = ui.ctx().layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("drop_hint"),
        ));
        painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(170));
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Drop to play",
            egui::FontId::proportional(32.0),
            theme::TEXT,
        );
    }

    fn import_modal(&mut self, ui: &mut egui::Ui) {
        let Some(id) = self.confirm_import.clone() else {
            return;
        };
        let Some(source) = self.config.source(&id).cloned() else {
            self.confirm_import = None;
            return;
        };
        let mut start = false;
        let mut close = false;
        let response = egui::Modal::new(egui::Id::unique("confirm_import"))
            .frame(modal_frame(ui))
            .show(ui.ctx(), |ui| {
            ui.set_width(460.0);
            ui.heading(format!("Import {}", source.name));
            ui.add_space(4.0);
            let size = source.options.max_download_mb.unwrap_or(1024);
            let target = source
                .options
                .import_path
                .clone()
                .unwrap_or_else(|| self.config.settings.local_library_path.clone());
            ui.label(format!(
                "This collection is published as one large bundle rather than individual \
                 files. Importing downloads it (up to {size} MB) and unpacks it into:"
            ));
            ui.label(egui::RichText::new(target).monospace());
            ui.label(
                "It can take a while and needs free disk space for the download and the \
                 unpacked tracks. If the bundle contains a RAR archive, an unpacker such as \
                 bsdtar, unrar, 7z or unar must be installed.",
            );
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if ui.button("Download and import").clicked() {
                    start = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if start {
            if self.busy_sources.insert(id.clone()) {
                self.worker.import(&id);
            }
            self.confirm_import = None;
        } else if close || response.should_close() {
            self.confirm_import = None;
        }
    }
}

/// Frame shared by the modal dialogs.
fn modal_frame(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::window(ui.style()).inner_margin(16)
}

/// Open the default output device, or fall back to a silent engine so the
/// rest of the player keeps working.
fn open_engine() -> (Engine, Option<String>) {
    match Engine::new() {
        Ok(engine) => (engine, None),
        Err(e) => (Engine::null(NULL_SAMPLE_RATE), Some(e.to_string())),
    }
}

/// A queue entry for a file that is not part of any library.
fn file_track(path: &Path) -> Track {
    let root = path.parent().unwrap_or(Path::new(""));
    if let Some(mut track) = Track::local(FILES_SOURCE, path, root) {
        track.id = path.to_string_lossy().into_owned();
        return track;
    }
    let file_name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    Track {
        id: path.to_string_lossy().into_owned(),
        source_id: FILES_SOURCE.to_string(),
        title: file_name.clone(),
        collection: String::new(),
        author: String::new(),
        format: TrackFormat::Other,
        file_name,
        download_url: String::new(),
        size: std::fs::metadata(path).ok().map(|m| m.len()),
        archive_member: None,
        is_archive: false,
        local_path: Some(path.to_path_buf()),
    }
}

/// Playable files directly inside a dropped folder, sorted by name.
fn playable_files_in(dir: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_file() && player::is_playable_path(path))
                .collect()
        })
        .unwrap_or_default();
    files.sort();
    files
}
