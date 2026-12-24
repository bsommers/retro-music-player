//! Small text helpers shared by the parsers and the file layer.

use std::sync::OnceLock;

use regex::Regex;

fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?s)<[^>]*>").unwrap())
}

/// Decode the HTML entities these sites actually use: the named basics plus
/// numeric references. Unknown entities are left as written.
pub fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp..];
        let end = rest[1..].find(|c: char| c == ';' || c == '&' || c.is_whitespace());
        let decoded = match end {
            Some(len) if rest.as_bytes()[1 + len] == b';' && len <= 10 => {
                let name = &rest[1..1 + len];
                let ch = match name {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    _ => name
                        .strip_prefix("#x")
                        .or_else(|| name.strip_prefix("#X"))
                        .map(|hex| u32::from_str_radix(hex, 16))
                        .or_else(|| name.strip_prefix('#').map(|dec| dec.parse::<u32>()))
                        .and_then(|n| n.ok())
                        .and_then(char::from_u32),
                };
                ch.map(|c| (c, len + 2))
            }
            _ => None,
        };
        match decoded {
            Some((c, consumed)) => {
                out.push(if c == '\u{a0}' { ' ' } else { c });
                rest = &rest[consumed..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Strip tags, decode entities and collapse whitespace.
pub fn clean_html(fragment: &str) -> String {
    let without_tags = tag_re().replace_all(fragment, " ");
    let decoded = decode_entities(&without_tags);
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Decode `%XX` escapes (invalid escapes are kept verbatim).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
            if let Some(v) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Last path segment of a URL, percent-decoded, without query or fragment.
pub fn url_file_name(url: &str) -> String {
    let no_fragment = url.split('#').next().unwrap_or(url);
    let no_query = no_fragment.split('?').next().unwrap_or(no_fragment);
    percent_decode(no_query.rsplit('/').next().unwrap_or(no_query))
}

const WINDOWS_RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

const MAX_FILE_NAME_CHARS: usize = 120;

/// Turn an untrusted name (remote file name, archive member, page title)
/// into a single safe path component: no separators, no `..`, no control
/// characters, nothing Windows reserves, bounded length. Never empty.
pub fn sanitize_file_name(name: &str) -> String {
    // Only the last component counts; directories in remote names are ignored.
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut cleaned = String::with_capacity(last.len());
    for c in last.chars() {
        let ok = c.is_alphanumeric() || " -_.()[]&',!+#@=~".contains(c);
        let c = if ok { c } else { '_' };
        // Collapse runs of whitespace and of replacement underscores.
        let repeat = (c == ' ' || c == '_') && cleaned.ends_with(c);
        if !repeat {
            cleaned.push(c);
        }
    }
    let trimmed = cleaned.trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    let mut result: String = trimmed.to_string();
    if result.chars().count() > MAX_FILE_NAME_CHARS {
        let (stem, ext) = match result.rsplit_once('.') {
            Some((s, e)) if e.chars().count() <= 8 && !s.is_empty() => {
                (s.to_string(), format!(".{e}"))
            }
            _ => (result.clone(), String::new()),
        };
        let keep = MAX_FILE_NAME_CHARS - ext.chars().count();
        let stem: String = stem.chars().take(keep).collect();
        result = format!("{}{}", stem.trim_end_matches(['.', ' ']), ext);
    }
    if result.is_empty() {
        return "track".to_string();
    }
    let stem = result.split('.').next().unwrap_or("");
    if WINDOWS_RESERVED.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        result.insert(0, '_');
    }
    result
}

/// Sanitize a relative path from an archive or remote listing into safe
/// components. `..`, `.`, empty and absolute parts are dropped.
pub fn sanitize_relative_path(path: &str) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for part in path.split(['/', '\\']) {
        if part.is_empty() || part == "." || part == ".." || part.ends_with(':') {
            continue;
        }
        out.push(sanitize_file_name(part));
    }
    if out.as_os_str().is_empty() {
        out.push("track");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_and_tags() {
        assert_eq!(decode_entities("4th &amp; Inches"), "4th & Inches");
        assert_eq!(decode_entities("4th & Inches"), "4th & Inches");
        assert_eq!(decode_entities("Tiny Music &#8211; A &#038; B"), "Tiny Music \u{2013} A & B");
        assert_eq!(decode_entities("&#x41;&bogus;&"), "A&bogus;&");
        assert_eq!(clean_html("<b>Main\n  Theme</b>&nbsp;"), "Main Theme");
    }

    #[test]
    fn url_names() {
        assert_eq!(url_file_name("https://x/a/4th_%26_Inches.mid?x=1#f"), "4th_&_Inches.mid");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("a%2"), "a%2");
        assert_eq!(percent_decode("%41%zz"), "A%zz");
    }

    #[test]
    fn sanitizes_hostile_names() {
        assert_eq!(sanitize_file_name("../../etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("..\\..\\boot.ini"), "boot.ini");
        assert_eq!(sanitize_file_name(".."), "track");
        assert_eq!(sanitize_file_name(""), "track");
        assert_eq!(sanitize_file_name(".hidden.mod"), "hidden.mod");
        assert_eq!(sanitize_file_name("a:b*c?.xm"), "a_b_c_.xm");
        assert_eq!(sanitize_file_name("song\0\n.mod"), "song_.mod");
        assert_eq!(sanitize_file_name("CON.mid"), "_CON.mid");
        assert_eq!(sanitize_file_name("nul"), "_nul");
        assert_eq!(sanitize_file_name("trailing. . "), "trailing");
        assert_eq!(sanitize_file_name("Björk – Jóga.it"), "Björk _ Jóga.it");
    }

    #[test]
    fn long_names_keep_their_extension() {
        let name = format!("{}.s3m", "x".repeat(400));
        let clean = sanitize_file_name(&name);
        assert_eq!(clean.chars().count(), 120);
        assert!(clean.ends_with(".s3m"));
    }

    #[test]
    fn relative_paths_cannot_escape() {
        let p = sanitize_relative_path("../../mods/../artists/a/song.mod");
        assert_eq!(p, std::path::PathBuf::from("mods").join("artists").join("a").join("song.mod"));
        let p = sanitize_relative_path("/etc/passwd");
        assert_eq!(p, std::path::PathBuf::from("etc").join("passwd"));
        let p = sanitize_relative_path("C:\\Windows\\x.mod");
        assert_eq!(p, std::path::PathBuf::from("Windows").join("x.mod"));
        assert_eq!(sanitize_relative_path("../.."), std::path::PathBuf::from("track"));
    }
}
