//! Effective bit depth: whether a file that declares more than 16 bits
//! really uses them.
//!
//! A 16-bit recording saved as 24-bit keeps its low 8 bits at zero in every
//! sample. That sounds exactly like the 16-bit original (CD quality), so it
//! isn't a quality fault, but the file isn't the high-resolution master its
//! header claims. Some edits splice a 16-bit source into a 24-bit project,
//! which leaves whole passages padded and the rest genuine.
//!
//! The decoder hands over `f32` samples scaled from the integers, and an
//! `f32` holds any integer of up to 24 bits exactly, so the integers can be
//! recovered for declared depths of 17 to 24 bits. 32-bit files are skipped.

/// Shortest declared depth checked: 16-bit files have nothing to pad.
const MIN_DECLARED_BITS: u32 = 17;
/// Longest depth whose samples survive the trip through `f32` exactly.
const MAX_DECLARED_BITS: u32 = 24;
/// Share of audible one-second blocks that must be padded before a partly
/// padded file is reported. A genuine 24-bit block has all 8 low bits at
/// zero by chance with odds far below one in a million.
const MIN_PADDED_SHARE: f32 = 0.1;

/// What the check found in a file declaring more than 16 bits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BitDepthFinding {
    /// Every sample has its low bits at zero: the audio is `effective` bits
    /// padded to `declared`.
    Padded { effective: u32, declared: u32 },
    /// This share of the audible one-second blocks is 16-bit audio padded
    /// to `declared`; the rest uses the full depth.
    PartlyPadded { share: f32, declared: u32 },
}

impl BitDepthFinding {
    /// A sentence for the quality report's reason.
    pub fn describe(&self) -> String {
        match *self {
            Self::Padded {
                effective,
                declared,
            } => format!(
                "The audio is {effective}-bit, padded with zeros to {declared} bits: it sounds \
                 the same as the {effective}-bit original, but it isn't a {declared}-bit master"
            ),
            Self::PartlyPadded { share, declared } => format!(
                "About {:.0}% of the audio is 16-bit padded with zeros to {declared} bits, in \
                 whole passages: often an edit that splices in a 16-bit source",
                share * 100.0
            ),
        }
    }
}

/// Collects the bit pattern of every sample as the audio streams by.
#[derive(Debug)]
pub(crate) struct BitDepthCheck {
    declared: u32,
    scale: f32,
    /// Low bits that are zero in 16-bit audio padded to `declared`.
    pad_mask: u32,
    all_bits: u32,
    block_bits: u32,
    block_len: usize,
    in_block: usize,
    block_index: u32,
    audible_blocks: u32,
    padded_blocks: u32,
    padded_seconds: Vec<u32>,
}

impl BitDepthCheck {
    /// A check for a stream declaring `bits` per sample, or `None` when the
    /// depth can't hold padding or can't be recovered from `f32`.
    pub fn new(bits: Option<u32>, sample_rate: u32, channels: usize) -> Option<Self> {
        let declared = bits.filter(|b| (MIN_DECLARED_BITS..=MAX_DECLARED_BITS).contains(b))?;
        #[allow(
            clippy::cast_precision_loss,
            reason = "a power of two up to 2^23 is exact in f32"
        )]
        let scale = (1_u32 << (declared - 1)) as f32;
        Some(Self {
            declared,
            scale,
            pad_mask: (1 << (declared - 16)) - 1,
            all_bits: 0,
            block_bits: 0,
            block_len: (sample_rate as usize * channels.max(1)).max(1),
            in_block: 0,
            block_index: 0,
            audible_blocks: 0,
            padded_blocks: 0,
            padded_seconds: Vec::new(),
        })
    }

    pub fn push(&mut self, samples: &[f32]) {
        for &sample in samples {
            #[allow(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the scaled sample is an integer of at most 24 bits; only its bit \
                          pattern matters"
            )]
            let bits = (sample * self.scale) as i32 as u32;
            self.block_bits |= bits;
            self.in_block += 1;
            if self.in_block == self.block_len {
                self.end_block();
            }
        }
    }

    fn end_block(&mut self) {
        if self.block_bits != 0 {
            self.audible_blocks += 1;
            if self.block_bits & self.pad_mask == 0 {
                self.padded_blocks += 1;
                self.padded_seconds.push(self.block_index);
            }
        }
        self.all_bits |= self.block_bits;
        self.block_bits = 0;
        self.in_block = 0;
        self.block_index += 1;
    }

    pub fn finish_with_spans(
        mut self,
    ) -> (Option<BitDepthFinding>, Vec<overtone_model::TimeRange>) {
        if self.in_block > 0 {
            self.end_block();
        }
        if self.all_bits == 0 {
            return (None, Vec::new());
        }
        let effective = self.declared - self.all_bits.trailing_zeros().min(self.declared);
        if effective < self.declared {
            return (
                Some(BitDepthFinding::Padded {
                    effective,
                    declared: self.declared,
                }),
                Vec::new(),
            );
        }
        #[allow(
            clippy::cast_precision_loss,
            reason = "block counts are far below f32's exact range"
        )]
        let share = self.padded_blocks as f32 / self.audible_blocks.max(1) as f32;
        if share < MIN_PADDED_SHARE {
            return (None, Vec::new());
        }
        let mut spans: Vec<overtone_model::TimeRange> = Vec::new();
        for sec in self.padded_seconds {
            let start = sec as f32;
            let end = (sec + 1) as f32;
            if let Some(last) = spans.last_mut()
                && (last.end_sec - start).abs() < 0.01
            {
                last.end_sec = end;
            } else {
                spans.push(overtone_model::TimeRange {
                    start_sec: start,
                    end_sec: end,
                });
            }
        }
        (
            Some(BitDepthFinding::PartlyPadded {
                share,
                declared: self.declared,
            }),
            spans,
        )
    }

    pub fn finish(self) -> Option<BitDepthFinding> {
        self.finish_with_spans().0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Samples as the decoder delivers 24-bit integers.
    fn from_ints(ints: impl Iterator<Item = i32>) -> Vec<f32> {
        ints.map(|v| v as f32 / 8_388_608.0).collect()
    }

    /// A deterministic 24-bit-looking sequence that uses every low bit.
    fn genuine(n: i32, seed: i32) -> impl Iterator<Item = i32> {
        (0..n).map(move |i| (i.wrapping_mul(2_654_435) ^ seed) % 4_000_000)
    }

    fn check(samples: &[f32]) -> Option<BitDepthFinding> {
        let mut check = BitDepthCheck::new(Some(24), 1000, 1).expect("24-bit is checked");
        check.push(samples);
        check.finish()
    }

    #[test]
    fn genuine_24_bit_reports_nothing() {
        assert_eq!(check(&from_ints(genuine(10_000, 7))), None);
    }

    #[test]
    fn sixteen_bit_padded_to_24_is_found() {
        let samples = from_ints(genuine(10_000, 7).map(|v| (v >> 8) << 8));
        assert_eq!(
            check(&samples),
            Some(BitDepthFinding::Padded {
                effective: 16,
                declared: 24
            })
        );
    }

    #[test]
    fn padded_passages_are_found_with_their_share() {
        // Ten one-second blocks of 1000 samples; four are padded.
        let samples = from_ints(genuine(10_000, 3).enumerate().map(|(i, v)| {
            if (3..7).contains(&(i / 1000)) {
                (v >> 8) << 8
            } else {
                v
            }
        }));
        let Some(BitDepthFinding::PartlyPadded { share, declared }) = check(&samples) else {
            panic!("expected partly padded");
        };
        assert_eq!(declared, 24);
        assert!((share - 0.4).abs() < 1e-6, "{share}");
    }

    #[test]
    fn silence_and_unsupported_depths_report_nothing() {
        assert_eq!(check(&vec![0.0; 5000]), None);
        assert!(BitDepthCheck::new(Some(16), 44_100, 2).is_none());
        assert!(BitDepthCheck::new(Some(32), 44_100, 2).is_none());
        assert!(BitDepthCheck::new(None, 44_100, 2).is_none());
    }
}
