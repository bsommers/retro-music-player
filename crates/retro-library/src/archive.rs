//! Listing and extracting members of `.lha` / `.lzh` and `.zip` archives.
//!
//! Archives come from the network, so member names are never used as paths
//! here: callers choose the destination and sizes are capped.

use std::fs;
use std::io::{Read, Write};
use std::path::Path;

use crate::error::{io_err, LibraryError, Result};
use crate::track::TrackFormat;

/// Largest single track we will unpack from an archive.
pub const MAX_MEMBER_BYTES: u64 = 256 * 1024 * 1024;
/// Stop listing after this many entries; nothing legitimate comes close.
const MAX_ENTRIES: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveKind {
    Lha,
    Zip,
}

impl ArchiveKind {
    /// Decide from the file name.
    pub fn from_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        let lower = lower.split(['?', '#']).next().unwrap_or(&lower);
        if lower.ends_with(".lha") || lower.ends_with(".lzh") {
            Some(Self::Lha)
        } else if lower.ends_with(".zip") {
            Some(Self::Zip)
        } else {
            None
        }
    }

    /// Decide from the file's first bytes (downloads do not always carry a
    /// useful name).
    pub fn sniff(path: &Path) -> Option<Self> {
        let mut head = [0u8; 8];
        let n = fs::File::open(path).ok()?.read(&mut head).ok()?;
        if n >= 4 && &head[..2] == b"PK" {
            Some(Self::Zip)
        } else if n >= 7 && head[2] == b'-' && head[3] == b'l' && head[6] == b'-' {
            Some(Self::Lha)
        } else {
            None
        }
    }

    pub fn detect(path: &Path, name_hint: &str) -> Option<Self> {
        Self::sniff(path).or_else(|| Self::from_name(name_hint))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMember {
    /// Path inside the archive, `/`-separated, exactly as stored.
    pub name: String,
    pub size: u64,
}

impl ArchiveMember {
    pub fn format(&self) -> Option<TrackFormat> {
        TrackFormat::from_file_name(&self.name)
    }
}

fn archive_err(path: &Path, message: impl ToString) -> LibraryError {
    LibraryError::Archive {
        archive: path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned(),
        message: message.to_string(),
    }
}

/// All regular files in the archive.
pub fn list_members(path: &Path, kind: ArchiveKind) -> Result<Vec<ArchiveMember>> {
    let mut members = Vec::new();
    match kind {
        ArchiveKind::Lha => {
            let mut reader = delharc::parse_file(path).map_err(|e| archive_err(path, e))?;
            loop {
                let header = reader.header();
                if !header.is_directory() {
                    members.push(ArchiveMember {
                        name: header.parse_pathname_to_str().replace('\\', "/"),
                        size: header.original_size,
                    });
                }
                if members.len() > MAX_ENTRIES {
                    return Err(archive_err(path, "too many entries"));
                }
                if !reader.next_file().map_err(|e| archive_err(path, e))? {
                    break;
                }
            }
        }
        ArchiveKind::Zip => {
            let file = fs::File::open(path).map_err(io_err(path))?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| archive_err(path, e))?;
            if zip.len() > MAX_ENTRIES {
                return Err(archive_err(path, "too many entries"));
            }
            for i in 0..zip.len() {
                let entry = zip.by_index(i).map_err(|e| archive_err(path, e))?;
                if entry.is_dir() {
                    continue;
                }
                let Ok(name) = entry.name() else { continue };
                members.push(ArchiveMember { name: name.replace('\\', "/"), size: entry.size() });
            }
        }
    }
    Ok(members)
}

/// Only the members this player can open.
pub fn list_tracks(path: &Path, kind: ArchiveKind) -> Result<Vec<ArchiveMember>> {
    Ok(list_members(path, kind)?.into_iter().filter(|m| m.format().is_some()).collect())
}

fn copy_capped(
    archive: &Path,
    member: &str,
    reader: &mut dyn Read,
    dest: &Path,
    max_bytes: u64,
) -> Result<u64> {
    if let Some(parent) = dest.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).map_err(io_err(parent))?;
    }
    let part = std::path::PathBuf::from(format!("{}.part", dest.display()));
    let result = (|| -> Result<u64> {
        let mut out = fs::File::create(&part).map_err(io_err(&part))?;
        let mut buf = vec![0u8; 64 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf).map_err(|e| archive_err(archive, e))?;
            if n == 0 {
                break;
            }
            done += n as u64;
            if done > max_bytes {
                return Err(LibraryError::TooLarge { what: member.to_string(), limit: max_bytes });
            }
            out.write_all(&buf[..n]).map_err(io_err(&part))?;
        }
        out.flush().map_err(io_err(&part))?;
        drop(out);
        fs::rename(&part, dest).map_err(io_err(dest))?;
        Ok(done)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&part);
    }
    result
}

/// Unpack the member called `member` (as returned by [`list_members`]) to
/// exactly `dest`. The member name never influences where data is written.
pub fn extract_member(
    path: &Path,
    kind: ArchiveKind,
    member: &str,
    dest: &Path,
    max_bytes: u64,
) -> Result<u64> {
    match kind {
        ArchiveKind::Lha => {
            let mut reader = delharc::parse_file(path).map_err(|e| archive_err(path, e))?;
            loop {
                let header = reader.header();
                let name = header.parse_pathname_to_str().replace('\\', "/");
                if !header.is_directory() && name == member {
                    if header.original_size > max_bytes {
                        return Err(LibraryError::TooLarge {
                            what: member.to_string(),
                            limit: max_bytes,
                        });
                    }
                    if !reader.is_decoder_supported() {
                        return Err(archive_err(
                            path,
                            format!("'{member}' uses an unsupported compression method"),
                        ));
                    }
                    let written = copy_capped(path, member, &mut reader, dest, max_bytes)?;
                    if reader.crc_check().is_err() {
                        let _ = fs::remove_file(dest);
                        return Err(archive_err(path, format!("'{member}' failed its CRC check")));
                    }
                    return Ok(written);
                }
                if !reader.next_file().map_err(|e| archive_err(path, e))? {
                    break;
                }
            }
            Err(archive_err(path, format!("no member named '{member}'")))
        }
        ArchiveKind::Zip => {
            let file = fs::File::open(path).map_err(io_err(path))?;
            let mut zip = zip::ZipArchive::new(file).map_err(|e| archive_err(path, e))?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i).map_err(|e| archive_err(path, e))?;
                if entry.is_dir() {
                    continue;
                }
                let matches = entry.name().map(|n| n.replace('\\', "/") == member).unwrap_or(false);
                if !matches {
                    continue;
                }
                if entry.size() > max_bytes {
                    return Err(LibraryError::TooLarge { what: member.to_string(), limit: max_bytes });
                }
                return copy_capped(path, member, &mut entry, dest, max_bytes);
            }
            Err(archive_err(path, format!("no member named '{member}'")))
        }
    }
}

/// Builders for tiny archives, shared by this crate's tests.
#[cfg(test)]
pub(crate) mod testing {
    use std::io::Write;

    fn crc16_arc(data: &[u8]) -> u16 {
        let mut crc = 0u16;
        for &byte in data {
            crc ^= byte as u16;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xA001 } else { crc >> 1 };
            }
        }
        crc
    }

    /// An LHA archive with level-0 headers and stored (`-lh0-`) members.
    pub fn build_lha(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, data) in files {
            let mut header = Vec::new();
            header.extend_from_slice(b"-lh0-");
            header.extend_from_slice(&(data.len() as u32).to_le_bytes());
            header.extend_from_slice(&(data.len() as u32).to_le_bytes());
            header.extend_from_slice(&0x2B2F_6000u32.to_le_bytes()); // MS-DOS timestamp
            header.push(0x20); // archive attribute
            header.push(0); // header level 0
            header.push(name.len() as u8);
            header.extend_from_slice(name.as_bytes());
            header.extend_from_slice(&crc16_arc(data).to_le_bytes());
            let checksum = header.iter().fold(0u8, |a, b| a.wrapping_add(*b));
            out.push(header.len() as u8);
            out.push(checksum);
            out.extend_from_slice(&header);
            out.extend_from_slice(data);
        }
        out.push(0);
        out
    }

    pub fn build_zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, data) in files {
            writer.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }
}

#[cfg(test)]
mod tests {
    use super::testing::*;
    use super::*;

    const FILES: &[(&str, &[u8])] = &[
        ("bombjack1.mid", b"MThd-fake-midi-one"),
        ("readme.txt", b"not music"),
        ("sub/C64-Turrican1.mid", b"MThd-fake-midi-two-longer"),
        ("../../evil.mod", b"M.K.payload"),
    ];

    fn check(kind: ArchiveKind, bytes: Vec<u8>, file_name: &str, evil: &str) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(file_name);
        fs::write(&path, bytes).unwrap();
        assert_eq!(ArchiveKind::sniff(&path), Some(kind));

        let all = list_members(&path, kind).unwrap();
        assert_eq!(all.len(), 4);
        let tracks = list_tracks(&path, kind).unwrap();
        let names: Vec<&str> = tracks.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["bombjack1.mid", "sub/C64-Turrican1.mid", evil]);
        assert_eq!(tracks[0].size, 18);
        assert_eq!(tracks[1].format(), Some(TrackFormat::Mid));

        let out = dir.path().join("out").join("t.mid");
        let n = extract_member(&path, kind, "sub/C64-Turrican1.mid", &out, 1024).unwrap();
        assert_eq!(n, 25);
        assert_eq!(fs::read(&out).unwrap(), b"MThd-fake-midi-two-longer");

        // A hostile member name is only ever a lookup key: the data lands at
        // the destination we chose.
        let evil_dest = dir.path().join("out").join("evil.mod");
        extract_member(&path, kind, evil, &evil_dest, 1024).unwrap();
        assert_eq!(fs::read(&evil_dest).unwrap(), b"M.K.payload");
        assert!(!dir.path().parent().unwrap().join("evil.mod").exists());

        let capped = dir.path().join("out").join("capped.mid");
        let err = extract_member(&path, kind, "bombjack1.mid", &capped, 5).unwrap_err();
        assert!(matches!(err, LibraryError::TooLarge { limit: 5, .. }), "{err}");
        assert!(!capped.exists());

        let err = extract_member(&path, kind, "missing.mid", &capped, 1024).unwrap_err();
        assert!(matches!(err, LibraryError::Archive { .. }), "{err}");
    }

    #[test]
    fn lha_members() {
        // delharc already strips `..` from stored paths when listing.
        check(ArchiveKind::Lha, build_lha(FILES), "C64_MID.lha", "evil.mod");
    }

    #[test]
    fn zip_members() {
        check(ArchiveKind::Zip, build_zip(FILES), "game.zip", "../../evil.mod");
    }

    #[test]
    fn kind_detection() {
        assert_eq!(ArchiveKind::from_name("mods/misc/C64_MID.LHA"), Some(ArchiveKind::Lha));
        assert_eq!(ArchiveKind::from_name("a.lzh"), Some(ArchiveKind::Lha));
        assert_eq!(ArchiveKind::from_name("https://x/y.zip?dl=1"), Some(ArchiveKind::Zip));
        assert_eq!(ArchiveKind::from_name("song.mod"), None);
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("junk.zip");
        fs::write(&path, b"<html>404 not found</html>").unwrap();
        assert_eq!(ArchiveKind::sniff(&path), None);
        assert!(list_members(&path, ArchiveKind::Zip).is_err());
        assert!(list_members(&path, ArchiveKind::Lha).is_err());
    }
}
