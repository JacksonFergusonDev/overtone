//! QuickTime stores chapter titles as timed text samples referenced by a
//! media track. Read their sample tables without reading any audio packets.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

use super::{Atom, children, read_u64};
use crate::analysis::dj_set::SetChapter;

const MAX_SAMPLES: u32 = 16_384;

fn bad_table() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid chapter sample table")
}

fn read_u32(reader: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    reader.read_exact(&mut bytes)?;
    Ok(u32::from_be_bytes(bytes))
}

fn child(atoms: &[Atom], kind: [u8; 4]) -> io::Result<Atom> {
    atoms
        .iter()
        .copied()
        .find(|atom| atom.kind == kind)
        .ok_or_else(bad_table)
}

fn inside(file: &mut File, atom: Atom) -> io::Result<Vec<Atom>> {
    children(file, atom.body, atom.end)
}

fn data(file: &mut File, atom: Atom, skip: u64) -> io::Result<io::Take<&mut File>> {
    if skip > atom.end - atom.body {
        return Err(bad_table());
    }
    file.seek(SeekFrom::Start(atom.body + skip))?;
    Ok(file.take(atom.end - atom.body - skip))
}

fn time_field(file: &mut File, atom: Atom) -> io::Result<u32> {
    let version = super::byte(&mut data(file, atom, 0)?)?;
    let skip = match version {
        0 => 12,
        1 => 20,
        _ => return Err(bad_table()),
    };
    read_u32(&mut data(file, atom, skip)?)
}

fn entries<T>(
    mut reader: impl Read,
    decode: impl Fn(&mut dyn Read) -> io::Result<T>,
) -> io::Result<Vec<T>> {
    let count = read_u32(&mut reader)?;
    if count > MAX_SAMPLES {
        return Err(bad_table());
    }
    (0..count).map(|_| decode(&mut reader)).collect()
}

fn word(mut reader: &mut dyn Read) -> io::Result<u32> {
    read_u32(&mut reader)
}

#[derive(Clone, Copy)]
struct ChunkRun {
    first: u32,
    samples: u32,
}

fn chunk_run(mut reader: &mut dyn Read) -> io::Result<ChunkRun> {
    let first = read_u32(&mut reader)?;
    let samples = read_u32(&mut reader)?;
    let _description = read_u32(&mut reader)?;
    Ok(ChunkRun { first, samples })
}

fn timing(mut reader: &mut dyn Read) -> io::Result<(u32, u32)> {
    Ok((read_u32(&mut reader)?, read_u32(&mut reader)?))
}

pub(super) fn chapters(file: &mut File, movie: &[Atom]) -> io::Result<Vec<SetChapter>> {
    let tracks: Vec<Vec<Atom>> = movie
        .iter()
        .copied()
        .filter(|atom| &atom.kind == b"trak")
        .filter_map(|track| inside(file, track).ok())
        .collect();

    let mut target = None;
    for track in &tracks {
        if let Ok(reference) = child(track, *b"tref")
            && let Ok(references) = inside(file, reference)
            && let Ok(chapter) = child(&references, *b"chap")
        {
            target = Some(read_u32(&mut data(file, chapter, 0)?)?);
            break;
        }
    }
    let Some(target) = target else {
        return Ok(Vec::new());
    };
    for track in &tracks {
        let Ok(header) = child(track, *b"tkhd") else {
            continue;
        };
        if time_field(file, header).ok() == Some(target) {
            return track_chapters(file, track);
        }
    }
    Ok(Vec::new())
}

fn track_chapters(file: &mut File, track: &[Atom]) -> io::Result<Vec<SetChapter>> {
    let media = inside(file, child(track, *b"mdia")?)?;
    let scale = time_field(file, child(&media, *b"mdhd")?)?;
    if scale == 0 {
        return Err(bad_table());
    }
    let info = inside(file, child(&media, *b"minf")?)?;
    let table = inside(file, child(&info, *b"stbl")?)?;
    let timings = entries(data(file, child(&table, *b"stts")?, 4)?, timing)?;
    let runs = entries(data(file, child(&table, *b"stsc")?, 4)?, chunk_run)?;
    let offsets = if let Ok(atom) = child(&table, *b"co64") {
        entries(data(file, atom, 4)?, |mut reader| read_u64(&mut reader))?
    } else {
        entries(data(file, child(&table, *b"stco")?, 4)?, |reader| {
            word(reader).map(u64::from)
        })?
    };
    let mut sizes = data(file, child(&table, *b"stsz")?, 4)?;
    let uniform = read_u32(&mut sizes)?;
    let sizes = if uniform == 0 {
        entries(sizes, word)?
    } else {
        let count = read_u32(&mut sizes)?;
        if count > MAX_SAMPLES {
            return Err(bad_table());
        }
        vec![uniform; count as usize]
    };
    read_samples(file, scale, &timings, &runs, &offsets, &sizes)
}

fn read_samples(
    file: &mut File,
    scale: u32,
    timings: &[(u32, u32)],
    runs: &[ChunkRun],
    offsets: &[u64],
    sizes: &[u32],
) -> io::Result<Vec<SetChapter>> {
    let mut steps = timings
        .iter()
        .flat_map(|&(count, step)| std::iter::repeat_n(step, count as usize));
    let mut runs = runs.iter().peekable();
    let mut samples_per_chunk = 0;
    let mut sizes = sizes.iter();
    let mut timestamp = 0_u64;
    let mut chapters = Vec::new();
    let file_len = file.metadata()?.len();
    for (index, &chunk_offset) in offsets.iter().enumerate() {
        let chunk = index + 1;
        while runs.peek().is_some_and(|run| (run.first as usize) < chunk) {
            let _ = runs.next();
        }
        if runs.peek().is_some_and(|run| run.first as usize == chunk) {
            samples_per_chunk = runs.next().ok_or_else(bad_table)?.samples;
        }
        let mut offset = chunk_offset;
        for _ in 0..samples_per_chunk {
            let Some(&size) = sizes.next() else {
                return Ok(chapters);
            };
            let Some(step) = steps.next() else {
                return Err(bad_table());
            };
            if size < 2 || u64::from(size) > file_len.saturating_sub(offset) {
                return Err(bad_table());
            }
            file.seek(SeekFrom::Start(offset))?;
            let mut length = [0; 2];
            file.read_exact(&mut length)?;
            let length = u16::from_be_bytes(length);
            if u32::from(length) > size - 2 {
                return Err(bad_table());
            }
            let mut text = vec![0; usize::from(length)];
            file.read_exact(&mut text)?;
            chapters.push(SetChapter {
                start_sec: timestamp as f64 / f64::from(scale),
                title: decode_text(&text)?,
            });
            timestamp += u64::from(step);
            offset += u64::from(size);
        }
    }
    Ok(chapters)
}

fn decode_text(text: &[u8]) -> io::Result<String> {
    let decoded = match text {
        [0xfe, 0xff, rest @ ..] => String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_be_bytes)
                .collect::<Vec<_>>(),
        ),
        [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .copied()
                .map(u16::from_le_bytes)
                .collect::<Vec<_>>(),
        ),
        _ => std::str::from_utf8(text)
            .map_err(|_| bad_table())?
            .to_owned(),
    };
    Ok(decoded.trim().to_owned())
}
