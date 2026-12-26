//! Background jobs. Every library call that can touch the network or a
//! large file runs on its own thread and reports back through a channel
//! that the UI drains once per frame, so the UI thread never blocks.

use std::cell::Cell;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use retro_audio::Decoder;
use retro_library::{Library, Progress, RefreshOutcome, Track};
use retro_midi::SoundFont;

use crate::player::{self, LoadedSoundFont};

/// How often a running job may report progress.
const PROGRESS_INTERVAL: Duration = Duration::from_millis(60);

/// A decoder ready to hand to the engine.
pub struct Ready {
    pub track: Track,
    pub path: PathBuf,
    pub decoder: Box<dyn Decoder>,
}

pub enum Event {
    /// Progress of the job identified by `job` (see [`Event::Finished`]).
    Progress {
        job: String,
        progress: Progress,
    },
    /// The job is over; its result event has already been sent.
    Finished {
        job: String,
    },
    Refreshed {
        source_id: String,
        result: Result<RefreshOutcome, String>,
    },
    RemoteSearched {
        source_id: String,
        query: String,
        result: Result<RefreshOutcome, String>,
    },
    Imported {
        source_id: String,
        result: Result<RefreshOutcome, String>,
    },
    Expanded {
        archive: Track,
        play: Option<u64>,
        result: Result<Vec<Track>, String>,
    },
    /// Outcome of a play request. `ticket` lets the UI drop results that a
    /// newer request has superseded.
    Playable {
        ticket: u64,
        title: String,
        result: Result<Ready, String>,
    },
    Saved {
        track: Track,
        result: Result<PathBuf, String>,
    },
    SoundFontFetched {
        result: Result<PathBuf, String>,
    },
    SoundFontLoaded {
        loaded: LoadedSoundFont,
    },
}

type Wake = Arc<dyn Fn() + Send + Sync>;

pub struct Worker {
    library: Arc<Library>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    wake: Wake,
    active: Arc<AtomicUsize>,
}

/// What a job body gets: a way to send its result and to report progress.
struct Job {
    key: String,
    tx: Sender<Event>,
    wake: Wake,
    last_progress: Cell<Option<Instant>>,
}

impl Job {
    fn send(&self, event: Event) {
        // The UI may have gone away during shutdown; nothing to do then.
        let _ = self.tx.send(event);
        (self.wake)();
    }

    fn progress(&self, progress: Progress) {
        let now = Instant::now();
        let due = match self.last_progress.get() {
            Some(last) => now.duration_since(last) >= PROGRESS_INTERVAL,
            None => true,
        };
        if due {
            self.last_progress.set(Some(now));
            self.send(Event::Progress { job: self.key.clone(), progress });
        }
    }
}

impl Worker {
    /// `wake` is called (from job threads) whenever an event is queued;
    /// the GUI passes a closure that requests a repaint.
    pub fn new(library: Arc<Library>, wake: impl Fn() + Send + Sync + 'static) -> Self {
        let (tx, rx) = mpsc::channel();
        Worker { library, tx, rx, wake: Arc::new(wake), active: Arc::new(AtomicUsize::new(0)) }
    }

    pub fn library(&self) -> &Arc<Library> {
        &self.library
    }

    /// Events queued since the last call, in order.
    pub fn poll(&self) -> Vec<Event> {
        self.rx.try_iter().collect()
    }

    /// Block until the next event (tests and command-line use).
    pub fn wait(&self, timeout: Duration) -> Option<Event> {
        self.rx.recv_timeout(timeout).ok()
    }

    /// Number of jobs still running.
    pub fn active(&self) -> usize {
        self.active.load(Ordering::Relaxed)
    }

    fn spawn(&self, key: String, body: impl FnOnce(&Library, &Job) + Send + 'static) {
        let library = self.library.clone();
        let active = self.active.clone();
        let job_tx = self.tx.clone();
        let wake = self.wake.clone();
        active.fetch_add(1, Ordering::Relaxed);
        let spawned = std::thread::Builder::new().name(format!("job:{key}")).spawn({
            let key = key.clone();
            let active = active.clone();
            move || {
                let job = Job { key: key.clone(), tx: job_tx, wake, last_progress: Cell::new(None) };
                body(&library, &job);
                active.fetch_sub(1, Ordering::Relaxed);
                job.send(Event::Finished { job: key });
            }
        });
        if spawned.is_err() {
            // Out of threads: undo the bookkeeping so the UI does not show
            // a job that will never finish.
            active.fetch_sub(1, Ordering::Relaxed);
            let _ = self.tx.send(Event::Finished { job: key });
            (self.wake)();
        }
    }

    pub fn refresh(&self, source_id: &str) {
        let id = source_id.to_string();
        self.spawn(format!("refresh:{id}"), move |library, job| {
            let result = library.refresh(&id, &|p| job.progress(p)).map_err(|e| e.to_string());
            job.send(Event::Refreshed { source_id: id, result });
        });
    }

    pub fn search_remote(&self, source_id: &str, query: &str) {
        let id = source_id.to_string();
        let query = query.to_string();
        self.spawn(format!("search:{id}"), move |library, job| {
            let result =
                library.search_remote(&id, &query, &|p| job.progress(p)).map_err(|e| e.to_string());
            job.send(Event::RemoteSearched { source_id: id, query, result });
        });
    }

    pub fn import(&self, source_id: &str) {
        let id = source_id.to_string();
        self.spawn(format!("import:{id}"), move |library, job| {
            let result = library.import_collection(&id, &|p| job.progress(p)).map_err(|e| e.to_string());
            job.send(Event::Imported { source_id: id, result });
        });
    }

    /// List an archive entry's members; with `play`, the UI starts the
    /// first one if that ticket is still current.
    pub fn expand(&self, archive: Track, play: Option<u64>) {
        self.spawn(format!("expand:{}/{}", archive.source_id, archive.id), move |library, job| {
            let result = library.expand(&archive, &|p| job.progress(p)).map_err(|e| e.to_string());
            job.send(Event::Expanded { archive, play, result });
        });
    }

    /// Fetch `track` (stream cache or local file) and open a decoder for it.
    pub fn play(&self, ticket: u64, track: Track, soundfont: Arc<SoundFont>, sample_rate: u32) {
        self.spawn("play".to_string(), move |library, job| {
            let title = track.title.clone();
            let result = library
                .fetch_track(&track, &|p| job.progress(p))
                .map_err(|e| e.to_string())
                .and_then(|path| {
                    player::open_decoder(&path, soundfont, sample_rate)
                        .map(|decoder| Ready { track, path, decoder })
                        .map_err(|e| e.to_string())
                });
            job.send(Event::Playable { ticket, title, result });
        });
    }

    pub fn save(&self, track: Track) {
        self.spawn(format!("save:{}/{}", track.source_id, track.id), move |library, job| {
            let result =
                library.save_to_library(&track, &|p| job.progress(p)).map_err(|e| e.to_string());
            job.send(Event::Saved { track, result });
        });
    }

    pub fn fetch_soundfont(&self) {
        self.spawn("soundfont-fetch".to_string(), move |library, job| {
            let result = library.fetch_soundfont(&|p| job.progress(p)).map_err(|e| e.to_string());
            job.send(Event::SoundFontFetched { result });
        });
    }

    /// Parse a SoundFont off the UI thread (a full GM font is tens of MB).
    pub fn load_soundfont(&self, path: Option<PathBuf>) {
        self.spawn("soundfont-load".to_string(), move |_, job| {
            job.progress(Progress::message("Loading SoundFont"));
            let loaded = player::load_soundfont_or_builtin(path.as_deref());
            job.send(Event::SoundFontLoaded { loaded });
        });
    }
}
