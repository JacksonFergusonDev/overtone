//! Musical keys in the notations DJ software writes.
//!
//! Tags and DJ libraries spell the same key many ways: Camelot (`8A`,
//! `08A`), Open Key (`1m`), and musical names (`Am`, `A minor`, `A Minor`,
//! `E m`, `Bbmaj`). [`MusicalKey::parse`] reads all of them into one value,
//! so keys compare and sort the same whichever app wrote them.

use std::fmt;

/// A key: its tonic as a pitch class and its mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MusicalKey {
    /// Pitch class of the tonic, 0 (C) to 11 (B).
    pub pitch: u8,
    pub minor: bool,
}

/// Tonic of Camelot `1A` (A flat minor) and `1B` (B major). Each step
/// round the wheel adds a fifth (7 semitones).
const CAMELOT_1A: u8 = 8;
const CAMELOT_1B: u8 = 11;

/// Names in the spellings Serato and Rekordbox show.
const MAJOR_NAMES: [&str; 12] = [
    "C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B",
];
const MINOR_NAMES: [&str; 12] = [
    "Cm", "C#m", "Dm", "Ebm", "Em", "Fm", "F#m", "Gm", "Abm", "Am", "Bbm", "Bm",
];

impl MusicalKey {
    pub fn new(pitch: u8, minor: bool) -> Self {
        Self {
            pitch: pitch % 12,
            minor,
        }
    }

    /// Reads a key in Camelot, Open Key, or musical notation. Returns
    /// `None` for anything else, so callers can keep the original text.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if text.is_empty() {
            return None;
        }
        parse_wheel(text).or_else(|| parse_name(text))
    }

    /// The key from a Camelot number (1 to 12) and letter.
    pub fn from_camelot(number: u8, minor: bool) -> Option<Self> {
        if !(1..=12).contains(&number) {
            return None;
        }
        let base = if minor { CAMELOT_1A } else { CAMELOT_1B };
        Some(Self::new(base + 7 * (number - 1), minor))
    }

    /// The key from Traktor's `MUSICAL_KEY VALUE`: 0 to 11 are C to B
    /// major, 12 to 23 are C to B minor.
    pub fn from_traktor(value: i64) -> Option<Self> {
        let value = u8::try_from(value).ok().filter(|v| *v < 24)?;
        Some(Self::new(value % 12, value >= 12))
    }

    /// Position on the Camelot wheel, 1 to 12.
    pub fn camelot_number(self) -> u8 {
        let base = if self.minor { CAMELOT_1A } else { CAMELOT_1B };
        // 7 is its own inverse modulo 12, so multiplying by 7 undoes the
        // fifths that `from_camelot` adds.
        ((self.pitch + 12 - base) * 7) % 12 + 1
    }

    /// Camelot notation, such as `8A`.
    pub fn camelot(self) -> String {
        let letter = if self.minor { 'A' } else { 'B' };
        format!("{}{letter}", self.camelot_number())
    }

    /// Open Key notation, such as `1m`.
    pub fn open_key(self) -> String {
        let number = (self.camelot_number() + 4) % 12 + 1;
        let letter = if self.minor { 'm' } else { 'd' };
        format!("{number}{letter}")
    }

    /// Musical name, such as `Am` or `F#`.
    pub fn name(self) -> &'static str {
        let names = if self.minor {
            &MINOR_NAMES
        } else {
            &MAJOR_NAMES
        };
        names[usize::from(self.pitch)]
    }

    /// Sort order round the Camelot wheel: `1A`, `1B`, `2A`, and so on.
    pub fn wheel_rank(self) -> u8 {
        (self.camelot_number() - 1) * 2 + u8::from(!self.minor)
    }

    /// Whether a DJ could mix the two keys: the same key, a fifth either
    /// way round the Camelot wheel in the same mode, or the relative key
    /// (same number, other letter).
    pub fn is_camelot_adjacent(self, other: Self) -> bool {
        let (a, b) = (self.camelot_number(), other.camelot_number());
        if self.minor == other.minor {
            let distance = (a + 12 - b) % 12;
            matches!(distance, 0 | 1 | 11)
        } else {
            a == b
        }
    }
}

impl fmt::Display for MusicalKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Camelot (`8A`, `08a`) or Open Key (`1m`, `12d`).
fn parse_wheel(text: &str) -> Option<MusicalKey> {
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 2 {
        return None;
    }
    let number: u8 = text[..digits].parse().ok()?;
    let rest = text[digits..].trim();
    match rest {
        "A" | "a" => MusicalKey::from_camelot(number, true),
        "B" | "b" => MusicalKey::from_camelot(number, false),
        "m" | "M" | "d" | "D" if (1..=12).contains(&number) => {
            let camelot = (number + 6) % 12 + 1;
            MusicalKey::from_camelot(camelot, rest.eq_ignore_ascii_case("m"))
        }
        _ => None,
    }
}

/// Musical names: a letter, accidentals, and a mode (`Am`, `A minor`,
/// `F#`, `Bbmaj`, `E m`, `C♯m`).
fn parse_name(text: &str) -> Option<MusicalKey> {
    let mut chars = text.chars().peekable();
    let letter = chars.next()?.to_ascii_uppercase();
    let natural: i32 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let mut shift = 0;
    while let Some(&c) = chars.peek() {
        match c {
            '#' | '♯' => shift += 1,
            'b' | '♭' => {
                // `Bbm` is B flat minor, but `B` followed by `b` alone could
                // only be a flat too, so any `b` after the letter is a flat.
                shift -= 1;
            }
            _ => break,
        }
        chars.next();
    }
    let mode: String = chars.collect::<String>().trim().to_ascii_lowercase();
    let minor = match mode.as_str() {
        "" | "maj" | "major" | "dur" => false,
        "m" | "min" | "minor" | "moll" | "-" => true,
        _ => return None,
    };
    let pitch = u8::try_from((natural + shift).rem_euclid(12)).ok()?;
    Some(MusicalKey::new(pitch, minor))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(text: &str) -> String {
        MusicalKey::parse(text).map_or_else(|| "-".to_string(), MusicalKey::camelot)
    }

    #[test]
    fn camelot_adjacent_keys_are_mixable_ones() {
        let am = MusicalKey::parse("8A").expect("key");
        for near in ["8A", "7A", "9A", "8B", "1A"] {
            let other = MusicalKey::parse(near).expect("key");
            assert_eq!(
                am.is_camelot_adjacent(other),
                near != "1A",
                "8A against {near}"
            );
        }
        let one_a = MusicalKey::parse("1A").expect("key");
        assert!(one_a.is_camelot_adjacent(MusicalKey::parse("12A").expect("key")));
        assert!(!am.is_camelot_adjacent(MusicalKey::parse("A").expect("parallel")));
        assert!(!am.is_camelot_adjacent(MusicalKey::parse("9B").expect("key")));
    }

    #[test]
    fn camelot_wheel_matches_the_published_chart() {
        let minor = [
            "Abm", "Ebm", "Bbm", "Fm", "Cm", "Gm", "Dm", "Am", "Em", "Bm", "F#m", "C#m",
        ];
        let major = [
            "B", "F#", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E",
        ];
        for (i, name) in minor.iter().enumerate() {
            assert_eq!(key(name), format!("{}A", i + 1), "{name}");
        }
        for (i, name) in major.iter().enumerate() {
            assert_eq!(key(name), format!("{}B", i + 1), "{name}");
        }
    }

    #[test]
    fn reads_every_spelling_found_in_real_libraries() {
        for (text, camelot) in [
            ("8A", "8A"),
            ("08A", "8A"),
            ("8a", "8A"),
            ("12B", "12B"),
            ("1m", "8A"),
            ("12m", "7A"),
            ("12d", "7B"),
            ("10d", "5B"),
            ("Am", "8A"),
            ("A minor", "8A"),
            ("A Minor", "8A"),
            ("E m", "9A"),
            ("G#m", "1A"),
            ("Abm", "1A"),
            ("Bbmaj", "6B"),
            ("C♯m", "12A"),
            ("C", "8B"),
            ("  Fm ", "4A"),
        ] {
            assert_eq!(key(text), camelot, "{text}");
        }
    }

    #[test]
    fn rejects_text_that_is_not_a_key() {
        for text in [
            "",
            "13A",
            "0B",
            "H",
            "fast",
            "5A - Energy 6",
            "Am/C",
            "123A",
        ] {
            assert_eq!(MusicalKey::parse(text), None, "{text}");
        }
    }

    #[test]
    fn formats_names_and_open_key() {
        let am = MusicalKey::parse("8A").expect("key");
        assert_eq!(am.name(), "Am");
        assert_eq!(am.open_key(), "1m");
        let c = MusicalKey::parse("C").expect("key");
        assert_eq!(c.open_key(), "1d");
        assert_eq!(MusicalKey::parse("Bbm").expect("key").name(), "Bbm");
        assert_eq!(MusicalKey::parse("A#m").expect("key").name(), "Bbm");
    }

    #[test]
    fn reads_traktor_key_values() {
        assert_eq!(MusicalKey::from_traktor(0).map(MusicalKey::name), Some("C"));
        assert_eq!(
            MusicalKey::from_traktor(21).map(MusicalKey::name),
            Some("Am")
        );
        assert_eq!(MusicalKey::from_traktor(24), None);
        assert_eq!(MusicalKey::from_traktor(-1), None);
    }

    #[test]
    fn ranks_round_the_wheel() {
        let rank = |text| MusicalKey::parse(text).expect("key").wheel_rank();
        assert!(rank("1A") < rank("1B"));
        assert!(rank("1B") < rank("2A"));
        assert_eq!(rank("12B"), 23);
    }
}
