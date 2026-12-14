/** Options for decompression calls. */
export interface DecompressOptions {
  /** Maximum decompressed bytes across all frames, 0 to 4294967295. */
  maxDecompressedSize?: number;
}

/** Decompression context that reuses its buffers across calls. */
export class Decompressor {
  /** Creates a context without a dictionary. */
  constructor();
  /** Creates a context for frames compressed with `dict`. */
  static withDict(dict: Dictionary): Decompressor;
  /**
   * Decompresses all frames in `input`.
   * @throws On invalid input, or output above `options.maxDecompressedSize`.
   */
  decompress(input: Uint8Array, options?: DecompressOptions): Uint8Array;
  /** Releases the WASM memory. Later calls throw. Safe to call twice. */
  free(): void;
  /** Calls `free()`, for `using`. */
  [Symbol.dispose](): void;
}

/**
 * A parsed zstd dictionary, as `zstd --train` writes it. This entry has its
 * own WASM instance: pass it only to functions of `@paddor/zrip/decode`.
 */
export class Dictionary {
  /** Parses dictionary bytes. Throws if they are not a valid dictionary. */
  constructor(data: Uint8Array);
  /** The dictionary ID that frames compressed with it carry. */
  readonly id: number;
  /** Releases the WASM memory. */
  free(): void;
  /** Calls `free()`, for `using`. */
  [Symbol.dispose](): void;
}

/** Loads the scalar, decode-only WASM module. Call it before anything else. */
export function init(): Promise<void>;
/** Initializes synchronously from preloaded WASM bytes. */
export function initSyncFromBytes(bytes: BufferSource): void;
/**
 * Decompresses all frames in `input`.
 * @throws On invalid input, or output above `options.maxDecompressedSize`.
 */
export function decompress(
  input: Uint8Array,
  options?: DecompressOptions,
): Uint8Array;
/** `decompress` for frames compressed with `dict`. */
export function decompressWithDict(
  input: Uint8Array,
  dict: Dictionary,
  options?: DecompressOptions,
): Uint8Array;
