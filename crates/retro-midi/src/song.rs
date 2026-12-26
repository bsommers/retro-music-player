//! MIDI file parsing: flattens all tracks into one list of channel events
//! with absolute sample positions.

use midly::{Format, MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use retro_audio::{DecodeError, TrackInfo};

/// Silence rendered after the last event so releases and reverb can ring out.
pub(crate) const TAIL_SECS: f64 = 1.5;

/// A channel voice message due at an absolute output frame.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Event {
    pub frame: u64,
    pub channel: u8,
    /// Status nibble: 0x80, 0x90, 0xB0, 0xC0 or 0xE0.
    pub command: u8,
    pub data1: u8,
    pub data2: u8,
}

impl Event {
    pub fn is_note(&self) -> bool {
        matches!(self.command, 0x80 | 0x90)
    }
}

pub(crate) struct Song {
    pub info: TrackInfo,
    pub events: Vec<Event>,
    /// Total length in frames, tail included.
    pub total_frames: u64,
}

enum Raw {
    Tempo(u32),
    Channel { channel: u8, command: u8, data1: u8, data2: u8 },
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).trim_matches(|c: char| c.is_whitespace() || c == '\0').to_string()
}

impl Song {
    pub fn parse(bytes: &[u8], sample_rate: u32) -> Result<Song, DecodeError> {
        let riff = bytes.starts_with(b"RIFF");
        let smf = Smf::parse(bytes).map_err(|e| DecodeError(format!("not a valid MIDI file: {e}")))?;

        let (format_no, sequential) = match smf.header.format {
            Format::SingleTrack => (0, false),
            Format::Parallel => (1, false),
            Format::Sequential => (2, true),
        };

        // Gather every tempo and channel event with its absolute tick.
        let mut raw: Vec<(u64, Raw)> = Vec::new();
        let mut title = String::new();
        let mut copyright = String::new();
        let mut notes_text: Vec<String> = Vec::new();
        let mut track_offset = 0u64;

        for (track_index, track) in smf.tracks.iter().enumerate() {
            let mut tick = track_offset;
            for event in track {
                tick += event.delta.as_int() as u64;
                match event.kind {
                    TrackEventKind::Midi { channel, message } => {
                        let (command, data1, data2) = match message {
                            MidiMessage::NoteOff { key, vel } => (0x80, key.as_int(), vel.as_int()),
                            MidiMessage::NoteOn { key, vel } => (0x90, key.as_int(), vel.as_int()),
                            MidiMessage::Controller { controller, value } => {
                                (0xB0, controller.as_int(), value.as_int())
                            }
                            MidiMessage::ProgramChange { program } => (0xC0, program.as_int(), 0),
                            MidiMessage::PitchBend { bend } => {
                                let v = bend.0.as_int();
                                (0xE0, (v & 0x7F) as u8, (v >> 7) as u8)
                            }
                            // The synthesizer has no aftertouch response.
                            MidiMessage::Aftertouch { .. } | MidiMessage::ChannelAftertouch { .. } => {
                                continue
                            }
                        };
                        let channel = channel.as_int();
                        raw.push((tick, Raw::Channel { channel, command, data1, data2 }));
                    }
                    TrackEventKind::Meta(MetaMessage::Tempo(us)) => {
                        raw.push((tick, Raw::Tempo(us.as_int())));
                    }
                    TrackEventKind::Meta(MetaMessage::TrackName(name)) => {
                        let name = text(name);
                        if name.is_empty() {
                            continue;
                        }
                        // The first track's name is the song title; later
                        // ones label instruments.
                        if track_index == 0 && title.is_empty() {
                            title = name;
                        } else {
                            notes_text.push(name);
                        }
                    }
                    TrackEventKind::Meta(MetaMessage::Copyright(c)) => {
                        if copyright.is_empty() {
                            copyright = text(c);
                        }
                    }
                    TrackEventKind::Meta(MetaMessage::Text(t)) => {
                        let t = text(t);
                        // Karaoke files carry one syllable per text event;
                        // keep only the header-like lines.
                        if !t.is_empty() && notes_text.len() < 64 && (t.len() > 3 || t.starts_with('@'))
                        {
                            notes_text.push(t);
                        }
                    }
                    _ => {}
                }
            }
            if sequential {
                track_offset = tick;
            }
        }

        // Stable sort keeps same-tick events in track order, so a tempo
        // change in the conductor track applies before notes on that tick.
        raw.sort_by_key(|(tick, _)| *tick);

        // Ticks to seconds.
        let (ticks_per_beat, fixed_secs_per_tick) = match smf.header.timing {
            Timing::Metrical(tpb) => (tpb.as_int().max(1) as f64, None),
            Timing::Timecode(fps, subframe) => {
                (1.0, Some(1.0 / (fps.as_f32() as f64 * subframe.max(1) as f64)))
            }
        };
        let mut secs_per_tick = fixed_secs_per_tick.unwrap_or(0.5 / ticks_per_beat);
        let mut now_secs = 0.0f64;
        let mut now_tick = 0u64;
        let mut events = Vec::with_capacity(raw.len());
        let mut used = [false; 16];
        let mut last_event_secs = 0.0f64;

        for (tick, item) in raw {
            now_secs += (tick - now_tick) as f64 * secs_per_tick;
            now_tick = tick;
            match item {
                Raw::Tempo(us_per_beat) => {
                    if fixed_secs_per_tick.is_none() {
                        secs_per_tick = us_per_beat.max(1) as f64 / 1_000_000.0 / ticks_per_beat;
                    }
                }
                Raw::Channel { channel, command, data1, data2 } => {
                    if command == 0x90 && data2 > 0 {
                        used[channel as usize] = true;
                    }
                    last_event_secs = now_secs;
                    events.push(Event {
                        frame: (now_secs * sample_rate as f64).round() as u64,
                        channel,
                        command,
                        data1,
                        data2,
                    });
                }
            }
        }

        if !used.iter().any(|u| *u) {
            return Err(DecodeError("MIDI file contains no notes".into()));
        }

        let duration_secs = last_event_secs + TAIL_SECS;
        let mut message = notes_text.join("\n");
        if !copyright.is_empty() {
            message =
                if message.is_empty() { copyright.clone() } else { format!("{copyright}\n{message}") };
        }
        let format = if riff {
            format!("RIFF MIDI (format {format_no})")
        } else {
            format!("Standard MIDI (format {format_no})")
        };

        Ok(Song {
            info: TrackInfo {
                title,
                artist: String::new(),
                format,
                duration_secs,
                channels: used.iter().filter(|u| **u).count() as u32,
                subsongs: vec![String::new()],
                message,
            },
            events,
            total_frames: (duration_secs * sample_rate as f64).round() as u64,
        })
    }
}
