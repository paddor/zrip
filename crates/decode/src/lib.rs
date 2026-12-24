//! The zstd (RFC 8878) decoder of [zrip](https://crates.io/crates/zrip),
//! without its encoder: one-shot, reusable-context, streaming
//! (`std::io::Read`) and push (sans-io) decoding.
//!
//! Depend on this crate instead of `zrip` to decode only: it does not build
//! `zrip-encode`. Its decode API is zrip's, so `zrip::` paths become
//! `zrip_decode::`. Only [`decompress_with_dict`] and
//! [`decompress_with_dict_and_limit`] differ: they take an
//! `Option<&Dictionary>`.
//!
//! ```
//! # let frame = zrip::compress(b"hello zstd", 1).unwrap();
//! let data = zrip_decode::decompress_with_limit(&frame, zrip_decode::SAFE_DECOMPRESS_LIMIT)?;
//! assert_eq!(data, b"hello zstd");
//! assert_eq!(
//!     zrip_decode::decompress_with_limit(&frame, 4),
//!     Err(zrip_decode::DecompressError::OutputTooSmall),
//! );
//! # Ok::<(), zrip_decode::DecompressError>(())
//! ```
#![cfg_attr(not(feature = "std"), no_std)]
#![cfg_attr(feature = "nightly", feature(optimize_attribute))]
#![forbid(unsafe_code)]

#[cfg(feature = "alloc")]
extern crate alloc;

/// Evaluates `$body` compiled for x86-64-v3 (AVX2, BMI1/2, LZCNT) when the CPU
/// supports it, and compiled for the build target otherwise.
///
/// Use it as a whole function body around a call to an `#[inline(always)]`
/// implementation, so the implementation is duplicated into both contexts.
/// `fearless_simd` selects the level at runtime and provides the safe
/// target-feature entry point. Without `simd`, or with `paranoid`, `$body`
/// runs as compiled for the build target.
#[cfg(all(
    feature = "std",
    feature = "simd",
    not(feature = "paranoid"),
    target_arch = "x86_64",
    not(target_feature = "avx2")
))]
macro_rules! simd_body {
    ($body:expr) => {
        match fearless_simd::Level::new().as_avx2() {
            Some(avx2) => fearless_simd::Simd::vectorize(
                avx2,
                #[inline(always)]
                || $body,
            ),
            None => $body,
        }
    };
}

#[cfg(not(all(
    feature = "std",
    feature = "simd",
    not(feature = "paranoid"),
    target_arch = "x86_64",
    not(target_feature = "avx2")
)))]
macro_rules! simd_body {
    ($body:expr) => {
        $body
    };
}

#[cfg(feature = "alloc")]
pub mod context;
pub(crate) mod exec;
pub(crate) mod fast_vec;
#[cfg(feature = "alloc")]
pub(crate) mod frame_state;
pub(crate) mod literals;
#[cfg(feature = "alloc")]
pub mod push;
pub(crate) mod seq_table;
pub(crate) mod sequences;
#[cfg(feature = "std")]
pub mod streaming;

pub use zrip_core::DecompressError;
#[cfg(feature = "alloc")]
pub use zrip_core::dict;
#[cfg(feature = "alloc")]
pub use zrip_core::dict::Dictionary;
pub use zrip_core::error;
pub use zrip_core::frame;
pub use zrip_core::{DEFAULT_DECOMPRESS_LIMIT, SAFE_DECOMPRESS_LIMIT};

#[cfg(feature = "alloc")]
pub use context::DecompressContext;
#[cfg(feature = "std")]
pub use streaming::FrameDecoder;

#[cfg(feature = "alloc")]
use alloc::boxed::Box;
#[cfg(feature = "alloc")]
use alloc::vec::Vec;

use crate::exec::{
    SequenceOutputScope, decode_execute_sequences, decode_execute_sequences_room,
    decode_execute_sequences_slice, decode_execute_single_sequence,
};
use crate::fast_vec::{Literals, WILDCOPY_OVERLENGTH};
use crate::literals::decode_literals_ws;
use crate::sequences::{SequenceDecodeTables, parse_sequence_count, parse_sequence_tables_ws};
use zrip_core::block::{BlockType, parse_block_header};
use zrip_core::frame::MAX_WINDOW_SIZE;
#[cfg(feature = "alloc")]
use zrip_core::frame::header::parse_frame_header_after_magic;
use zrip_core::frame::header::{FrameHeader, parse_frame_header};
use zrip_core::huffman::decode::{build_pair_table, pair_table_symbols};
use zrip_core::huffman::{HuffmanDecodeEntry, PAIR_TABLE_LOG};
use zrip_core::xxhash::Xxh64State;

/// Literals a dictionary's single-symbol table decodes before its two-symbol
/// rows are built: about what the build costs.
const DICT_PAIRS_MIN_LITERALS: usize = 4096;

/// Whether a dictionary's two-symbol table that holds `symbols` in `rows` rows
/// is worth using. On Zen 4, dictionaries of text yield 1.6-1.7 symbols per
/// lookup, and small messages take up to 20% less time with it. Those of
/// `samba` and `xml` yield 1.4-1.5 and save up to 9%. Those of `ooffice`,
/// `mozilla` and `x-ray` yield 1.0-1.3 and lose a little. The Apple M5 decodes
/// all of them faster.
fn dict_pairs_pay(symbols: usize, rows: usize) -> bool {
    cfg!(target_arch = "aarch64") || symbols * 10 > rows * 13
}

/// Block decoding scratch and table caches, kept across blocks and frames
/// so repeated decodes neither reallocate nor rebuild unchanged tables.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct BlockDecodeWorkspace {
    /// Literals decoded out of the block, then `LITERAL_OVERREAD` zero
    /// bytes of slack for the chunked copies.
    pub literal_buf: Vec<u8>,
    /// Huffman decode table for compressed and treeless literals.
    pub huf_table: Vec<HuffmanDecodeEntry>,
    /// Table log of `huf_table`: its longest code, in bits.
    pub huf_table_log: u8,
    /// Two-symbol rows for `huf_table`, built on first use.
    pub huf_pairs: Vec<u32>,
    /// Whether `huf_pairs` describes the current `huf_table`.
    pub huf_pairs_valid: bool,
    /// Single-symbol rows of the 4-stream fast loop for `huf_table`, built
    /// on first use.
    pub huf_rows: Vec<u16>,
    /// Whether `huf_rows` describes the current `huf_table`.
    pub huf_rows_valid: bool,
    /// `huf_table` came from this frame or its dictionary, so treeless
    /// literals may use it. Cleared at each frame start.
    pub huf_valid: bool,
    /// Scratch: `huf_weights` plus the implied last weight.
    pub huf_all_weights: Vec<u8>,
    /// Weights parsed from the current Huffman tree description.
    pub huf_weights: Vec<u8>,
    /// Weights `huf_table` was built from. Equal weights skip the rebuild.
    pub huf_last_weights: Vec<u8>,
    /// Whether `huf_last_weights` describes `huf_table`.
    pub huf_last_weights_valid: bool,
    /// Raw bytes of the last Huffman tree description. Equal bytes skip
    /// parsing the weights.
    pub huf_last_header: Vec<u8>,
    /// Whether `huf_last_header` describes `huf_table`.
    pub huf_last_header_valid: bool,
    /// Scratch: normalized counts of an FSE table description.
    pub fse_dist: Vec<i16>,
    /// Scratch: built FSE decode rows, for sequence tables and Huffman
    /// weights.
    pub fse_build_buf: Vec<zrip_core::fse::FseDecodeEntry>,
    /// One-shot sequence tables, kept between frames to avoid reallocating.
    /// `None` while a frame holds them, or after it failed.
    pub seq_tables: Option<Box<SequenceDecodeTables>>,
    /// Raw bytes of the last sequence table header without repeat modes:
    /// the key of `seq_table_cache`.
    pub seq_table_header: Vec<u8>,
    /// The tables `seq_table_header` decodes to.
    pub seq_table_cache: Option<Box<SequenceDecodeTables>>,
    /// The own rows of the tables `seq_table_cache` builds still equal its
    /// rows, so a cache hit copies only the modes.
    pub seq_table_cache_tables_current: bool,
    /// A table description was parsed since the workspace was made, so the
    /// next one fills `seq_table_cache`. A one-shot call that decodes one
    /// block then never allocates and copies the cache it would not read.
    pub seq_table_cache_wanted: bool,
    /// The context dictionary's sequence tables, built once.
    pub cached_dict_tables: Option<Box<SequenceDecodeTables>>,
    /// The context dictionary's repeat offsets.
    pub cached_dict_rep: [u32; 3],
    /// The context dictionary's Huffman table and table log.
    pub cached_dict_huf: Option<(Vec<HuffmanDecodeEntry>, u8)>,
    /// Two-symbol rows for `cached_dict_huf`, empty until
    /// [`Self::dict_pairs_ready`] builds them.
    pub cached_dict_pairs: Vec<u32>,
    /// Literals left to decode in single streams with the dictionary's table
    /// before `cached_dict_pairs` is built.
    pub dict_pairs_after: usize,
    /// `huf_table` still holds the cached dictionary's table, unchanged
    /// since a frame restored it, so the next frame needs no copy. Every
    /// write to it clears this.
    pub huf_is_dict: bool,
}

impl BlockDecodeWorkspace {
    /// An empty workspace. Tables are built on first use.
    pub(crate) fn new() -> Self {
        Self {
            literal_buf: Vec::new(),
            huf_table: Vec::new(),
            huf_table_log: 0,
            huf_pairs: Vec::new(),
            huf_pairs_valid: false,
            huf_rows: Vec::new(),
            huf_rows_valid: false,
            huf_valid: false,
            huf_all_weights: Vec::new(),
            huf_weights: Vec::new(),
            huf_last_weights: Vec::new(),
            huf_last_weights_valid: false,
            huf_last_header: Vec::new(),
            huf_last_header_valid: false,
            fse_dist: Vec::new(),
            fse_build_buf: Vec::new(),
            // Built on first use; streaming decoders keep their own tables.
            seq_tables: None,
            seq_table_header: Vec::new(),
            seq_table_cache: None,
            seq_table_cache_tables_current: false,
            seq_table_cache_wanted: false,
            cached_dict_tables: None,
            // RFC 8878's initial repeat offsets.
            cached_dict_rep: [1, 4, 8],
            cached_dict_huf: None,
            cached_dict_pairs: Vec::new(),
            dict_pairs_after: DICT_PAIRS_MIN_LITERALS,
            huf_is_dict: false,
        }
    }

    /// Starts a frame without a Huffman table, so treeless literals fail
    /// until one is set. Keeps the header and weight caches.
    pub(crate) fn reset_huffman_state(&mut self) {
        self.huf_valid = false;
    }

    /// Records that `huf_table` was replaced, so the cached Huffman header and
    /// weights no longer describe it.
    pub(crate) fn huffman_table_replaced(&mut self) {
        self.huf_is_dict = false;
        self.huf_pairs_valid = false;
        self.huf_rows_valid = false;
        self.huf_last_weights_valid = false;
        self.huf_last_header_valid = false;
    }

    /// Records that the live sequence tables were replaced and no longer
    /// match `seq_table_cache`, so the next cache hit copies the cached
    /// tables instead of only their modes.
    pub(crate) fn seq_tables_replaced(&mut self) {
        self.seq_table_cache_tables_current = false;
    }

    /// Builds `dict`'s sequence tables and copies its Huffman table once,
    /// for every frame that uses it.
    #[cfg(feature = "alloc")]
    pub(crate) fn cache_dict(&mut self, dict: &zrip_core::dict::Dictionary) {
        let mut st = Box::new(SequenceDecodeTables::new_default());
        st.load_dict(dict);
        self.cached_dict_tables = Some(st);
        self.cached_dict_rep = *dict.rep_offsets();
        if let Some((t, l)) = dict.huf_table() {
            self.cached_dict_huf = Some((t.to_vec(), l));
        }
        self.cached_dict_pairs.clear();
        self.dict_pairs_after = DICT_PAIRS_MIN_LITERALS;
    }

    /// Whether `cached_dict_pairs` can decode the next `literals` literals.
    /// Builds the rows once the dictionary's table has decoded enough
    /// literals to pay for them, so a context used for a few messages never
    /// builds them.
    #[inline(always)]
    pub(crate) fn dict_pairs_ready(&mut self, literals: usize) -> bool {
        if !self.cached_dict_pairs.is_empty() {
            return true;
        }
        match self.dict_pairs_after.checked_sub(literals) {
            Some(left) => {
                self.dict_pairs_after = left;
                false
            }
            None => self.build_dict_pairs(),
        }
    }

    /// Builds `cached_dict_pairs`. False if the dictionary's codes are too
    /// long for them, or for them to pay; it is then not asked again.
    #[cold]
    #[inline(never)]
    fn build_dict_pairs(&mut self) -> bool {
        self.dict_pairs_after = usize::MAX;
        let Some((ref table, log)) = self.cached_dict_huf else {
            return false;
        };
        if log > PAIR_TABLE_LOG
            || build_pair_table(table, log, &mut self.cached_dict_pairs).is_err()
            || !dict_pairs_pay(
                pair_table_symbols(&self.cached_dict_pairs),
                self.cached_dict_pairs.len(),
            )
        {
            self.cached_dict_pairs = Vec::new();
            return false;
        }
        true
    }
}

/// Size of the skippable frame at the start of `data`, its 8-byte header
/// included, or `None` if `data` does not start with a whole one.
pub(crate) fn skip_skippable_frame(data: &[u8]) -> Option<usize> {
    if data.len() < 8 {
        return None;
    }
    let magic = u32::from_le_bytes([data[0], data[1], data[2], data[3]]);
    // Skippable magics are `0x184D2A50..=0x184D2A5F`.
    if (magic & 0xFFFF_FFF0) != 0x184D_2A50 {
        return None;
    }
    let frame_size = u32::from_le_bytes([data[4], data[5], data[6], data[7]]) as usize;
    let total = frame_size.checked_add(8)?;
    if total > data.len() {
        return None;
    }
    Some(total)
}

/// Bytes still allowed under `max_output`, given the output written since
/// `output_start`. Fails with `OutputTooSmall` once the limit is passed.
pub(crate) fn remaining_output_limit(
    output_len: usize,
    output_start: usize,
    max_output: usize,
) -> Result<usize, DecompressError> {
    let written = output_len
        .checked_sub(output_start)
        .expect("output length should not shrink during decompression");
    max_output
        .checked_sub(written)
        .ok_or(DecompressError::OutputTooSmall)
}

/// Where one-shot frame decoding writes: a growing `Vec`, or a caller's
/// buffer ([`SliceOutput`]). The frame decoder checks every write against
/// its output limit first, and a buffer's limit is its free space, so the
/// writes always fit.
pub(crate) trait FrameOutput {
    /// Bytes written so far.
    fn len(&self) -> usize;
    /// The output from `start` on.
    fn tail(&self, start: usize) -> &[u8];
    /// Makes room for a frame that declares `size` bytes.
    fn reserve_frame(&mut self, size: usize);
    /// Appends `bytes`.
    fn push(&mut self, bytes: &[u8]);
    /// Appends `count` copies of `byte`.
    fn push_fill(&mut self, byte: u8, count: usize);
    /// Cuts the output to `len` bytes.
    fn truncate(&mut self, len: usize);
    /// Room the sequence loop first takes for a block that may write
    /// `max_block` bytes and likely writes at most `guess`.
    fn first_room(guess: usize, max_block: usize) -> usize;
    /// Decodes and executes a block's sequences onto the output.
    fn decode_sequences(
        &mut self,
        seq_data: &[u8],
        num_sequences: u32,
        seq_tables: &SequenceDecodeTables,
        rep_offsets: &mut [u32; 3],
        literals: Literals<'_>,
        scope: SequenceOutputScope<'_>,
    ) -> Result<(), DecompressError>;
}

impl FrameOutput for Vec<u8> {
    #[inline(always)]
    fn len(&self) -> usize {
        Vec::len(self)
    }

    #[inline(always)]
    fn tail(&self, start: usize) -> &[u8] {
        &self[start..]
    }

    #[inline(always)]
    fn reserve_frame(&mut self, size: usize) {
        self.reserve(size + WILDCOPY_OVERLENGTH);
    }

    #[inline(always)]
    fn push(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }

    #[inline(always)]
    fn push_fill(&mut self, byte: u8, count: usize) {
        self.resize(Vec::len(self) + count, byte);
    }

    #[inline(always)]
    fn truncate(&mut self, len: usize) {
        Vec::truncate(self, len);
    }

    /// The loop zeroes its room up front, so it starts at the guess.
    #[inline(always)]
    fn first_room(guess: usize, max_block: usize) -> usize {
        guess.min(max_block)
    }

    #[inline(always)]
    fn decode_sequences(
        &mut self,
        seq_data: &[u8],
        num_sequences: u32,
        seq_tables: &SequenceDecodeTables,
        rep_offsets: &mut [u32; 3],
        literals: Literals<'_>,
        scope: SequenceOutputScope<'_>,
    ) -> Result<(), DecompressError> {
        decode_sequences_dispatch(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            self,
            scope,
        )
    }
}

/// A caller's buffer and the bytes decoded into it so far. Bytes past
/// `len` hold whatever the caller left there, or scratch from the copies.
pub(crate) struct SliceOutput<'a> {
    buf: &'a mut [u8],
    len: usize,
}

impl<'a> SliceOutput<'a> {
    pub(crate) fn new(buf: &'a mut [u8]) -> Self {
        Self { buf, len: 0 }
    }

    /// Bytes still free.
    pub(crate) fn free(&self) -> usize {
        self.buf.len() - self.len
    }
}

impl FrameOutput for SliceOutput<'_> {
    #[inline(always)]
    fn len(&self) -> usize {
        self.len
    }

    #[inline(always)]
    fn tail(&self, start: usize) -> &[u8] {
        &self.buf[start..self.len]
    }

    #[inline(always)]
    fn reserve_frame(&mut self, _size: usize) {}

    #[inline(always)]
    fn push(&mut self, bytes: &[u8]) {
        let end = self.len + bytes.len();
        self.buf[self.len..end].copy_from_slice(bytes);
        self.len = end;
    }

    #[inline(always)]
    fn push_fill(&mut self, byte: u8, count: usize) {
        let end = self.len + count;
        self.buf[self.len..end].fill(byte);
        self.len = end;
    }

    #[inline(always)]
    fn truncate(&mut self, len: usize) {
        self.len = self.len.min(len);
    }

    /// Nothing to zero: all the room is there at once.
    #[inline(always)]
    fn first_room(_guess: usize, max_block: usize) -> usize {
        max_block
    }

    #[inline(always)]
    fn decode_sequences(
        &mut self,
        seq_data: &[u8],
        num_sequences: u32,
        seq_tables: &SequenceDecodeTables,
        rep_offsets: &mut [u32; 3],
        literals: Literals<'_>,
        scope: SequenceOutputScope<'_>,
    ) -> Result<(), DecompressError> {
        decode_sequences_dispatch_slice(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            self.buf,
            &mut self.len,
            scope,
        )
    }
}

/// Decompresses every frame in `input` into `output`, skipping skippable
/// frames. Returns the number of bytes written.
///
/// Fails with [`DecompressError::OutputTooSmall`] if the output does not
/// fit in `output`. Bytes past the returned length may be overwritten.
pub fn decompress_to_slice(input: &[u8], output: &mut [u8]) -> Result<usize, DecompressError> {
    let mut ws = Box::new(BlockDecodeWorkspace::new());
    decompress_to_slice_with_workspace(input, output, None, &mut ws)
}

/// [`decompress_to_slice`] with a dictionary and a workspace.
pub(crate) fn decompress_to_slice_with_workspace(
    input: &[u8],
    output: &mut [u8],
    dict: Option<&zrip_core::dict::Dictionary>,
    ws: &mut BlockDecodeWorkspace,
) -> Result<usize, DecompressError> {
    let mut out = SliceOutput::new(output);
    let mut offset = 0;
    while offset < input.len() {
        let remaining = &input[offset..];
        if let Some(skip_len) = skip_skippable_frame(remaining) {
            offset += skip_len;
            continue;
        }
        let frame_limit = out.free();
        offset += decompress_frame(remaining, &mut out, frame_limit, dict, ws)?;
    }
    Ok(out.len)
}

/// Decompresses every frame in `input`, skipping skippable frames.
///
/// The output size is unbounded ([`DEFAULT_DECOMPRESS_LIMIT`]). Use
/// [`decompress_with_limit`] for untrusted input.
pub fn decompress(input: &[u8]) -> Result<Vec<u8>, DecompressError> {
    decompress_with_dict_and_limit(input, None, zrip_core::DEFAULT_DECOMPRESS_LIMIT)
}

/// Decompress with an explicit output size limit.
///
/// Returns [`DecompressError::OutputTooSmall`] if the decompressed output would
/// exceed `max_output_size` bytes. Use [`SAFE_DECOMPRESS_LIMIT`] when
/// processing untrusted input to prevent memory exhaustion attacks.
pub fn decompress_with_limit(
    input: &[u8],
    max_output_size: usize,
) -> Result<Vec<u8>, DecompressError> {
    decompress_with_dict_and_limit(input, None, max_output_size)
}

/// Decompresses every frame in `input` and appends the output to `output`.
/// Returns the number of bytes appended.
pub fn decompress_into(input: &[u8], output: &mut Vec<u8>) -> Result<usize, DecompressError> {
    let max_output = zrip_core::DEFAULT_DECOMPRESS_LIMIT;
    // On the stack: a one-shot call saves the allocation.
    let mut ws = BlockDecodeWorkspace::new();
    let start = output.len();
    let mut offset = 0;
    while offset < input.len() {
        let remaining = &input[offset..];
        if let Some(skip_len) = skip_skippable_frame(remaining) {
            offset += skip_len;
            continue;
        }
        let frame_limit = remaining_output_limit(output.len(), start, max_output)?;
        let consumed = decompress_frame(remaining, output, frame_limit, None, &mut ws)?;
        offset += consumed;
    }
    Ok(output.len() - start)
}

/// What a single-frame decode used and wrote
/// ([`decompress_frame_into`], [`DecompressContext::decompress_frame_into`](crate::context::DecompressContext::decompress_frame_into)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodedFrame {
    /// Input bytes the frame took, skippable frames before it included.
    /// The rest of the input was not read.
    pub consumed: usize,
    /// Output bytes appended.
    pub produced: usize,
}

/// Decodes the first zstd frame in `input` and appends at most
/// `max_output` bytes of its output to `output`. Skippable frames before
/// it are skipped. Bytes after the frame are not read, so trailing padding
/// or further frames do not fail the call, as in ruzstd and libtiff.
///
/// [`decompress`] decodes every frame instead, and fails on bytes after the
/// last one. To split a buffer without decoding,
/// [`find_frame_compressed_size`](frame::find_frame_compressed_size)
/// gives the size of its first frame.
///
/// Fails with [`DecompressError::InputExhausted`] if `input` holds no zstd
/// frame (it is empty or has only skippable frames), with
/// [`DecompressError::OutputTooSmall`] past `max_output`, and as
/// [`decompress`] does on a malformed frame or a wrong checksum. On error,
/// `output` keeps its old length.
pub fn decompress_frame_into(
    input: &[u8],
    output: &mut Vec<u8>,
    max_output: usize,
) -> Result<DecodedFrame, DecompressError> {
    let mut ws = Box::new(BlockDecodeWorkspace::new());
    decompress_first_frame(input, output, max_output, None, &mut ws)
}

/// [`decompress_frame_into`] with a dictionary and a workspace.
pub(crate) fn decompress_first_frame(
    input: &[u8],
    output: &mut Vec<u8>,
    max_output: usize,
    dict: Option<&zrip_core::dict::Dictionary>,
    ws: &mut BlockDecodeWorkspace,
) -> Result<DecodedFrame, DecompressError> {
    let mut offset = 0;
    while let Some(skip_len) = skip_skippable_frame(&input[offset..]) {
        offset += skip_len;
    }
    if offset == input.len() {
        return Err(DecompressError::InputExhausted);
    }
    let start = output.len();
    match decompress_frame(&input[offset..], output, max_output, dict, ws) {
        Ok(consumed) => Ok(DecodedFrame {
            consumed: offset + consumed,
            produced: output.len() - start,
        }),
        Err(err) => {
            output.truncate(start);
            Err(err)
        }
    }
}

/// Like [`decompress`], with an optional dictionary.
///
/// A frame that names a dictionary ID fails with
/// [`DecompressError::DictRequired`] without `dict`, and with
/// [`DecompressError::DictMismatch`] if `dict` has another ID.
pub fn decompress_with_dict(
    input: &[u8],
    dict: Option<&zrip_core::dict::Dictionary>,
) -> Result<Vec<u8>, DecompressError> {
    decompress_with_dict_and_limit(input, dict, zrip_core::DEFAULT_DECOMPRESS_LIMIT)
}

/// Like [`decompress_with_dict`], with an output size limit.
///
/// Fails with [`DecompressError::OutputTooSmall`] once the output would
/// exceed `max_output_size` bytes.
pub fn decompress_with_dict_and_limit(
    input: &[u8],
    dict: Option<&zrip_core::dict::Dictionary>,
    max_output_size: usize,
) -> Result<Vec<u8>, DecompressError> {
    let mut output = Vec::new();
    // On the stack: a one-shot call saves the allocation.
    let mut ws = BlockDecodeWorkspace::new();
    let mut offset = 0;

    while offset < input.len() {
        let remaining = &input[offset..];
        if let Some(skip_len) = skip_skippable_frame(remaining) {
            offset += skip_len;
            continue;
        }
        let frame_limit = remaining_output_limit(output.len(), 0, max_output_size)?;
        let consumed = decompress_frame(remaining, &mut output, frame_limit, dict, &mut ws)?;
        offset += consumed;
    }

    Ok(output)
}

/// Decodes the frame at the start of `input`, magic included, and appends
/// at most `max_output` bytes to `output`. Returns the input bytes consumed.
pub(crate) fn decompress_frame<O: FrameOutput>(
    input: &[u8],
    output: &mut O,
    max_output: usize,
    dict: Option<&zrip_core::dict::Dictionary>,
    ws: &mut BlockDecodeWorkspace,
) -> Result<usize, DecompressError> {
    let header = parse_frame_header(input)?;
    decompress_frame_with_header(input, output, max_output, dict, ws, header)
}

/// Like `decompress_frame`, for a frame whose magic number was stripped.
#[cfg(feature = "alloc")]
pub(crate) fn decompress_frame_after_magic(
    input: &[u8],
    output: &mut Vec<u8>,
    max_output: usize,
    dict: Option<&zrip_core::dict::Dictionary>,
    ws: &mut BlockDecodeWorkspace,
) -> Result<usize, DecompressError> {
    let header = parse_frame_header_after_magic(input, 0)?;
    decompress_frame_with_header(input, output, max_output, dict, ws, header)
}

fn decompress_frame_with_header<O: FrameOutput>(
    input: &[u8],
    output: &mut O,
    max_output: usize,
    dict: Option<&zrip_core::dict::Dictionary>,
    ws: &mut BlockDecodeWorkspace,
    header: FrameHeader,
) -> Result<usize, DecompressError> {
    // No window cap here: one-shot output is the history, so the window
    // doesn't bound memory; `max_output` does. Streaming decoders cap it.
    if let Some(frame_dict_id) = header.dict_id {
        match dict {
            Some(d) if d.id() == frame_dict_id => {}
            Some(d) => {
                return Err(DecompressError::DictMismatch {
                    expected: frame_dict_id,
                    got: d.id(),
                });
            }
            None => return Err(DecompressError::DictRequired),
        }
    }

    // A frame may not write more than it declares, so its declared size is
    // its output limit. Each block then reserves at most the bytes still to
    // come, and the reservation up front covers the whole frame.
    let (max_output, overrun) = match header.frame_content_size {
        Some(fcs) => {
            let fcs = usize::try_from(fcs)
                .ok()
                .filter(|&fcs| fcs <= max_output)
                .ok_or(DecompressError::OutputTooSmall)?;
            // Trust the declared size up to 128 MiB, so a forged header
            // cannot force a huge allocation.
            let hint = fcs.min(MAX_WINDOW_SIZE as usize);
            output.reserve_frame(hint);
            (fcs, DecompressError::FrameSizeMismatch)
        }
        None => (max_output, DecompressError::OutputTooSmall),
    };

    let mut offset = header.header_size;
    let output_start = output.len();
    let block_size_max = header
        .window_size
        .min(zrip_core::frame::MAX_BLOCK_SIZE as u64) as usize;

    let dict_history: &[u8] = if let Some(d) = dict { d.content() } else { &[] };

    let mut seq_tables = None;
    let mut rep_offsets = [1u32, 4, 8];
    initial_huffman_state(ws, dict);

    let mut hasher = if header.content_checksum {
        Some(Xxh64State::new(0))
    } else {
        None
    };

    loop {
        if offset + 3 > input.len() {
            return Err(DecompressError::InputExhausted);
        }
        let block_header = parse_block_header(&input[offset..])?;
        offset += 3;

        let block_size = block_header.block_size as usize;

        // `Block_Maximum_Size`: the window, at most 128 KiB. It bounds every
        // block: the compressed size, and the output of raw and RLE blocks.
        if block_size > block_size_max {
            return Err(DecompressError::BlockTooLarge);
        }

        let block_output_start = output.len();
        match block_header.block_type {
            BlockType::Raw => {
                if offset + block_size > input.len() {
                    return Err(DecompressError::InputExhausted);
                }
                if output.len() - output_start + block_size > max_output {
                    return Err(overrun);
                }
                output.push(&input[offset..offset + block_size]);
                offset += block_size;
            }
            BlockType::Rle => {
                if offset >= input.len() {
                    return Err(DecompressError::InputExhausted);
                }
                if output.len() - output_start + block_size > max_output {
                    return Err(overrun);
                }
                let byte = input[offset];
                output.push_fill(byte, block_size);
                offset += 1;
            }
            BlockType::Compressed => {
                if offset + block_size > input.len() {
                    return Err(DecompressError::InputExhausted);
                }
                if seq_tables.is_none() {
                    // A frame that failed after taking the tables dropped
                    // them; fresh tables do not match the table cache.
                    let mut initial_tables = ws.seq_tables.take().unwrap_or_else(|| {
                        ws.seq_tables_replaced();
                        Box::new(SequenceDecodeTables::new_default())
                    });
                    let initial_rep_offsets =
                        initial_sequence_state(initial_tables.as_mut(), ws, dict);
                    seq_tables = Some(initial_tables);
                    rep_offsets = initial_rep_offsets;
                }
                let block_data = &input[offset..offset + block_size];
                decode_compressed_block(
                    block_data,
                    output,
                    output_start,
                    max_output,
                    block_size_max,
                    seq_tables
                        .as_deref_mut()
                        .expect("sequence tables are initialized before compressed blocks"),
                    &mut rep_offsets,
                    ws,
                    dict_history,
                )
                .map_err(|err| {
                    if err == DecompressError::OutputTooSmall {
                        overrun.clone()
                    } else {
                        err
                    }
                })?;
                offset += block_size;
            }
        }
        // As in C zstd, `Block_Maximum_Size` bounds every block's output.
        if output.len() - block_output_start > block_size_max {
            return Err(DecompressError::BlockTooLarge);
        }
        if let Some(ref mut hasher) = hasher {
            hasher.update(output.tail(block_output_start));
        }

        if block_header.last_block {
            break;
        }
    }

    if let Some(tables) = seq_tables.take() {
        ws.seq_tables = Some(tables);
    }

    if let Some(ref mut hasher) = hasher {
        let hash = hasher.finish();
        // The frame stores the low 32 bits of XXH64 with seed 0.
        let expected_checksum = (hash & 0xFFFF_FFFF) as u32;

        if offset + 4 > input.len() {
            return Err(DecompressError::InputExhausted);
        }
        let stored_checksum = u32::from_le_bytes([
            input[offset],
            input[offset + 1],
            input[offset + 2],
            input[offset + 3],
        ]);
        offset += 4;

        if expected_checksum != stored_checksum {
            return Err(DecompressError::ChecksumMismatch {
                expected: stored_checksum,
                got: expected_checksum,
            });
        }
    }

    if let Some(fcs) = header.frame_content_size
        && (output.len() - output_start) as u64 != fcs
    {
        return Err(DecompressError::FrameSizeMismatch);
    }

    Ok(offset)
}

/// Sets up the Huffman table for a frame: the dictionary's, or none, so
/// treeless literals fail until a block sets one.
#[inline]
pub(crate) fn initial_huffman_state(
    ws: &mut BlockDecodeWorkspace,
    dict: Option<&zrip_core::dict::Dictionary>,
) {
    ws.reset_huffman_state();
    if let Some((ref t, l)) = ws.cached_dict_huf {
        // Frames that only reuse the dictionary's table leave it in place.
        if !ws.huf_is_dict {
            ws.huf_table.clear();
            ws.huf_table.extend_from_slice(t);
            ws.huffman_table_replaced();
            ws.huf_is_dict = true;
        }
        ws.huf_table_log = l;
        ws.huf_valid = true;
    } else if let Some(d) = dict
        && let Some((t, l)) = d.huf_table()
    {
        ws.huf_table.clear();
        ws.huf_table.extend_from_slice(t);
        ws.huf_table_log = l;
        ws.huf_valid = true;
        ws.huffman_table_replaced();
    }
}

/// Sets up `tables` for a frame's first compressed block. Returns the
/// frame's initial repeat offsets: the dictionary's, or RFC 8878's.
pub(crate) fn initial_sequence_state(
    tables: &mut SequenceDecodeTables,
    ws: &mut BlockDecodeWorkspace,
    dict: Option<&zrip_core::dict::Dictionary>,
) -> [u32; 3] {
    if let Some(ref cached) = ws.cached_dict_tables {
        tables.start_dict_frame(cached);
        ws.cached_dict_rep
    } else if let Some(d) = dict {
        tables.reset_default();
        ws.seq_tables_replaced();
        tables.load_dict(d);
        *d.rep_offsets()
    } else {
        tables.clear_repeat_flags();
        [1u32, 4, 8]
    }
}

/// Match bytes a block's first room allows per byte of its sequence section.
/// A sequence takes two to three bytes there, so only blocks whose matches
/// average well over 100 bytes write more.
const ROOM_PER_SEQUENCE_BYTE: usize = 64;

/// Decodes one compressed block body and appends its output. Fails with
/// `OutputTooSmall` past `max_output` bytes since `output_start`, and with
/// `BlockTooLarge` past `block_size_max`, the frame's `Block_Maximum_Size`,
/// which also bounds the literals.
#[allow(clippy::too_many_arguments)]
fn decode_compressed_block<O: FrameOutput>(
    data: &[u8],
    output: &mut O,
    output_start: usize,
    max_output: usize,
    block_size_max: usize,
    seq_tables: &mut SequenceDecodeTables,
    rep_offsets: &mut [u32; 3],
    ws: &mut BlockDecodeWorkspace,
    dict_history: &[u8],
) -> Result<(), DecompressError> {
    let (lit_consumed, lits_at) = decode_literals_ws(data, ws, block_size_max)?;

    let remaining = &data[lit_consumed..];

    // As in C zstd, the sequence count is required, and a block without
    // sequences ends right after it.
    let (num_sequences, seq_count_size) = parse_sequence_count(remaining)?;
    if num_sequences == 0 {
        if remaining.len() != seq_count_size {
            return Err(DecompressError::CorruptSequences);
        }
        let lits = lits_at.resolve(data, &ws.literal_buf).as_slice();
        if output.len() - output_start + lits.len() > max_output {
            return Err(DecompressError::OutputTooSmall);
        }
        output.push(lits);
        return Ok(());
    }

    let table_data = &remaining[seq_count_size..];
    let tables_consumed = parse_sequence_tables_ws(table_data, seq_tables, ws)?;
    let seq_tables = seq_tables.for_block(ws.cached_dict_tables.as_deref());

    let seq_data = &table_data[tables_consumed..];

    let before = output.len();
    let room = remaining_output_limit(output.len(), output_start, max_output)?;
    let max_block = room.min(block_size_max);
    let literals = lits_at.resolve(data, &ws.literal_buf);

    // The sequence loop zeroes the block's room up front. The room starts
    // at a guess from the block's size, so a small block zeroes little even
    // when the frame does not tell its size. A block that writes more
    // starts over with all the room it may use.
    let first_rep_offsets = *rep_offsets;
    let mut max_block_output = O::first_room(
        seq_data
            .len()
            .saturating_mul(ROOM_PER_SEQUENCE_BYTE)
            .saturating_add(literals.len()),
        max_block,
    );
    loop {
        let scope = SequenceOutputScope {
            output_base: output_start,
            max_block_output,
            history: dict_history,
        };
        let result = output.decode_sequences(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            scope,
        );
        match result {
            Err(DecompressError::BlockTooLarge) if max_block_output < max_block => {
                output.truncate(before);
                // A lone sequence sets its repeat offsets before it runs.
                *rep_offsets = first_rep_offsets;
                max_block_output = max_block;
            }
            // The output limit, not the block's maximum, ran out.
            Err(DecompressError::BlockTooLarge) if room <= block_size_max => {
                return Err(DecompressError::OutputTooSmall);
            }
            result => return result,
        }
    }
}

/// Decodes and executes a block's sequences. Runs once per block.
///
/// Kept out of line: inlined, the SIMD kernel's code depends on the size of
/// its caller. Dropping a cold check from `decompress_frame_with_header` let
/// LLVM inline the AVX2 kernel there, and decoding got 9% slower.
#[inline(never)]
pub(crate) fn decode_sequences_dispatch(
    seq_data: &[u8],
    num_sequences: u32,
    seq_tables: &SequenceDecodeTables,
    rep_offsets: &mut [u32; 3],
    literals: Literals<'_>,
    output: &mut Vec<u8>,
    scope: SequenceOutputScope<'_>,
) -> Result<(), DecompressError> {
    // A lone sequence, common in tiny payloads, skips the loop's setup.
    // Without history, both paths drop the dictionary checks.
    if num_sequences == 1 {
        let literals = literals.as_slice();
        return simd_body!(if scope.history.is_empty() {
            decode_execute_single_sequence::<false>(
                seq_data,
                seq_tables,
                rep_offsets,
                literals,
                output,
                scope,
            )
        } else {
            decode_execute_single_sequence::<true>(
                seq_data,
                seq_tables,
                rep_offsets,
                literals,
                output,
                scope,
            )
        });
    }

    if !scope.near_history(output.len(), num_sequences) {
        decode_sequences_loop::<false>(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            output,
            scope,
        )
    } else {
        decode_sequences_loop::<true>(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            output,
            scope,
        )
    }
}

/// The sequence loop of [`decode_sequences_dispatch`], one function for each
/// `NEAR_HISTORY`: in a shared one, the two loops change each other's code.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(
    not(all(feature = "std", feature = "simd", not(feature = "paranoid"))),
    inline(never)
)]
fn decode_sequences_loop<const NEAR_HISTORY: bool>(
    seq_data: &[u8],
    num_sequences: u32,
    seq_tables: &SequenceDecodeTables,
    rep_offsets: &mut [u32; 3],
    literals: Literals<'_>,
    output: &mut Vec<u8>,
    scope: SequenceOutputScope<'_>,
) -> Result<(), DecompressError> {
    #[cfg(all(feature = "std", feature = "simd", not(feature = "paranoid")))]
    {
        let level = fearless_simd::Level::new();
        return fearless_simd::dispatch!(level, _simd => decode_execute_sequences::<NEAR_HISTORY>(seq_data, num_sequences, seq_tables, rep_offsets, literals, output, scope));
    }

    // Scalar build: no `std`, no `simd`, or `paranoid`.
    #[allow(unreachable_code)]
    decode_execute_sequences::<NEAR_HISTORY>(
        seq_data,
        num_sequences,
        seq_tables,
        rep_offsets,
        literals,
        output,
        scope,
    )
}

/// [`decode_sequences_dispatch`] into a caller's buffer: the block starts at
/// `*len` in `output`, and `*len` is set to where the output ends
/// ([`decode_execute_sequences_slice`]). Runs once per block.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_sequences_dispatch_slice(
    seq_data: &[u8],
    num_sequences: u32,
    seq_tables: &SequenceDecodeTables,
    rep_offsets: &mut [u32; 3],
    literals: Literals<'_>,
    output: &mut [u8],
    len: &mut usize,
    scope: SequenceOutputScope<'_>,
) -> Result<(), DecompressError> {
    if !scope.near_history(*len, num_sequences) {
        decode_sequences_loop_slice::<false>(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            output,
            len,
            scope,
        )
    } else {
        decode_sequences_loop_slice::<true>(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            output,
            len,
            scope,
        )
    }
}

/// The sequence loop of [`decode_sequences_dispatch_slice`], one function for each
/// `NEAR_HISTORY`: in a shared one, the two loops change each other's code.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(not(all(feature = "std", feature = "simd")), inline(never))]
fn decode_sequences_loop_slice<const NEAR_HISTORY: bool>(
    seq_data: &[u8],
    num_sequences: u32,
    seq_tables: &SequenceDecodeTables,
    rep_offsets: &mut [u32; 3],
    literals: Literals<'_>,
    output: &mut [u8],
    len: &mut usize,
    scope: SequenceOutputScope<'_>,
) -> Result<(), DecompressError> {
    #[cfg(all(feature = "std", feature = "simd"))]
    {
        let level = fearless_simd::Level::new();
        return fearless_simd::dispatch!(level, _simd => decode_execute_sequences_slice::<NEAR_HISTORY>(seq_data, num_sequences, seq_tables, rep_offsets, literals, output, len, scope));
    }

    // Scalar build: no `std` or no `simd`.
    #[allow(unreachable_code)]
    decode_execute_sequences_slice::<NEAR_HISTORY>(
        seq_data,
        num_sequences,
        seq_tables,
        rep_offsets,
        literals,
        output,
        len,
        scope,
    )
}

/// [`decode_sequences_dispatch`] into a streaming history: the block starts
/// at `*len` in `output`, the room past its output stays for the next
/// block, and `*len` is set to where the output ends
/// ([`decode_execute_sequences_room`]). Runs once per block.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn decode_sequences_dispatch_room(
    seq_data: &[u8],
    num_sequences: u32,
    seq_tables: &SequenceDecodeTables,
    rep_offsets: &mut [u32; 3],
    literals: Literals<'_>,
    output: &mut Vec<u8>,
    len: &mut usize,
    scope: SequenceOutputScope<'_>,
) -> Result<(), DecompressError> {
    // A lone sequence appends to the output, so it takes the one-shot path
    // only when no room follows the output.
    if num_sequences == 1 && *len == output.len() {
        let result = decode_sequences_dispatch(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            output,
            scope,
        );
        *len = output.len();
        return result;
    }

    if !scope.near_history(*len, num_sequences) {
        decode_sequences_loop_room::<false>(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            output,
            len,
            scope,
        )
    } else {
        decode_sequences_loop_room::<true>(
            seq_data,
            num_sequences,
            seq_tables,
            rep_offsets,
            literals,
            output,
            len,
            scope,
        )
    }
}

/// The sequence loop of [`decode_sequences_dispatch_room`], one function for each
/// `NEAR_HISTORY`: in a shared one, the two loops change each other's code.
#[allow(clippy::too_many_arguments)]
#[cfg_attr(
    not(all(feature = "std", feature = "simd", not(feature = "paranoid"))),
    inline(never)
)]
fn decode_sequences_loop_room<const NEAR_HISTORY: bool>(
    seq_data: &[u8],
    num_sequences: u32,
    seq_tables: &SequenceDecodeTables,
    rep_offsets: &mut [u32; 3],
    literals: Literals<'_>,
    output: &mut Vec<u8>,
    len: &mut usize,
    scope: SequenceOutputScope<'_>,
) -> Result<(), DecompressError> {
    #[cfg(all(feature = "std", feature = "simd", not(feature = "paranoid")))]
    {
        let level = fearless_simd::Level::new();
        return fearless_simd::dispatch!(level, _simd => decode_execute_sequences_room::<NEAR_HISTORY>(seq_data, num_sequences, seq_tables, rep_offsets, literals, output, len, scope));
    }

    // Scalar build: no `std`, no `simd`, or `paranoid`.
    #[allow(unreachable_code)]
    decode_execute_sequences_room::<NEAR_HISTORY>(
        seq_data,
        num_sequences,
        seq_tables,
        rep_offsets,
        literals,
        output,
        len,
        scope,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    fn push_block_header(out: &mut Vec<u8>, last: bool, block_type: u32, block_size: usize) {
        let raw = ((block_size as u32) << 3) | (block_type << 1) | u32::from(last);
        out.push(raw as u8);
        out.push((raw >> 8) as u8);
        out.push((raw >> 16) as u8);
    }

    #[test]
    fn decompresses_frame_after_magic() {
        let mut frame = Vec::new();
        frame.push(0x20);
        frame.push(5);
        push_block_header(&mut frame, true, 0, 5);
        frame.extend_from_slice(b"hello");

        let mut output = Vec::new();
        let mut ws = BlockDecodeWorkspace::new();
        let consumed =
            decompress_frame_after_magic(&frame, &mut output, usize::MAX, None, &mut ws).unwrap();
        assert_eq!(consumed, frame.len());
        assert_eq!(output, b"hello");
    }

    #[test]
    fn frame_reset_keeps_explicit_huffman_cache() {
        let mut ws = BlockDecodeWorkspace::new();
        ws.huf_valid = true;
        ws.huf_last_weights_valid = true;
        ws.huf_last_weights.extend_from_slice(&[1, 2, 3]);

        ws.reset_huffman_state();

        assert!(!ws.huf_valid);
        assert!(ws.huf_last_weights_valid);
        assert_eq!(ws.huf_last_weights, [1, 2, 3]);
    }

    #[cfg(feature = "std")]
    #[test]
    fn stream_decoders_are_small_to_move() {
        // Callers move decoders into readers, enums and results, and each
        // move copies the whole value.
        assert!(core::mem::size_of::<streaming::FrameDecoder<&[u8]>>() <= 128);
        assert!(core::mem::size_of::<push::PushDecoder>() <= 128);
    }
}

#[cfg(test)]
mod safety_tests {
    use super::*;
    use alloc::vec::Vec;
    use zrip_core::bitstream::writer::BitWriter;
    use zrip_core::frame::{MAX_BLOCK_SIZE, ZSTD_MAGIC};

    fn push_block_header(out: &mut Vec<u8>, last: bool, block_type: u32, block_size: usize) {
        let raw = ((block_size as u32) << 3) | (block_type << 1) | u32::from(last);
        out.push(raw as u8);
        out.push((raw >> 8) as u8);
        out.push((raw >> 16) as u8);
    }

    fn frame_with_oversized_compressed_block_output() -> Vec<u8> {
        let mut frame = Vec::new();
        frame.extend_from_slice(&ZSTD_MAGIC.to_le_bytes());
        frame.push(0x00);
        frame.push(0x00);

        push_block_header(&mut frame, false, 0, 1);
        frame.push(b'A');

        let mut block = Vec::new();
        let trailing_literals = 65usize;
        block.push(0x04 | (((trailing_literals & 0x0f) as u8) << 4));
        block.push((trailing_literals >> 4) as u8);
        block.extend(core::iter::repeat_n(b'B', trailing_literals));

        block.push(1);
        block.push(0x54);
        block.extend_from_slice(&[0, 2, 52]);

        let mut seq_bits = BitWriter::new();
        let ml_extra = MAX_BLOCK_SIZE as u32 - 65_539;
        seq_bits.write_bits(ml_extra, 16);
        seq_bits.write_bits(0, 2);
        seq_bits.close_reverse_stream();
        block.extend_from_slice(&seq_bits.into_bytes());

        push_block_header(&mut frame, true, 2, block.len());
        frame.extend_from_slice(&block);
        frame
    }

    #[test]
    fn compressed_block_rejects_trailing_literals_over_block_limit() {
        let frame = frame_with_oversized_compressed_block_output();
        assert!(decompress(&frame).is_err());
    }

    /// A frame of a raw block and a compressed block whose `count` sequences
    /// each copy three bytes from offset 3, with a sequence bitstream that
    /// holds the offset bits of only the first `with_bits` of them.
    fn frame_with_short_sequence_stream(count: u8, with_bits: u8) -> Vec<u8> {
        let mut frame = Vec::new();
        frame.extend_from_slice(&ZSTD_MAGIC.to_le_bytes());
        frame.push(0x00);
        frame.push(0x00);

        push_block_header(&mut frame, false, 0, 8);
        frame.extend_from_slice(b"ABCDEFGH");

        let mut block = Vec::new();
        // Raw literals "xy", then RLE tables: literal length code 0, offset
        // code 2 (two extra bits) and match length code 0.
        block.push(2 << 3);
        block.extend_from_slice(b"xy");
        block.push(count);
        block.push(0x54);
        block.extend_from_slice(&[0, 2, 0]);
        let mut seq_bits = BitWriter::new();
        // Offset value 4 + 2: offset 3.
        for _ in 0..with_bits {
            seq_bits.write_bits(2, 2);
        }
        seq_bits.close_reverse_stream();
        block.extend_from_slice(&seq_bits.into_bytes());

        push_block_header(&mut frame, true, 2, block.len());
        frame.extend_from_slice(&block);
        frame
    }

    #[test]
    fn sequence_streams_that_read_past_their_start_are_rejected() {
        assert_eq!(
            decompress(&frame_with_short_sequence_stream(1, 1)).unwrap(),
            b"ABCDEFGHFGHxy"
        );
        assert_eq!(
            decompress(&frame_with_short_sequence_stream(2, 1)),
            Err(DecompressError::CorruptSequences)
        );
        // A block with one sequence takes its own path.
        assert_eq!(
            decompress(&frame_with_short_sequence_stream(1, 0)),
            Err(DecompressError::CorruptSequences)
        );
    }
}
