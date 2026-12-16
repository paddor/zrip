# zrip-decode

The zstd decoder of [zrip](https://crates.io/crates/zrip), without its encoder.

Depend on `zrip-decode` instead of `zrip` to decode only: it does not build
`zrip-encode`. Its decode API is zrip's, so `zrip::` paths become
`zrip_decode::`. Only `decompress_with_dict` and
`decompress_with_dict_and_limit` differ: they take an `Option<&Dictionary>`.

```toml
[dependencies]
zrip-decode = "0.8"
```

```rust
let data = zrip_decode::decompress_with_limit(&frame, zrip_decode::SAFE_DECOMPRESS_LIMIT)?;
```

It has the same `std`, `alloc`, `simd` and `paranoid` features as zrip. See
the [zrip README](https://github.com/paddor/zrip#readme).
