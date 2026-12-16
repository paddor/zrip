# zrip

Pure Rust zstd codec. The decoder reads standard zstd blocks and frames
produced at any zstd compression level. The encoder supports levels -7 through
4 for fast transfer pipelines. First-class dictionary support.

## Why zrip

- **Speed.** Negative levels beat C zstd's speed at the same ratio on most
  files. See [Performance](#performance).
- **Small inputs.** Tuned for hot loops of small messages. On 512 B to 8 KiB
  inputs, round trips beat C zstd at every level. See
  [Performance](#performance).
- **No `unsafe`.** Every zrip crate is `#![forbid(unsafe_code)]`. The
  default `simd` feature adds `fearless_simd`, which uses `unsafe` inside;
  `default-features = false` without `simd` builds with no `unsafe` at all.
  See [SAFETY.md](SAFETY.md).
- **Small.** About 15k lines of Rust. No levels above 4; their extra ratio
  matters for storage, not transfers.
- **Dictionaries.** Built-in FastCOVER training.
- **Push API.** Sans-io `PushEncoder` and `PushDecoder` for async codecs and
  protocol stacks. See [Push](#push-sans-io).
- **Adaptive level.** Picks the level at run time from what limits the
  transfer: output, CPU, or input. See [Adaptive level](#adaptive-level).
- **`no_std` + `alloc`.** The `frame` feature needs `std`.
- **WebAssembly.** [`@paddor/zrip`](https://jsr.io/@paddor/zrip) on JSR and
  npm, with WASM SIMD detection. On npm, `@paddor/zrip/decode` decodes
  only, from a 136 KB WASM file.

## Performance

![zstd pipeline benchmark](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/summary.svg)

<details>
<summary>x86_64 details (per-file pipeline, scatter, matrix, small inputs)</summary>

![per-file pipeline](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/pipeline.svg)
![encode speed vs compression ratio](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/scatter.svg)
![decode speed vs compression ratio](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/decode_scatter.svg)
![per-file encode/decode matrix](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/matrix.svg)
![tiny input pipeline by compressibility](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/tiny_matrix.svg)
![small input encode throughput](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/small_encode.svg)
![small input decode throughput](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/small_decode.svg)
</details>

<details>
<summary>x86_64 dictionaries (Silesia slices from 64 B to 1 MiB, with and without a dictionary)</summary>

![dictionary sweep at level 1](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/sweep.svg)
![dictionary sweep at level 3](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/x86_64/sweep_l3.svg)
</details>

<details>
<summary>aarch64 (Apple M5, Linux VM)</summary>

![aarch64 pipeline summary](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/summary.svg)
![aarch64 per-file pipeline](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/pipeline.svg)
![aarch64 encode speed vs compression ratio](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/scatter.svg)
![aarch64 decode speed vs compression ratio](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/decode_scatter.svg)
![aarch64 per-file encode/decode matrix](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/matrix.svg)
![aarch64 tiny input pipeline by compressibility](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/tiny_matrix.svg)
![aarch64 small input encode throughput](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/small_encode.svg)
![aarch64 small input decode throughput](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/small_decode.svg)
![aarch64 dictionary sweep at level 1](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/sweep.svg)
![aarch64 dictionary sweep at level 3](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/aarch64/sweep_l3.svg)
</details>

<details>
<summary>wasm32 (wasmtime)</summary>

![wasm32 pipeline summary](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/wasm32/summary.svg)
![wasm32 per-file pipeline](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/wasm32/pipeline.svg)
![wasm32 encode speed vs compression ratio](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/wasm32/scatter.svg)
![wasm32 per-file encode/decode matrix](https://raw.githubusercontent.com/paddor/zrip/main/doc/charts/wasm32/matrix.svg)
</details>

## API

Levels go from -7 (fastest) to 4. Level 0 means the default, level 1.
[DESIGN.md](DESIGN.md) lists each level's parameters.

```rust
// One-shot (allocating)
let compressed = zrip::compress(input, 1)?;
let original   = zrip::decompress(&compressed)?;

// One-shot into caller buffer
let n = zrip::compress_into(input, &mut output_buf, 1)?;
zrip::decompress_into(&compressed, &mut output_vec)?;
// Into a buffer of the decoded size: fails if the output does not fit.
let len = zrip::decompress_to_slice(&compressed, &mut decoded_buf)?;

// Reusable context (amortizes table allocation across calls)
let mut ctx = zrip::CompressContext::new(1)?;
let compressed = ctx.compress(input)?;

let mut dec = zrip::DecompressContext::new();
let original = dec.decompress(&compressed)?;

// Reuse context state while writing into caller-owned buffers.
let mut frame = vec![0u8; zrip::compress_bound(input.len())];
let n = ctx.compress_into(input, &mut frame)?;
let mut owned = Vec::new();
dec.decompress_into(&frame[..n], &mut owned)?;
let len = dec.decompress_to_slice(&frame[..n], &mut decoded_buf)?;

// Decode only the first frame and ignore what follows it (padding, more
// frames). `consumed` is the input the frame took.
let decoded = zrip::decompress_frame_into(&padded, &mut owned, max_output)?;
let rest = &padded[decoded.consumed..];
```

### Streaming

```rust
use std::io::Write;

let mut enc = zrip::FrameEncoder::new(Vec::new(), 1)?;
enc.write_all(b"hello")?;
enc.write_all(b" world")?;
let compressed = enc.finish()?;

use std::io::Read;
let mut dec = zrip::FrameDecoder::new(&compressed[..]);
let mut out = String::new();
dec.read_to_string(&mut out)?;
```

`FrameEncoder` and `FrameDecoder` own persistent hash tables and
workspace buffers. Call `reset()` to start a new frame while reusing
all allocations:

```rust
let mut enc = zrip::FrameEncoder::new(Vec::new(), 1)?;
enc.write_all(b"first frame")?;
let first  = enc.reset(Vec::new())?;  // finishes frame, keeps buffers
enc.write_all(b"second frame")?;
let second = enc.finish()?;
```

### Push (sans-io)

`PushEncoder` and `PushDecoder` take input in chunks of any size and write
into caller buffers of any size, like zstd's `ZSTD_compressStream2` and
`ZSTD_decompressStream`. Use them where `Read`/`Write` don't fit: async
codecs, HTTP bodies, sans-io protocol stacks. They need only `alloc`.

```rust
use zrip::push::{EndOp, PushDecoder, PushEncoder, Status};

let mut enc = PushEncoder::new(1)?;
let mut frame = Vec::new();
for chunk in chunks {
    enc.encode_to_vec(chunk, &mut frame, EndOp::Continue)?;
}
enc.encode_to_vec(&[], &mut frame, EndOp::End)?;

let mut dec = PushDecoder::new();
let mut buf = [0u8; 4096];
let p = dec.decode(&frame, &mut buf)?;
// p.consumed, p.produced, p.status: NeedsInput, NeedsOutput or Finished
```

`decode` stops at each frame end with `Status::Finished`; call again for
the next frame. At end of input, `finish()` rejects a truncated frame.
`PushDecoder::max_window()` sets the window cap (128 MiB by default), and
with it the history kept.

### Large-window and long distance matching

The normal match finder operates within a sliding window (512 KiB at L1).
LDM finds matches at distances up to `1 << window_log` bytes by sampling
positions into a separate hash table. Useful for data with long-range
repeats: log files, database dumps, source archives. See
[DESIGN.md](DESIGN.md) for how LDM works.

```rust
let opts = zrip::Options::default().window_log(24).ldm(true);
let compressed = zrip::compress_opts(input, 1, &opts)?;
```

Streaming with LDM:

```rust
use std::io::Write;
let opts = zrip::Options::default().window_log(24).ldm(true);
let mut enc = zrip::FrameEncoder::with_options(Vec::new(), 1, &opts)?;
enc.write_all(input)?;
let compressed = enc.finish()?;
```

`.ldm(true)` without `window_log` uses a 128 MiB window (`window_log` 27), like
`zstd --long`. One-shot calls shrink it to the input. `FrameEncoder` does not
know its input size, so its frames always advertise 128 MiB, even short ones,
and decoders must allow that window. Set `window_log` for a smaller window.

`window_log` controls the maximum match distance (24 = 16 MiB, 27 = 128 MiB).
One-shot frames up to 128 MiB advertise their content size as the window, so
there LDM can reach the whole input. The main cost is memory: the encoder
allocates an LDM hash table of up to 8 MiB. `FrameEncoder` also buffers up to
twice the window, and `FrameDecoder` keeps up to two windows. On a long stream
at `window_log=27` that is ~275 MiB to encode and ~260 MiB to decode. On data
without long-range repeats, LDM adds overhead with no ratio benefit.

### Dictionary compression

```rust
let dict = zrip::Dictionary::from_bytes(&dict_bytes)?;
let compressed = zrip::compress_with_dict(input, 1, &dict)?;
let original   = zrip::decompress_with_dict(&compressed, &dict)?;
```

Streaming with a dictionary:

```rust
let mut enc = zrip::FrameEncoder::with_dict(Vec::new(), 1, dict.clone())?;
enc.write_all(input)?;
let compressed = enc.finish()?;

let mut dec = zrip::FrameDecoder::with_dict(&compressed[..], dict);
let mut output = Vec::new();
dec.read_to_end(&mut output)?;
```

`CompressContext::with_dict()` and `DecompressContext::with_dict()`
provide the same reuse for one-shot compression.

### Dictionary training

Build a dictionary from sample data using the built-in FastCOVER trainer.
Requires the `dict_builder` feature.

```rust
use zrip::dict::{train_dict_fastcover, fastcover::FastCoverParams};

let samples: Vec<&[u8]> = messages.iter().map(|m| m.as_bytes()).collect();
let dict = train_dict_fastcover(&samples, 16384, FastCoverParams::default());
// Use with compress_with_dict() / decompress_with_dict()
```

The size counts the dictionary header and tables, as in C zstd. Sizes under
256 bytes (`zrip::dict::MIN_DICT_SIZE`) count as 256.

`FastCoverParams { k: 0, ..Default::default() }` tries segment sizes from 32
to 2048 bytes on held-out samples and keeps the best. Small dictionaries gain
most: up to 20% smaller frames with 2 KiB on JSON logs. Training takes 3-8
times as long.

### Adaptive level

`zrip::adaptive::AdaptiveLevel` picks the level at run time. The caller reports
each window's compression work and what limited it: output, CPU, or idle input.
It settles on the best measured level, which the caller applies with
`CompressContext::set_level()`.

A sender that measures its output uses `zrip::adaptive::LevelWalk` instead.
It takes an `OutputWindow` per window (time the output refused bytes, batches
that stopped with input left), checks each step against the input rate it
carried, and now and then tries level -4.

## Features

| Feature        | Default | Description                                   |
|:---------------|:-------:|:----------------------------------------------|
| `std`          | yes     | Enables `FrameEncoder`, `FrameDecoder`        |
| `frame`        | yes     | Frame header parsing and writing; implies `std` |
| `alloc`        | yes     | `no_std` + heap via `alloc` crate; includes `CompressContext`, `DecompressContext` |
| `ldm`          | yes     | Long distance matching for large-window compression |
| `dict_builder` | no      | FastCOVER dictionary training                  |
| `simd`         | yes     | [`fearless_simd`](https://crates.io/crates/fearless_simd) runtime dispatch (AVX2+BMI2, NEON, SIMD128), `unsafe` inside `fearless_simd`; implies `std` |
| `paranoid`     | no      | Scalar paths even with `simd`: no `fearless_simd` code runs, but the dependency stays (see [SAFETY.md](SAFETY.md)) |
| `nightly`      | no      | `#[optimize]` attributes on hot functions      |

To decode only, depend on [`zrip-decode`](https://crates.io/crates/zrip-decode)
instead. It is zrip's decoder without `zrip-encode`, with the same decode API
at the same paths: `zrip::` becomes `zrip_decode::`. Only
`decompress_with_dict` and `decompress_with_dict_and_limit` take an
`Option<&Dictionary>`.

## Safety

[SAFETY.md](SAFETY.md) describes how zrip stays fast without `unsafe` and
catalogs C zstd memory safety bugs that Rust prevents by construction.

All codec paths are fuzz-tested (21 targets). Fuzz targets cover round-trip
correctness, cross-validation against C zstd, streaming, dictionary modes,
push chunking, and corruption resistance (bitflip, splice, truncate,
overwrite). A differential test and fuzz target check that the decoder
accepts exactly the frames C zstd accepts; [DEVELOPMENT.md](DEVELOPMENT.md)
lists the one exception.

## Design

[DESIGN.md](DESIGN.md) covers the encode/decode pipeline, performance
architecture, SIMD dispatch, compile-time specialization, and divergences
from C zstd.

## License

MIT. See [LICENSE](LICENSE).
