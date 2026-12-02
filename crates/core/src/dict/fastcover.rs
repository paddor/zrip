//! Dictionary content selection after C zstd's FastCOVER. Simpler:
//! candidate segments are sampled, and only the segment size is searched.

#![forbid(unsafe_code)]

use alloc::vec;
use alloc::vec::Vec;

use crate::dict::MIN_DICT_SIZE;
use crate::dict::finalize::{coded_bits, finalize_dictionary};

/// FastCOVER parameters.
pub struct FastCoverParams {
    /// Segment size in bytes. 0 picks the size whose dictionary codes
    /// held-out samples best, as C zstd's
    /// `ZDICT_optimizeTrainFromBuffer_fastCover` does, which makes training
    /// 3 to 8 times slower.
    pub k: usize,
    /// d-mer size in bytes. The frequency table has `2^min(4 * d, 24)`
    /// counters.
    pub d: usize,
    /// Step between counted d-mer positions; 0 acts as 1.
    pub accel: usize,
}

impl Default for FastCoverParams {
    fn default() -> Self {
        Self {
            k: 2048,
            d: 8,
            accel: 1,
        }
    }
}

/// Picks up to `dict_size` bytes of content from `samples`: the `k`-byte
/// segments whose d-mers are most frequent, best last. Pads with the end
/// of the samples when segments run out. Samples shorter than `k` in
/// total come back as is, cut to `dict_size`. Sizes under
/// [`MIN_DICT_SIZE`] count as `MIN_DICT_SIZE`, as in
/// [`finalize_dictionary`](super::finalize::finalize_dictionary), which
/// keeps the end of the content that fits beside its tables.
pub fn select_segments(samples: &[&[u8]], dict_size: usize, params: &FastCoverParams) -> Vec<u8> {
    let dict_size = dict_size.max(MIN_DICT_SIZE);
    let (d, accel) = (params.d, params.accel.max(1));
    if params.k != 0 {
        return DmerCounts::new(samples, d, accel, Vec::new()).select(dict_size, params.k);
    }
    let (k, freqs) = best_k(samples, dict_size, d, accel);
    DmerCounts::new(samples, d, accel, freqs).select(dict_size, k)
}

/// Segment sizes [`FastCoverParams::k`] 0 tries. C zstd tries 50 to 2000.
const K_CANDIDATES: [usize; 7] = [32, 64, 128, 256, 512, 1024, 2048];

/// The segment size whose dictionary, trained on three in four samples,
/// codes the others in the fewest bits by [`coded_bits`], and the zeroed
/// count table, for reuse. Under four samples, all of them train and
/// test.
fn best_k(samples: &[&[u8]], dict_size: usize, d: usize, accel: usize) -> (usize, Vec<u32>) {
    let (train, test): (Vec<&[u8]>, Vec<&[u8]>) = if samples.len() < 4 {
        (samples.to_vec(), samples.to_vec())
    } else {
        let (train, test): (Vec<_>, Vec<_>) =
            samples.iter().enumerate().partition(|(i, _)| i % 4 != 3);
        (
            train.into_iter().map(|(_, &s)| s).collect(),
            test.into_iter().map(|(_, &s)| s).collect(),
        )
    };
    let mut counts = DmerCounts::new(&train, d, accel, Vec::new());
    let k = K_CANDIDATES
        .into_iter()
        .filter(|&k| k > d && k <= dict_size)
        .map(|k| {
            let content = counts.select(dict_size, k);
            let dict = finalize_dictionary(&content, &train, dict_size);
            (coded_bits(&dict, &test), k)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map_or(FastCoverParams::default().k, |(_, k)| k);
    (k, counts.into_freqs())
}

/// The samples' d-mers and how often each occurs. Selection lowers the
/// counts and restores them, so selections with several segment sizes
/// share one count.
struct DmerCounts {
    concat: Vec<u8>,
    d: usize,
    /// Counter index of the d-mer at each position.
    hashes: Vec<u32>,
    /// Counts, without d-mers that span two samples.
    freqs: Vec<u32>,
}

impl DmerCounts {
    /// Counts every `accel`th d-mer of each sample in `freqs`, a zeroed
    /// table from [`DmerCounts::into_freqs`] or an empty one.
    fn new(samples: &[&[u8]], d: usize, accel: usize, mut freqs: Vec<u32>) -> Self {
        let mut concat = Vec::new();
        let mut offsets = Vec::new();
        for &sample in samples {
            offsets.push(concat.len());
            concat.extend_from_slice(sample);
        }
        offsets.push(concat.len());
        if concat.len() < d {
            return Self {
                concat,
                d,
                hashes: Vec::new(),
                freqs,
            };
        }

        let num_dmers = concat.len() - d + 1;
        // 4 bits per d-mer byte, at most 2^24 counters (64 MiB).
        let freq_table_size = 1usize << (d * 4).min(24);
        let freq_mask = freq_table_size - 1;
        if freqs.len() != freq_table_size {
            freqs = vec![0u32; freq_table_size];
        }

        let hashes: Vec<u32> = (0..num_dmers)
            .map(|i| (hash_dmer(&concat[i..i + d]) & freq_mask) as u32)
            .collect();

        for s in 0..samples.len() {
            let (start, end) = (offsets[s], offsets[s + 1]);
            let mut i = start;
            while i + d <= end {
                freqs[hashes[i] as usize] += 1;
                i += accel;
            }
        }
        Self {
            concat,
            d,
            hashes,
            freqs,
        }
    }

    /// The count table, zeroed.
    fn into_freqs(mut self) -> Vec<u32> {
        for &h in &self.hashes {
            self.freqs[h as usize] = 0;
        }
        self.freqs
    }

    /// [`select_segments`] with segments of `k` bytes. Leaves the counts
    /// as it found them.
    fn select(&mut self, dict_size: usize, k: usize) -> Vec<u8> {
        let Self {
            concat,
            d,
            hashes,
            freqs,
        } = self;
        let d = *d;
        if concat.len() < d || concat.len() < k {
            return concat[..dict_size.min(concat.len())].to_vec();
        }
        let num_dmers = hashes.len();

        let mut best_segments: Vec<(usize, u64)> = Vec::new();
        let content_budget = dict_size;
        let mut collected = 0usize;

        let mut used = vec![false; concat.len()];
        let seg_dmers = k - d + 1;
        // Counts zeroed below, to restore.
        let mut zeroed: Vec<(usize, u32)> = Vec::new();

        // Each round scores about 512 evenly spaced start positions: by summing
        // their d-mers' counts, or from prefix sums of all counts where that
        // reads fewer.
        let step = (num_dmers / 512).max(1);
        let starts = (concat.len() + 1 - k).div_ceil(step);
        let summed = starts * seg_dmers < num_dmers;
        let mut prefix = vec![0u64; if summed { 0 } else { num_dmers + 1 }];

        while collected < content_budget {
            // Counts change each round.
            if !summed {
                for i in 0..num_dmers {
                    prefix[i + 1] = prefix[i] + freqs[hashes[i] as usize] as u64;
                }
            }

            let mut best_pos = 0;
            let mut best_score = 0u64;

            let mut pos = 0;
            while pos + k <= concat.len() {
                if !used[pos] {
                    let score = if summed {
                        hashes[pos..pos + seg_dmers]
                            .iter()
                            .map(|&h| u64::from(freqs[h as usize]))
                            .sum()
                    } else {
                        prefix[pos + seg_dmers] - prefix[pos]
                    };
                    if score > best_score {
                        best_score = score;
                        best_pos = pos;
                    }
                }
                pos += step;
            }

            if best_score == 0 {
                break;
            }

            best_segments.push((best_pos, best_score));

            // Zero the chosen d-mers so later picks favor other content.
            for &h in &hashes[best_pos..best_pos + seg_dmers] {
                let h = h as usize;
                if freqs[h] != 0 {
                    zeroed.push((h, freqs[h]));
                    freqs[h] = 0;
                }
            }
            for u in &mut used[best_pos..best_pos + k] {
                *u = true;
            }

            collected += k;
        }

        // As C zstd: fill from the end, best pick first, so the best segment
        // ends nearest the data, and cut the last pick to the room left.
        let mut content = vec![0u8; content_budget];
        let mut tail = content_budget;
        for &(pos, _) in &best_segments {
            if tail == 0 {
                break;
            }
            let end = (pos + k).min(concat.len());
            let size = (end - pos).min(tail);
            tail -= size;
            content[tail..tail + size].copy_from_slice(&concat[pos..pos + size]);
        }
        if tail > 0 {
            // Too few segments: the samples' last bytes fill the front.
            let pad = tail.min(concat.len());
            content.drain(..tail - pad);
            let pad_from = concat.len() - pad;
            content[..pad].copy_from_slice(&concat[pad_from..]);
        }
        for (h, count) in zeroed {
            freqs[h] = count;
        }
        content
    }
}

#[inline(always)]
fn hash_dmer(dmer: &[u8]) -> usize {
    let len = dmer.len();
    if len <= 8 {
        let v = read_le_partial(dmer);
        v.wrapping_mul(0x9E37_79B9_7F4A_7C15) as usize
    } else {
        let mut h = read_le_u64(dmer).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let mut off = 8;
        while off + 8 <= len {
            h = h.rotate_left(11) ^ read_le_u64(&dmer[off..]).wrapping_mul(0x9E37_79B9_7F4A_7C15);
            off += 8;
        }
        if off < len {
            h = h.rotate_left(11)
                ^ read_le_partial(&dmer[off..]).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
        h as usize
    }
}

#[inline(always)]
fn read_le_u64(data: &[u8]) -> u64 {
    u64::from_le_bytes([
        data[0], data[1], data[2], data[3], data[4], data[5], data[6], data[7],
    ])
}

#[inline(always)]
fn read_le_partial(data: &[u8]) -> u64 {
    let mut v = 0u64;
    let mut i = 0;
    while i < data.len() {
        v |= (data[i] as u64) << (i * 8);
        i += 1;
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Log lines of a few kinds, `len` bytes or so each.
    fn lines(n: usize, len: usize) -> Vec<Vec<u8>> {
        let kinds = ["GET /api/users", "POST /api/orders", "DELETE /api/carts"];
        (0..n)
            .map(|i| {
                let mut line =
                    alloc::format!("{} id={} status={}", kinds[i % 3], i * 7919, 200 + i % 5);
                while line.len() < len {
                    line.push_str(" ok");
                }
                line.into_bytes()
            })
            .collect()
    }

    #[test]
    fn searched_segment_size_is_a_candidate_that_fits() {
        let samples = lines(200, 120);
        let refs: Vec<&[u8]> = samples.iter().map(Vec::as_slice).collect();
        for (dict_size, d) in [
            (MIN_DICT_SIZE, 8),
            (2048, 8),
            (2048, 16),
            (MIN_DICT_SIZE, 64),
        ] {
            let params = FastCoverParams { k: 0, d, accel: 1 };
            let (k, freqs) = best_k(&refs, dict_size, d, 1);
            assert!(freqs.iter().all(|&c| c == 0), "dict {dict_size} d {d}");
            assert!(K_CANDIDATES.contains(&k), "dict {dict_size} d {d}: k {k}");
            assert!(k > d && k <= dict_size, "dict {dict_size} d {d}: k {k}");
            assert_eq!(
                select_segments(&refs, dict_size, &params),
                DmerCounts::new(&refs, d, 1, Vec::new()).select(dict_size, k),
                "dict {dict_size} d {d}"
            );
        }
    }

    #[test]
    fn selections_restore_the_counts_they_share() {
        let samples = lines(300, 90);
        let refs: Vec<&[u8]> = samples.iter().map(Vec::as_slice).collect();
        // d 4 keeps the table at 2^16 counters.
        let mut shared = DmerCounts::new(&refs, 4, 1, Vec::new());
        let counted = shared.freqs.clone();
        for dict_size in [MIN_DICT_SIZE, 4096] {
            for k in K_CANDIDATES.into_iter().chain([16, 3000]) {
                let fresh = DmerCounts::new(&refs, 4, 1, Vec::new()).select(dict_size, k);
                assert_eq!(shared.select(dict_size, k), fresh, "dict {dict_size} k {k}");
                assert_eq!(shared.freqs, counted, "dict {dict_size} k {k}");
            }
        }
        // A reused table counts as a new one.
        let reused = DmerCounts::new(&refs, 4, 1, shared.into_freqs());
        assert_eq!(reused.freqs, counted);
    }

    #[test]
    fn under_four_samples_all_train_and_test() {
        let samples = lines(3, 400);
        for n in 1..=3 {
            let refs: Vec<&[u8]> = samples[..n].iter().map(Vec::as_slice).collect();
            let params = FastCoverParams {
                k: 0,
                ..FastCoverParams::default()
            };
            let content = select_segments(&refs, 1024, &params);
            assert!(!content.is_empty() && content.len() <= 1024, "{n} samples");
        }
    }
}
