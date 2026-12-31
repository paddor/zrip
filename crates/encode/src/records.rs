//! Match search for arrays of 8-byte values, such as timestamps, IDs and
//! pointers.
//!
//! Neighboring values share their high bytes, often 3 to 5 of them. The Fast
//! search hashes seven bytes, so it only finds such short matches where its
//! repeat check happens to land on them, and its step grows past them. Here
//! the search goes value by value: it looks each one up whole, and else
//! matches its high bytes with those of the value before.
//!
//! The lookup makes columns with repeated values smaller, but takes a third
//! of the encode time, and its far matches decode slower. The fastest level
//! that searches this way, L-2, goes without it.
#[cfg(feature = "alloc")]
use alloc::vec::Vec;

use crate::fast::{hash_val, in_window};
use crate::primitives::{count_match, hash_load, hash_store, rd32, rd64};
use crate::strategy::LevelParams;
use zrip_core::Sequence;

/// Bytes per value.
const WIDTH: usize = 8;
/// Values that [`Layout::detect`] compares with the ones before them.
const SAMPLES: usize = 64;
/// Samples checked before the first look at the counts. Most other data ends
/// there.
const FIRST_SAMPLES: usize = 8;
/// A byte of the value counts as shared if at most this many samples differ
/// in it. Tables in executables have 8 or more, arrays of values up to 4.
const MAX_DIFFERENT: u8 = 4;
/// Shorter blocks leave too few values per sample.
const MIN_VALUES: usize = 4 * SAMPLES;

/// Whether the search looks values up whole. L-2 does not: of the levels that
/// hash seven bytes, it alone both starts at a step of 3 and grows it fast.
fn looks_up(params: &LevelParams) -> bool {
    params.target_length < 2 || params.search_strength > 4
}

/// Where the values of a block lie, and which of their bytes they share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Layout {
    /// Offset from the block start to the first varying byte of a value,
    /// below [`WIDTH`].
    varying: usize,
    /// Bytes that a value shares with the one before it. They follow its
    /// varying bytes.
    shared: usize,
}

impl Layout {
    /// Samples a block for 8-byte values with 3 to 5 neighboring bytes in
    /// common, at any alignment.
    pub(crate) fn detect(
        src: &[u8],
        block_start: usize,
        block_end: usize,
        params: &LevelParams,
    ) -> Option<Self> {
        let values = (block_end - block_start) / WIDTH;
        if values < MIN_VALUES {
            return None;
        }
        let stride = (values - 2) / SAMPLES * WIDTH;
        let mut different = [0u8; WIDTH];
        let mut sampled = [0u64; SAMPLES];
        let mut uniform = 0;
        for (i, value) in sampled.iter_mut().enumerate() {
            let pos = block_start + WIDTH + i * stride;
            *value = rd64(src, pos);
            uniform += usize::from(*value == value.rotate_left(8));
            let diff = (*value ^ rd64(src, pos - WIDTH)).to_ne_bytes();
            for (count, byte) in different.iter_mut().zip(diff) {
                *count += u8::from(byte != 0);
            }
            if i + 1 == FIRST_SAMPLES
                && different.iter().filter(|&&n| n <= MAX_DIFFERENT).count() < 3
            {
                return None;
            }
        }
        let is_shared = |i: usize| different[i % WIDTH] <= MAX_DIFFERENT;
        let shared = (0..WIDTH).filter(|&i| is_shared(i)).count();
        // Values of one repeated byte are halves of 16-byte integers. The
        // Fast search finds their long runs.
        if !(3..=5).contains(&shared) || uniform > SAMPLES / 8 {
            return None;
        }
        // One run of shared bytes, which may wrap around.
        let mut ends = (0..WIDTH).filter(|&i| !is_shared(i) && is_shared(i + WIDTH - 1));
        let varying = ends.next()?;
        if ends.next().is_some() {
            return None;
        }
        // With few distinct values, the Fast search copies several at once.
        // Without lookups, one repeated sample is a reason to leave them to it.
        let max_repeated = usize::from(looks_up(params));
        sampled.sort_unstable();
        let repeated = sampled.windows(2).filter(|pair| pair[0] == pair[1]).count();
        (repeated <= max_repeated).then_some(Self { varying, shared })
    }
}

/// Finds matches in `src[block_start..block_end]` and appends them to
/// `sequences`. `hash_table` is the Fast search's: entries are positions,
/// which are compared before use, so the two searches can share it.
pub(crate) fn compress_block(
    src: &[u8],
    block_start: usize,
    block_end: usize,
    layout: Layout,
    params: &LevelParams,
    hash_table: &mut [u32],
    sequences: &mut Vec<Sequence>,
) {
    let search = Search {
        src,
        block_end,
        shared: layout.shared,
        params,
        anchor: block_start,
        // The first varying byte of a value. The search reads up to 12 bytes
        // before the shared bytes that follow it.
        pos: block_start + 2 * WIDTH + layout.varying,
    };
    if looks_up(params) {
        search.run::<true>(hash_table, sequences);
    } else {
        search.run::<false>(hash_table, sequences);
    }
}

struct Search<'a> {
    src: &'a [u8],
    block_end: usize,
    shared: usize,
    params: &'a LevelParams,
    /// End of the last match.
    anchor: usize,
    /// The first varying byte of the next value.
    pos: usize,
}

impl Search<'_> {
    /// Searches the rest of the block. With `LOOK_UP`, looks each value up
    /// whole first.
    #[inline(always)]
    fn run<const LOOK_UP: bool>(&self, hash_table: &mut [u32], sequences: &mut Vec<Sequence>) {
        let Self { src, block_end, .. } = *self;
        let max_distance = 1usize << self.params.window_log;
        let mut anchor = self.anchor;
        let mut pos = self.pos;
        while pos + 2 * WIDTH <= block_end {
            if LOOK_UP {
                let value = rd64(src, pos);
                let slot = hash_val::<0, 8>(value, self.params.hash_log);
                let idx = hash_load(hash_table, slot) as usize;
                hash_store(hash_table, slot, pos as u32);
                if anchor <= pos && in_window(pos, idx, max_distance) && rd64(src, idx) == value {
                    let len = WIDTH + count_match(src, pos + WIDTH, idx + WIDTH, block_end);
                    sequences.push(Sequence {
                        literal_length: (pos - anchor) as u32,
                        offset: (pos - idx) as u32,
                        match_length: len as u32,
                    });
                    anchor = pos + len;
                    pos += len / WIDTH * WIDTH;
                    continue;
                }
            }

            let shared = pos + WIDTH - self.shared;
            pos += WIDTH;
            // `to_le` puts the first byte lowest, as reads are in native
            // order.
            let diff = (rd64(src, shared) ^ rd64(src, shared - WIDTH)).to_le();
            let len = (diff.trailing_zeros() / 8) as usize;
            if len < 3 || shared < anchor {
                continue;
            }
            let before = (rd32(src, shared - 4) ^ rd32(src, shared - 4 - WIDTH)).to_le();
            let back = ((before.leading_zeros() / 8) as usize).min(shared - anchor);
            sequences.push(Sequence {
                literal_length: (shared - back - anchor) as u32,
                offset: WIDTH as u32,
                match_length: (len + back) as u32,
            });
            anchor = shared + len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `count` values that start `lead` bytes into the buffer.
    fn array(lead: usize, count: usize, value: impl Fn(u64) -> u64) -> Vec<u8> {
        let mut bytes = alloc::vec![0xa5; lead];
        for i in 0..count as u64 {
            // SplitMix64, as a source of varying bytes.
            let mut x = i.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            bytes.extend_from_slice(&value(x ^ (x >> 31)).to_le_bytes());
        }
        bytes
    }

    fn timestamp(x: u64) -> u64 {
        1_704_067_200_000_000 + x % 4000 * 1_000_000
    }

    fn detect(bytes: &[u8]) -> Option<Layout> {
        Layout::detect(
            bytes,
            0,
            bytes.len(),
            &crate::strategy::level_params(1).unwrap(),
        )
    }

    #[test]
    fn detects_values_at_any_alignment() {
        for lead in 0..2 * WIDTH {
            let layout = detect(&array(lead, 4096, |x| 0xabcd_ef01_0000_0000 | (x >> 32)));
            let expected = Layout {
                varying: lead % WIDTH,
                shared: 4,
            };
            assert_eq!(layout, Some(expected), "lead {lead}");
        }
    }

    #[test]
    fn leaves_other_data_to_the_fast_search() {
        assert_eq!(detect(&array(0, 4096, |x| x)), None, "random");
        assert_eq!(detect(&array(0, 4096, |_| 7)), None, "constant");
        assert_eq!(detect(&array(0, 4096, |x| x % 200)), None, "one byte");
        assert_eq!(detect(&array(0, 4096, |x| (x % 9) << 20)), None, "distinct");
        assert_eq!(detect(&array(0, MIN_VALUES - 1, timestamp)), None, "short");
        let decimals: Vec<u8> = array(0, 4096, |x| x >> 34)
            .as_chunks::<8>()
            .0
            .iter()
            .flat_map(|v| [*v, [0; 8]].concat())
            .collect();
        assert_eq!(detect(&decimals), None, "16-byte integers");
    }

    #[test]
    fn round_trips_and_shrinks_arrays() {
        // Two blocks, the second one short.
        const COUNT: usize = 20_000;
        for lead in 0..WIDTH {
            for shared in 3..=5 {
                let high = 0x0102_0304_0506_0708 << (64 - 8 * shared);
                let mut bytes = array(lead, COUNT, |x| high | (x >> (8 * shared)));
                bytes.resize(bytes.len() + (lead + shared) % WIDTH, 3);
                let level = [-2, -1, 1, 2][(lead + shared) % 4];
                let frame = zrip::compress(&bytes, level).unwrap();
                assert_eq!(zrip::decompress(&frame).unwrap(), bytes);
                // The varying bytes are random. A quarter byte per value is
                // left for the sequences, and 2% for all else.
                let limit = COUNT * (8 - shared) + COUNT / 4 + bytes.len() / 50;
                assert!(
                    frame.len() < limit,
                    "level {level} lead {lead} shared {shared}: {} of {limit}",
                    frame.len()
                );
            }
        }
    }

    #[test]
    fn finds_repeated_values() {
        let bytes = array(0, 40_000, |x| {
            0xabcd_ef01_0000_0000 | ((x % 1000) * 0x003d_0907)
        });
        assert!(detect(&bytes).is_some());
        let frame = zrip::compress(&bytes, 1).unwrap();
        assert_eq!(zrip::decompress(&frame).unwrap(), bytes);
        // Far less than the four varying bytes per value.
        assert!(frame.len() < 40_000 * 5 / 2, "{}", frame.len());
    }
}
