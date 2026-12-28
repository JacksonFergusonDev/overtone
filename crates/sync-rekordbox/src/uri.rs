//! `Location` attribute encoding.
//!
//! Hand-written instead of the `percent-encoding` crate: the rule is one
//! line (keep `A-Z a-z 0-9 - . _ ~ /`, encode every other byte), and it must
//! work on raw path bytes without any Unicode handling, which is what keeps
//! NFC and NFD file names distinct.
//!
//! On Windows the drive letter keeps its colon, as in
//! `file://localhost/C:/Music/a.mp3`, and the rest is encoded from the path's
//! UTF-8. A network share becomes the `file://server/share/...` form of
//! RFC 8089, which has not been checked against Rekordbox.

use std::ffi::OsStr;
use std::fmt::Write as _;
use std::path::{Component, Path, PathBuf, Prefix};

const PREFIX: &str = "file://localhost";

/// `file://localhost/...` for an absolute path. Every byte except
/// `A-Z a-z 0-9 - . _ ~ /` is percent-encoded from the path's raw bytes (the
/// colon after a Windows drive letter excepted), so no Unicode normalization
/// happens and the file is found exactly as stored. Empty and repeated
/// separators are dropped, so the path never contains a double slash.
pub fn location_uri(path: &Path) -> String {
    let mut out = String::from(PREFIX);
    let mut any = false;
    for component in path.components() {
        let name: &OsStr = match component {
            // Only Windows paths have a prefix, and it comes first.
            Component::Prefix(prefix) => {
                match prefix.kind() {
                    Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => {
                        out.push('/');
                        out.push(char::from(letter));
                        out.push(':');
                    }
                    Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => {
                        out.truncate("file://".len());
                        push_encoded(&mut out, server);
                        out.push('/');
                        push_encoded(&mut out, share);
                    }
                    Prefix::Verbatim(_) | Prefix::DeviceNS(_) => {}
                }
                continue;
            }
            Component::RootDir | Component::CurDir => continue,
            Component::ParentDir => OsStr::new(".."),
            Component::Normal(name) => name,
        };
        out.push('/');
        push_encoded(&mut out, name);
        any = true;
    }
    if !any {
        out.push('/');
    }
    out
}

fn push_encoded(out: &mut String, name: &OsStr) {
    // The raw bytes on Unix, and UTF-8 on Windows.
    for &byte in name.as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
}

/// Inverse of [`location_uri`]. Also accepts `file:///...`. Returns `None`
/// when the text isn't a `file://` location, has a bad escape, or on Windows
/// isn't UTF-8.
pub fn location_from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri
        .strip_prefix(PREFIX)
        .or_else(|| uri.strip_prefix("file://"))?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let digits = bytes.get(i + 1..i + 3)?;
            if !digits.iter().all(u8::is_ascii_hexdigit) {
                return None;
            }
            let hex = std::str::from_utf8(digits).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    path_from_bytes(out)
}

#[cfg(unix)]
#[expect(clippy::unnecessary_wraps, reason = "Windows paths can fail to decode")]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    Some(PathBuf::from(std::ffi::OsString::from_vec(bytes)))
}

/// `/C:/a` is the drive path `C:\a`, and text with no leading slash starts
/// with a server name.
#[cfg(not(unix))]
fn path_from_bytes(bytes: Vec<u8>) -> Option<PathBuf> {
    let text = String::from_utf8(bytes).ok()?.replace('/', "\\");
    Some(PathBuf::from(match text.strip_prefix('\\') {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        Some(_) => text,
        None => format!("\\\\{text}"),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_special_characters() {
        let path = Path::new("/Users/dj/My Music/A & B (live) 100% #1.mp3");
        assert_eq!(
            location_uri(path),
            "file://localhost/Users/dj/My%20Music/A%20%26%20B%20%28live%29%20100%25%20%231.mp3"
        );
    }

    #[test]
    fn keeps_nfc_and_nfd_distinct() {
        let nfc = location_uri(Path::new("/m/\u{e9}.mp3"));
        let nfd = location_uri(Path::new("/m/e\u{301}.mp3"));
        assert_eq!(nfc, "file://localhost/m/%C3%A9.mp3");
        assert_eq!(nfd, "file://localhost/m/e%CC%81.mp3");
    }

    // A leading `//` is a network share on Windows.
    #[cfg(unix)]
    #[test]
    fn never_emits_a_double_slash() {
        let uri = location_uri(Path::new("//a///b//c.mp3"));
        assert_eq!(uri, "file://localhost/a/b/c.mp3");
        assert!(!uri["file://".len()..].contains("//"));
        assert_eq!(location_uri(Path::new("/")), "file://localhost/");
    }

    #[test]
    fn decodes_what_it_encodes() {
        for raw in [
            "/Users/dj/My Music/A & B (live) 100% #1.mp3",
            "/m/\u{e9}.mp3",
            "/m/e\u{301}.mp3",
        ] {
            let path = Path::new(raw);
            assert_eq!(location_from_uri(&location_uri(path)), Some(path.into()));
        }
        assert_eq!(
            location_from_uri("file:///a/b%20c"),
            Some(PathBuf::from("/a/b c"))
        );
        assert_eq!(location_from_uri("http://x"), None);
        assert_eq!(location_from_uri("file://localhost/a%2"), None);
    }

    #[cfg(windows)]
    #[test]
    fn encodes_windows_paths() {
        for (raw, uri) in [
            (
                r"C:\Users\dj\My Music\é.mp3",
                "file://localhost/C:/Users/dj/My%20Music/%C3%A9.mp3",
            ),
            (r"D:\", "file://localhost/D:/"),
            (r"\\nas\music\a b.mp3", "file://nas/music/a%20b.mp3"),
        ] {
            assert_eq!(location_uri(Path::new(raw)), uri);
            assert_eq!(location_from_uri(uri), Some(PathBuf::from(raw)));
        }
        assert_eq!(
            location_uri(Path::new(r"\\?\C:\m\a.mp3")),
            "file://localhost/C:/m/a.mp3"
        );
        assert_eq!(location_from_uri("file://localhost/C:/%FF"), None);
    }
}
