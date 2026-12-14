# @paddor/zrip

Pure Rust zstd codec compiled to WebAssembly. Decodes standard zstd blocks and
frames produced at any compression level. Encodes levels -7 through 4 for fast
transfer pipelines. First-class dictionary support.

Automatically detects WASM SIMD support and loads the appropriate binary.

## Usage

```js
import { compress, decompress, init } from "@paddor/zrip";

await init();

const data = new TextEncoder().encode("hello world".repeat(1000));
const compressed = compress(data, 1);
const original = decompress(compressed);
const bounded = decompress(compressed, { maxDecompressedSize: data.length });
```

## Decode only

`@paddor/zrip/decode` decodes without the encoder. It loads one scalar WASM file
of 136 KB (42 KB gzipped) instead of 426-443 KB, at the same decode speed. SIMD
decodes only 2-3% faster, so this entry has no SIMD build.

```js
import { decompress, init } from "@paddor/zrip/decode";

await init();
const original = decompress(compressed);
```

It exports `init`, `initSyncFromBytes`, `decompress`, `decompressWithDict`,
`Decompressor` and `Dictionary`. Its WASM instance is separate from the full
entry, so a `Dictionary` works only with the entry that created it.

## Vite

`init()` loads `pkg/zrip_simd.wasm` or `pkg/zrip_wasm_bg.wasm` with
`new URL(..., import.meta.url)`, and the decode entry loads
`pkg/decode/zrip_wasm_bg.wasm`. Vite builds emit the files that the app imports
as assets. The dev server pre-bundles dependencies away from them, so exclude
the package:

```js
// vite.config.js
export default {
  optimizeDeps: { exclude: ["@paddor/zrip"] },
};
```

## Source

Rust source and native benchmarks:
[github.com/paddor/zrip](https://github.com/paddor/zrip)
