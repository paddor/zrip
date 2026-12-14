import {
  compress as wasmCompress,
  compressBound as wasmCompressBound,
  Compressor as _Compressor,
  compressWithDict as wasmCompressWithDict,
  decompress as wasmDecompress,
  Decompressor as WasmDecompressor,
  decompressWithDict as wasmDecompressWithDict,
  Dictionary as _Dictionary,
  initSync,
} from "./pkg/zrip_wasm.js";
import {
  decompressorClass,
  loadWasmBytes,
  maxDecompressedSize,
} from "./shared.js";

export const Compressor = _Compressor;
export const Dictionary = _Dictionary;
export const Decompressor = decompressorClass(WasmDecompressor);

const SIMD_TEST = new Uint8Array([
  0x00,
  0x61,
  0x73,
  0x6d,
  0x01,
  0x00,
  0x00,
  0x00,
  0x01,
  0x05,
  0x01,
  0x60,
  0x00,
  0x01,
  0x7b,
  0x03,
  0x02,
  0x01,
  0x00,
  0x0a,
  0x0a,
  0x01,
  0x08,
  0x00,
  0x41,
  0x00,
  0xfd,
  0x0f,
  0xfd,
  0x62,
  0x0b,
]);

let initialized = false;

export async function init() {
  if (initialized) return;

  const simd = WebAssembly.validate(SIMD_TEST);
  // Literal URLs let bundlers find and emit exactly these two files.
  const wasmUrl = simd
    ? new URL("./pkg/zrip_simd.wasm", import.meta.url)
    : new URL("./pkg/zrip_wasm_bg.wasm", import.meta.url);
  const bytes = await loadWasmBytes(wasmUrl);
  initSync({ module: new WebAssembly.Module(bytes) });
  initialized = true;
}

export function initSyncFromBytes(bytes) {
  if (initialized) return;
  initSync({ module: new WebAssembly.Module(bytes) });
  initialized = true;
}

export function compress(input, level = 1) {
  return wasmCompress(input, level);
}

export function decompress(input, options) {
  return wasmDecompress(input, maxDecompressedSize(options));
}

export function compressBound(inputLen) {
  return wasmCompressBound(inputLen);
}

export function compressWithDict(input, level, dict) {
  return wasmCompressWithDict(input, level, dict);
}

export function decompressWithDict(input, dict, options) {
  return wasmDecompressWithDict(input, dict, maxDecompressedSize(options));
}
