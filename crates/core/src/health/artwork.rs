use std::fs::File;
use std::io::Cursor;
use std::path::Path;

use image::{ImageReader, Limits};
use overtone_audio::import_check::LARGE_ARTWORK_BYTES;
use overtone_audio::tags::read_cover_art_from_file;
use overtone_model::Track;

use super::{Action, Category, HealthFinding, Severity, track_finding};

const MIN_SIDE: u32 = 300;
const MAX_SIDE: u32 = 4096;
const MAX_DECODE_BYTES: u64 = 64 * 1024 * 1024;

/// Returns whether the byte-size limit already produced an artwork finding.
pub(super) fn collect(track: &Track, file: File, findings: &mut Vec<HealthFinding>) -> bool {
    let mut add = |code, severity, title, detail| {
        findings.push(track_finding(
            track,
            code,
            Category::Artwork,
            severity,
            title,
            detail,
            Action::Artwork,
        ));
    };
    let bytes = match read_cover_art_from_file(file, Path::new(&track.path)) {
        Ok(None) => {
            add(
                "missing_art",
                Severity::Notice,
                "No embedded artwork",
                "No cover was found in the file tags.".into(),
            );
            return false;
        }
        Ok(Some(bytes)) => bytes,
        Err(err) => {
            add(
                "unreadable_art_tags",
                Severity::Notice,
                "Could not check artwork",
                err.to_string(),
            );
            return false;
        }
    };
    for issue in inspect(&bytes) {
        add(issue.code, issue.severity, issue.title, issue.detail);
    }
    bytes.len() > LARGE_ARTWORK_BYTES
}

struct ArtworkIssue {
    code: &'static str,
    severity: Severity,
    title: &'static str,
    detail: String,
}

fn inspect(bytes: &[u8]) -> Vec<ArtworkIssue> {
    let mut issues = Vec::new();
    let mut add = |code, severity, title, detail| {
        issues.push(ArtworkIssue {
            code,
            severity,
            title,
            detail,
        });
    };
    if bytes.len() > LARGE_ARTWORK_BYTES {
        add(
            "oversized_art",
            Severity::Warning,
            "Oversized embedded artwork",
            // A dismissed finding is matched by its text, so rewording this
            // brings back every cover someone already dismissed.
            format!(
                "The embedded cover is {} bytes. Large tags can slow DJ imports.",
                bytes.len()
            ),
        );
    }
    let reader = || ImageReader::new(Cursor::new(bytes)).with_guessed_format();
    let Ok(header) = reader() else { return issues };
    if header
        .format()
        .is_some_and(|format| !format.reading_enabled())
    {
        add(
            "unsupported_art",
            Severity::Notice,
            "Unsupported artwork format",
            "Overtone could not verify this image format.".into(),
        );
        return issues;
    }
    let Ok((width, height)) = header.into_dimensions() else {
        add(
            "corrupt_art",
            Severity::Warning,
            "Unreadable embedded artwork",
            "The embedded image header is missing or could not be decoded.".into(),
        );
        return issues;
    };
    if width > MAX_SIDE || height > MAX_SIDE {
        add(
            "large_art_dimensions",
            Severity::Notice,
            "Large artwork dimensions",
            format!(
                "The cover is {width} × {height} pixels. Image verification stops at {MAX_SIDE} pixels per side."
            ),
        );
        return issues;
    }
    let Ok(mut image) = reader() else {
        return issues;
    };
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_DECODE_BYTES);
    image.limits(limits);
    match image.decode() {
        Ok(_) if width.min(height) < MIN_SIDE => add(
            "small_art",
            Severity::Notice,
            "Low-resolution artwork",
            format!(
                "The cover is {width} × {height} pixels. At least {MIN_SIDE} pixels on both sides is recommended."
            ),
        ),
        Ok(_) => {}
        Err(image::ImageError::Limits(_)) => add(
            "art_decode_limit",
            Severity::Notice,
            "Could not check artwork",
            "Decoding the cover would exceed the image memory limit.".into(),
        ),
        Err(_) => add(
            "corrupt_art",
            Severity::Warning,
            "Unreadable embedded artwork",
            "The embedded image data could not be decoded.".into(),
        ),
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_small_corrupt_and_oversized_covers() {
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(32, 32)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        assert_eq!(inspect(&png)[0].code, "small_art");
        assert_eq!(inspect(&png[..40])[0].code, "corrupt_art");
        let oversized = vec![0; LARGE_ARTWORK_BYTES + 1];
        assert_eq!(inspect(&oversized)[0].code, "oversized_art");
        assert_eq!(inspect(&[])[0].code, "corrupt_art");
    }
}
