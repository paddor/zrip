# Changelog

## [Unreleased]

### Changed

- Levels -2 to 2 compress arrays of 8-byte values better, such as timestamps,
  IDs and pointers whose neighbors share 3 to 5 bytes. Levels 1 and 2 do so
  for inputs over 16 KiB. At level 1, the timestamp columns of the NYC taxi
  data set shrink by 21% and are now 6% smaller than C zstd's, instead of 19%
  larger. On an Apple M5, they take about 1.5 times as long as before to
  compress, still less than with C zstd, and 1.4 times as long to decompress,
  since they hold more matches. Sorted microsecond timestamps shrink by 21%
  too, and both directions get faster.
  - Level -2 trades some of the gain for speed: it skips the search for
    repeated values. The taxi timestamps shrink by 13-14% there and keep
    their speed in both directions.

## [0.8.38] - 2026-12-24

### Changed

- Frames decode faster with a dictionary, small ones most. On Zen 4, inputs
  of 512 B to 8 KB take 11-17% less time on average, text up to 40% less.
  Inputs of 64 B take 4% less and inputs of 64 KB 7% less; only 64-byte
  slices of `ooffice` take 5% (5 ns) longer. On an Apple M5, most inputs up
  to 16 KB take 4-42% less time. Frames without a dictionary keep their speed
  on Zen 4 and take 5-17% less time on the M5. The decode-only WASM file
  grows by 7.2 KB.
  - A match that lies in the dictionary is copied in 32-byte chunks, like a
    match in the output, instead of byte-exactly. Small blocks near the
    frame's start, and all blocks on AArch64, do so inside the sequence loop.
  - A context that has decoded 4096 literals with the dictionary's Huffman
    table builds a two-symbol table once and then reads two literals per
    lookup, as C zstd does. On x86, it does so only if the table yields more
    than 1.3 symbols per lookup.

## [0.8.37] - 2026-12-16

### Fixed

- `PushDecoder` and `FrameDecoder` decode streams of more than 4 GiB on
  32-bit targets such as wasm32. Their default limit, `usize::MAX`, means
  no limit there too; it failed them with `OutputTooSmall` at 4 GiB.

## [0.8.36] - 2026-12-16

### Added

- The npm package has a decode-only entry, `@paddor/zrip/decode`. It loads
  one scalar WASM file of 136 KB (43 KB gzipped), built without the
  encoder, instead of 427-444 KB, and decodes at the same speed. It has no
  SIMD build: on ROOT zstd pages in Node 24, SIMD decodes only 2-3%
  faster. The package grows by 159 KB unpacked. The `zrip-wasm` crate
  gains a default `encode` feature. Bump the npm package to `0.5.34`.
- `zrip-decode` can stand in for `zrip` in crates that only decompress. It
  names zrip's decode API at zrip's paths, such as
  `zrip_decode::decompress_with_limit`, `zrip_decode::DecompressError` and
  `zrip_decode::push::PushDecoder`, and does not build `zrip-encode`. A
  clean release build of a crate that decodes takes 21 s of CPU time
  instead of 35 s.

### Fixed

- TypeScript finds the types of `@paddor/zrip/decode` when it ignores
  `exports`, as with `resolvePackageJsonExports: false`. The npm package
  maps the subpath in `typesVersions`. Bump the npm package to `0.5.35`.

## [0.8.35] - 2026-12-04

### Fixed

- The npm package names its two WASM files in literal URLs and reads them
  in Node through `process.getBuiltinModule`. Vite builds now emit only the
  two `.wasm` files, without stray copies of `zrip_wasm.js` and
  `zrip_wasm.d.ts`, and no longer warn that `node:fs/promises` was
  externalized for the browser. The README shows the
  `optimizeDeps.exclude` setting that Vite's dev server needs.

## [0.8.34] - 2026-12-03

### Fixed

- A frame reserves at most 1 MiB of output before it writes, not its input
  size, and grows the output as it goes. A `CompressContext` that
  compressed a large input to a small frame kept an output buffer the size
  of that input until it was dropped.
- With a dictionary, an input above 1 MiB is no longer copied after the
  dictionary. Its frame still names the dictionary and starts from its
  tables and repeat offsets, but matches only within the input. A
  `CompressContext` kept that copy until it was dropped.

## [0.8.33] - 2026-12-02

### Added

- `FastCoverParams { k: 0, .. }` picks the segment size by trial, as C
  zstd's `ZDICT_optimizeTrainFromBuffer_fastCover` does. It trains a
  dictionary on three in four samples for each size from 32 to 2048 bytes,
  and keeps the size whose dictionary codes the other samples in the fewest
  bits, estimated by greedy matching. The trials share one count of the
  samples' d-mers. Training takes 3-8 times as long: on 64-100 KiB of
  samples with a 2 KiB dictionary, 22-27 ms instead of 8-9 ms.
  On held-out JSON, text, XML and source code slices of 64 bytes to 4 KiB,
  frames with a 2 KiB dictionary shrink 4-5% on average, up to 20% on JSON
  logs, and grow 0.7% at most. With a 16 KiB dictionary they stay the same
  on average and grow 2.7% at most. The default `k` stays 2048.

### Changed

- Inputs of 0 and 1 bytes size their match tables to the input, as larger
  inputs already did. A reused `CompressContext` cleared full-size tables
  for every 1-byte frame: it now encodes one in about 60 ns instead of
  0.55 us at L-7, 1.5 us at L1, 18 us at L3 and 74 us at L4 (C zstd:
  0.24 us). Blocks under 7 bytes skip the match search and are stored raw,
  as in C zstd, so 2- to 6-byte frames encode 15-33% faster. Output is
  unchanged.
- Dictionary frames decode faster with a reused `DecompressContext` or
  `FrameDecoder`. Blocks read the dictionary's sequence tables in place
  instead of copying them in for every frame. On 64-byte JSON frames with a
  2 KiB dictionary trained by C zstd, a reused context decodes zrip's frames
  20-41% faster (L-7: 0.21 us instead of 0.35 us, C zstd 0.17 us) and C
  zstd's frames 7-13% faster. A `FrameDecoder` built the tables again for
  every frame: it now decodes 64-byte frames in 0.34 us instead of 2.65 us.
- Blocks that keep literals raw (L-7, and L-6 to L-1 on small inputs)
  repeat a dictionary's sequence tables when they cost fewer bits than the
  predefined ones, by an estimate built once per dictionary, as C zstd's
  fast levels repeat them. With a 2 KiB dictionary trained by C zstd on
  JSON records, L-7 frames shrink 4% at 256 bytes and 7-9% from 1 KiB up,
  and L-6 to L-2 frames 5-11% from 256 bytes up. Encoding takes 2-6%
  longer on x86-64 and up to 4% longer on AArch64. zrip decodes these
  frames up to 6% faster on x86-64 and up to 7% slower on AArch64.
- Dictionaries zrip trains hold sequence tables trained on the samples
  instead of the predefined ones. Greedy matching of the samples against
  the content counts their codes, where C zstd compresses them, and each
  table takes the accuracy log that codes them and their frames' final
  states in the fewest bits, so small samples get small tables. On
  held-out JSON, text, XML and source code slices of 64 bytes to 4 KiB,
  L1 and L3 frames shrink up to 13%, L-7 frames up to 8%, and C zstd's
  frames with the same dictionaries up to 14%; one case grows 1.1%. L1
  and L3 encode 3-35% faster, as blocks repeat the dictionary's tables
  instead of building their own, and 4 KiB frames decode up to 31%
  faster. L-7 encodes up to 4% slower. Training takes 7-13% longer.
- With a dictionary whose sequence tables can beat the predefined ones,
  blocks that build no tables of their own pick between the two by
  per-code costs instead of a rough estimate. Blocks build their own once
  the dictionary's tables code them more than 10% and 48 bytes past their
  entropy, down from 20% and 32 bytes: tables trained on short samples fit
  longer inputs worse, and an 8 KiB L1 frame with a dictionary trained on
  512-byte samples came out 1% larger than without the dictionary.
- FastCOVER scores candidate segments from their own d-mer counts when
  that reads fewer counts than prefix sums over all samples. It picks the
  same content 40-59% faster on 2-8 MiB of samples with a 16 KiB
  dictionary, and as fast on smaller sample sets.

## [0.8.32] - 2026-12-01

### Changed

- Small messages compress faster with a dictionary. A `CompressContext`
  with a dictionary converts the dictionary's entropy tables once and shares
  them with every frame instead of copying them per frame. While the
  dictionary's sequence tables apply, the predefined ones are encoded only
  when their estimate comes within a fifth of the dictionary's. Literals of
  up to 1 KiB that the held Huffman table can encode skip the flatness
  check. On 1,041 corrosion changesets of 1.1 KB on average with a 16 KiB
  dictionary, a reused context encodes 29% faster at L1 (4.9 us, C zstd
  4.7 us) and 23% faster at L3 (6.9 us, C zstd 5.7 us). Flushed 256-byte
  `PushEncoder` messages encode 23-30% faster. Some dictionary frames
  change, by at most 4 bytes.
- Literal runs of up to 4 KiB in which no byte is common stay raw without
  building a Huffman table first, as in C zstd. Without a dictionary,
  random inputs of 64 B to 1 KiB compress 2.2-3.8x faster at levels 1-4.
  On Silesia, only xml cut into 256 B and 1 KiB messages without a
  dictionary changes, by 4-21 bytes per 1.6-2.7 MB.

### Fixed

- The `zrip-core`, `zrip-decode` and `zrip-encode` packages include the
  MIT `LICENSE` file. Only the `zrip` package did.

## [0.8.31] - 2026-11-29

### Added

- `adaptive::LevelWalk` adapts the level for a sender that measures its
  output. Each `OutputWindow` names the time the output refused bytes and
  how many batches stopped with input left or freed a full input queue.
  The walk drives `AdaptiveLevel` from that, checks each step against the
  input rate it carried, and now and then tries level -4, which takes over
  when it carries more. `LevelWalk::carry` counts input other encoders
  finished at an earlier level. `MIN_WINDOW_TIME` is the window's minimum
  wall time. The walk is OMQ's, from its adaptive `zstd+tcp://`.

## [0.8.30] - 2026-11-27

### Fixed

- Frames whose 8-byte content size is `u64::MAX` decode as frames without
  a content size, as in C zstd, which reads that value as
  `ZSTD_CONTENTSIZE_UNKNOWN`. Every decoder rejected them.

### Added

- `decompress_frame_into(input, &mut Vec<u8>, max_output)` and
  `DecompressContext::decompress_frame_into`: skip leading skippable frames,
  decode the first zstd frame with its checksum, and return a
  `DecodedFrame` with the bytes `consumed` and `produced`. Bytes after the
  frame are not read, so padding or further frames do not fail the call, as
  in ruzstd and libtiff; unlike ruzstd, a bad checksum still fails. On error
  the output keeps its old length.
- `decompress_to_slice(input, &mut [u8])` and
  `DecompressContext::decompress_to_slice`: decode every frame into a
  caller's buffer and return the length, as C zstd's `ZSTD_decompressDCtx`
  does. The buffer's length is the limit, output that does not fit fails
  with `OutputTooSmall`, and the buffer needs no zeroing. lsm-tree's block
  reads, which decoded into a `Vec` and copied, take 1-4% less time.

### Changed

- `FrameDecoder` and `PushDecoder` keep their frame state in a `Box`: they
  take 80 and 96 bytes instead of 12.8 KB, which every move copied. The
  predefined sequence tables are built at compile time into one static, as
  in C zstd. mysql_common binlog transactions of 376 B-1.5 KB decode 13-18%
  faster, and a fresh `FrameDecoder` on 376 B went from 16% slower than C
  zstd to 6% faster. A new stream decoder makes two allocations instead of
  one.
- One-shot decoding no longer fills the 12 KB sequence table cache for a
  frame of one block, and `decompress_into` and
  `decompress_with_dict_and_limit` keep their workspace on the stack. 1 KiB
  messages decode 41% faster through `decompress`; lsm-tree's 4 KiB block
  reads take 7-8% less time, with 10 allocations instead of 13.
- Huffman literals and compressed blocks must save C zstd's minimum gain
  (`ZSTD_minGain`) at the fast strategies, or they stay raw, and the size
  estimates use the same bound. lsm-tree blocks of random values read 9x
  faster (6.71 to 0.73 µs per 4 KiB, as C zstd) for 0.36% more bytes, and
  64-256 B Silesia slices decode 12-42% faster. Small near-incompressible
  slices take up to 1.1% more bytes, whole Silesia files at most 0.04%.
- L1 to L4 search inputs of up to 16 KiB with their own settings, and L2 to
  L4 those of up to 256 KiB, as C zstd picks its parameters by input size.
  Up to 16 KiB, L1 hashes six bytes and L2 five, and L3 searches denser up
  to 1 KiB. L1 and L2 write 1-3% less on 512 B-16 KiB inputs and run 3-21%
  slower there, and lsm-tree's 4 KiB metric blocks went from 11.5% to 2.4%
  larger than C zstd's at L1. The negative levels and inputs over
  256 KiB do not change.
- `paranoid` turns off the `fearless_simd` dispatch in the encoder and the
  decoder, so a `paranoid` build runs no `unsafe` code even when another
  crate enables `simd`. `SAFETY.md` lists which builds contain or run
  `unsafe`.
- Large frames decode 1-3% slower (L3 and L4 Silesia files 2-3%): the
  one-shot frame decoder is generic over its output since
  `decompress_to_slice`, and the sequence loop compiles with more spills.

## [0.8.29] - 2026-11-26

### Fixed

- Trained dictionaries fill the size asked for, header and tables
  included, as C zstd does. They came out 110-150 bytes short, because
  256 bytes were kept for a header that takes about 110, and a 256-byte
  dictionary held no content. Sizes under 256 bytes
  (`zrip::dict::MIN_DICT_SIZE`), which C zstd rejects, give a 256-byte
  dictionary; they gave a 127-byte one of padding.

### Changed

- The `simd` feature implies `std`, as `ldm` does. Builds with `alloc` and
  `simd` but without `std` decoded without SIMD, because the decoder needs
  `std` to detect the CPU at run time. They linked `std` already, through
  `zrip-encode` and `fearless_simd`, so no build gains a requirement.

## [0.8.28] - 2026-11-26

### Fixed

- zrip depends on the exact zrip-core, zrip-decode and zrip-encode versions
  it is released with. zrip 0.8.0 to 0.8.23 accept any newer sub-crate of
  the same minor version, and since zrip-decode 0.8.20 moved to zrip-core
  0.14 they fail to build when their dependencies are resolved anew. Use
  0.8.24 or later.
- x86 decodes as fast as in 0.8.26 again. 0.8.27 decoded one-shot JSON
  messages of 1.8-116 KB 3-21% slower: it built the 16-bit rows of each new
  Huffman table in a second pass, and on x86 its row loop kept the stream
  positions on the stack. The table build now stores the rows, and x86
  reads table entries.

### Changed

- A new `PushDecoder` or `FrameDecoder` reserves and zeroes room for the
  messages it decodes, not for a whole 128 KiB block, so glibc no longer
  hands each new decoder fresh pages. A new `PushDecoder` per stream of 19
  small flushed messages on a 64 KiB window decodes 17x faster, in a
  quarter of C zstd's time.

## [0.8.27] - 2026-11-25

### Changed

- L-7 grows its search step every 16 bytes without a match, as L-6 does.
  Its ratio on Silesia slices rises from 1.50 to 1.59, and it encodes
  slower. L4's short hash table doubles, so L4 no longer encodes highly
  compressible data faster than L3. Blocks whose matches cover an eighth
  or more keep literals raw at L-6 to L-3 above 5.1, 5.25, 5.4 and 6 bits
  per byte, so each level decodes faster than the next.

- Huffman literals decode from 16-bit table rows, as C zstd's
  `HUF_DEltX1` does: one load per symbol.

- On AArch64 the sequence loop decodes the next sequence before it
  executes the current one: 15-30% faster on Apple M5. Other targets keep
  the plain loop.

- The sequence loop drops its branch hints. Decoding is 3% faster in
  native and portable builds, up to 9% on short matches.

- One-shot decoding sizes each block's output room from the block, not a
  whole 128 KiB, for frames without a content size. A 256-byte frame
  decodes in 1.8 us instead of 4.8 us, and `decompress` no longer returns
  a 131 KiB buffer for it.

- `PushDecoder` and `FrameDecoder` no longer zero 128 KiB of output room
  for each block: the room stays from block to block, and each byte is
  zeroed once. Streams of small flushed blocks decode about 8x faster: a
  210-byte message takes 0.4 us instead of 3.2 us.

- Blocks whose custom sequence tables would not beat the predefined ones
  no longer build them. The encoder now sizes the section from the
  normalized tables and their exact descriptions before it builds the
  encoding tables and codes the sequences. Flushed 2 KB JSON messages
  encode 5.5% faster. Output sizes move by at most a few bytes per input, in
  either direction.

### Fixed

- The decoders reject what C zstd 1.6.0 rejects. `Block_Maximum_Size`
  bounds the output of every block, and in one-shot decoding the size of
  raw and RLE blocks too, not only compressed ones. `FrameDecoder` and
  `PushDecoder` reject empty compressed blocks, and frames whose last block
  is empty but whose output does not match the declared content size. The
  differential tests and fuzz targets now compare with C zstd 1.6.0.

- A `PushDecoder` or `FrameDecoder` reset after a frame whose sequence
  table description failed partway no longer decodes later frames with the
  broken tables. Valid frames failed, and without a checksum they could
  decode to wrong bytes. One-shot contexts were not affected.

- `Dictionary::from_bytes` rejects repeat offsets larger than the
  dictionary content, as C zstd does. `finalize_dictionary` no longer
  writes such dictionaries: it picks the repeat offsets from the content
  it keeps and pads content shorter than 8 bytes with zeros in front.

## [0.8.26] - 2026-11-24

### Added

- `Options::content_checksum(false)` leaves the content checksum out of
  frames from `compress_opts`, `FrameEncoder::with_options` and
  `PushEncoder::with_options`, as `CompressContext::set_content_checksum`
  already could. Frames get 4 bytes shorter and skip the XXH64 pass. C zstd
  writes no checksum by default.

### Changed

- Levels 3 and 4 search as C zstd does on inputs over 256 KiB: the step
  grows once every 256 bytes without a match, instead of after every miss
  (L3) or every 8 bytes (L4). A block after one that compressed to more
  than 60% of its size still grows it after every miss, so
  low-compressibility data stays above 100 MB/s. On Silesia, L3 output is
  3.9% smaller, 1.6% larger than C zstd's instead of 5.7%, at 11% less
  speed. L4 output is 0.2% smaller at the same speed.

## [0.8.25] - 2026-11-24

### Changed

- A step that `AdaptiveLevel` reverts again at the same level waits twice
  as long before its next try: 32, 64, 128, then 256 windows.

### Fixed

- `FrameDecoder` and `PushDecoder` reserved a frame's whole declared
  content size, up to two windows, at its header, so a 14-byte header could
  make them reserve 256 MiB. A header now reserves at most 8 MiB of
  history, and no more than the output limit allows. Past that, a frame
  grows once to the rest of its content size, within two windows.
- `PushDecoder` parsed the next block header after filling the output
  buffer, so a corrupt next block failed the call that filled it, and that
  call's output was lost. It now returns `NeedsOutput` first.
- The crate package included `npm/LICENSE` and `npm/README.md`.

## [0.8.24] - 2026-11-21

### Changed

- Huffman literals decode faster. The 4-stream loop runs in C zstd's
  bounds, so small sections no longer finish in the checked tail, and the
  four streams' lookups interleave: the literal sections of 2 KiB to 32 KiB
  frames take 3.0 to 3.6 cycles per symbol instead of 3.8 to 4.8. Sequence
  tables are built in one pass. Level 1 and 2 frames of 512 B to 8 KiB now
  decode faster than with C zstd.
- Builds without CPU flags, as dependent crates build, decode literals and
  sequence tables with BMI2 and LZCNT when the CPU has them, as C zstd
  does. Such a build decodes C zstd's frames of 128 B to 32 KiB at 0.86x
  to 0.98x of C zstd's speed instead of 0.71x to 0.80x.

### Fixed

- Frames whose Huffman weight table gives symbols past 12, which C zstd
  accepts as long as none is decoded, failed to decode. Weight tables of
  accuracy log 6 that give symbol 12, which C zstd rejects, decoded.

## [0.8.23] - 2026-11-20

### Changed

- Level -3 searches as level -4 does, hashing eight bytes, in a table twice
  the size. Its old search gained almost nothing over -4 on highly
  compressible files and compressed worse than -4 on inputs up to 256 KiB.
  Across the Silesia files, -3 now sits between -4 and -2 in both speed and
  ratio: highly compressible files compress 3% better and encode 3% faster,
  the others encode 13% to 64% faster and compress up to 4% worse.
- Level -7 grows its search step every 8 bytes without a match instead of
  every 16. On text it encoded barely faster than -6 while compressing much
  worse; now it is 11% to 24% faster than -6. It encodes 4% to 25% faster
  than before and compresses 3% to 4% worse on all but the least
  compressible files.
- Decoding accepts exactly the frames C zstd 1.5.7 accepts, with the same
  output, checked by a differential test and fuzz target. Only corrupt
  4-stream Huffman literals, which C zstd's fast decoder does not check,
  still fail in zrip. It now takes Huffman tables of 12 bits, which C
  zstd's decoder takes and RFC 8878 does not allow, and 4-stream literals
  of 6 and 9 bytes, whose last stream is empty. As in C zstd's one-shot
  decoder, `decompress` holds only compressed blocks to the block size
  limit. As in its streaming decoder, `FrameDecoder` and `PushDecoder`
  read a compressed block of size 0 as empty, skip the content size check
  of a frame that ends with an empty block, and check the output limit
  only against output.

### Fixed

- Level -7 with a dictionary could write frames that no decoder accepts.
  After a block with the predefined sequence tables, a later block of
  almost only literals could still reuse the dictionary's tables. Affects
  0.8.18 to 0.8.22.
- On 32-bit targets, a skippable frame of almost 4 GiB in `decompress`
  overflowed its size and was skipped by a few bytes only.
- Frames C zstd rejects no longer decode: window logs over 31 (30 on 32-bit
  targets), Huffman descriptions without two codes of the table's length,
  literals over a window smaller than 128 KiB, and compressed blocks that
  write past the block size limit. `FrameDecoder` and `PushDecoder` reject
  single-segment frames over 128 MiB up front instead of failing at a far
  match.
- On big-endian targets, the Fast levels extended matches backward by a
  wrong count, so frames could decode to other data.
- Long distance matching with 256-entry buckets (`bucket_size_log` 8),
  which C zstd allows, kept one entry per bucket.
- Trained dictionaries keep their best segment whole: a dictionary over its
  size cut the end of the best segment instead of the start of the last
  pick, as C zstd does. Their IDs come from C zstd's formula and stay out
  of the ranges RFC 8878 reserves, and a top repeat offset equal to a
  default no longer drops it.

## [0.8.22] - 2026-11-20

### Added

- `MIN_LEVEL` and `MAX_LEVEL` name the lowest and highest compression
  levels, -7 and 4, beside `DEFAULT_LEVEL`.
- `PushEncoder::encode_uninit` and `PushDecoder::decode_uninit` write into
  uninitialized buffers, so callers such as async I/O adapters need not
  zero them first.
- `PushDecoder::at_frame_end` tells whether a frame ended and no later
  input was read, for callers that missed the one `Status::Finished`.

### Changed

- Literal sections under 64 bytes never build a fresh Huffman table, as in C
  zstd: they reuse the previous one or stay raw. Raw literals and raw blocks
  keep the table the decoder holds instead of dropping it, so later blocks can
  still reuse it. A stream flushed every 256 bytes encodes 1.9x faster at
  level 1 and 1.7x at level 3, and compresses 5.8% and 2.5% better. 15-byte
  messages at levels 1 and 3 encode in 0.1 µs instead of 2.1 µs. Highly
  compressible 256-byte inputs encode up to 2.2x faster and compress up to
  14% worse, close to C zstd's size; at 512 bytes, up to 2% worse.
- Trained dictionaries carry a Huffman table with a code for every byte,
  weighted by the literals the samples leave when matched against the
  dictionary content, as C zstd's are. They held a placeholder table that
  coded no literals. Frames reuse the table, as in C. With such a dictionary,
  64-byte frames encode 1.75x faster at levels 1 and 3, 256-byte frames 1.5x
  faster and 9% smaller at level 3, and 1 KiB frames 1.3x faster and 4-5%
  smaller. 1 KiB frames decode 1.4x faster and 64-byte frames 8% slower,
  since their literals are now Huffman-coded.
- `Options::window_log(0)` selects the level's default window, as in C
  zstd, instead of the smallest one. Other values are still clamped to
  1 KiB through 128 MiB, which the docs now say.

### Fixed

- The decoder rejects three kinds of block that C zstd rejects and it
  accepted: a compressed block without a sequence count, bytes after a zero
  sequence count (zstd's `zeroSeq_extraneous.zst` test file), and a block
  larger than the window.
- The streaming and push decoders count output in 64 bits, so on 32-bit
  targets they decode streams and frames past 4 GiB.

## [0.8.21] - 2026-11-20

### Changed

- Levels 3 and 4 compress 17-52% faster in builds without
  `target-cpu=native`, which is how dependent crates build zrip, with or
  without LTO. The DFast match search kept a closure out of line there, and
  every probed position spilled its captures to the stack and called it;
  0.8.20's dictionary support added to that. The search now breaks out of
  its probe loop with the match and handles it after the loop, as C zstd
  does. Frames are byte-identical. Builds with `target-cpu=native` move by
  -4% to +2%.

## [0.8.20] - 2026-11-19

### Fixed

- Compressing with a dictionary could panic or write a corrupt frame. A
  block could repeat the dictionary's sequence tables when its offset codes
  went past what they hold, as a far match can. Repeat mode now needs the
  tables to hold every code of the block, as C zstd checks.

### Changed

- Small dictionary frames encode and decode as in C zstd. Levels 3 and 4
  keep the dictionary in its own tables beside small input tables instead
  of clearing and prefilling 256 KiB per frame. Literals up to 1 KiB reuse
  the dictionary's Huffman table, blocks reuse its sequence tables unless
  they fit badly, and frames within their window are single-segment. With a
  16 KiB dictionary, a 64 B frame at level 3 takes 2 µs instead of 43 and
  1 KiB takes 9 µs instead of 63. 64 B frames are 11-13% smaller and decode
  in 0.37 µs instead of 1.01.
- `CompressContext::with_dict` builds its tables on first use. Made per call
  for 16 KiB inputs at level 3, it takes 97 µs instead of 705.
- Match tables are zeroed at most once per frame, and a reused `PushEncoder`
  or `FrameEncoder` clears only the slots a small frame wrote. A reused
  encoder that flushes 1 KiB frames runs 2.5x faster at level 3 and 5x at
  level 4.
- One-shot frames reserve sequences for their input instead of 192 KiB, and
  streams grow their window by doubling instead of reserving a block for
  their first byte.

## [0.8.19] - 2026-11-19

### Changed

- One-shot `compress` and new contexts allocate less. Sequence bitstreams
  go straight into the block output, reserved from an exact bound instead of
  zeroed worst-case scratch buffers, and the literal buffer is sized to the
  block's literals. `CompressContext::new` allocates nothing until the first
  frame, which sizes and zeroes the hash tables once. At 256 KiB, a one-shot
  call takes 14-31% fewer page faults and runs about 6% faster. A context
  made per call for 1-16 KiB inputs runs 1.2-3x faster, and a reused context
  encodes about 1% slower. Output is unchanged.

## [0.8.18] - 2026-11-18

### Added

- `zrip::frame::find_frame_compressed_size`: size of the first frame in a
  buffer, from the frame and block headers alone, like C zstd's
  `ZSTD_findFrameCompressedSize`. Splits concatenated frames and checks that
  a buffer holds exactly one frame without decoding it.
- `zrip::push::{PushEncoder, PushDecoder}`: push-style (sans-io) streaming.
  Feed input in chunks of any size, drain output into caller buffers of any
  size, with `NeedsInput`/`NeedsOutput`/`Finished` status. `EndOp::Flush`
  ends a block, `EndOp::End` a frame. A frame that ends before any of it
  was written is encoded in one pass, the same bytes as `compress`. The
  decoder reads multi-frame streams and skippable frames, takes a
  dictionary and an output limit, `max_window` lowers or raises the 128 MiB
  window cap, and `finish()` reports a truncated frame. Both need only
  `alloc`.

### Changed

- `FrameEncoder` and `FrameDecoder` share their frame state with the push
  types. `FrameDecoder::with_limit` now reports a crossed limit as
  `OutputTooSmall` instead of `CorruptSequences`.
- `FrameDecoder` rejects a bad magic number as soon as it reads it, instead
  of reading the rest of a frame header first.
- `FrameDecoder` decodes each block straight into its window history
  instead of a separate buffer, reserves a known content size up front, and
  builds the predefined sequence tables once per decoder instead of once per
  frame. Silesia decodes 12-64% faster at levels 1 and 3.
- `FrameEncoder` appends input straight into its window, grows it in large
  steps, and allocates hash tables on the first block. Silesia encodes 1-30%
  faster.
- Retune Fast levels -6 to 2 for speed. Levels -6 to -4 hash and confirm 8
  bytes, -3 to -1 hash 7, most negative levels skip ahead faster in literal
  runs, and levels 1 and 2 use smaller hash tables. On medium-compressibility
  Silesia files, levels -4 to 2 encode 11-17% faster for 2.5-3.4% less ratio.
  Highly compressible files encode faster and mostly compress better, and
  literal-heavy files encode up to 2.3x faster. On 64 KiB inputs the trade
  is steeper: levels -6 to -2 lose up to 10% of ratio for 29-59% more speed.
- Level -7 Huffman-codes literals in blocks over 32 KiB where matches cover
  under 1/8 of the data and literals fit in 6.09 bits per byte. Such blocks
  were stored raw before. Low-compressibility Silesia files compress 1.015:1
  instead of 1.000:1 at about the same speed.
- Literals use four Huffman streams from 256 literals, as C zstd does, and
  two-symbol decode tables only for sections of at least 24 KiB. Huffman
  tables build in about half the time. On 512 B to 8 KiB Silesia slices,
  level 1 encodes 22% faster and decodes 9% faster, for 0.6% larger output.
- Huffman streams encode the way C zstd does, with two bit containers and no
  copy per stream, and code lengths are limited in place. Level 1 encodes
  another 10-16% faster on 512 B to 8 KiB inputs and 19% faster on
  literal-heavy 128 KiB blocks.

### Fixed

- One-shot decoding (`decompress*`, `DecompressContext`) no longer rejects
  frames whose window exceeds 128 MiB. One-shot output is the history, so
  the window never bounded its memory; `max_output` does. C zstd's
  one-shot decoder accepts these frames too. `FrameDecoder` still caps the
  window, since it keeps the history.

## [0.8.17] - 2026-11-12

### Changed

- `CompressContext` needs only the `alloc` feature, not `std`. `no_std`
  builds can reuse one context across calls instead of allocating a fresh
  workspace for every one-shot call.

## [0.8.16] - 2026-11-02

### Changed

- `FrameDecoder` keeps up to two windows of history and drops the older one
  when full, instead of trimming it after every block. A stream with a
  128 MiB window decodes at 2.5 GB/s instead of 24 MB/s, and one with an
  8 MiB window at 2.8 GB/s instead of 340 MB/s. A long stream with a 128 MiB
  window now takes about 260 MiB to decode, not 130 MiB.

### Fixed

- `FrameDecoder` with a dictionary keeps the whole dictionary reachable
  until the frame has produced a full window, as RFC 8878 allows. It dropped
  the start of the dictionary early, so C zstd frames that copied from there
  failed with `InvalidOffset`.

## [0.8.15] - 2026-11-02

### Changed

- `Options::ldm(true)` without `window_log` uses a 128 MiB window, like
  `zstd --long`, so streams find repeats past the level's window. One-shot
  calls shrink it to the input. `FrameEncoder` frames always advertise
  128 MiB, even short ones, and a long stream takes about 275 MiB to encode
  and 130 MiB to decode. Set `window_log` for a smaller window.

### Fixed

- `compress_opts` with LDM sizes its hash table for the window after shrinking
  that to the input. A 1 KiB input at `window_log` 24 allocated the full 8 MiB
  table and took 261 µs instead of 8 µs.
- `compress_opts` with `ldm(true)` and no `window_log` no longer panics in
  debug builds on inputs of 2 to 16 bytes.
- One-shot inputs just above a multiple of 4 GiB keep their level's window and
  hash tables. The input size was cut to 32 bits, so 4 GiB + 5 bytes got
  `window_log` 3 and 8-byte blocks. An input of exactly 4 GiB panicked in
  debug builds.
- One-shot compression keeps finding matches past 4 GiB. Hash table positions
  wrapped there, so the rest of the input lost nearly all matches: 4.5 GiB at
  L4 gave ratio 13.65 instead of 159. Frames stayed valid. This hit every
  one-shot path, including `CompressContext` and dictionaries. `FrameEncoder`
  was not affected.

## [0.8.14] - 2026-10-31

### Changed

- Retune L-3 through L4 for faster encoding of low-compressibility inputs,
  at some cost in ratio. On `sao` and `x-ray`, L-3 to L-1 encode 21% to 29%
  faster with ratios about 0.5% lower. L1 to L4 encode 21% to 66% faster
  with ratios 3.5% to 4.6% lower.
- One-shot calls and `CompressContext` keep the denser L3 and L4 search for
  inputs up to 256 KiB. `FrameEncoder` does not know its input size and
  always uses the sparser search, so short streams at those levels can come
  out up to about 16% larger than one-shot frames.
- Bump the JSR and npm packages to `0.5.16`.

### Fixed

- `DecompressContext::with_dict` and `FrameDecoder::with_dict` load the
  predefined sequence table when a block selects Predefined_Mode. They kept
  decoding with the dictionary's table, so valid frames failed with
  `CorruptSequences` or returned wrong bytes. Only dictionaries with their
  own sequence tables were affected, such as those from `zstd --train`.
- LDM no longer emits offsets past the window a frame advertises. This hit
  streaming with a repeat 1 to 2 windows back, and one-shot frames past
  128 MiB. Those frames could fail in `FrameDecoder` and C zstd.
- Blocks no longer exceed the frame's window. `FrameEncoder` at `window_log`
  below 17, and one-shot frames past 128 MiB at such a `window_log`, cut
  128 KiB blocks that C zstd rejected.
- Custom `LevelParams` with `hash_log` 14 and `min_match` 4 now honor
  `window_log`. They used a fixed 512 KiB distance, which could pass the
  advertised window.
- The npm package export gains a `default` condition, so
  `require.resolve("@paddor/zrip")` finds the entry and the WASM files
  next to it. Bump the npm package to `0.5.15`.
- Correct endpoint level labels in `small_encode.svg` and prevent
  overlapping labels.

## [0.8.13] - 2026-10-20

### Added

- `zrip::adaptive::AdaptiveLevel` walks the compression level toward ratio
  or speed. The caller reports each window's `CompressStats` and what
  limited it: `Bottleneck::Output`, `Cpu`, or `Input`.
- `CompressContext::set_level()` and `CompressContext::level()`. A context
  with a dictionary prepares it again for the new level.

### Changed

- Faster encoding of compressible blocks with Huffman literals. The
  incompressibility probe stops at the first byte value past its bound, and
  the literal histogram reuses the density sample's counts. Output is
  unchanged.
- Bump the JSR and npm packages to `0.5.14`.

### Fixed

- Dictionaries at levels -7 to 2 no longer cost ratio. Inputs up to 16 KiB
  used a weaker match finder than inputs without a dictionary, and larger
  inputs never matched the dictionary. Both now use the regular match
  finder, with dictionary matches of the level's minimum length. Inputs up
  to 8 KiB keep the dictionary in a separate table.

## [0.8.12] - 2026-10-19

### Changed

- All crates now enforce `#![forbid(unsafe_code)]`. The `paranoid` feature
  remains available and has no effect today.
- Faster decoding and encoding.
- Retuned levels. L-7 targets LZ4's niche with raw literals and long
  matches only; level -8 runs as L-7. L-6 to L-4 encode faster. L3 and L4
  use a match finder modeled on C zstd's: faster, with better ratios.
- Bump the JSR and npm packages to `0.5.12`.

### Fixed

- A sequences bitstream that runs out of bits early fails with
  `CorruptSequences`, as in C zstd, instead of returning wrong bytes.

## [0.8.11] - 2026-09-27

### Changed

- A frame that declares its content size may not write past it. A raw or
  RLE block past the declared size fails with `FrameSizeMismatch` before it
  is copied. A compressed block past it fails with `CorruptSequences`, as it
  already did for the caller's output limit. Both used to fail with
  `FrameSizeMismatch` after the last block.
- Bump the JSR and npm packages to `0.5.11`.

### Fixed

- A frame that declares a content size of up to 128 MiB decodes into one
  allocation of that size plus 64 bytes. Each block reserved 128 KiB past
  its start, so near the end of the frame the output doubled and was
  copied: a 1 MB frame decoded into a 2 MB buffer and a 2 KB frame into a
  128 KiB buffer. This affected `decompress`, `decompress_into` and a
  `DecompressContext` decoding into a new `Vec`.

## [0.8.10] - 2026-09-26

### Changed

- `DecompressContext` is available with the `alloc` feature in `no_std`
  builds. It no longer requires `std`.
- Bump the JSR and npm packages to `0.5.10`.

### Fixed

- `DecompressContext` and `FrameDecoder` no longer decode a frame with stale
  sequence tables from the previous frame. After a failed frame, a reused
  context could accept a malformed frame or reject a valid one, and
  `FrameDecoder` could reject valid concatenated frames whose first block
  repeats the previous frame's table header.
- `FrameDecoder` with a dictionary no longer reuses the previous frame's
  cached Huffman header after installing the dictionary's table, which made
  valid concatenated dictionary frames fail with `BadHuffmanStream`.

## [0.8.9] - 2026-09-25

### Added

- Added caller-owned output methods to `DecompressContext` for pipelines that
  need decoded buffers to outlive the next context call without copying.
- Added `CompressContext::compress_into`, which writes a frame into a
  caller-owned slice while reusing the context's tables.

### Fixed

- `CompressContext::with_dict` no longer panics when an input that restores
  the prepared hash table snapshot follows one that took the per-call
  dictionary path, such as a small then a large input at L3.
- `compress_bound` now covers frames with a dictionary ID and an 8-byte
  content size.
- Huffman literal compression no longer silently falls back to raw literals.
  Code lengths are limited to 11 bits instead of rejecting deeper trees, and
  literals with byte values above 128 use FSE-compressed Huffman weights.
  Compressed output is up to 23% smaller on Silesia text at negative levels.
- Reuse of the previous block's Huffman table is now chosen by estimated size
  against a fresh table, not only against raw literals.
- Blocks without usable matches are Huffman-coded as literal-only blocks
  instead of being stored raw.
- A block that falls back to raw storage no longer leaves its Huffman table
  available for reuse by the next block, which could reference a table the
  decoder never received.
- Huffman literal headers with more than 255 explicit weights are rejected,
  as in C zstd.

### Changed

- The encoder selects AVX2/BMI2 code paths at runtime through
  `fearless_simd`. Builds without `target-cpu=native` now run the match
  finders and block encoder with BMI2 on supporting CPUs. Upgraded
  `fearless_simd` to 1.0.
- Faster encoding: word-wise backward match extension, fixed-width literal
  copies, and a Huffman encoder that writes four symbols per flush.
- The encoder's bit writers no longer use `unsafe`.
- Faster decoding: literal runs copy a fixed 16 bytes when the source allows
  it (no length-dependent branches), and the 4-stream Huffman decoder runs a
  precomputed number of check-free rounds. Up to 25% faster on text and
  literal-heavy input, 14-20% in `paranoid` builds.
- Retuned the fast levels now that Huffman literals work. L-8 to L-1 hash
  6 bytes instead of 5, L1 and L2 hash 6 bytes with larger tables and more
  aggressive skip acceleration. Geomean over 14 Silesia and web files:
  L-8 to L2 encode 25-50% faster, L-7 to L2 compress 6-17% smaller, L-8
  compresses 1.3% larger.
- L-8 is now L-7 with a larger step and faster skip acceleration. It keeps
  Huffman literals and no longer gives up on blocks with few matches.
  Geomean over Silesia: 508 MB/s at ratio 2.02, against L-7 at 468 MB/s
  and 2.06. The old L-8 reached 576 MB/s at 1.75.
- Small inputs on the negative levels skip Huffman literals up to a
  per-level size: 2 KiB at L-1, growing 1.5x or 1.33x per level to 24 KiB
  at L-8. At 2 KiB and below every negative level skips Huffman, for hot
  loops over small messages.
- On those inputs the negative levels search for matches more densely
  (smaller step, 5-byte minimum match), so they still compress: on a 2 KiB
  slice of dickens, 1.08 at L-8, 1.13 at L-7, up to 1.31 at L-1.
- Inputs in that raw-literal range skip the incompressibility sampling. It
  cost about as much as their match search. L-8 encodes 1-2 KiB text inputs
  about 2x faster.
- `force_raw_literals` parameters no longer give up on blocks with few
  matches.
- The streaming encoder no longer switches to raw literals because a flushed
  block is small.
- Faster Huffman table setup for small blocks: Huffman weights use FSE table
  log 5 only, as C zstd does, and the literal entropy check reuses the
  literal histogram.
- L-8 to L-1 keep dense literals raw (sampled entropy above 6.25 bits per
  byte). Low-compressibility input encodes at over 500 MiB/s on these
  levels.
- Faster decoding of small blocks. Custom FSE sequence tables are built in
  place, Huffman weights decode four per refill, and Huffman table setup no
  longer branches on zero weights. Decoding 512 B to 2 KiB slices of C zstd
  L3 output is 1.15x to 1.8x faster.
- Faster decoding of blocks that carry their own FSE tables, common from
  1 KiB up. FSE decode tables spread without per-symbol branches, table
  descriptions parse from a bit window, cached sequence tables copy only
  their used entries, and the last symbols of each Huffman stream decode
  without per-symbol refills. Decoding 1 to 2 KiB slices of C zstd L3
  output is 1.24x to 1.30x faster, 512 B slices 1.07x to 1.09x.
- Benchmark charts compare against lz4rip 0.11.7, `small_decode.svg` covers
  512 B to 1 MiB like `small_encode.svg`, and the outdated aarch64 charts are
  removed.
- Bump `zrip-core` to `0.11.0`, `zrip-encode` to `0.9.0`, and `zrip-decode`
  to `0.8.8`.
- Bump `@paddor/zrip` to `0.5.9` on JSR and npm.

## [0.8.8] - 2026-09-10

### Added

- Added reusable-context control over the standard frame content checksum for
  formats that already authenticate decoded content.
- Added npm package metadata, Node-compatible WASM initialization, and a dry
  pack/test path for `@paddor/zrip`.
- Added an npm release workflow that builds, smokes, and publishes
  `@paddor/zrip` from GitHub Actions with OIDC provenance.

### Fixed

- Fix JSR package initialization after `deno bundle` by importing WASM and
  its generated bindings through the module graph.
- Accept explicitly encoded dictionary ID zero without requiring a dictionary.
- Ignore the unused frame descriptor bit while retaining reserved-bit checks.
- Correct `FrameDecoder` skippable-frame lengths and reject truncated payloads.
- Reject incomplete streaming frame headers, including after a complete frame.
- Discard failed decoder output and require `FrameDecoder::reset` after decoding
  or reader errors, preventing later reads from returning rejected block data.
- Keep `FrameEncoder` failed after write, flush, or finalization errors,
  including partial writes and `WouldBlock`. Discard incomplete output and
  create a new encoder after an error.

### Changed

- Bump `zrip-core` to `0.10.1` and `zrip-encode`/`zrip-decode` to `0.8.7`.
- Bump `@paddor/zrip` to `0.5.8` on JSR and npm.

## [0.8.7]

### Changed

- Accelerated repeated no-match scanning in the fast and dfast encoders.
- Refreshed benchmark charts and updated their codec ordering and summary
  geomean calculation.
- Bumped JSR package `@paddor/zrip` to 0.5.7.

## [0.8.6]

### Changed

- Bumped JSR package `@paddor/zrip` to 0.5.6.
- Bumped `fearless_simd` to 0.7.0 and simplified runtime SIMD dispatch to use
  the upstream cached level detection.
- Replaced the published `zrip-core` CPU tier helper with a narrower BMI2
  feature predicate.
- Refreshed x86_64 benchmark charts.

### Fixed

- Emit explicit bounded window descriptors for large, dictionary, and
  no-content-size zstd frames instead of deriving unbounded decode windows from
  content size.

## [0.8.5]

### Added

- Added JSR decompression options for maximum decompressed size limits.

### Changed

- Bumped JSR package `@paddor/zrip` to 0.5.5.

### Fixed

- The JSR package now ships scalar WASM as `zrip_wasm_bg.wasm`, matching
  wasm-bindgen glue while keeping `zrip_simd.wasm` for SIMD auto-detection.
- Enforce decompression output limits across concatenated zstd frames instead
  of applying the limit independently to each frame.

## [0.8.4]

### Added

- Added Kani proof harnesses for unsafe encoder and decoder primitive bounds.

### Changed

- Updated the JSR publish workflow to run `jsr publish` from GitHub Actions
  for provenance-backed CI publishing.
- Bumped JSR package `@paddor/zrip` to 0.5.3.
- Bumped `fearless_simd` to 0.6 and the MSRV to Rust 1.89.
- Replaced the Python chart scripts with the Rust Plotters chart generator.
- Reworked benchmark corpus bootstrap and removed the `binggan` benchmark.
- Refreshed x86_64 benchmark charts.
- Marked helper functions with caller-upheld safety preconditions as
  `unsafe fn`.

### Fixed

- Made `compress_into` write directly into the caller-provided output buffer.

## [0.8.3]

### Added

- Added Miri regression coverage for unsafe-boundary failures and
  adversarial malformed inputs found during the safety audit.
- Added `scripts/overnight_memory_audit.sh`, a pre-release Miri and ASAN fuzz
  audit harness that records per-phase logs and summaries while reusing the
  bounded unsafe-primitives Miri helper.
- Bumped JSR package `@paddor/zrip` to 0.5.2 for the current Rust codec.

### Changed

- Tightened safe API boundary validation before unsafe codec primitives run.
- Moved bitstream and Huffman unsafe operations behind narrower scratch and
  primitive adapters, reducing duplicated unsafe surface area.
- Fixed reverse bitstream fast-refill bounds and documented the pointer
  invariant used by the optimized path.
- Removed unused bitstream and sequence helpers after the boundary cleanup.
- Moved sequence table masks into `SeqTable` and avoided mask reloads in the
  decode hot path.
- Kept `paranoid` primitive loads in safe Rust while reducing redundant
  bounds checks with fixed-size slice chunks.
- Documented the chart refresh workflow and refreshed x86_64 and wasm32
  benchmark charts.
- Bumped the internal `zrip-core` crate to 0.9.0 for its internal API cleanup;
  `zrip`, `zrip-encode`, and `zrip-decode` remain patch releases.

## [0.8.2]

### Added

- Added decode APIs for zstd frames whose 4-byte magic number is stored out
  of band, matching OpenZL transform payloads.
- Added `scripts/miri_unsafe_primitives.sh`, a bounded parallel Miri runner
  for the unsafe encode and decode primitive tests.
- Added `release-plz` automation for release PRs, tags, crates.io
  publishing, and GitHub releases.

### Changed

- Avoid repeated predefined LL/OF/ML sequence table clones when compressed
  blocks keep using predefined sequence tables.
- Specialized one-sequence decode execution and wide match copies for tiny
  OpenZL-style zstd frames.
- Unrolled the multi-sequence decode loop when the reverse bit reader can use
  its fast refill path.
- Reuse identical explicit Huffman decode tables across frames.
- Folded Huffman weight max scanning into the weight-sum pass.
- Tuned encoder levels L-7 through L4 for smoother speed and ratio spacing,
  including the small-input curves.
- Simplified and documented unsafe primitive boundaries in the encode,
  decode, and core crates.
- Updated README, DESIGN, SAFETY, and DEVELOPMENT docs for level 0 behavior,
  all-level decode support, current unsafe boundaries, and release audit
  workflow.
- Updated JSR package docs and tests for L-8 encode support and all-level
  decode compatibility.
- Bumped benchmark comparison dependencies, including structured-zstd 0.0.48.
- Refreshed x86_64 and wasm32 benchmark charts.

## [0.8.1]

### Changed

- Reused Huffman decode tables and `MaybeUninit` FSE sequence table storage
  to remove per-block decode allocations.
- Specialized decoder no-history execution and sequence table reads to
  reduce decode hot-loop work.
- Specialized DFast MLS4, Fast L1 hash-log, and rare Fast MLS7 encode hot
  paths.
- Preserved copied `MaybeUninit` sequence entries for the default path while
  borrowing sequence table entries in `paranoid` builds, recovering
  `paranoid` decode throughput.
- Refreshed x86_64 benchmark charts after rebenchmarking `zrip` and
  `zrip paranoid` with performance governor and turbo off.
- JSR package `@paddor/zrip` bumped to 0.5.1 for the current Rust codec.

## [0.8.0]

### Added

- Level -8 (zrip-only): same parameters as old L-7 but with
  `force_raw_literals`, extending the level range from [-7, 4] to [-8, 4].
  Old L-7 now gets Huffman-compressed literals while L-8 trades ratio for
  maximum encode throughput.
- 3-tier dictionary setup in `CompressContext` adapts hash table
  initialization to input size: micro inputs use a linear-scan attached
  match finder with raw literals, small inputs add Huffman from dict
  tables, large inputs copy the full hash snapshot.
- Decode-side dictionary FSE/Huffman caching: pre-promotes dict tables at
  construction time so each frame clones promoted tables instead of
  rebuilding from raw dictionary entries.
### Changed

- L2 `hash_log` raised from 16 (256 KB) to 17 (512 KB) for better ratio.
- `huf_worth_trying` minimum gain threshold raised from n/256 (~0.4%) to
  n/32 (~3%) to skip Huffman table builds on marginally compressible
  blocks.
- Per-level raw literals size ramp skips Huffman for tiny blocks.
- Decode doctests changed to `no_run` so Miri does not attempt
  `fearless_simd::dispatch!` AVX2 paths it cannot emulate.

## [0.7.3]

### Fixed

- Three UB vulnerabilities found by miri:
  - `ReverseBitReader::refill_fast` could underflow `ptr` and read out of
    bounds on short streams. Now returns early instead of relying on
    `debug_assert!`.
  - Huffman decode functions trusted `table_log` without checking that the
    table had enough entries, allowing out-of-bounds `get_unchecked`.
    All entry points now validate `table.len() >= 1 << table_log`.
  - Sequence execution did not check trailing-literal length against the
    block-size limit, allowing `fast_extend_from_slice` to write past the
    reserved capacity.
- `compress_with_params` and `level_params_for_size` now clamp `hash_log`
  and `chain_log` to [6, 30], preventing out-of-bounds hash table access
  when callers supply extreme values.

## [0.7.2]

### Fixed

- README: corrected "Safe decoder" claim. The decode crate has unsafe in
  `fast_vec.rs`; only the `paranoid` feature makes it fully safe.
- Regenerated small-input benchmark chart with structured-zstd 0.0.45.

## [0.7.1]

### Fixed

- Excluded `jsr/` directory from the published crate package.

## [0.7.0]

### Changed

- Decoder SIMD dispatch replaced with `fearless_simd::dispatch!`. Removed
  the entire `simd_decode/` directory (3 platform-specific fused decode
  loops, ~1300 lines) and all platform SIMD primitives in `core/simd/`
  (~800 lines). A single safe Rust implementation in `exec.rs` now handles
  all platforms; `fearless_simd` compiles it with the appropriate target
  features at build time.
- FSE sequence decode tables changed from `Vec` + raw-pointer
  `FseSeqTableView` to fixed-size `[FseSeqDecodeEntry; 512]` arrays with
  `state & 511` indexing. LLVM proves the index is always in bounds,
  eliminating bounds checks and all associated unsafe. Smaller stack frame
  (232 bytes vs 296 bytes).
- Decoder literal and match copies use wild-copy functions in `fast_vec.rs`:
  16-byte unaligned load/store loops for non-overlapping copies, pattern
  stamping for small overlapping offsets, `write_bytes` for RLE. Under
  `paranoid`, these fall back to `extend_from_slice` and
  `extend_from_within`.
- `paranoid` feature now gets full SIMD multiversioning via `fearless_simd`
  (no unsafe needed). Only Huffman BMI2 dispatch and wild-copy are gated
  out. Paranoid decode throughput improved significantly compared to 0.6.0
  where SIMD dispatch was unavailable.
- Bumped structured-zstd bench dependency to 0.0.45 and regenerated all
  benchmark charts (x86_64, wasm32).
- Updated DEVELOPMENT.md with paranoid bench instructions and full chart
  workflow.

### Removed

- `crates/decode/src/simd_decode/` (x86_64, aarch64, wasm32 fused decode).
- `crates/core/src/simd/` platform modules (avx2, sse2, bmi2, neon,
  simd128, scalar, copy). Only `CpuTier` enum and `cpu_tier()` remain for
  Huffman BMI2 dispatch.

## [0.6.0]

### Added

- WASM SIMD128 decode path: fused FSE decode+execute loop
  (`simd_decode/wasm32/decode.rs`) and core SIMD primitives (wildcopy,
  copy_match, common_prefix_len) in `simd/wasm32/simd128.rs`. Dispatched
  via `CpuTier::Wasm32Simd128` at compile time when
  `target_feature = "simd128"` is enabled.
- Long distance matching (LDM) encoder (`ldm.rs`): gear hash scan with
  gap fill via Fast/DFast strategy. Controlled via `Options::ldm(true)`
  and `Options::window_log(n)`. Enabled by default via the `ldm` feature
  flag, with zero runtime cost when not activated.
- Cross-block match references in streaming encoder: matches can now
  reference data from prior blocks within the window, improving
  compression ratio on multi-block inputs.
- `Options` API for configuring `window_log` and `ldm` on
  `compress_opts()` and `FrameEncoder::with_options()`.
- wasm32 benchmark charts (`doc/charts/wasm32/`) comparing zrip
  (SIMD128), zrip paranoid (no SIMD), C zstd (libzstd via wasi-sdk),
  and structured-zstd.
- `--profile` flag for plot scripts (`scripts/profiles.py`) enabling
  per-target chart generation with consistent codec colors and labels.
- Streaming, LDM, and cross-block matching tests in
  `tests/streaming.rs`.

### Fixed

- 32-bit overflow in `parse_compressed_header` format-3 branch
  (`literals.rs`): `(data[4] as usize) << 28` overflows on wasm32
  where usize is 32 bits. Fixed by accumulating into u64.
- `cpu_tier()` now returns `Scalar` under Miri to avoid UB from CPUID
  intrinsics.
- Unused variable warning on targets without prefetch support.

### Changed

- Bench cache layout restructured to per-target directories
  (`~/.cache/zrip/{arch}/L{level}/{codec}.jsonl`).
- Corpus paths resolved via `CARGO_MANIFEST_DIR` so bench downloads
  land in `bench/corpus/` regardless of working directory.
- JSR package `@paddor/zrip` bumped to 0.3.0.

## [0.5.1]

### Fixed

- Decoder now enforces per-table accuracy log limits: literal lengths
  and match lengths max 9, offsets max 8 (RFC 8878 section 3.1.1.3.2.1).
- Decoder rejects Huffman weight FSE tables with accuracy log > 6
  (RFC 8878 section 4.2.1).
- Decoder rejects Huffman streams with leftover bits after decoding.
- Decoder validates match offset does not exceed total output produced
  so far (current block + previous blocks + dictionary).
- Decoder validates sequence execution does not consume more literals
  than available, and that the last sequence uses all remaining literals.
- Decoder validates cooked match length and literal length values are
  within bounds.
- Decoder rejects Repeat_Mode on first block when no prior FSE table
  exists.

### Added

- `tests/spec_conformance.rs`: comprehensive test suite covering all
  new decoder validation paths and existing error paths.
- JSR publish workflow (`.github/workflows/jsr.yml`) with provenance
  via OIDC. Builds WASM and publishes `@paddor/zrip` on push to main.

### Changed

- JSR package `@paddor/zrip` bumped to 0.2.0: added package description,
  JSDoc on all exported symbols (`Compressor`, `Decompressor`,
  `Dictionary`), and rebuilt WASM artifacts.
- Bumped structured-zstd bench dependency to 0.0.44 and regenerated
  benchmark charts.

## [0.5.0]

### Added

- `paranoid` feature: compiles pure safe Rust with zero unsafe code.
  `#![forbid(unsafe_code)]` enforced on all four crate roots. Every
  unchecked operation has a safe alternative behind `#[cfg(feature =
  "paranoid")]`. SIMD modules gated out entirely; `cpu_tier()` returns
  `Scalar`. Even with paranoid, zrip L1 encode is >2x faster than
  ruzstd.
- CI job for `--features paranoid`: test + clippy.
- WebAssembly package published as
  [`@paddor/zrip`](https://jsr.io/@paddor/zrip) on JSR. Scalar and
  SIMD128 variants with auto-detection. 15% faster encode and 14%
  faster decode than C zstd compiled to WASM.

### Changed

- Replaced pointer-based `exec.rs` (scalar sequence decoder) with safe
  index-based implementation using `Vec<u8>` operations. Zero
  performance impact on default builds (SIMD handles all decode on
  AVX2/NEON hardware). Deleted `decode/src/primitives.rs` (dead code
  after this change).
- Regenerated x86_64 benchmark charts with paranoid data.

## [0.4.0]

### Added

- `PreparedDict` for hot-loop dictionary compression: pre-computes hash
  tables and entropy tables once, amortizing setup across many small
  compress calls.
- `decompress_with_limit(input, max_output_size)` and
  `SAFE_DECOMPRESS_LIMIT` constant for bounded decompression that
  rejects frames claiming unreasonable output sizes.
- Dict entropy table reuse and small-input optimizations for Fast
  strategy: skips redundant Huffman/FSE table construction when
  dictionary tables can be reused, improving throughput on small inputs.

### Fixed

- Integer overflow in `compress_bound` for near-`usize::MAX` inputs.

### Changed

- Split `CorruptSequences` error into specific variants
  (`CorruptLiteralLength`, `CorruptMatchLength`, `CorruptOffset`) for
  better diagnostics.
- Restricted internal types from leaking through `pub use` of
  sub-crates.
- Deduplicated `parse_fse_table_description`, `build_decode_table`,
  `write_seq_count`, and `write_frame_header` helpers across encode and
  decode paths.
- Replaced `assert_unchecked` with cold-path panic in
  `assert_rep_valid` for safer debug builds.
- Added `debug_assert` guards for Huffman table and unsafe invariants.
- Gated std-only tests and examples behind `feature = "std"`.
- Updated benchmark charts with structured-zstd 0.0.42 results and
  added L-3/L-1 lines to small-input chart.
- Added codebase size note to README.

## [0.3.4]

### Added

- SECURITY.md with private vulnerability reporting instructions.

## [0.3.3]

### Fixed

- Bump sub-crate versions to allow publishing on crates.io (0.3.2
  sub-crates were never published).

## [0.3.2]

### Added

- DESIGN.md: encode/decode pipeline, SIMD dispatch, compile-time
  specialization, level parameters, and divergences from C zstd.
- SAFETY.md: catalogs 17 verified C zstd memory safety bugs that Rust
  prevents by construction (CVEs, OSS-Fuzz findings, AFL reports).
- Per-file pipeline chart (`plot_pipeline.py` and `pipeline.svg`).
- aarch64 benchmark charts behind collapsible in README.
- Dictionary training example in README (`train_dict_fastcover`).

### Changed

- Replaced stale README performance tables with auto-generated charts.
- Chart legend label changed from "safe API" to "encapsulated unsafe".
- Fixed README Levels table: min-match was wrong for L1 (said 7, is 4)
  and L2 (said 6, is 4).
- `detect_hardware()` in plot scripts now supports `ZRIP_CPU` env var
  for macOS/aarch64 chart subtitle.
- Added `include` field to Cargo.toml for crates.io packaging.

## [0.3.1]

### Fixed

- UB in SIMD decode: `wildcopy_neon_write32` computed an out-of-bounds pointer
  before checking if the fast path applies, triggering UB even when `len < 32`.
- Removed dead `decode_sequences_neon` that referenced undefined variables and
  would fail to compile on aarch64.
- Fixed `eprintln!("")` clippy warning in decode_compare example.

### Changed

- Split monolithic 3k-line test file into focused modules (`roundtrip`,
  `interop`, `streaming`, `dict`, `adversarial`, `proptest_tests`).
- Made tests Miri-compatible: avoid C zstd FFI and SIMD paths under Miri,
  use pure-Rust scalar fallbacks.
- Removed stale version badge from README.

## [0.3.0]

### Added

- Streaming dictionary compression: `FrameEncoder::with_dict()`,
  `FrameDecoder::with_dict()`, and `reset_with_dict()` for buffer-reusing
  streaming with trained dictionaries.
- `CompressContext::with_dict()` and `DecompressContext::with_dict()` for
  reusable one-shot dictionary compression.

### Changed

- Encapsulated all unsafe behind `primitives.rs` modules with safe
  `pub(crate)` signatures. Every algorithm module now enforces
  `#![forbid(unsafe_code)]`. Unsafe confined to primitives, SIMD intrinsics,
  and the 4-stream Huffman decoder.

## [0.2.1]

### Fixed

- Sub-crate feature flags: `std` now correctly enables `alloc` in zrip-encode
  and zrip-decode, fixing compilation when published to crates.io.
- Added version specifiers to workspace path dependencies for crates.io
  publishing.

## [0.2.0]

### Changed

- Split into workspace crates (zrip-core, zrip-encode, zrip-decode). Public API
  unchanged.
- Encode throughput improved 4-17% across all levels:
  - Reduced instruction count 9.6% via gather loop and stack-allocated FSE
    tables in the block encoder.
  - Likely/unlikely branch hints on encode and decode fast paths.
  - Inlined DFast rep offsets and hash helpers to eliminate aliasing barriers.
  - Switched DFast short hash to h5 for +5% encode speed.
  - Fixed DFast `rep_match_loop` to avoid redundant hash lookups.
  - Reduced match finder register pressure by eliminating ip3 and deferring
    hash computation.
- Decode throughput improved 5-24% across all levels:
  - Reduced decode instruction count via inline rep offsets and no-history
    specialization.
  - Likely/unlikely branch hints on decode fast paths.
- Switched negative levels to 5-byte hash for fewer false collisions.
- Fixed L1/L2 accidentally using hash5 when min_match >= 5.
- Removed dead code and unused unchecked modules across workspace.
- Updated dev-dependency structured-zstd to 0.0.40.

## [0.1.4]

### Changed

- Split README benchmark table by compressible/incompressible corpus.

## [0.1.3]

### Changed

- Level 0 now maps to the library default (level 1) instead of returning an
  error. Exported `DEFAULT_LEVEL` constant.
- L-7 now emits raw literals and uses predefined FSE tables only, skipping
  Huffman encoding and custom FSE table construction. Lower ratio, higher
  throughput.

## [0.1.2]

### Changed

- Aligned negative-level params to C zstd 1.5.7: window_log 14->19,
  hash_log 14->13. The larger window improves ratio at negative levels
  (L-7: 2.19x -> 2.39x geomean) and the smaller hash table (32KB, fits L1
  cache) keeps encode speed competitive.
- Updated dev-dependency structured-zstd to 0.0.37.

### Added

- Encode speed vs compression ratio scatter chart showing all levels L-7..L4.

## [0.1.1]

### Changed

- Aligned L1 and L2 compression parameters to C zstd 1.5.7 defaults
  (hash_log 17->14 at L1, 18->16 at L2), reducing hash table pressure on L1
  cache and improving encode throughput on all data.
- L1 encode throughput improved ~18% (193->228 MB/s geomean).
- L1 decode throughput improved ~18% (566->667 MB/s geomean).
- L3 DFast window_log increased from 20 to 21 to match C zstd.

### Added

- Mid-block match ratio bail-out in the Fast encoder: blocks with poor match
  rates are detected and emitted as raw blocks early, avoiding wasted work on
  incompressible data.
- Encoder pre-check in block_encoder that skips FSE/Huffman encoding when
  total match bytes cannot beat a raw block.

## [0.1.0]

- Initial release: Fast/DFast encode (levels -7..4), decode, streaming,
  dictionary compression (COVER/FastCOVER), SIMD-dispatched hot paths, no_std.
