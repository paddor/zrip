import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import test from "node:test";
import * as full from "../src/mod.js";
import * as decode from "../src/decode.js";

await full.init();
await decode.init();

test("decodes frames from the full entry", () => {
  const data = new TextEncoder().encode("decode-only entry".repeat(200));
  for (let level = -7; level <= 4; level++) {
    assert.deepEqual(decode.decompress(full.compress(data, level)), data);
  }
});

test("has no encoder", () => {
  assert.equal(decode.compress, undefined);
  assert.equal(decode.Compressor, undefined);
  const require = createRequire(import.meta.url);
  const entry = require.resolve("@paddor/zrip/decode");
  const wasm = readFileSync(
    resolve(dirname(entry), "pkg/decode/zrip_wasm_bg.wasm"),
  );
  const names = WebAssembly.Module.exports(new WebAssembly.Module(wasm)).map((
    e,
  ) => e.name);
  assert.ok(names.includes("decompress"));
  assert.ok(!names.some((n) => n.startsWith("compress")));
});

test("is less than half the size of the full scalar build", () => {
  const require = createRequire(import.meta.url);
  const pkg = resolve(dirname(require.resolve("@paddor/zrip")), "pkg");
  const decodeSize = statSync(join(pkg, "decode/zrip_wasm_bg.wasm")).size;
  const fullSize = statSync(join(pkg, "zrip_wasm_bg.wasm")).size;
  assert.ok(decodeSize * 2 < fullSize, `${decodeSize} vs ${fullSize}`);
});

test("decompress limit applies", () => {
  const data = new TextEncoder().encode("limited output".repeat(20));
  const compressed = full.compress(data);

  assert.throws(() =>
    decode.decompress(compressed, { maxDecompressedSize: data.length - 1 })
  );
  assert.deepEqual(
    decode.decompress(compressed, { maxDecompressedSize: data.length }),
    data,
  );
  assert.throws(
    () => decode.decompress(compressed, { maxDecompressedSize: -1 }),
    RangeError,
  );
});

test("stateful decompressor", () => {
  const data = new TextEncoder().encode("stateful decompression".repeat(50));
  const decompressor = new decode.Decompressor();

  assert.deepEqual(decompressor.decompress(full.compress(data)), data);
  decompressor.free();
  decompressor.free();
  assert.throws(() => decompressor.decompress(full.compress(data)), TypeError);
});

test("dictionary frames", (t) => {
  if (spawnSync("zstd", ["--version"]).status !== 0) {
    t.skip("zstd CLI not installed");
    return;
  }
  const dir = mkdtempSync(join(tmpdir(), "zrip-decode-"));
  try {
    const samples = [];
    for (let i = 0; i < 200; i++) {
      const sample = JSON.stringify({
        id: i,
        user: `user_${i % 20}`,
        action: ["click", "view", "scroll", "type"][i % 4],
        ts: 1700000000 + i * 60,
      });
      samples.push(sample);
      writeFileSync(join(dir, `s${i}`), sample);
    }
    const dictPath = join(dir, "dict");
    const train = spawnSync("zstd", [
      "--train",
      ...samples.map((_, i) => join(dir, `s${i}`)),
      "-o",
      dictPath,
    ]);
    assert.equal(train.status, 0, String(train.stderr));
    const dictBytes = readFileSync(dictPath);

    const input = new TextEncoder().encode(samples.slice(0, 10).join("\n"));
    const compressed = full.compressWithDict(
      input,
      1,
      new full.Dictionary(dictBytes),
    );
    const dict = new decode.Dictionary(dictBytes);

    assert.deepEqual(decode.decompressWithDict(compressed, dict), input);
    const decompressor = decode.Decompressor.withDict(dict);
    assert.deepEqual(decompressor.decompress(compressed), input);
    decompressor.free();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("package layout serves the decode WASM next to the resolved entry", () => {
  const require = createRequire(import.meta.url);
  const entry = require.resolve("@paddor/zrip/decode");
  const wasm = resolve(dirname(entry), "pkg/decode/zrip_wasm_bg.wasm");
  assert.ok(existsSync(wasm));
  assert.ok(WebAssembly.validate(readFileSync(wasm)));
});

test("typesVersions maps the decode types for TypeScript without exports", () => {
  const pkg = JSON.parse(
    readFileSync(new URL("../package.json", import.meta.url), "utf8"),
  );
  const types = pkg.exports["./decode"].types;
  assert.deepEqual(pkg.typesVersions, { "*": { decode: [types] } });
  assert.ok(existsSync(new URL(types, new URL("../", import.meta.url))));
});
