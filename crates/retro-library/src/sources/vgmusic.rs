//! `midi_directory`: a static HTML page listing `.mid` files grouped by
//! game, as served by VGMusic.
//!
//! Real markup (2026): one `<table>`; a game starts with
//! `<tr class="gameheader"><td class="header" colspan="5">1942</td></tr>`,
//! followed by one row per file:
//! `<td><a href="1942.mid">Main Theme</a> <td align="right">22431 bytes
//!  <td align="center">Sequencer <td class="comments">...`.
//! Cells are not closed and hrefs are relative to the listing page.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::config::LibrarySource;
use crate::error::{LibraryError, Result};
use crate::sources::{join_url, Source, SourceContext};
use crate::text::{clean_html, url_file_name};
use crate::track::{Track, TrackFormat};

pub struct MidiDirectorySource {
    config: LibrarySource,
}

impl MidiDirectorySource {
    pub fn new(config: &LibrarySource) -> Self {
        MidiDirectorySource { config: config.clone() }
    }

    fn page_urls(&self) -> Vec<String> {
        let base = format!("{}/", self.config.base());
        self.config
            .options
            .start_paths
            .iter()
            .filter_map(|path| join_url(&base, path))
            .collect()
    }
}

impl Source for MidiDirectorySource {
    fn browse(&self, ctx: &SourceContext<'_>) -> Result<Vec<Track>> {
        let urls = self.page_urls();
        if urls.is_empty() {
            return Err(LibraryError::Unsupported(format!(
                "library '{}' has no listing pages configured (options.start_paths)",
                self.config.id
            )));
        }
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        for url in &urls {
            ctx.report(format!("Reading {url}"));
            let html = ctx.fetcher.get_text(url)?;
            for track in parse_midi_directory(&html, url, &self.config.id) {
                if seen.insert(track.id.clone()) {
                    tracks.push(track);
                }
            }
        }
        if tracks.is_empty() {
            return Err(LibraryError::Parse {
                source_id: self.config.id.clone(),
                message: "the listing page contained no .mid links (has the site layout changed?)"
                    .into(),
            });
        }
        Ok(tracks)
    }
}

fn row_split() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<tr\b").unwrap())
}

fn cell_split() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)<t[dh]\b[^>]*>").unwrap())
}

fn midi_link() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<a\s[^>]*?href\s*=\s*["']([^"']+?\.(?:mid|midi|rmi))["'][^>]*>(.*?)</a>"#)
            .unwrap()
    })
}

fn byte_size() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)([\d,]+)\s*bytes").unwrap())
}

/// Parse a VGMusic-style directory page. `page_url` is the page's own URL
/// (links are relative to it).
pub fn parse_midi_directory(html: &str, page_url: &str, source_id: &str) -> Vec<Track> {
    let mut tracks = Vec::new();
    let mut game = String::new();
    for row in row_split().split(html).skip(1) {
        let tag_end = row.find('>').unwrap_or(0);
        if row[..tag_end].to_ascii_lowercase().contains("gameheader") {
            // The header row is one cell holding the game's name.
            let cell = cell_split().split(row).nth(1).unwrap_or("");
            let cell = cell.split("</").next().unwrap_or(cell);
            game = clean_html(cell);
            continue;
        }
        let Some(link) = midi_link().captures(row) else { continue };
        let Some(url) = join_url(page_url, &link[1]) else { continue };
        let file_name = url_file_name(&url);
        let title = clean_html(&link[2]);
        // Cells after the one holding the link: size, sequencer, comments.
        let cells: Vec<&str> = cell_split().split(row).collect();
        let link_cell = cells.iter().position(|c| midi_link().is_match(c)).unwrap_or(0);
        let size = cells
            .get(link_cell + 1)
            .and_then(|c| byte_size().captures(c))
            .and_then(|m| m[1].replace(',', "").parse().ok());
        let author = cells
            .get(link_cell + 2)
            .filter(|c| !c.to_ascii_lowercase().contains("comments"))
            .map(|c| clean_html(c))
            .unwrap_or_default();
        tracks.push(Track {
            id: file_name.clone(),
            source_id: source_id.to_string(),
            title: if title.is_empty() { file_name.clone() } else { title },
            collection: game.clone(),
            author,
            format: TrackFormat::Mid,
            file_name,
            download_url: url,
            size,
            archive_member: None,
            is_archive: false,
            local_path: None,
        });
    }
    tracks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::fetch::MockFetcher;
    use crate::sources::testing::{fixture, Harness};

    const PAGE: &str = "https://vgmusic.com/music/computer/commodore/commodore/";

    #[test]
    fn parses_real_listing() {
        let tracks = parse_midi_directory(&fixture("vgmusic_c64.html"), PAGE, "vgmusic-c64");
        assert!(tracks.len() >= 8, "{}", tracks.len());
        let first = &tracks[0];
        assert_eq!(first.title, "Main Theme");
        assert_eq!(first.collection, "1942");
        assert_eq!(first.file_name, "1942.mid");
        assert_eq!(first.download_url, format!("{PAGE}1942.mid"));
        assert_eq!(first.size, Some(22431));
        assert_eq!(first.format, TrackFormat::Mid);
        assert!(!first.is_archive && first.archive_member.is_none());

        // Percent-escapes: decoded for the file name, kept in the URL; raw
        // ampersands in game names survive.
        let inches = tracks.iter().find(|t| t.collection == "4th & Inches").unwrap();
        assert_eq!(inches.file_name, "4th_&_Inches.mid");
        assert_eq!(inches.download_url, format!("{PAGE}4th_%26_Inches.mid"));

        let games: HashSet<&str> = tracks.iter().map(|t| t.collection.as_str()).collect();
        assert_eq!(games.len(), 8);
        assert!(tracks.iter().all(|t| !t.title.is_empty() && t.size.is_some()));
        assert!(tracks.iter().any(|t| !t.author.is_empty()), "sequencer column should be read");
        assert!(tracks.iter().all(|t| !t.author.contains("Comments")));
        let ids: HashSet<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(ids.len(), tracks.len());
    }

    #[test]
    fn tolerates_markup_drift_and_junk() {
        let html = r#"<TABLE><TR CLASS='gameheader x'><TH colspan=5><b>Zak &amp; Co</b></TH></TR>
            <TR><TD><A class="f" HREF='sub/zak.MID'><i>Title</i> Tune</A></TD><TD>1,234 bytes</TD><TD>Someone</TD></TR>
            <tr><td><a href="readme.txt">not music</a></td></tr>
            <tr><td><a href="javascript:evil.mid">bad scheme</a></td></tr>"#;
        let tracks = parse_midi_directory(html, PAGE, "s");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].collection, "Zak & Co");
        assert_eq!(tracks[0].title, "Title Tune");
        assert_eq!(tracks[0].size, Some(1234));
        assert_eq!(tracks[0].author, "Someone");
        assert_eq!(tracks[0].download_url, format!("{PAGE}sub/zak.MID"));
        assert!(parse_midi_directory("", PAGE, "s").is_empty());
        assert!(parse_midi_directory("<html>Service unavailable</html>", PAGE, "s").is_empty());
    }

    #[test]
    fn browse_fetches_configured_pages_and_reports_empty_listings() {
        let config = Config::default();
        let source = MidiDirectorySource::new(config.source("vgmusic-c64").unwrap());
        let harness = Harness::new();

        let mock = MockFetcher::new().with(PAGE, fixture("vgmusic_c64.html"));
        let tracks = harness.run(&mock, |ctx| source.browse(ctx)).unwrap();
        assert!(tracks.len() >= 8);
        assert_eq!(mock.requests(), [PAGE]);

        let changed = MockFetcher::new().with(PAGE, "<html>We redesigned!</html>");
        let err = harness.run(&changed, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Parse { .. }), "{err}");

        let offline = MockFetcher::new();
        offline.set_offline(true);
        let err = harness.run(&offline, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Network { .. }), "{err}");
    }
}
