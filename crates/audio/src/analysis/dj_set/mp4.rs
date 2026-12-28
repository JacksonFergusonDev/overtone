//! Read chapter tracks and lists that the current MP4 demuxer does not expose.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

use super::SetChapter;

#[derive(Clone, Copy)]
struct Atom {
    kind: [u8; 4],
    body: u64,
    end: u64,
}

fn children(file: &mut File, start: u64, end: u64) -> io::Result<Vec<Atom>> {
    let mut atoms = Vec::new();
    let mut offset = start;
    while end.saturating_sub(offset) >= 8 && atoms.len() < 4096 {
        file.seek(SeekFrom::Start(offset))?;
        let mut short = [0; 4];
        let mut kind = [0; 4];
        file.read_exact(&mut short)?;
        file.read_exact(&mut kind)?;
        let mut header = 8;
        let mut size = u64::from(u32::from_be_bytes(short));
        if size == 1 {
            if end - offset < 16 {
                break;
            }
            size = read_u64(file)?;
            header = 16;
        } else if size == 0 {
            size = end - offset;
        }
        if size < header || size > end - offset {
            break;
        }
        atoms.push(Atom {
            kind,
            body: offset + header,
            end: offset + size,
        });
        offset += size;
    }
    Ok(atoms)
}

fn read_u64(reader: &mut impl Read) -> io::Result<u64> {
    let mut value = [0; 8];
    reader.read_exact(&mut value)?;
    Ok(u64::from_be_bytes(value))
}

fn byte(reader: &mut impl Read) -> io::Result<u8> {
    let mut out = [0];
    reader.read_exact(&mut out)?;
    Ok(out[0])
}

pub(super) fn chapters(path: &Path) -> io::Result<Vec<SetChapter>> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let Some(movie) = children(&mut file, 0, len)?
        .into_iter()
        .find(|atom| &atom.kind == b"moov")
    else {
        return Ok(Vec::new());
    };
    let movie_atoms = children(&mut file, movie.body, movie.end)?;
    if let Ok(chapters) = quicktime::chapters(&mut file, &movie_atoms)
        && !chapters.is_empty()
    {
        return Ok(chapters);
    }
    let mut list = None;
    for atom in movie_atoms {
        if &atom.kind == b"chpl" {
            list = Some(atom);
            break;
        }
        if &atom.kind == b"udta"
            && let Some(found) = children(&mut file, atom.body, atom.end)?
                .into_iter()
                .find(|child| &child.kind == b"chpl")
        {
            list = Some(found);
            break;
        }
    }
    let Some(list) = list else {
        return Ok(Vec::new());
    };
    file.seek(SeekFrom::Start(list.body))?;
    let input = &mut file.take(list.end - list.body);
    let version = byte(input)?;
    let mut flags = [0; 3];
    input.read_exact(&mut flags)?;
    if version != 0 {
        let mut reserved = [0; 4];
        input.read_exact(&mut reserved)?;
    }
    let count = byte(input)?;
    let mut chapters = Vec::with_capacity(usize::from(count));
    for _ in 0..count {
        let start_sec = read_u64(input)? as f64 / 10_000_000.0;
        let mut encoded = vec![0; usize::from(byte(input)?)];
        input.read_exact(&mut encoded)?;
        chapters.push(SetChapter {
            start_sec,
            title: String::from_utf8_lossy(&encoded).trim().to_owned(),
        });
    }
    Ok(chapters)
}

mod quicktime;

#[cfg(test)]
mod proptests;
