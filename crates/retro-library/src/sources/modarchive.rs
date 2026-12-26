//! `tracker_archive`: The Mod Archive's HTML search (no API key needed).
//!
//! Real structure (2026): `index.php?request=search&query=Q&submit=Find
//! &search_type=filename_or_songtitle&page=N`, 40 results per page, one
//! `<tr>` each:
//!
//! `<a href="https://api.modarchive.org/downloads.php?moduleid=166670#82371-c64.mod" title="Download">`
//! `<span class="format-icon">MOD</span>`
//! `<a class="standard-link" href="index.php?request=view_by_moduleid&amp;query=166670">82371-c64.mod</a>`
//! `<span class="module-listing"> c64 </span>` (the song title)
//!
//! The download link serves the raw module; its fragment is the file name.

use std::collections::HashSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::config::LibrarySource;
use crate::error::Result;
use crate::sources::{encode_query, join_url, Source, SourceContext};
use crate::text::{clean_html, percent_decode};
use crate::track::{Track, TrackFormat};

const DEFAULT_MAX_PAGES: u32 = 3;
const DEFAULT_QUERY: &str = "c64";

pub struct ModArchiveSource {
    config: LibrarySource,
}

impl ModArchiveSource {
    pub fn new(config: &LibrarySource) -> Self {
        ModArchiveSource { config: config.clone() }
    }

    pub fn search_url(&self, query: &str, page: u32) -> String {
        format!(
            "{}/index.php?request=search&query={}&submit=Find&search_type=filename_or_songtitle&page={}",
            self.config.base(),
            encode_query(query),
            page
        )
    }

    fn default_query(&self) -> String {
        self.config
            .options
            .search_query
            .as_deref()
            .map(str::trim)
            .filter(|q| !q.is_empty())
            .unwrap_or(DEFAULT_QUERY)
            .to_string()
    }
}

impl Source for ModArchiveSource {
    fn browse(&self, ctx: &SourceContext<'_>) -> Result<Vec<Track>> {
        self.search(ctx, &self.default_query())
    }

    fn search(&self, ctx: &SourceContext<'_>, query: &str) -> Result<Vec<Track>> {
        let query = query.trim();
        if query.is_empty() {
            return self.browse(ctx);
        }
        let max_pages = self.config.options.max_pages.unwrap_or(DEFAULT_MAX_PAGES).max(1);
        let mut tracks = Vec::new();
        let mut seen = HashSet::new();
        let mut last_page = 1;
        let mut page = 1;
        while page <= last_page.min(max_pages) {
            let url = self.search_url(query, page);
            ctx.report(format!("Searching The Mod Archive for \"{query}\" (page {page})"));
            let html = match ctx.fetcher.get_text(&url) {
                Ok(html) => html,
                // Keep what earlier pages gave us; fail only if there is nothing.
                Err(e) if tracks.is_empty() => return Err(e),
                Err(_) => break,
            };
            let found = parse_modarchive_search(&html, &url, &self.config.id);
            let before = tracks.len();
            tracks.extend(found.into_iter().filter(|t| seen.insert(t.id.clone())));
            if tracks.len() == before {
                break;
            }
            last_page = last_page.max(parse_modarchive_page_count(&html));
            page += 1;
        }
        // No results is a legitimate answer to a search, not an error.
        Ok(tracks)
    }

    fn has_remote_search(&self) -> bool {
        true
    }
}

fn regexes() -> &'static (Regex, Regex, Regex, Regex, Regex, Regex) {
    static RE: OnceLock<(Regex, Regex, Regex, Regex, Regex, Regex)> = OnceLock::new();
    RE.get_or_init(|| {
        (
            Regex::new(r"(?i)<tr\b").unwrap(),
            Regex::new(
                r#"(?i)href\s*=\s*["']([^"'#]*downloads\.php\?moduleid=(\d+)[^"'#]*)(?:#([^"']*))?["']"#,
            )
            .unwrap(),
            Regex::new(r#"(?is)<span\s+class\s*=\s*["']format-icon["']\s*>(.*?)</span>"#).unwrap(),
            Regex::new(r#"(?is)view_by_moduleid[^>]*>(.*?)</a>"#).unwrap(),
            Regex::new(r#"(?is)<span\s+class\s*=\s*["']module-listing["']\s*>(.*?)</span>"#).unwrap(),
            Regex::new(r"(?i)[?&;]page=(\d+)").unwrap(),
        )
    })
}

/// Parse one page of search results.
pub fn parse_modarchive_search(html: &str, page_url: &str, source_id: &str) -> Vec<Track> {
    let (row_split, download, format_icon, name_link, listing, _) = regexes();
    let mut tracks = Vec::new();
    for row in row_split.split(html).skip(1) {
        let Some(dl) = download.captures(row) else { continue };
        let module_id = dl[2].to_string();
        let Some(mut url) = join_url(page_url, &dl[1]) else { continue };
        let file_name = dl
            .get(3)
            .map(|m| percent_decode(m.as_str()))
            .filter(|n| !n.trim().is_empty())
            .or_else(|| name_link.captures(row).map(|m| clean_html(&m[1])))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| format!("module-{module_id}"));
        // The first module-listing span is the song title; a later one
        // holds the rating link.
        let title = listing
            .captures(row)
            .map(|m| clean_html(&m[1]))
            .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("unrated"))
            .unwrap_or_else(|| file_name.clone());
        let format = TrackFormat::from_file_name(&file_name)
            .or_else(|| {
                format_icon
                    .captures(row)
                    .and_then(|m| TrackFormat::from_extension(clean_html(&m[1]).trim()))
            })
            .unwrap_or(TrackFormat::Other);
        // Keep the file name in the fragment, as the site does: harmless to
        // the server and it makes the URL self-describing.
        url.push('#');
        url.push_str(&encode_query(&file_name).replace('+', "%20"));
        tracks.push(Track {
            id: module_id,
            source_id: source_id.to_string(),
            title,
            collection: String::new(),
            author: String::new(),
            format,
            file_name,
            download_url: url,
            size: None,
            archive_member: None,
            is_archive: false,
            local_path: None,
        });
    }
    tracks
}

/// Highest page the pager links to (1 if there is no pager).
pub fn parse_modarchive_page_count(html: &str) -> u32 {
    let page = &regexes().5;
    page.captures_iter(html).filter_map(|m| m[1].parse::<u32>().ok()).max().unwrap_or(1).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use crate::error::LibraryError;
    use crate::fetch::MockFetcher;
    use crate::sources::testing::{fixture, Harness};

    const PAGE: &str = "https://modarchive.org/index.php?request=search&query=c64";

    #[test]
    fn parses_real_search_results() {
        let html = fixture("modarchive_search.html");
        let tracks = parse_modarchive_search(&html, PAGE, "modarchive");
        assert_eq!(tracks.len(), 6);
        let first = &tracks[0];
        assert_eq!(first.id, "166670");
        assert_eq!(first.file_name, "82371-c64.mod");
        assert_eq!(first.title, "c64");
        assert_eq!(first.format, TrackFormat::Mod);
        assert_eq!(
            first.download_url,
            "https://api.modarchive.org/downloads.php?moduleid=166670#82371-c64.mod"
        );
        assert!(!first.is_archive);
        let xm = &tracks[1];
        assert_eq!(
            (xm.id.as_str(), xm.file_name.as_str(), xm.format),
            ("150777", "c64_-_comic_bakery.xm", TrackFormat::Xm)
        );
        assert_eq!(tracks[2].title, "C64 - loop song");
        assert_eq!(parse_modarchive_page_count(&html), 3);
    }

    #[test]
    fn less_common_formats_are_classified_not_dropped() {
        let tracks = parse_modarchive_search(&fixture("modarchive_search_p2.html"), PAGE, "modarchive");
        assert_eq!(tracks.len(), 3);
        let formats: HashSet<TrackFormat> = tracks.iter().map(|t| t.format).collect();
        assert!(formats.contains(&TrackFormat::It));
        assert!(formats.contains(&TrackFormat::Other), "MED / MPTM are 'Other'");
    }

    #[test]
    fn format_falls_back_to_the_icon_and_junk_is_ignored() {
        let html = r#"<table><tr><td>
            <a href='https://api.modarchive.org/downloads.php?moduleid=7'>get</a>
            <span class='format-icon'>S3M</span>
            <a href="index.php?request=view_by_moduleid&amp;query=7">mystery</a>
            </td></tr><tr><td><a href="downloads.php?moduleid=abc">bad id</a></td></tr></table>"#;
        let tracks = parse_modarchive_search(html, PAGE, "m");
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].format, TrackFormat::S3m);
        assert_eq!(tracks[0].file_name, "mystery");
        assert_eq!(tracks[0].title, "mystery");
        assert!(parse_modarchive_search("<html>captcha</html>", PAGE, "m").is_empty());
        assert_eq!(parse_modarchive_page_count("<html></html>"), 1);
    }

    #[test]
    fn browse_uses_default_query_and_respects_page_limit() {
        let mut config = Config::default();
        config.libraries[3].options.max_pages = Some(2);
        let source = ModArchiveSource::new(config.source("modarchive").unwrap());
        let mock = MockFetcher::new()
            .with(&source.search_url("c64", 1), fixture("modarchive_search.html"))
            .with(&source.search_url("c64", 2), fixture("modarchive_search_p2.html"))
            .with(&source.search_url("c64", 3), fixture("modarchive_search.html"));
        let harness = Harness::new();
        let tracks = harness.run(&mock, |ctx| source.browse(ctx)).unwrap();
        assert_eq!(tracks.len(), 9);
        assert_eq!(mock.requests().len(), 2, "max_pages = 2");
        assert!(mock.requests()[0].contains("query=c64&") && mock.requests()[0].ends_with("page=1"));

        // A user query is URL-encoded and hits the site.
        let q = source.search_url("last ninja & co", 1);
        assert!(q.contains("query=last+ninja+%26+co"));
        mock.insert(&q, "<html>no results</html>");
        assert!(harness.run(&mock, |ctx| source.search(ctx, "last ninja & co")).unwrap().is_empty());

        // Page 2 failing keeps page 1; page 1 failing is an error.
        let flaky =
            MockFetcher::new().with(&source.search_url("c64", 1), fixture("modarchive_search.html"));
        assert_eq!(harness.run(&flaky, |ctx| source.browse(ctx)).unwrap().len(), 6);
        let dead = MockFetcher::new();
        dead.set_offline(true);
        let err = harness.run(&dead, |ctx| source.browse(ctx)).unwrap_err();
        assert!(matches!(err, LibraryError::Network { .. }));
    }
}
