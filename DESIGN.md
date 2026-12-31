# Design

zrip is a zstd codec in safe Rust. It encodes levels -7 to 4, the Fast and
DFast strategies, and decodes any standard zstd frame. Its niche is fast
compression for transfers, the role of LZ4, with standard zstd frames and
better ratios.

This file gives the high-level design. [SAFETY.md](SAFETY.md) covers the
no-`unsafe` approach, [DEVELOPMENT.md](DEVELOPMENT.md) build, test and
benchmark commands.

## Crates

| Crate | Path | Role |
|-------|------|------|
| `zrip-core` | `crates/core` | Bitstreams, FSE, Huffman, frame headers, XXH64, dictionary training |
| `zrip-encode` | `crates/encode` | Match finders, block encoder, streaming encoder, LDM, adaptive level |
| `zrip-decode` | `crates/decode` | Block and sequence decoding, streaming decoder |
| `zrip` | `src/lib.rs` | Facade that re-exports the public API |

Everything builds with `no_std` + `alloc`. Frames, streaming, LDM and
dictionary training need `std`. The `jsr/` and `npm/` packages wrap the
same code as WebAssembly.

## Encoder

### Pipeline

```
compress -> level_params_for_size -> per 128 KiB block:
  Fast or DFast match finder -> sequences
  -> block encoder: literals (raw or Huffman) + sequences (FSE)
  -> compressed block, or raw block if it saves under 1/64
```

Blocks under 7 bytes skip the match finder and go out raw, as in C zstd:
their block header and one sequence take as many bytes as the raw block.

`CompressContext` owns the hash tables, sequence buffer and block workspace,
and reuses them across calls.

Hash tables hold `u32` positions. When a block would pass that range, the
block loops move the tables down to one window behind it (`rebase.rs`), and
the finders search from there.

### Levels

Parameters start from C zstd's `ZSTD_defaultCParameters`, except L-7 to L-3.
L-2 to L4 are retuned to search less in long literal runs.
Level 0 maps to level 1. Level -8 runs as L-7. Small inputs clamp the hash
and window logs to the input size, so tables stay cheap to clear.

| Level | Strategy | Hash table | Window | Min match | Target | Search strength |
|------:|:---------|:-----------|:-------|:---------:|-------:|----------------:|
| -7 | Fast | 32 KiB | 512 KiB | 8 | 2 | 4 |
| -6 | Fast | 32 KiB | 512 KiB | 8 | 5 | 4 |
| -5 | Fast | 32 KiB | 512 KiB | 8 | 4 | 4 |
| -4 | Fast | 32 KiB | 512 KiB | 8 | 2 | 4 |
| -3 | Fast | 64 KiB | 512 KiB | 8 | 2 | 4 |
| -2 | Fast | 64 KiB | 512 KiB | 7 | 2 | 4 |
| -1 | Fast | 64 KiB | 512 KiB | 7 | 2 | 5 |
| 1 | Fast | 64 KiB | 512 KiB | 7 | 1 | 4 |
| 2 | Fast | 128 KiB | 1 MiB | 7 | 1 | 4 |
| 3 | DFast | 512 + 256 KiB | 2 MiB | 5 | 1 | 0 |
| 4 | DFast | 1 + 2 MiB | 16 MiB | 5 | 1 | 3 |

`Target` sets the search step. The step grows by one every
`1 << search_strength` bytes without a match.

- **L-7** aims at LZ4: raw literals and matches of eight bytes or more, so
  frames hold few sequences, no Huffman tables, and decode fast. Matches are
  its only compression, so it grows its step slower than C's negative
  levels. A 64 KiB table gained as much ratio, but missed the cache so often
  that L-6 encoded highly compressible data faster.
- **L-6 to L-3** hash 8 bytes at shorter steps than C's negative levels.
  Longer matches leave fewer bytes to Huffman coding, the costly part. L-3
  searches as L-4 does, in a table twice the size.
- **L-2 to L2** grow their step faster than C, so long literal runs cost
  fewer probes. Frequent matches keep the initial step and most of the ratio.
  L1 and L2 hash seven bytes to favor longer matches.
- **Small inputs at L1 to L4.** As C zstd picks parameters by input size,
  inputs of up to 16 KiB search with their own settings. L1 hashes six
  bytes and L2 five (C's L1): seven-byte hashes missed the short repeats of
  such inputs, and L1 wrote 11.5% more than C on 4 KiB blocks of metric
  points. Up to 2 KiB, L2 hashes six bytes in a table twice the input's
  size and L3 searches denser up to 1 KiB, so L2 stays below L3. From 16
  to 256 KiB, L2 grows its step slower than L1, which it matched there.
- **L3 and L4** list the search strength for inputs above 256 KiB. L3 grows
  its step after each unsuccessful probe. One-shot calls and `CompressContext`
  use 4 (L3) and 6 (L4) for inputs up to 256 KiB, not counting a dictionary,
  because sparse initial tables cost too much ratio there. `FrameEncoder` does
  not know its input size and always uses the listed values.

### Fast match finder (`fast.rs`)

A port of C zstd's four-cursor `ZSTD_compressBlock_fast_noDict_generic`. Each
iteration probes two positions and reuses hashes across them. The rep offset
is checked at the step-ahead cursor. After a match, a loop takes rep matches
with no literals in between. Const generics fix the hash width (`MLS`) and,
for common table sizes, the hash log, so the hash shift is a constant and
table indexes need no bounds checks.

MLS 5 to 7 set only the hash width; a match needs four equal bytes, as in C.
MLS 8 is zrip's own and needs eight. A block that finds too few matches goes
out raw.

### Arrays of 8-byte values (`records.rs`)

Timestamps, IDs and pointers share their high bytes with the value before
them. Those matches are 3 to 5 bytes long at distance 8, so a 7-byte hash
cannot find them and the growing step skips them. Before a Fast block with
`min_match` 7, `Layout::detect` compares 64 samples with the values before
them, and leaves after 8 for most other data. If the block is such an array,
`compress_block` goes value by value: it looks the whole value up in the Fast
hash table, and else matches its shared bytes at distance 8.

L-2 skips that lookup. It would make the taxi data set's timestamp columns
about 7% smaller there, but they would take 1.5 times as long to compress and
1.25 times as long to decompress. The other levels keep it: without it,
columns whose values repeat, but not next to each other, grow by up to half.
No rule for single blocks replaced this choice, as the share of repeated
values often only shows late in a block.

No Silesia file holds such arrays, so the charts do not cover this search.
`tests/columns.rs` compares generated columns with C zstd, and the
performance gate has `columns_*` cases.

The Fast search keeps blocks with few distinct values and arrays of 16-byte
integers, where it finds longer matches.

### DFast match finder (`dfast.rs`)

Follows C zstd's `ZSTD_compressBlock_doubleFast`: a long table of 8-byte
hashes and a short table of `min_match`-byte hashes. One position at a time:
rep 0 one byte ahead, then the long table, then the short one. A short match
also tries the long table at the next position.

### Block encoder (`block_encoder.rs`)

- **Sequences.** One pass packs all sequences into codes and extra bits and
  counts code frequencies. FSE encoding then walks the packed array. The
  encoder picks the smallest of predefined, custom and repeat tables. Blocks
  with under 64 sequences use predefined or repeat tables. Blocks that keep
  literals raw skip the counts: per-code costs, built once per dictionary,
  pick the predefined tables or the dictionary's.
- **Literals.** Huffman with treeless reuse of the previous table, four
  streams from 1 KiB up. Literals stay raw when Huffman cannot win: order-0
  entropy above 7.97 bits per byte, or above 6.25 at L-6 to L-1. Faster
  levels leave more literals, and Huffman literals decode slower than
  matches, so in blocks with matches over an eighth or more L-6 to L-3
  keep literals raw above 5.1, 5.25, 5.4 and 6 bits per byte. Each level
  then decodes faster than the next. Long literal runs are judged on
  samples, as in C zstd. As C's `ZSTD_minGain`, Huffman must also save
  1/64 of the literals plus two bytes: random values with a few repeated
  bytes gained 0.5% and decoded 9x slower than raw.
- **Small inputs.** Building a Huffman table costs a few microseconds at any
  size. So L-6 to L-1 keep literals raw up to a per-level size (2 KiB at L-1
  to 12 KiB at L-6) and search denser to make up for it.
- **Fallback.** A block that saves under 1/64 of its size plus two bytes
  goes out raw, as in C zstd, and the rep offsets roll back.

### Dictionaries

`PreparedDict` parses the dictionary once: content, rep offsets, and the
Huffman and FSE tables turned into encode tables for the first block. It
keeps a prefilled hash table of the dictionary content per minimum match the
level uses. `CompressContext::set_level()` prepares it again.

- **Attach** (up to 8 KiB, C zstd's fast-strategy limit, or one block
  outside the snapshot's size tier): the regular Fast finder with a `DICT`
  const flag. A fresh input table; misses fall back to the read-only dict
  table.
- **Copy** (larger, in the snapshot's tier): copy the prefilled table and
  search normally. Outside the tier, prefill per call. DFast always does this.
- **Name only** (above 1 MiB): matching the content needs the input copied
  after it, and the content is in reach only for the first window. The
  frame names the dictionary and starts from its tables and rep offsets,
  but matches only within the input.

`zrip-core` trains dictionaries with FastCOVER and writes the standard zstd
dictionary format. Greedy matching of the samples against the content gives
the entropy tables. Each FSE table gets the accuracy log that codes the
samples' sequences and the final states of their blocks in the fewest bits,
with a state for every code. With `k` 0, FastCOVER trains a dictionary on
three in four samples for each segment size and keeps the size whose
dictionary codes the rest in the fewest bits.

### Streaming (`streaming.rs`)

`FrameEncoder<W: Write>` buffers 128 KiB blocks and keeps earlier blocks in a
window buffer, so matches cross block boundaries. When the buffer passes
twice the window, it shifts the hash entries and compacts. `Options` set the
window log and LDM. `reset()` starts a new frame and keeps all buffers.

### Long distance matching (`ldm.rs`)

For windows beyond the level default, up to 128 MiB, the default with LDM on.
A gear rolling hash picks split points, about one position in
`2^hash_rate_log`. Each split
stores position and checksum in a bucketed table (up to 2^20 entries, 16 per
bucket) and probes for a confirmed match of 64 bytes or more. The regular
Fast or DFast finder fills the gaps between LDM matches. The output is plain
zstd sequences, so decoders need nothing special, only the larger window.

### Adaptive level (`adaptive.rs`)

`AdaptiveLevel` picks a level for a sender whose bottleneck moves, like C
zstd's `--adapt`. The caller records each frame in `CompressStats` and names
each window's bottleneck: output (go for ratio), CPU (go for speed) or idle
input. The level moves one step at a time, reverts a step that clearly hurts,
and settles on the best measured level. It allocates nothing and works
without `std`.

`LevelWalk` (`adaptive/walk.rs`) drives `AdaptiveLevel` for a sender that
measures its output. It names the bottleneck from an `OutputWindow`: blocked
output, batches that stopped with input left, or a full input queue. A step
that carries more than 5% less input than the best recent level is blamed
on encoding above that level and on the output below it. Now and then one
window runs at level -4, which takes over when it carries more. OMQ's
adaptive `zstd+tcp://` uses this walk.

## Decoder

### Pipeline

```
decompress -> frame header -> per block:
  literals (raw, RLE or Huffman) + sequence tables (FSE)
  -> decode_execute_sequences: decode one sequence, copy its literals and match
```

`DecompressContext` reuses the output buffer and the block workspace.
`FrameDecoder<R: Read>` streams and caps the window at 128 MiB. Its history
holds up to two windows of output and drops the older one when full, so the
`memmove` happens once per window, not once per block. The room past the
output that a block's copies may write into stays from block to block, so
each byte of it is zeroed once, not once per block: a stream of small
flushed blocks would otherwise zero 128 KiB for each. As in one-shot
decoding, a compressed block's first room is a guess from its sequence
section and literals, or the room left by earlier blocks if that is more,
and a block that writes more starts over with `Block_Maximum_Size`. A new
decoder on small messages so reserves and zeroes only what they need. With
a whole block of room, glibc gave every new decoder fresh pages: a new
`PushDecoder` per stream of 19 small messages on a 64 KiB window took 4.5x
C zstd's time per message.

### Sequence execution (`exec.rs`, `fast_vec.rs`)

One loop, shaped after C zstd's `ZSTD_decompressSequences_body`.
Sequences are decoded and executed in the same pass.

- **AArch64.** `exec/aarch64.rs` executes each sequence after decoding the
  next, and its decoder holds the table rows of its states, loaded as soon
  as the states are read. The copies then overlap the next sequence's bit
  reads, and the bit position stays out of stack slots: 15-30% faster on
  Apple M5. On x86_64 the same loop spills more and is 5-10% slower, so
  x86_64 and the other targets keep the plain loop.

- **Bit reader.** `SeqBits` carries the stream's unread bits as one number
  instead of C's container, fill and position. That frees two registers in a
  loop that spills, about 7% faster.
- **Tables.** Each FSE row holds the next state and the value's baseline and
  extra bits. Tables are fixed-size and masked, and bit counts are a 32-variant
  enum, so LLVM knows their range.
  A block reads each table from the predefined set, the context dictionary's
  tables or its own rows, as C zstd's `DDict` does. Only a block that mixes
  sources copies rows into its own, once.
- **Checks.** Three tests per sequence: the block limit, literals far enough
  from their end, and the offset. They imply the bounds of each copy's first
  chunk, so LLVM drops those checks. Anything unusual goes to a `#[cold]` exact
  path with the original error order.
- **Wild copies.** Literals and matches copy in 32-byte chunks, may write past
  the sequence into zeroed slack, and spread short offsets the C zstd way.
  Decoded literals carry 32 bytes of padding.

### Huffman (`core/src/huffman/decode_4stream.rs`)

Four streams decode interleaved, five symbols per stream per round. Codes of
at most five bits use a two-symbol table, like C zstd's `HUF_DEltX2`.
Otherwise the fast loop reads 16-bit rows, as C's `HUF_DEltX1`: the code
length in the low byte, so the bit container shifts by the whole row, and
the symbol in the high byte. A lookup is one load with the index scaled in
the address. The table build stores each row next to its entry, so a new
table costs no second pass. Only tables from a dictionary or built for one
stream get their rows from the entries, once per table.

x86 reads the table entries instead (`FAST_LOOP_ROWS`). With rows, LLVM
kept the four stream positions on the stack, so each reload waited on a
store forward, and JSON literals decoded up to 9% slower on an i7-8700B.
Decoding the streams one after another, not interleaved, freed the
registers but was 5% slower still.

## Platform dispatch

The encoder wraps hot per-block functions in `simd_body!`, which runs them
through [`fearless_simd`](https://crates.io/crates/fearless_simd)'s AVX2 path
when the CPU has it. The decoder's sequence loop uses
`fearless_simd::dispatch!` (AVX2 + BMI2 on x86_64, NEON on aarch64, SIMD128 on
wasm32). Without `simd`, or with `paranoid`, the scalar build runs. `simd`
implies `std`, which the runtime CPU detection needs.
No zrip crate has `unsafe`; `fearless_simd` keeps the `#[target_feature]`
calls, which need `unsafe` inside it ([SAFETY.md](SAFETY.md)).

## Out of scope

Greedy, Lazy, BtLazy2, BtOpt and BtUltra, so levels 5 to 22. zrip stays in
the Fast and DFast part of the curve, where encode speed matters more than
ratio.
