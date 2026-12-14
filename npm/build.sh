#!/bin/sh
set -e
cd "$(dirname "$0")"

# Node initialization uses wasm-bindgen's web API, independently of JSR's
# native WASM imports. Build into the npm package without replacing JSR files.
(cd ../jsr && bash build.sh web ../npm/src/pkg)

# The decode-only entry gets one scalar build without the encoder. SIMD
# decodes only 2-3% faster.
DECODE=src/pkg/decode
TMP=src/pkg-decode-tmp
rm -rf "$TMP"

echo "==> Building decode-only scalar WASM..."
(cd ../jsr/wasm && RUSTFLAGS="" wasm-pack build --target web --release \
  --out-dir "../../npm/$TMP" -- --no-default-features)

mkdir -p "$DECODE"
mv "$TMP/zrip_wasm.js" "$TMP/zrip_wasm.d.ts" "$TMP/zrip_wasm_bg.wasm" \
  "$TMP/zrip_wasm_bg.wasm.d.ts" "$DECODE/"
rm -rf "$TMP"

echo "==> Done. decode-only scalar: $(wc -c < "$DECODE/zrip_wasm_bg.wasm") bytes"
