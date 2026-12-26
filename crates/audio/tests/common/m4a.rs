//! Synthetic M4A files, built atom by atom so tests can produce any layout,
//! and a reader of them that shares no code with the writer.

#![allow(dead_code)]
#![allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "atom kinds are written as byte string literals"
)]

/// One atom with a 32-bit size.
pub fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(body.len() + 8)
        .expect("small")
        .to_be_bytes()
        .to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(body);
    out
}

/// One atom with a 64-bit size.
pub fn large(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = 1u32.to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(&(body.len() as u64 + 16).to_be_bytes());
    out.extend_from_slice(body);
    out
}

pub fn data(type_code: u32, value: &[u8]) -> Vec<u8> {
    let mut body = type_code.to_be_bytes().to_vec();
    body.extend_from_slice(&[0; 4]);
    body.extend_from_slice(value);
    atom(b"data", &body)
}

pub fn text_item(kind: &[u8; 4], value: &str) -> Vec<u8> {
    atom(kind, &data(1, value.as_bytes()))
}

pub fn freeform_item(mean: &str, name: &str, values: &[Vec<u8>]) -> Vec<u8> {
    let full = |text: &str| [&[0u8; 4][..], text.as_bytes()].concat();
    let mut body = atom(b"mean", &full(mean));
    body.extend(atom(b"name", &full(name)));
    for value in values {
        body.extend_from_slice(value);
    }
    atom(b"----", &body)
}

pub fn itunes_item(name: &str, value: &str) -> Vec<u8> {
    freeform_item("com.apple.iTunes", name, &[data(1, value.as_bytes())])
}

pub fn tmpo_item(bpm: u16) -> Vec<u8> {
    atom(b"tmpo", &data(21, &bpm.to_be_bytes()))
}

pub fn pair_item(kind: &[u8; 4], number: u16, total: u16) -> Vec<u8> {
    let mut value = vec![0, 0];
    value.extend_from_slice(&number.to_be_bytes());
    value.extend_from_slice(&total.to_be_bytes());
    if kind == b"trkn" {
        value.extend_from_slice(&[0, 0]);
    }
    atom(kind, &data(0, &value))
}

/// Serato's items as they appear in real files, one without any value.
pub fn serato_items() -> Vec<Vec<u8>> {
    let markers: Vec<u8> = (0..700u32).map(|i| b'A' + (i % 26) as u8).collect();
    vec![
        freeform_item("com.serato.dj", "markersv2", &[data(1, &markers)]),
        freeform_item("com.serato.dj", "beatgrid", &[data(1, &markers[..90])]),
        freeform_item("com.serato.dj", "primingoffset", &[]),
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetaKind {
    /// Version and flags before the children, as iTunes writes it.
    Full,
    /// QuickTime's plain atom.
    Plain,
}

/// A file to build. The default is what Serato-analyzed files look like:
/// `ftyp moov free mdat`, with padding after `ilst` too.
#[derive(Debug, Clone)]
pub struct M4a {
    pub moov_first: bool,
    /// Length of each `mdat` body.
    pub mdats: Vec<usize>,
    pub traks: usize,
    pub chunks_per_trak: usize,
    pub co64: bool,
    /// `None` leaves `udta` out.
    pub udta: Option<Udta>,
    /// Padding after `moov`: length of the whole atom and its fill byte.
    pub top_padding: Option<(usize, u8)>,
    pub large_moov: bool,
    pub large_mdat: bool,
    /// The last `mdat` has size 0: it runs to the end of the file.
    pub mdat_to_end: bool,
    /// Puts `udta` ahead of the tracks, so their offset tables follow it.
    pub udta_first: bool,
    /// Atoms appended to `moov`, and to the top level before `mdat`.
    pub moov_extra: Vec<u8>,
    pub top_extra: Vec<u8>,
    /// Extra atoms inside the first track's `stbl`.
    pub stbl_extra: Vec<u8>,
    /// The sample description's kind.
    pub codec: [u8; 4],
}

#[derive(Debug, Clone)]
pub struct Udta {
    /// `None` leaves `meta` out.
    pub meta: Option<Meta>,
    /// Other children, before `meta`.
    pub others: Vec<u8>,
    /// QuickTime's four zero bytes at the end.
    pub terminator: bool,
}

#[derive(Debug, Clone)]
pub struct Meta {
    pub kind: MetaKind,
    pub handler: [u8; 4],
    /// `None` leaves `ilst` out.
    pub items: Option<Vec<Vec<u8>>>,
    /// Padding after `ilst`: length of the whole atom and its fill byte.
    pub padding: Option<(usize, u8)>,
}

impl Default for Meta {
    fn default() -> Self {
        Self {
            kind: MetaKind::Full,
            handler: *b"mdir",
            items: Some(
                [
                    vec![text_item(b"\xa9nam", "Title"), text_item(b"\xa9grp", "")],
                    serato_items(),
                    vec![tmpo_item(174), itunes_item("initialkey", "Am")],
                ]
                .concat(),
            ),
            padding: Some((300, 1)),
        }
    }
}

impl Default for Udta {
    fn default() -> Self {
        Self {
            meta: Some(Meta::default()),
            others: Vec::new(),
            terminator: false,
        }
    }
}

impl Default for M4a {
    fn default() -> Self {
        Self {
            moov_first: true,
            mdats: vec![4000],
            traks: 1,
            chunks_per_trak: 4,
            co64: false,
            udta: Some(Udta::default()),
            top_padding: Some((2000, 0)),
            large_moov: false,
            large_mdat: false,
            mdat_to_end: false,
            udta_first: false,
            moov_extra: Vec::new(),
            top_extra: Vec::new(),
            stbl_extra: Vec::new(),
            codec: *b"mp4a",
        }
    }
}

pub fn padding(len: usize, fill: u8) -> Vec<u8> {
    atom(b"free", &vec![fill; len - 8])
}

pub fn hdlr(handler: &[u8; 4]) -> Vec<u8> {
    let mut body = vec![0; 8];
    body.extend_from_slice(handler);
    body.extend_from_slice(b"appl");
    body.extend_from_slice(&[0; 9]);
    atom(b"hdlr", &body)
}

impl M4a {
    /// The same layout with `items` in `ilst`.
    pub fn with_items(items: Vec<Vec<u8>>) -> Self {
        let mut spec = Self::default();
        spec.meta_mut().items = Some(items);
        spec
    }

    pub fn meta_mut(&mut self) -> &mut Meta {
        self.udta
            .get_or_insert_with(Udta::default)
            .meta
            .get_or_insert_with(Meta::default)
    }

    fn udta_bytes(&self) -> Vec<u8> {
        let Some(udta) = &self.udta else {
            return Vec::new();
        };
        let mut body = udta.others.clone();
        if let Some(meta) = &udta.meta {
            let mut inner = match meta.kind {
                MetaKind::Full => vec![0; 4],
                MetaKind::Plain => Vec::new(),
            };
            inner.extend(hdlr(&meta.handler));
            if let Some(items) = &meta.items {
                inner.extend(atom(b"ilst", &items.concat()));
            }
            if let Some((len, fill)) = meta.padding {
                inner.extend(padding(len, fill));
            }
            body.extend(atom(b"meta", &inner));
        }
        if udta.terminator {
            body.extend_from_slice(&[0; 4]);
        }
        atom(b"udta", &body)
    }

    fn trak(&self, offsets: &[u64]) -> Vec<u8> {
        let full = |fields: &[u32]| {
            let mut body = vec![0; 4];
            body.extend(fields.iter().flat_map(|f| f.to_be_bytes()));
            body
        };
        let count = u32::try_from(offsets.len()).expect("few chunks");
        let table = if self.co64 {
            let mut body = full(&[count]);
            body.extend(offsets.iter().flat_map(|o| o.to_be_bytes()));
            atom(b"co64", &body)
        } else {
            let mut body = full(&[count]);
            body.extend(
                offsets
                    .iter()
                    .flat_map(|o| u32::try_from(*o).expect("small").to_be_bytes()),
            );
            atom(b"stco", &body)
        };
        // AudioSampleEntry: reserved, data reference, version, two
        // channels, 16 bits, and 44.1 kHz in 16.16.
        let mut entry = vec![0; 6];
        entry.extend(1u16.to_be_bytes());
        entry.extend([0; 8]);
        entry.extend(2u16.to_be_bytes());
        entry.extend(16u16.to_be_bytes());
        entry.extend([0; 4]);
        entry.extend((44_100u32 << 16).to_be_bytes());
        let mut stsd = full(&[1]);
        stsd.extend(atom(&self.codec, &entry));
        let mut stbl = atom(b"stsd", &stsd);
        stbl.extend(atom(b"stts", &full(&[1, 100, 1024])));
        stbl.extend(atom(b"stsc", &full(&[1, 1, 25, 1])));
        stbl.extend(atom(b"stsz", &full(&[8, 100])));
        stbl.extend(table);
        stbl.extend_from_slice(&self.stbl_extra);
        let mut mdia = atom(b"mdhd", &full(&[0, 0, 44_100, 102_400, 0]));
        let mut handler = full(&[0]);
        handler.extend_from_slice(b"soun");
        handler.extend([0; 13]);
        mdia.extend(atom(b"hdlr", &handler));
        mdia.extend(atom(b"minf", &atom(b"stbl", &stbl)));
        let mut trak = atom(b"tkhd", &full(&[0, 0, 1, 0, 102_400, 0, 0, 0, 0, 0]));
        trak.extend(atom(b"mdia", &mdia));
        atom(b"trak", &trak)
    }

    fn moov(&self, offsets: &[u64]) -> Vec<u8> {
        let mut mvhd = vec![0; 4];
        for field in [0u32, 0, 44_100, 102_400] {
            mvhd.extend(field.to_be_bytes());
        }
        mvhd.resize(100, 0);
        let mut body = atom(b"mvhd", &mvhd);
        if self.udta_first {
            body.extend(self.udta_bytes());
        }
        for trak in 0..self.traks {
            let per = self.chunks_per_trak;
            body.extend(self.trak(&offsets[trak * per..(trak + 1) * per]));
        }
        if !self.udta_first {
            body.extend(self.udta_bytes());
        }
        body.extend_from_slice(&self.moov_extra);
        if self.large_moov {
            large(b"moov", &body)
        } else {
            atom(b"moov", &body)
        }
    }

    pub fn build(&self) -> Vec<u8> {
        let mut ftyp = b"M4A \0\0\0\0M4A mp42isom".to_vec();
        ftyp = atom(b"ftyp", &ftyp);
        let chunks = self.traks * self.chunks_per_trak;
        let top_padding = self
            .top_padding
            .map_or_else(Vec::new, |(len, fill)| padding(len, fill));
        let mdats: Vec<Vec<u8>> = self
            .mdats
            .iter()
            .enumerate()
            .map(|(m, len)| {
                let body: Vec<u8> = (0..*len)
                    .map(|i| u8::try_from((i * 7 + m * 31) % 251).expect("a byte"))
                    .collect();
                let last = m + 1 == self.mdats.len();
                if self.mdat_to_end && last {
                    let mut out = 0u32.to_be_bytes().to_vec();
                    out.extend_from_slice(b"mdat");
                    out.extend(body);
                    out
                } else if self.large_mdat {
                    large(b"mdat", &body)
                } else {
                    atom(b"mdat", &body)
                }
            })
            .collect();
        let header = |m: usize| mdats[m].len() - self.mdats[m];
        // The offsets don't change moov's size, so measure it first.
        let moov_len = self.moov(&vec![0; chunks]).len();
        let mut at = ftyp.len() + self.top_extra.len();
        if self.moov_first {
            at += moov_len + top_padding.len();
        }
        let mut starts = Vec::new();
        for (m, mdat) in mdats.iter().enumerate() {
            starts.push(at + header(m));
            at += mdat.len();
        }
        let offsets: Vec<u64> = (0..chunks)
            .map(|i| {
                let m = i % self.mdats.len();
                (starts[m] + (i * 37) % self.mdats[m].max(1)) as u64
            })
            .collect();
        let moov = self.moov(&offsets);
        let mut file = ftyp;
        if self.moov_first {
            file.extend(moov);
            file.extend(&top_padding);
            file.extend(&self.top_extra);
            file.extend(mdats.concat());
        } else {
            file.extend(&self.top_extra);
            file.extend(mdats.concat());
            file.extend(moov);
            file.extend(&top_padding);
        }
        file
    }
}

/// What a file holds, read without any code of Overtone's.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Contents {
    /// The kinds of the top-level atoms.
    pub top: Vec<[u8; 4]>,
    pub mdats: Vec<Vec<u8>>,
    /// Each `ilst` child, whole.
    pub items: Vec<Vec<u8>>,
    /// For each chunk offset, the audio it points at: which `mdat` and how
    /// far into it.
    pub chunks: Vec<(usize, usize)>,
    /// Every atom in `moov` outside the metadata and offset tables.
    pub other: Vec<Vec<u8>>,
}

fn be(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |acc, b| (acc << 8) | u64::from(*b))
}

/// `(kind, start, body, end)` of each atom in `bytes[from..to]`.
pub fn atoms(bytes: &[u8], from: usize, to: usize) -> Vec<([u8; 4], usize, usize, usize)> {
    let mut out = Vec::new();
    let mut pos = from;
    while pos + 8 <= to {
        let mut size = usize::try_from(be(&bytes[pos..pos + 4])).expect("size");
        let mut header = 8;
        if size == 1 {
            size = usize::try_from(be(&bytes[pos + 8..pos + 16])).expect("size");
            header = 16;
        } else if size == 0 {
            size = to - pos;
        }
        assert!(size >= header && pos + size <= to, "bad atom at {pos}");
        let kind = bytes[pos + 4..pos + 8].try_into().expect("kind");
        out.push((kind, pos, pos + header, pos + size));
        pos += size;
    }
    assert!(to - pos == 0 || bytes[pos..to].iter().all(|b| *b == 0));
    out
}

fn read_moov(file: &[u8], from: usize, to: usize, mdats: &[(usize, usize)], out: &mut Contents) {
    for (kind, start, body, end) in atoms(file, from, to) {
        match &kind {
            b"trak" | b"mdia" | b"minf" | b"stbl" | b"udta" => {
                read_moov(file, body, end, mdats, out);
            }
            b"meta" => {
                let plain = &file[body + 4..body + 8] == b"hdlr";
                let from = if plain { body } else { body + 4 };
                // The handler belongs to the metadata, which may be new.
                let children = atoms(file, from, end);
                if let Some(ilst) = children.iter().find(|a| &a.0 == b"ilst") {
                    read_moov(file, ilst.1, ilst.3, mdats, out);
                }
            }
            b"ilst" => {
                for (_, start, _, end) in atoms(file, body, end) {
                    out.items.push(file[start..end].to_vec());
                }
            }
            b"stco" | b"co64" => {
                let width = if &kind == b"stco" { 4 } else { 8 };
                let count = usize::try_from(be(&file[body + 4..body + 8])).expect("count");
                for i in 0..count {
                    let at = body + 8 + i * width;
                    let offset = usize::try_from(be(&file[at..at + width])).expect("offset");
                    let found = mdats
                        .iter()
                        .position(|(s, e)| (*s..*e).contains(&offset))
                        .unwrap_or_else(|| panic!("offset {offset} is outside the audio"));
                    out.chunks.push((found, offset - mdats[found].0));
                }
            }
            b"free" | b"skip" => {}
            _ => out.other.push(file[start..end].to_vec()),
        }
    }
}

pub fn read(file: &[u8]) -> Contents {
    let top = atoms(file, 0, file.len());
    let mdats: Vec<(usize, usize)> = top
        .iter()
        .filter(|a| &a.0 == b"mdat")
        .map(|a| (a.2, a.3))
        .collect();
    let mut out = Contents {
        top: top.iter().map(|a| a.0).collect(),
        mdats: mdats.iter().map(|(s, e)| file[*s..*e].to_vec()).collect(),
        ..Contents::default()
    };
    for (kind, _, body, end) in top {
        if &kind == b"moov" {
            read_moov(file, body, end, &mdats, &mut out);
        }
    }
    out
}

/// An item's kind, or `----:name`.
pub fn item_name(item: &[u8]) -> String {
    let kind: [u8; 4] = item[4..8].try_into().expect("kind");
    if &kind == b"----" {
        let name = atoms(item, 8, item.len())
            .into_iter()
            .find(|a| &a.0 == b"name")
            .expect("name");
        format!(
            "----:{}",
            String::from_utf8_lossy(&item[name.2 + 4..name.3])
        )
    } else {
        kind.iter()
            .map(|b| if *b == 0xA9 { '©' } else { char::from(*b) })
            .collect()
    }
}
