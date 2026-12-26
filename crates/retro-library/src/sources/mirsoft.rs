//! `midi_and_mod_archive`: Mirsoft's World of Game Music.
//!
//! Real structure (2026): two listings, `gamemids-archive.php` and
//! `gamemods-archive.php`, each filterable with `id_platform` (18 is
//! "Commodore 64/128") and a free-text `hladaj` field, 50 rows per page
//! selected with `selection=N`. A row is one *game*, not one tune:
//!
//! `<TR><TD><a href="./gmb/music_info.php?id_ele=..">Game: Game rip</a></TD>
//!  <TD><a href="./gmb/musician_info.php?..">Composer</a><br></TD><TD>243 KB</TD>
//!  ... <a href="./wogm_download.php?data=BASE64"><IMG ..></a></TD></tr>`
//!
//! and the download is a zip of that game's files. `data` is base64 of the
//! PHP-serialised pair `a:2:{i:0;s:4:"1262";i:1;i:1781016994;}`: the entry
//! id and the time the page was rendered. Entries are therefore indexed as
//! archives and expanded into tracks on demand, with the token rebuilt at
//! download time.

use std::collections::HashSet;
use std::sync::OnceLock;

use base64::Engine;
use regex::Regex;

use crate::cache::unix_now;
use crate::config::LibrarySource;
use crate::error::{LibraryError, Result};
use crate::sources::{encode_query, join_url, Source, SourceContext};
use crate::text::{clean_html, percent_decode, sanitize_file_name};
use crate::track::{Track, TrackFormat};

/// Commodore 64/128 in Mirsoft's platform list.
pub const PLATFORM_C64: u32 = 18;
const DEFAULT_MAX_PAGES: u32 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Mids,
    Mods,
}

impl Section {
    pub const ALL: [Section; 2] = [Section::Mids, Section::Mods];

    fn page(self) -> &'static str {
        match self {
            Section::Mids => "gamemids-archive.php",
            Section::Mods => "gamemods-archive.php",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Section::Mids => "mid",
            Section::Mods => "mod",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Section::Mids => "game MIDIs",
            Section::Mods => "game modules",
        }
    }

    fn format_hint(self) -> TrackFormat {
        match self {
            Section::Mids => TrackFormat::Mid,
            Section::Mods => TrackFormat::Mod,
        }
    }
}

pub struct MirsoftSource {
    config: LibrarySource,
}

impl MirsoftSource {
    pub fn new(config: &LibrarySource) -> Self {
        MirsoftSource { config: config.clone() }
    }

    /// Listing URL, in the exact shape the site's own pager links use.
    pub fn listing_url(&self, section: Section, query: &str, page: u32) -> String {
        format!(
            "{}/{}?&inside_link=1&id_platform={}&id_music_type=0&complete_only=0&new_only=0\
             &hladaj={}&order=&order_desc=0&selection={}",
            self.config.base(),
            section.page(),
            self.config.options.platform_id.unwrap_or(PLATFORM_C64),
            encode_query(query),
            page
        )
    }

    fn list(&self, ctx: &SourceContext<'_>, query: &str) -> Result<Vec<Track>> {
        let max_pages = self.config.options.max_pages.unwrap_or(DEFAULT_MAX_PAGES).max(1);
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        let mut first_error = None;
        for section in Section::ALL {
            let mut last_page = 1;
            let mut page = 1;
            while page <= last_page.min(max_pages) {
                let url = self.listing_url(section, query, page);
                ctx.report(format!("Reading Mirsoft {} (page {page})", section.label()));
                let html = match ctx.fetcher.get_text(&url) {
                    Ok(html) => html,
                    // The host is down: asking for the other section would
                    // only double the wait.
                    Err(e @ LibraryError::Network { .. }) if tracks.is_empty() => return Err(e),
                    Err(e) => {
                        first_error.get_or_insert(e);
                        break;
                    }
                };
                let found = parse_mirsoft_listing(&html, &url, &self.config.id, section);
                let new = found.into_iter().filter(|t| seen.insert(t.id.clone())).collect::<Vec<_>>();
                if new.is_empty() {
                    break;
                }
                tracks.extend(new);
                last_page = last_page.max(parse_mirsoft_page_count(&html));
                page += 1;
            }
        }
        match (tracks.is_empty(), first_error) {
            // Nothing at all and a section failed: that failure is the answer.
            (true, Some(e)) => Err(e),
            _ => Ok(tracks),
        }
    }
}

impl Source for MirsoftSource {
    fn browse(&self, ctx: &SourceContext<'_>) -> Result<Vec<Track>> {
        let query = self.config.options.search_query.clone().unwrap_or_default();
        let tracks = self.list(ctx, &query)?;
        if tracks.is_empty() {
            return Err(LibraryError::Parse {
                source_id: self.config.id.clone(),
                message: "the archive pages listed no downloads (has the site layout changed?)".into(),
            });
        }
        Ok(tracks)
    }

    fn search(&self, ctx: &SourceContext<'_>, query: &str) -> Result<Vec<Track>> {
        self.list(ctx, query)
    }

    fn has_remote_search(&self) -> bool {
        true
    }

    fn resolve_download_url(&self, track: &Track) -> String {
        match entry_id_from_track_id(&track.id) {
            Some(entry) => {
                format!(
                    "{}/wogm_download.php?data={}",
                    self.config.base(),
                    download_token(entry, unix_now())
                )
            }
            None => track.download_url.clone(),
        }
    }
}

/// `"mid:14006/sub/a.mid"` -> `"14006"`.
fn entry_id_from_track_id(id: &str) -> Option<&str> {
    let (_, rest) = id.split_once(':')?;
    let entry = rest.split('/').next()?;
    (!entry.is_empty() && entry.bytes().all(|b| b.is_ascii_digit())).then_some(entry)
}

/// Build the `data` parameter of `wogm_download.php` for an entry.
pub fn download_token(entry_id: &str, unix_time: u64) -> String {
    let serialized = format!("a:2:{{i:0;s:{}:\"{}\";i:1;i:{};}}", entry_id.len(), entry_id, unix_time);
    base64::engine::general_purpose::STANDARD.encode(serialized)
}

/// The entry id inside a `data` token (or a bare base64 `id_ele` value).
fn decode_entry_id(token: &str) -> Option<String> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r#"s:\d+:"(\d+)""#).unwrap());
    let token = percent_decode(token);
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(token.trim())
        .or_else(|_| {
            base64::engine::general_purpose::STANDARD_NO_PAD.decode(token.trim_end_matches('='))
        })
        .ok()?;
    let text = String::from_utf8_lossy(&bytes);
    if let Some(m) = re.captures(&text) {
        return Some(m[1].to_string());
    }
    let text = text.trim();
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.to_string())
}

fn regexes() -> &'static (Regex, Regex, Regex, Regex, Regex, Regex) {
    static RE: OnceLock<(Regex, Regex, Regex, Regex, Regex, Regex)> = OnceLock::new();
    RE.get_or_init(|| {
        (
            Regex::new(r"(?i)<tr\b").unwrap(),
            Regex::new(r#"(?i)href\s*=\s*["']([^"']*wogm_download\.php\?data=([A-Za-z0-9+/=%]+))["']"#)
                .unwrap(),
            Regex::new(r#"(?is)music_info\.php\?id_ele=([A-Za-z0-9+/=%]*)["'][^>]*>(.*?)</a>"#).unwrap(),
            Regex::new(r#"(?is)musician_info\.php[^>]*>(.*?)</a>"#).unwrap(),
            Regex::new(r"(?i)>\s*([\d.,]+)\s*(KB|MB|B)\s*<").unwrap(),
            Regex::new(r"(?i)[?&;]selection=(\d+)").unwrap(),
        )
    })
}

/// Parse one page of `gamemids-archive.php` / `gamemods-archive.php`.
pub fn parse_mirsoft_listing(
    html: &str,
    page_url: &str,
    source_id: &str,
    section: Section,
) -> Vec<Track> {
    let (row_split, download, title_re, musician, size_re, _) = regexes();
    let mut tracks = Vec::new();
    for row in row_split.split(html).skip(1) {
        let Some(dl) = download.captures(row) else { continue };
        let title_match = title_re.captures(row);
        // Prefer the id inside the download token; fall back to the info link.
        let entry = decode_entry_id(&dl[2])
            .or_else(|| title_match.as_ref().and_then(|m| decode_entry_id(&m[1])));
        let Some(entry) = entry else { continue };
        let Some(url) = join_url(page_url, &dl[1]) else { continue };
        let title = title_match.map(|m| clean_html(&m[2])).unwrap_or_default();
        let title = if title.is_empty() { format!("Mirsoft entry {entry}") } else { title };
        // "Game name: Game rip" -> the game is everything before the last colon.
        let game = match title.rsplit_once(": ") {
            Some((game, _kind)) => game.to_string(),
            None => title.clone(),
        };
        let authors: Vec<String> =
            musician.captures_iter(row).map(|m| clean_html(&m[1])).filter(|a| !a.is_empty()).collect();
        let size = size_re.captures(row).and_then(|m| {
            let value: f64 = m[1].replace(',', "").parse().ok()?;
            let unit = match m[2].to_ascii_uppercase().as_str() {
                "MB" => 1024.0 * 1024.0,
                "KB" => 1024.0,
                _ => 1.0,
            };
            Some((value * unit) as u64)
        });
        tracks.push(Track {
            id: format!("{}:{}", section.prefix(), entry),
            source_id: source_id.to_string(),
            file_name: format!("{}.zip", sanitize_file_name(&title)),
            title,
            collection: game,
            author: authors.join(", "),
            format: section.format_hint(),
            download_url: url,
            size,
            archive_member: None,
            is_archive: true,
            local_path: None,
        });
    }
    tracks
}

/// Highest page number the pager links to (1 if there is no pager).
pub fn parse_mirsoft_page_count(html: &str) -> u32 {
    let selection = &regexes().5;
    selection.captures_iter(html).filter_map(|m| m[1].parse::<u32>().ok()).max().unwrap_or(1).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::fetch::MockFetcher;
    use crate::sources::testing::{fixture, Harness};

    const PAGE: &str = "https://mirsoft.info/gamemids-archive.php?id_platform=18";

    #[test]
    fn parses_real_midi_listing() {
        let html = fixture("mirsoft_gamemids.html");
        let tracks = parse_mirsoft_listing(&html, PAGE, "mirsoft-c64", Section::Mids);
        assert_eq!(tracks.len(), 5);
        let first = &tracks[0];
        assert_eq!(first.id, "mid:1262");
        assert_eq!(first.title, "11th Hour, The: Game rip");
        assert_eq!(first.collection, "11th Hour, The");
        assert_eq!(first.author, "George Alistair Sanger");
        assert_eq!(first.size, Some(243 * 1024));
        assert_eq!(first.format, TrackFormat::Mid);
        assert_eq!(first.file_name, "11th Hour, The_ Game rip.zip");
        assert!(first.is_archive);
        assert!(first.download_url.starts_with("https://mirsoft.info/wogm_download.php?data="));
        assert!(tracks.iter().all(|t| t.is_archive && t.id.starts_with("mid:")));
        // The pager on the unfiltered listing reaches page 90.
        assert_eq!(parse_mirsoft_page_count(&html), 90);
    }

    #[test]
    fn parses_real_module_listing_with_several_composers() {
        let html = fixture("mirsoft_gamemods.html");
        let tracks = parse_mirsoft_listing(&html, PAGE, "mirsoft-c64", Section::Mods);
        assert_eq!(tracks.len(), 5);
        assert_eq!(tracks[0].id, "mod:14070");
        assert_eq!(tracks[0].collection, "'Round'n'Round");
        assert_eq!(tracks[0].author, "Michael Andersson");
        assert_eq!(tracks[0].format, TrackFormat::Mod);
        assert_eq!(tracks[1].collection, "1000 Miglia");
        assert_eq!(tracks[1].size, Some(793 * 1024));
    }

    #[test]
    fn token_round_trip_matches_the_sites_format() {
        // Token copied from a real page: entry 1262 rendered at 1781016994.
        let real = "YToyOntpOjA7czo0OiIxMjYyIjtpOjE7aToxNzgxMDE2OTk0O30=";
        assert_eq!(download_token("1262", 1781016994), real);
        assert_eq!(decode_entry_id(real).as_deref(), Some("1262"));
        assert_eq!(decode_entry_id("MTI2Mg==").as_deref(), Some("1262"));
        assert_eq!(decode_entry_id("!!!"), None);
        assert_eq!(entry_id_from_track_id("mid:14006/sub/a.mid"), Some("14006"));
        assert_eq!(entry_id_from_track_id("nonsense"), None);
    }

    #[test]
    fn browse_pages_both_sections_and_rebuilds_tokens() {
        let config = Config::default();
        let source = MirsoftSource::new(config.source("mirsoft-c64").unwrap());
        let url = source.listing_url(Section::Mids, "", 1);
        assert!(url.starts_with("https://mirsoft.info/gamemids-archive.php?"));
        assert!(url.contains("id_platform=18") && url.ends_with("selection=1"));

        // Page 1 of each section is the fixture; page 2 repeats it, which
        // must end paging instead of walking on to page 90.
        let mock = MockFetcher::new();
        for (section, file) in
            [(Section::Mids, "mirsoft_gamemids.html"), (Section::Mods, "mirsoft_gamemods.html")]
        {
            for page in 1..=2 {
                mock.insert(&source.listing_url(section, "", page), fixture(file));
            }
        }
        let harness = Harness::new();
        let tracks = harness.run(&mock, |ctx| source.browse(ctx)).unwrap();
        assert_eq!(tracks.len(), 10);
        assert_eq!(mock.requests().len(), 4);

        let fresh = source.resolve_download_url(&tracks[0]);
        let token = fresh.strip_prefix("https://mirsoft.info/wogm_download.php?data=").unwrap();
        assert_eq!(decode_entry_id(token).as_deref(), Some("1262"));
        assert_ne!(fresh, tracks[0].download_url, "token must carry the current time");

        // Search goes through the site's own text filter.
        let q = source.listing_url(Section::Mods, "last ninja", 1);
        assert!(q.contains("hladaj=last+ninja"));
        mock.insert(&q, fixture("mirsoft_gamemods.html"));
        let found = harness.run(&mock, |ctx| source.search(ctx, "last ninja")).unwrap();
        assert_eq!(found.len(), 5, "mids section 404s, mods section answers");
    }

    #[test]
    fn unreachable_or_changed_site_is_a_clear_error() {
        let config = Config::default();
        let source = MirsoftSource::new(config.source("mirsoft-c64").unwrap());
        let harness = Harness::new();
        let offline = MockFetcher::new();
        offline.set_offline(true);
        let err = harness.run(&offline, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Network { .. }), "{err}");

        let changed = MockFetcher::new();
        for section in Section::ALL {
            changed.insert(&source.listing_url(section, "", 1), "<html><body>new site</body></html>");
        }
        let err = harness.run(&changed, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Parse { .. }), "{err}");
        assert!(parse_mirsoft_listing("<tr><td>x</td></tr>", PAGE, "s", Section::Mids).is_empty());
    }
}
