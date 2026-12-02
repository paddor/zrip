//! Turns trained content into a zstd dictionary: header, entropy tables,
//! repeat offsets, content.

#![forbid(unsafe_code)]

use alloc::vec;
use alloc::vec::Vec;

use crate::dict::{DICT_MAGIC, MIN_DICT_SIZE};
use crate::fse::{
    LL_BASELINE_TABLE, LL_BITS_TABLE, LL_MAX_SYMBOL, ML_BASELINE_TABLE, ML_BITS_TABLE,
    ML_MAX_SYMBOL, OF_MAX_SYMBOL,
};
use crate::fse::{LL_DEFAULT_ACCURACY, ML_DEFAULT_ACCURACY, OF_DEFAULT_ACCURACY};
use crate::fse::{LL_DEFAULT_DIST, ML_DEFAULT_DIST, OF_DEFAULT_DIST};
use crate::huffman::encode::HuffmanEncodeTable;

/// Least content a dictionary holds: the largest default repeat offset.
const MIN_CONTENT: usize = 8;

/// Magic, dictionary ID and the three repeat offsets.
const FIXED_HEADER: usize = 4 + 4 + 12;

/// Builds a dictionary of at most `dict_size` bytes, header and tables
/// included, from the end of `content`. Sizes under [`MIN_DICT_SIZE`] count
/// as `MIN_DICT_SIZE`. The entropy tables follow the literals and sequences
/// the samples leave when matched against the content. Without sequences,
/// or where trained FSE tables do not fit beside the least content, the
/// predefined ones stay.
pub fn finalize_dictionary(content: &[u8], samples: &[&[u8]], dict_size: usize) -> Vec<u8> {
    let dict_size = dict_size.max(MIN_DICT_SIZE);

    // As C zstd's `ZDICT_finalizeDictionary`: the tables follow all content
    // that fits beside the fixed header, then the content is cut to what
    // fits beside the tables too. The tables code every byte and code, so
    // they hold for the shorter content.
    let candidate = &content[content.len() - content.len().min(dict_size - FIXED_HEADER)..];
    let stats = sample_stats(candidate, samples, compute_rep_offsets(candidate, samples));
    let huf_table = literal_table(&stats.literals);
    let huf = huf_table.weights_description();
    // Without sequences to train on, the predefined tables stay.
    let fse_tables = Some(trained_fse_tables(&stats, dict_size))
        .filter(|t| {
            stats.blocks > 0 && FIXED_HEADER + huf.len() + t.len() + MIN_CONTENT <= dict_size
        })
        .unwrap_or_else(default_fse_tables);
    let room = dict_size - FIXED_HEADER - huf.len() - fse_tables.len();
    debug_assert!(
        room >= MIN_CONTENT,
        "MIN_DICT_SIZE holds the predefined tables"
    );

    let content_len = content.len().min(room);
    let content_start = content.len() - content_len;
    // As C zstd, content shorter than the largest default repeat offset is
    // padded with zeros in front, so every repeat offset reaches into it.
    let padded;
    let kept = if content_len < MIN_CONTENT {
        let mut bytes = vec![0u8; MIN_CONTENT - content_len];
        bytes.extend_from_slice(&content[content_start..]);
        padded = bytes;
        &padded[..]
    } else {
        &content[content_start..]
    };

    let rep_offsets = compute_rep_offsets(kept, samples);
    let dict_id = compute_dict_id(content);

    let mut dict = Vec::with_capacity(dict_size);

    // Magic
    dict.extend_from_slice(&DICT_MAGIC.to_le_bytes());
    // Dict ID
    dict.extend_from_slice(&dict_id.to_le_bytes());

    // Huffman table, then the offset, match length and literal length
    // tables.
    dict.extend_from_slice(huf);
    dict.extend_from_slice(&fse_tables);

    // Repeat offsets
    dict.extend_from_slice(&rep_offsets[0].to_le_bytes());
    dict.extend_from_slice(&rep_offsets[1].to_le_bytes());
    dict.extend_from_slice(&rep_offsets[2].to_le_bytes());

    // Content
    dict.extend_from_slice(kept);

    debug_assert!(dict.len() <= dict_size);
    dict
}

/// The OF, ML and LL tables' descriptions of the predefined distributions.
fn default_fse_tables() -> Vec<u8> {
    use crate::fse::table_builder::serialize_fse_table_description as describe;
    let mut out = describe(&OF_DEFAULT_DIST, OF_DEFAULT_ACCURACY);
    out.extend_from_slice(&describe(&ML_DEFAULT_DIST, ML_DEFAULT_ACCURACY));
    out.extend_from_slice(&describe(&LL_DEFAULT_DIST, LL_DEFAULT_ACCURACY));
    out
}

/// Shortest match on a new offset, as at levels 3 and 4.
const LITERAL_MIN_MATCH: usize = 5;

/// Nearly flat counts whose table has a description, as C zstd's
/// `ZDICT_flatLit`. A flat table over all 256 bytes has none: every weight
/// is the same, which the FSE-compressed form cannot code, and the direct
/// form holds only 128 weights.
const FLAT_LITERALS: [u32; 256] = {
    let mut counts = [2; 256];
    counts[0] = 4;
    counts[253] = 1;
    counts[254] = 1;
    counts
};

/// A Huffman table with a code for every byte, weighted by `literals`.
/// Literals too few or too flat for a describable table get
/// [`FLAT_LITERALS`]'s, as in C zstd.
fn literal_table(literals: &[u32; 256]) -> HuffmanEncodeTable {
    HuffmanEncodeTable::from_histogram(literals)
        .or_else(|| HuffmanEncodeTable::from_histogram(&FLAT_LITERALS))
        .expect("flat literal counts build a table")
}

/// What greedy matching leaves in the samples against the content: the
/// literals and the codes of the sequences, as the entropy tables code
/// them.
struct SampleStats {
    /// Literal bytes, each counted once more, so the Huffman table codes
    /// every byte and frames can always reuse it.
    literals: [u32; 256],
    /// Literal length, offset and match length codes.
    ll: [u32; LL_CODES],
    of: [u32; OF_CODES],
    ml: [u32; ML_CODES],
    /// Samples with sequences: each of their blocks ends on the states of
    /// the three tables.
    blocks: u64,
    /// Extra bits of the sequences' lengths and offsets.
    extra_bits: u64,
}

const LL_CODES: usize = LL_MAX_SYMBOL as usize + 1;
const OF_CODES: usize = OF_MAX_SYMBOL as usize + 1;
const ML_CODES: usize = ML_MAX_SYMBOL as usize + 1;

/// Shortest match on the first repeat offset, as the fast encoders check
/// it.
const REPEAT_MIN_MATCH: usize = 4;

/// Greedy matching of each sample against `content` and its own earlier
/// bytes, as an encoder with `content` as its dictionary: matches on the
/// first repeat offset, which starts as `rep_offsets[0]`, of
/// [`REPEAT_MIN_MATCH`] bytes or more, others of [`LITERAL_MIN_MATCH`] or
/// more. C zstd gathers these by compressing the samples.
fn sample_stats(content: &[u8], samples: &[&[u8]], rep_offsets: [u32; 3]) -> SampleStats {
    const CONTENT_LOG: u32 = 16;
    const SAMPLE_LOG: u32 = 12;
    let hash = |b: &[u8], log: u32| {
        let v = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        (v.wrapping_mul(0x9E37_79B1) >> (32 - log)) as usize
    };

    let mut in_content = alloc::vec![usize::MAX; 1 << CONTENT_LOG];
    for i in 0..content.len().saturating_sub(LITERAL_MIN_MATCH - 1) {
        in_content[hash(&content[i..], CONTENT_LOG)] = i;
    }

    let mut stats = SampleStats {
        literals: [1; 256],
        ll: [0; LL_CODES],
        of: [0; OF_CODES],
        ml: [0; ML_CODES],
        blocks: 0,
        extra_bits: 0,
    };
    let mut in_sample = alloc::vec![usize::MAX; 1 << SAMPLE_LOG];
    for sample in samples {
        in_sample.fill(usize::MAX);
        let mut rep = rep_offsets;
        let mut literals_from = 0;
        let mut pos = 0;
        let mut sequences = false;
        while pos < sample.len() {
            let ll = pos - literals_from;
            // The longest match, preferring the first repeat offset after
            // literals, as the fast encoders check it.
            let (mut len, mut offset) = (0, 0);
            if pos + LITERAL_MIN_MATCH <= sample.len() {
                if ll > 0 {
                    let found = match_len(content, sample, pos, rep[0] as usize);
                    if found >= REPEAT_MIN_MATCH {
                        (len, offset) = (found, rep[0] as usize);
                    }
                }
                let rest = &sample[pos..];
                let at = in_content[hash(rest, CONTENT_LOG)];
                if at != usize::MAX {
                    let back = content.len() - at + pos;
                    let found = match_len(content, sample, pos, back);
                    if found >= LITERAL_MIN_MATCH && found > len {
                        (len, offset) = (found, back);
                    }
                }
                let slot = hash(rest, SAMPLE_LOG);
                let at = in_sample[slot];
                if at != usize::MAX {
                    let found = match_len(content, sample, pos, pos - at);
                    if found >= LITERAL_MIN_MATCH && found > len {
                        (len, offset) = (found, pos - at);
                    }
                }
                in_sample[slot] = pos;
            }
            if len == 0 {
                let byte = usize::from(sample[pos]);
                stats.literals[byte] = stats.literals[byte].saturating_add(1);
                pos += 1;
                continue;
            }
            let ov = offset_value(&mut rep, offset as u32, ll == 0);
            let (ll_code, ml_code) = (
                code(&LL_BASELINE_TABLE, ll as u32),
                code(&ML_BASELINE_TABLE, len as u32),
            );
            let of_code = (31 - ov.leading_zeros()) as usize;
            stats.ll[ll_code] += 1;
            stats.ml[ml_code] += 1;
            stats.of[of_code] += 1;
            stats.extra_bits += u64::from(LL_BITS_TABLE[ll_code])
                + u64::from(ML_BITS_TABLE[ml_code])
                + of_code as u64;
            sequences = true;
            pos += len;
            literals_from = pos;
        }
        stats.blocks += u64::from(sequences);
    }
    stats
}

/// Estimated bits of `samples` compressed with `dict`, a dictionary
/// [`finalize_dictionary`] built: the entropy of the literals and sequence
/// codes that greedy matching against its content leaves, plus the extra
/// bits.
pub(crate) fn coded_bits(dict: &[u8], samples: &[&[u8]]) -> f64 {
    let dict = super::Dictionary::from_bytes(dict).expect("a finalized dictionary");
    let stats = sample_stats(dict.content(), samples, *dict.rep_offsets());
    let entropy = |counts: &[u32]| {
        let total = counts.iter().map(|&c| f64::from(c)).sum::<f64>();
        counts
            .iter()
            .filter(|&&c| c > 0)
            .map(|&c| f64::from(c) * (total / f64::from(c)).log2())
            .sum::<f64>()
    };
    let literals = stats.literals.map(|c| c - 1);
    entropy(&literals)
        + entropy(&stats.ll)
        + entropy(&stats.of)
        + entropy(&stats.ml)
        + stats.extra_bits as f64
}

/// Bytes `sample[i..]` has in common with the bytes `offset` back, in the
/// content followed by the sample.
fn match_len(content: &[u8], sample: &[u8], i: usize, offset: usize) -> usize {
    let rest = &sample[i..];
    if offset == 0 || offset > content.len() + i {
        return 0;
    }
    if offset <= i {
        return common(rest, &sample[i - offset..]);
    }
    let from = content.len() + i - offset;
    let head = common(rest, &content[from..]);
    if from + head < content.len() {
        return head;
    }
    head + common(&rest[head..], sample)
}

/// Bytes `a` and `b` have in common at their starts, compared 8 at a
/// time.
fn common(a: &[u8], b: &[u8]) -> usize {
    let len = a.len().min(b.len());
    let mut pos = 0;
    while pos + 8 <= len {
        let diff = u64::from_le_bytes(a[pos..pos + 8].try_into().unwrap())
            ^ u64::from_le_bytes(b[pos..pos + 8].try_into().unwrap());
        if diff != 0 {
            return pos + (diff.trailing_zeros() / 8) as usize;
        }
        pos += 8;
    }
    while pos < len && a[pos] == b[pos] {
        pos += 1;
    }
    pos
}

/// The offset value that codes `offset` after the repeat offsets `rep`,
/// which it then updates, as RFC 8878: 1 to 3 name a repeat offset, shifted
/// by one without literals, larger values are the offset plus 3.
fn offset_value(rep: &mut [u32; 3], offset: u32, no_literals: bool) -> u32 {
    let named = if no_literals {
        [rep[1], rep[2], rep[0].wrapping_sub(1)]
    } else {
        *rep
    };
    let ov = named
        .iter()
        .position(|&r| r == offset)
        .map_or(offset + 3, |k| k as u32 + 1);
    // The first repeat offset with literals keeps the history; the one
    // naming the second swaps the first two; every other value shifts.
    let keep = !no_literals && ov == 1;
    let swap = ov == 2 - u32::from(no_literals);
    if !(keep || swap) {
        rep[2] = rep[1];
    }
    if !keep {
        rep[1] = rep[0];
    }
    rep[0] = offset;
    ov
}

/// The code of `value` in a table of code baselines.
fn code(baselines: &[u32], value: u32) -> usize {
    baselines.partition_point(|&b| b <= value) - 1
}

/// The descriptions of the offset, match length and literal length tables
/// that code `stats` in the fewest bits. As C zstd, every literal and match
/// length code gets a state, and every offset code that reaches the
/// dictionary or a 128 KiB block behind it, so frames can always repeat the
/// tables.
fn trained_fse_tables(stats: &SampleStats, dict_size: usize) -> Vec<u8> {
    use crate::fse::table_builder::serialize_fse_table_description as describe;
    let of_codes = (usize::BITS - (dict_size + (128 << 10)).leading_zeros()) as usize;
    let (of, of_log) = trained_table(&stats.of[..of_codes.min(OF_CODES)], stats.blocks, 8);
    let (ml, ml_log) = trained_table(&stats.ml, stats.blocks, 9);
    let (ll, ll_log) = trained_table(&stats.ll, stats.blocks, 9);
    let mut out = describe(&of, of_log);
    out.extend_from_slice(&describe(&ml, ml_log));
    out.extend_from_slice(&describe(&ll, ll_log));
    out
}

/// The distribution of every code in `counts`, each counted once more, and
/// its accuracy log, up to `max_log`, that code the counts plus `blocks`
/// final states in the fewest bits.
fn trained_table(counts: &[u32], blocks: u64, max_log: u8) -> (Vec<i16>, u8) {
    let smoothed: Vec<u32> = counts.iter().map(|&c| c.saturating_add(1)).collect();
    let min_log = (usize::BITS - (counts.len() - 1).leading_zeros()).max(5) as u8;
    (min_log..=max_log)
        .map(|log| {
            let dist = spread_states(&smoothed, log);
            let code_bits: f64 = counts
                .iter()
                .zip(&dist)
                .map(|(&c, &n)| f64::from(c) * (f64::from(1u32 << log) / f64::from(n)).log2())
                .sum();
            let bits = code_bits + (blocks * u64::from(log)) as f64;
            (bits, dist, log)
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, dist, log)| (dist, log))
        .expect("a log in range")
}

/// Splits 2^`log` states among codes with `counts`, all nonzero, so they
/// code in the fewest bits: each code takes one state, every further state
/// goes where it saves the most. There must be no more codes than states.
fn spread_states(counts: &[u32], log: u8) -> Vec<i16> {
    let size = 1u32 << log;
    let total: u64 = counts.iter().map(|&c| u64::from(c)).sum();
    let mut states: Vec<u32> = counts
        .iter()
        .map(|&c| ((u64::from(c) << log) / total).max(1) as u32)
        .collect();
    let mut used: u32 = states.iter().sum();
    // Bits saved by one more state, or lost by one fewer.
    let gain = |c: u32, n: u32| f64::from(c) * (f64::from(n + 1) / f64::from(n)).log2();
    while used < size {
        let i = (0..counts.len())
            .max_by(|&a, &b| gain(counts[a], states[a]).total_cmp(&gain(counts[b], states[b])))
            .unwrap();
        states[i] += 1;
        used += 1;
    }
    while used > size {
        let i = (0..counts.len())
            .filter(|&i| states[i] > 1)
            .min_by(|&a, &b| {
                gain(counts[a], states[a] - 1).total_cmp(&gain(counts[b], states[b] - 1))
            })
            .unwrap();
        states[i] -= 1;
        used -= 1;
    }
    states.iter().map(|&n| n as i16).collect()
}

/// Repeat offsets: the distances back from the end of `content` at which
/// sample starts match most (4 bytes or more), in place of the defaults
/// `[1, 4, 8]`. C zstd always writes the defaults. `content` is what the
/// dictionary keeps, at least [`MIN_CONTENT`] bytes, so each offset reaches
/// into it.
fn compute_rep_offsets(content: &[u8], samples: &[&[u8]]) -> [u32; 3] {
    let max_offset = content.len().min(1024);
    if max_offset == 0 {
        return [1, 4, 8];
    }

    // For each offset, count total match bytes across samples
    let mut offset_scores = Vec::with_capacity(max_offset);
    let content_len = content.len();

    for offset in 1..=max_offset as u32 {
        let mut total_matches = 0u32;

        for &sample in samples.iter().take(50) {
            let check_len = sample.len().min(128);
            let start_in_content = content_len - offset as usize;
            let comparable = check_len.min(content_len - start_in_content);
            let content_slice = &content[start_in_content..start_in_content + comparable];
            let sample_slice = &sample[..comparable];

            let mut m = 0;
            while m < comparable && content_slice[m] == sample_slice[m] {
                m += 1;
            }
            if m >= 4 {
                total_matches += m as u32;
            }
        }

        if total_matches > 0 {
            offset_scores.push((offset, total_matches));
        }
    }

    offset_scores.sort_unstable_by_key(|e| core::cmp::Reverse(e.1));

    // The three best offsets, then the defaults they leave out.
    let mut rep = [0u32; 3];
    let mut found = 0usize;
    for offset in offset_scores
        .iter()
        .map(|&(offset, _)| offset)
        .chain([1, 4, 8])
    {
        if found == 3 {
            break;
        }
        if !rep[..found].contains(&offset) {
            rep[found] = offset;
            found += 1;
        }
    }
    rep
}

/// As C zstd (`ZDICT_finalizeDictionary`): XXH64 of `content`, mapped into
/// `32768..2^31`. RFC 8878 reserves the IDs below and above.
fn compute_dict_id(content: &[u8]) -> u32 {
    let id = crate::xxhash::xxh64(content, 0) % ((1 << 31) - 32768) + 32768;
    id as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_content_is_padded_to_the_repeat_offsets() {
        for len in 0..12usize {
            let content: Vec<u8> = (1..=len as u8).collect();
            let dict = finalize_dictionary(&content, &[b"sample bytes"], 4096);
            let parsed = crate::dict::Dictionary::from_bytes(&dict).expect("valid dictionary");
            assert_eq!(parsed.content().len(), len.max(MIN_CONTENT));
            assert!(parsed.content().ends_with(&content));
        }
    }

    #[test]
    fn repeat_offsets_stay_inside_the_kept_content() {
        // A 512-byte dictionary keeps less than 512 bytes of content. The
        // sample matches 600 bytes before the content's end, outside of them.
        let content: Vec<u8> = (0..2048u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let sample = &content[2048 - 600..2048 - 500];
        let dict = finalize_dictionary(&content, &[sample], 512);
        let parsed = crate::dict::Dictionary::from_bytes(&dict).expect("valid dictionary");
        assert_eq!(dict.len(), 512);
        assert!(parsed.content().len() < 512);
        assert_eq!(*parsed.rep_offsets(), [1, 4, 8]);
    }

    #[test]
    fn dictionaries_fill_the_size_asked_for() {
        // As C zstd: the content takes what the header and tables leave.
        // Sizes under the least count as the least.
        let content: Vec<u8> = (0..65536u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let samples = [&content[1000..1300], &content[40_000..40_200]];
        for size in [0, 1, 16, 64, 127, 255, 256, 257, 300, 1024, 16384] {
            let dict = finalize_dictionary(&content, &samples, size);
            assert_eq!(dict.len(), size.max(MIN_DICT_SIZE), "size {size}");
            let parsed = crate::dict::Dictionary::from_bytes(&dict).expect("valid dictionary");
            assert!(content.ends_with(parsed.content()), "size {size}");
        }
    }

    #[test]
    fn the_largest_tables_fit_the_least_size() {
        // A Huffman description takes at most 128 bytes: one header byte
        // below 128, then that many bytes.
        let largest = FIXED_HEADER + default_fse_tables().len() + 128;
        assert!(largest + MIN_CONTENT <= MIN_DICT_SIZE, "{largest}");
    }

    #[test]
    fn flat_literal_counts_build_a_table() {
        assert!(HuffmanEncodeTable::from_histogram(&[1; 256]).is_none());
        let table = HuffmanEncodeTable::from_histogram(&FLAT_LITERALS).unwrap();
        assert!(table.estimate_bits(&[1; 256]).is_some(), "codes every byte");
    }

    #[test]
    fn samples_without_literals_get_the_flat_table() {
        let content: Vec<u8> = (0..4096u32).map(|i| (i * 7 % 251) as u8).collect();
        let flat = HuffmanEncodeTable::from_histogram(&FLAT_LITERALS).unwrap();
        for samples in [&[][..], &[&b""[..]], &[&content[100..200]]] {
            let table = literal_table(&sample_stats(&content, samples, [1, 4, 8]).literals);
            assert_eq!(table.weights_description(), flat.weights_description());
        }
    }
    /// JSON-like records with spread field values.
    fn records(n: u32) -> Vec<Vec<u8>> {
        (0..n)
            .map(|i| {
                let r = i.wrapping_mul(2_654_435_761);
                format!(
                    r#"{{"id":{},"user":"u{}","score":{}.{},"tags":["{}"],"ts":{}}}"#,
                    r % 100_000,
                    r >> 20,
                    r % 97,
                    r % 13,
                    ["alpha", "beta", "gamma"][(r % 3) as usize],
                    1_700_000_000 + (r >> 8)
                )
                .into_bytes()
            })
            .collect()
    }

    #[test]
    fn trained_tables_cover_every_code() {
        let samples = records(500);
        let refs: Vec<&[u8]> = samples.iter().map(Vec::as_slice).collect();
        let content = records(40).concat();
        for size in [1024, 4096, 1 << 16] {
            let dict =
                crate::dict::Dictionary::from_bytes(&finalize_dictionary(&content, &refs, size))
                    .expect("valid dictionary");
            let of_codes = (usize::BITS - (size + (128 << 10)).leading_zeros()) as usize;
            for (table, codes, max_log) in [
                (dict.ll_table(), LL_CODES, 9),
                (dict.of_table(), of_codes, 8),
                (dict.ml_table(), ML_CODES, 9),
            ] {
                let (table, log) = table.expect("trained table");
                assert!(log > 5 && log <= max_log, "size {size}: log {log}");
                let mut seen = [false; 64];
                for entry in table {
                    seen[usize::from(entry.symbol)] = true;
                }
                assert!(seen[..codes].iter().all(|&s| s), "size {size}: {seen:?}");
            }
        }
    }

    #[test]
    fn samples_without_sequences_keep_the_predefined_tables() {
        let content = records(40).concat();
        for samples in [&[][..], &[&b"no repeats"[..]]] {
            let dict =
                crate::dict::Dictionary::from_bytes(&finalize_dictionary(&content, samples, 4096))
                    .expect("valid dictionary");
            let logs =
                [dict.ll_table(), dict.of_table(), dict.ml_table()].map(|t| t.map(|(_, l)| l));
            assert_eq!(
                logs,
                [
                    Some(LL_DEFAULT_ACCURACY),
                    Some(OF_DEFAULT_ACCURACY),
                    Some(ML_DEFAULT_ACCURACY)
                ]
            );
        }
    }

    #[test]
    fn spread_states_code_in_the_fewest_bits() {
        let bits = |counts: &[u32], states: &[i16], log: u8| -> f64 {
            counts
                .iter()
                .zip(states)
                .map(|(&c, &n)| f64::from(c) * (f64::from(1u32 << log) / f64::from(n)).log2())
                .sum()
        };
        for counts in [
            [1u32, 1, 1, 1],
            [100, 1, 1, 1],
            [50, 30, 15, 5],
            [7, 7, 300, 2],
        ] {
            let log = 5;
            let states = spread_states(&counts, log);
            assert_eq!(states.iter().map(|&n| i32::from(n)).sum::<i32>(), 32);
            assert!(states.iter().all(|&n| n >= 1));
            // Every split of the 32 states, each code taking one or more.
            let mut best = f64::MAX;
            for a in 1..30i16 {
                for b in 1..31 - a {
                    for c in 1..32 - a - b {
                        best = best.min(bits(&counts, &[a, b, c, 32 - a - b - c], log));
                    }
                }
            }
            assert!(
                bits(&counts, &states, log) <= best + 1e-9,
                "{counts:?}: {states:?}"
            );
        }
    }

    #[test]
    fn many_short_blocks_take_small_tables() {
        // Few codes per block: the final states, one table log each per
        // block, outweigh a finer distribution.
        let counts: Vec<u32> = (0..36).map(|c| if c < 4 { 1000 } else { 3 }).collect();
        assert_eq!(trained_table(&counts, 1_000_000, 9).1, 6);
        assert_eq!(trained_table(&counts, 0, 9).1, 9);
    }

    #[test]
    fn offset_values_follow_the_repeat_offsets() {
        let mut rep = [1, 4, 8];
        // With literals, 1 to 3 name the repeat offsets.
        assert_eq!(offset_value(&mut rep, 4, false), 2);
        assert_eq!(rep, [4, 1, 8]);
        assert_eq!(offset_value(&mut rep, 4, false), 1);
        assert_eq!(rep, [4, 1, 8]);
        assert_eq!(offset_value(&mut rep, 8, false), 3);
        assert_eq!(rep, [8, 4, 1]);
        // Without literals, they name the second, the third, and the first
        // minus one.
        assert_eq!(offset_value(&mut rep, 4, true), 1);
        assert_eq!(rep, [4, 8, 1]);
        assert_eq!(offset_value(&mut rep, 3, true), 3);
        assert_eq!(rep, [3, 4, 8]);
        // Other offsets shift in.
        assert_eq!(offset_value(&mut rep, 100, false), 103);
        assert_eq!(rep, [100, 3, 4]);
    }
}
