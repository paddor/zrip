// C zstd cross-validation tests.
#![cfg(feature = "std")]

const BLOCK: usize = zrip::frame::MAX_BLOCK_SIZE; // 128 KiB
const KNUTH: u32 = 0x9E37_79B1;
/// C zstd's highest level. Its ultra levels, in tests running in parallel,
/// run out of a 32-bit address space.
const C_MAX_LEVEL: i32 = if cfg!(target_pointer_width = "32") {
    19
} else {
    22
};

// ===== Encoder: zrip compress -> C decompress =====

#[test]
fn zrip_compress_c_decompress() {
    let original: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
    let compressed = zrip::compress(&original, 1).unwrap();
    let decompressed = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn roundtrip_all_levels_c_cross_validate() {
    let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(200_000).copied().collect();
    for level in [-7, -6, -5, -4, -3, -2, -1, 1, 2, 3, 4] {
        let compressed = zrip::compress(&original, level).unwrap();
        let c_decompressed = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("level {level} C decompress: {e}"));
        assert_eq!(c_decompressed, original, "level {level} C roundtrip");
    }
}

#[test]
fn roundtrip_all_levels_random_c_cross_validate() {
    let original: Vec<u8> = (0..100_000u32)
        .map(|i| ((i.wrapping_mul(KNUTH)) >> 24) as u8)
        .collect();
    for level in [-7, -6, -5, -4, -3, -2, -1, 1, 2, 3, 4] {
        let compressed = zrip::compress(&original, level).unwrap();
        let c_decompressed = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("level {level} C decompress: {e}"));
        assert_eq!(c_decompressed, original, "level {level} C roundtrip");
    }
}

/// Literals whose optimal Huffman tree is deeper than 11 bits: a few very
/// common symbols and a tail of rare ones, in pseudo-random order.
#[test]
fn roundtrip_deep_huffman_tree_c_cross_validate() {
    let mut cumulative = Vec::new();
    let (mut a, mut b, mut total) = (1u32, 1u32, 0u32);
    for _ in 0..20 {
        total += a;
        cumulative.push(total);
        (a, b) = (b, a + b);
    }
    let original: Vec<u8> = (0..200_000u32)
        .map(|i| {
            let r = i.wrapping_mul(KNUTH).rotate_left(7) % total;
            cumulative.iter().position(|&c| r < c).unwrap() as u8 + b'a'
        })
        .collect();
    for level in [-7, -5, -1, 1, 3, 4] {
        let compressed = zrip::compress(&original, level).unwrap();
        let c_decompressed = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("level {level} C decompress: {e}"));
        assert_eq!(c_decompressed, original, "level {level} C roundtrip");
        assert_eq!(zrip::decompress(&compressed).unwrap(), original);
    }
}

#[test]
fn frames_without_checksum_c_decompress() {
    use std::io::Write;

    let text = b"frames without a content checksum ".repeat(20);
    let large: Vec<u8> = text.iter().cycle().take(300_000).copied().collect();
    let off = zrip::Options::default().content_checksum(false);
    for data in [&text[..], &large] {
        for level in [-7, 1, 3, 4] {
            let one_shot = zrip::compress_opts(data, level, &off).unwrap();
            let mut writer = zrip::FrameEncoder::with_options(Vec::new(), level, &off).unwrap();
            writer.write_all(data).unwrap();
            let streamed = writer.finish().unwrap();
            for frame in [one_shot, streamed] {
                assert_eq!(zstd::decode_all(&frame[..]).unwrap(), data, "level {level}");
            }
        }
    }
}

/// Literals that Huffman-code well but contain almost no repeats: blocks
/// without sequences must still be compressed, not stored raw.
#[test]
fn literals_only_blocks_compress_and_c_decodes() {
    let original: Vec<u8> = (0..65_536u32)
        .map(|i| {
            let r = i.wrapping_mul(KNUTH).rotate_left(13).wrapping_mul(KNUTH);
            // Skewed toward low symbols: about 5 bits of entropy per byte.
            ((r >> 26) & (r >> 20) & 63) as u8 + b' '
        })
        .collect();
    // L-7 keeps literals raw.
    for level in [-6, -5, -1, 1, 3] {
        let compressed = zrip::compress(&original, level).unwrap();
        assert!(
            compressed.len() * 10 < original.len() * 9,
            "level {level}: {} bytes from {}",
            compressed.len(),
            original.len()
        );
        let c_decompressed = zstd::decode_all(&compressed[..]).unwrap();
        assert_eq!(c_decompressed, original, "level {level} C roundtrip");
        assert_eq!(zrip::decompress(&compressed).unwrap(), original);
    }
}

#[test]
fn roundtrip_zeros_c_cross_validate() {
    let original = vec![0u8; 100_000];
    let compressed = zrip::compress(&original, 1).unwrap();
    let c_decompressed = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(c_decompressed, original);
}

#[test]
fn roundtrip_empty_c_cross_validate() {
    let compressed = zrip::compress(b"", 1).unwrap();
    let c_decompressed = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(c_decompressed, b"");
}

#[test]
fn roundtrip_all_same_bytes_c_cross_validate() {
    for b in [0u8, 1, 127, 128, 254, 255] {
        let original = vec![b; 50_000];
        let compressed = zrip::compress(&original, 1).unwrap();
        let c_dec = zstd::decode_all(&compressed[..]).unwrap();
        assert_eq!(c_dec, original, "byte {b} C");
    }
}

#[test]
fn roundtrip_all_levels_all_patterns_c_cross_validate() {
    let patterns: Vec<(&str, Vec<u8>)> = vec![
        ("single_byte", vec![0x42; 10000]),
        (
            "two_bytes",
            vec![0xAA, 0x55].into_iter().cycle().take(10000).collect(),
        ),
        ("ascending", (0u8..=255).cycle().take(10000).collect()),
        (
            "text_like",
            b"hello world! "
                .iter()
                .cycle()
                .take(10000)
                .copied()
                .collect(),
        ),
        (
            "random_ish",
            (0..10000u32)
                .map(|i| {
                    (u64::from(i)
                        .wrapping_mul(6_364_136_223_846_793_005_u64)
                        .wrapping_add(1_442_695_040_888_963_407_u64)
                        >> 56) as u8
                })
                .collect(),
        ),
    ];

    for level in [-7, -5, -3, -1, 1, 2, 3, 4] {
        for (name, data) in &patterns {
            let compressed = zrip::compress(data, level).unwrap();
            let c_decompressed = zstd::decode_all(&compressed[..])
                .unwrap_or_else(|e| panic!("pattern={name} level={level} C: {e}"));
            assert_eq!(&c_decompressed, data, "pattern={name} level={level} C rt");
        }
    }
}

#[test]
fn roundtrip_exact_block_fill_c_cross_validate() {
    for delta in [-2i32, -1, 0, 1, 2] {
        let size = BLOCK as i32 + delta;
        if size <= 0 {
            continue;
        }
        let size = size as usize;
        let data: Vec<u8> = (0..size as u32)
            .map(|i| ((i.wrapping_mul(KNUTH)) >> 24) as u8)
            .collect();
        let compressed = zrip::compress(&data, 1).unwrap();
        let c_dec = zstd::decode_all(&compressed[..]).unwrap();
        assert_eq!(c_dec, data, "size {size} C");
    }
}

#[test]
fn roundtrip_incompressible_random_c_cross_validate() {
    let data: Vec<u8> = (0..50_000u64)
        .map(|i| {
            let x = i
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (x >> 33) as u8
        })
        .collect();
    for level in [-7, -1, 1, 3, 4] {
        let compressed = zrip::compress(&data, level).unwrap();
        let c_dec =
            zstd::decode_all(&compressed[..]).unwrap_or_else(|e| panic!("level {level} C: {e}"));
        assert_eq!(c_dec, data, "level {level} C");
    }
}

#[test]
fn roundtrip_zero_literal_lengths_c_cross_validate() {
    let data = vec![0xABu8; 200_000];
    for level in [1, 2, 3, 4] {
        let compressed = zrip::compress(&data, level).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed at L{level}: {e}"));
        assert_eq!(decoded, data, "zero-ll round-trip mismatch at L{level}");
    }
}

#[test]
fn roundtrip_alternating_rep_offsets_ll0_c_cross_validate() {
    let mut data = Vec::with_capacity(100_000);
    let pat_a = b"ABCDEFGH";
    let pat_b = b"12345678";
    for i in 0..12500 {
        if i % 2 == 0 {
            data.extend_from_slice(pat_a);
        } else {
            data.extend_from_slice(pat_b);
        }
    }
    for level in [1, 3] {
        let compressed = zrip::compress(&data, level).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed at L{level}: {e}"));
        assert_eq!(
            decoded, data,
            "alternating rep offsets mismatch at L{level}"
        );
    }
}

#[test]
fn roundtrip_match_length_boundaries_c_cross_validate() {
    let mut data = Vec::with_capacity(200_000);
    let pattern: Vec<u8> = (0..32).collect();
    for &target_ml in &[3usize, 4, 8, 16, 32, 64, 130, 131, 258, 259, 512] {
        data.extend_from_slice(&[0xFF; 64]);
        let rep = target_ml / pattern.len() + 1;
        let source: Vec<u8> = pattern
            .iter()
            .copied()
            .cycle()
            .take(rep * pattern.len())
            .collect();
        data.extend_from_slice(&source[..target_ml.max(32)]);
        data.extend_from_slice(&source[..target_ml.max(32)]);
    }
    for level in [1, 3] {
        let compressed = zrip::compress(&data, level).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed at L{level}: {e}"));
        assert_eq!(decoded, data, "ML boundary mismatch at L{level}");
    }
}

#[test]
fn roundtrip_single_symbol_distribution_c_cross_validate() {
    let mut data = Vec::with_capacity(100_000);
    let pattern = b"WXYZ";
    for _ in 0..12500 {
        data.extend_from_slice(b"____");
        data.extend_from_slice(pattern);
    }
    for level in [1, 3] {
        let compressed = zrip::compress(&data, level).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed at L{level}: {e}"));
        assert_eq!(decoded, data, "single-symbol FSE mismatch at L{level}");
    }
}

#[test]
fn roundtrip_large_literal_runs_c_cross_validate() {
    let mut data = Vec::with_capacity(200_000);
    let mut rng = 0xDEAD_BEEF_u32;
    for _ in 0..100 {
        for _ in 0..1024 {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            data.push((rng >> 16) as u8);
        }
        for j in 0..32u8 {
            data.push(j);
        }
        for j in 0..32u8 {
            data.push(j);
        }
    }
    for level in [1, 3] {
        let compressed = zrip::compress(&data, level).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed at L{level}: {e}"));
        assert_eq!(decoded, data, "large LL run mismatch at L{level}");
    }
}

#[test]
fn roundtrip_concatenated_frames_c_cross_validate() {
    let data1: Vec<u8> = (0..50_000).map(|i| (i % 251) as u8).collect();
    let data2: Vec<u8> = (0..50_000).map(|i| ((i * 7) % 251) as u8).collect();
    let c1 = zrip::compress(&data1, 1).unwrap();
    let c2 = zrip::compress(&data2, 3).unwrap();
    let mut stream = c1.clone();
    stream.extend_from_slice(&c2);

    let decoded = zstd::decode_all(&stream[..]).unwrap();
    let mut expected = data1.clone();
    expected.extend_from_slice(&data2);
    assert_eq!(decoded, expected);
}

#[test]
fn roundtrip_block_boundary_sizes_c_cross_validate() {
    for size in [BLOCK - 1, BLOCK, BLOCK + 1, 2 * BLOCK, 2 * BLOCK + 1] {
        let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(size).copied().collect();
        let compressed = zrip::compress(&original, 1).unwrap();
        let decompressed =
            zstd::decode_all(&compressed[..]).unwrap_or_else(|e| panic!("size {size}: {e}"));
        assert_eq!(decompressed, original, "size {size}");
    }
}

#[test]
#[ignore = "allocates more than 128 MiB to exercise the large-frame header path"]
fn large_plain_frame_header_has_bounded_window_and_c_decompresses() {
    struct ZeroSink {
        len: usize,
    }

    impl std::io::Write for ZeroSink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            assert!(buf.iter().all(|&b| b == 0));
            self.len += buf.len();
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let size = zrip::frame::MAX_WINDOW_SIZE as usize + 1;
    let original = vec![0u8; size];
    let compressed = zrip::compress(&original, 1).unwrap();

    let header = zrip::frame::header::parse_frame_header(&compressed).unwrap();
    assert!(!header.single_segment);
    assert_eq!(header.frame_content_size, Some(size as u64));
    assert_eq!(header.window_size, 1 << 19);
    assert!(header.content_checksum);

    let mut decoder = zstd::Decoder::new(compressed.as_slice()).unwrap();
    let mut sink = ZeroSink { len: 0 };
    std::io::copy(&mut decoder, &mut sink).unwrap();
    assert_eq!(sink.len, size);
}

#[test]
#[cfg(target_pointer_width = "64")]
#[ignore = "allocates 4.5 GiB and needs --release to finish in reasonable time"]
fn one_shot_keeps_matching_past_4_gib() {
    struct CompareSink<'a> {
        expected: &'a [u8],
    }

    impl std::io::Write for CompareSink<'_> {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let (head, tail) = self.expected.split_at(buf.len());
            assert!(head == buf, "decoded bytes differ");
            self.expected = tail;
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    // Random 4 KiB slices of a small pool. Offsets keep changing, so the ratio
    // depends on the hash tables, not on one long repcode run.
    let size = 9usize << 29;
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    let pool: Vec<u8> = (0..256usize << 10)
        .map(|_| b'a' + (next() >> 59) as u8)
        .collect();
    let mut original = Vec::with_capacity(size);
    while original.len() < size {
        let at = (next() as usize) % (pool.len() - 4096);
        let n = 4096.min(size - original.len());
        original.extend_from_slice(&pool[at..at + n]);
    }

    let mut compressed = vec![0u8; 256 << 20];
    let written = zrip::compress_into(&original, &mut compressed, 4).unwrap();
    assert!(
        written < size / 100,
        "the tail past 4 GiB should still match: {written} bytes"
    );

    let mut decoder = zstd::Decoder::new(&compressed[..written]).unwrap();
    let mut sink = CompareSink {
        expected: &original,
    };
    std::io::copy(&mut decoder, &mut sink).unwrap();
    assert_eq!(sink.expected.len(), 0, "decoded output is short");
}

#[test]
fn roundtrip_single_bytes_c_cross_validate() {
    for b in 0u8..=255 {
        let original = vec![b];
        let compressed = zrip::compress(&original, 1).unwrap();
        let decompressed =
            zstd::decode_all(&compressed[..]).unwrap_or_else(|e| panic!("byte {b:#04x}: {e}"));
        assert_eq!(decompressed, original, "byte {b:#04x}");
    }
}

#[test]
fn roundtrip_size_sweep_c_cross_validate() {
    for exp in 0..=17 {
        let size = 1usize << exp;
        let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(size).copied().collect();
        let compressed = zrip::compress(&original, 1).unwrap();
        let decompressed =
            zstd::decode_all(&compressed[..]).unwrap_or_else(|e| panic!("size {size}: {e}"));
        assert_eq!(decompressed, original, "size {size}");
    }
}

#[test]
fn compress_with_params_roundtrip_c_cross_validate() {
    let data = b"params test".repeat(5000);
    let params = zrip::LevelParams {
        strategy: zrip::encode::strategy::Strategy::Fast,
        window_log: 17,
        hash_log: 15,
        chain_log: 15,
        search_log: 0,
        min_match: 4,
        target_length: 4,
        search_strength: 7,
        force_raw_literals: false,
        #[cfg(feature = "ldm")]
        ldm_params: None,
    };
    let compressed = zrip::compress_with_params(&data, &params).unwrap();
    let c_ref = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(c_ref, data);
}

#[test]
fn compress_into_c_cross_validate() {
    let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(10000).copied().collect();
    let mut buf = vec![0u8; original.len() + 100];
    let n = zrip::compress_into(&original, &mut buf, 1).unwrap();
    let decompressed = zstd::decode_all(&buf[..n]).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn rep_offset2_rotation_cross_validate() {
    let mut data = vec![0u8; 64 * 1024];
    let mut rng = 0x1234_5678_u32;
    for b in &mut data {
        rng = rng.wrapping_mul(1_103_515_245).wrapping_add(12345);
        *b = (rng >> 16) as u8 & 0x1F;
    }
    for chunk in data.chunks_mut(512) {
        if chunk.len() >= 64 {
            let (left, right) = chunk.split_at_mut(32);
            right[..16].copy_from_slice(&left[..16]);
            if chunk.len() >= 128 {
                let (left, right) = chunk.split_at_mut(80);
                right[..16].copy_from_slice(&left[48..64]);
            }
        }
    }
    for level in [3, 4] {
        let compressed = zrip::compress(&data, level).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed at L{level}: {e}"));
        assert_eq!(decoded, data, "rep offset rotation mismatch at L{level}");
    }
}

#[test]
fn roundtrip_negative_levels_cross_validate() {
    let data: Vec<u8> = (0..100_000u32)
        .map(|i| ((i.wrapping_mul(KNUTH)) >> 24) as u8)
        .collect();
    for level in [-7, -6, -5, -4, -3, -2, -1] {
        let compressed = zrip::compress(&data, level).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed at L{level}: {e}"));
        assert_eq!(decoded, data, "C zstd round-trip mismatch at L{level}");
    }
}

#[test]
fn roundtrip_corpus_l3_cross_validate() {
    for name in &[
        "dickens", "mr", "mozilla", "nci", "ooffice", "osdb", "reymont", "samba", "sao", "webster",
        "x-ray", "xml",
    ] {
        let path = format!("corpus/silesia/{name}");
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        let compressed = zrip::compress(&data, 3).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed for {name} L3: {e}"));
        assert_eq!(decoded, data, "C zstd round-trip mismatch for {name} L3");
    }
}

#[test]
fn roundtrip_corpus_l4_cross_validate() {
    for name in &[
        "dickens", "mr", "mozilla", "nci", "ooffice", "osdb", "reymont", "samba", "sao", "webster",
        "x-ray", "xml",
    ] {
        let path = format!("corpus/silesia/{name}");
        let Ok(data) = std::fs::read(&path) else {
            continue;
        };
        let compressed = zrip::compress(&data, 4).unwrap();
        let decoded = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("C zstd decode failed for {name} L4: {e}"));
        assert_eq!(decoded, data, "C zstd round-trip mismatch for {name} L4");
    }
}

// ===== Decoder: C compress -> zrip decompress =====

#[test]
fn decompress_c_zstd_empty() {
    let compressed = zstd::encode_all(&b""[..], 1).unwrap();
    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, b"");
}

#[test]
fn decompress_c_zstd_hello() {
    let original = b"Hello, World!";
    let compressed = zstd::encode_all(&original[..], 1).unwrap();
    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn decompress_c_zstd_repetitive() {
    let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(10000).copied().collect();
    let compressed = zstd::encode_all(&original[..], 1).unwrap();
    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn decompress_c_zstd_all_levels() {
    let original: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
    for level in [1, 2, 3, 4] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level} mismatch");
    }
}

#[test]
fn decompress_c_zstd_negative_levels() {
    let original: Vec<u8> = (0u8..=255).cycle().take(4096).collect();
    for level in [-7, -5, -3, -1] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level} mismatch");
    }
}

#[test]
fn decompress_c_zstd_random() {
    let original: Vec<u8> = (0..100_000u32)
        .map(|i| ((i.wrapping_mul(KNUTH)) >> 24) as u8)
        .collect();
    for level in [1, 3, 5, 9] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level} mismatch");
    }
}

#[test]
fn decompress_c_zstd_small_data() {
    for size in [1, 2, 3, 4, 7, 8, 15, 16, 31, 32, 63, 64, 127, 128, 255] {
        let original: Vec<u8> = (0u8..=255).cycle().take(size).collect();
        let compressed = zstd::encode_all(&original[..], 1).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("size {size}: {e}"));
        assert_eq!(decompressed, original, "size {size} mismatch");
    }
}

#[test]
fn xxh64_matches_c_zstd_checksum() {
    let data = b"test data for checksum validation with zrip and C zstd";
    let mut encoder = zstd::Encoder::new(Vec::new(), 1).unwrap();
    encoder.include_checksum(true).unwrap();
    std::io::Write::write_all(&mut encoder, data).unwrap();
    let compressed = encoder.finish().unwrap();

    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, data);
}

#[test]
fn decompress_c_zstd_high_levels() {
    let original: Vec<u8> = (0u8..=255).cycle().take(8192).collect();
    for level in [5, 9, 15, 19, C_MAX_LEVEL] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level} mismatch");
    }
}

#[test]
fn decompress_c_all_levels_all_patterns() {
    let patterns: Vec<(&str, Vec<u8>)> = vec![
        ("single_byte", vec![0x42; 10000]),
        (
            "two_bytes",
            vec![0xAA, 0x55].into_iter().cycle().take(10000).collect(),
        ),
        ("ascending", (0u8..=255).cycle().take(10000).collect()),
        (
            "descending",
            (0u8..=255).rev().cycle().take(10000).collect(),
        ),
        (
            "text_like",
            b"the quick brown fox jumps over the lazy dog. "
                .iter()
                .cycle()
                .take(10000)
                .copied()
                .collect(),
        ),
        ("long_match", {
            let pattern: Vec<u8> = (0..1000).map(|i| (i % 251) as u8).collect();
            pattern.iter().cycle().take(10000).copied().collect()
        }),
        (
            "random_ish",
            (0..10000u32)
                .map(|i| {
                    (u64::from(i)
                        .wrapping_mul(6_364_136_223_846_793_005_u64)
                        .wrapping_add(1_442_695_040_888_963_407_u64)
                        >> 56) as u8
                })
                .collect(),
        ),
    ];

    for level in [-7, -5, -3, -1, 1, 2, 3, 4, 5, 9, 15, C_MAX_LEVEL] {
        for (name, data) in &patterns {
            let compressed = zstd::encode_all(&data[..], level).unwrap();
            let decompressed = zrip::decompress(&compressed)
                .unwrap_or_else(|e| panic!("pattern={name} level={level}: {e}"));
            assert_eq!(&decompressed, data, "pattern={name} level={level}");
        }
    }
}

#[test]
fn decompress_c_block_boundary_sizes() {
    for size in [BLOCK - 1, BLOCK, BLOCK + 1, 200_000] {
        let original: Vec<u8> = (0..size as u32)
            .map(|i| ((i.wrapping_mul(KNUTH)) >> 24) as u8)
            .collect();
        let compressed = zstd::encode_all(&original[..], 1).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("size {size}: {e}"));
        assert_eq!(decompressed, original, "size {size}");
    }
}

#[test]
fn decompress_c_high_entropy() {
    let original: Vec<u8> = (0..50_000u32)
        .map(|i| {
            let x = i
                .wrapping_mul(KNUTH)
                .wrapping_add(i.wrapping_mul(1_103_515_245));
            (x >> 16) as u8
        })
        .collect();
    for level in [1, 3, 9, C_MAX_LEVEL] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level}");
    }
}

#[test]
fn decompress_c_one_long_match() {
    let mut original = vec![0u8; 50_000];
    original[0] = 1;
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level}");
    }
}

#[test]
fn decompress_c_many_short_matches() {
    let original: Vec<u8> = b"abcd".iter().cycle().take(50_000).copied().collect();
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level}");
    }
}

#[test]
fn decompress_c_alternating_compressible_incompressible() {
    let mut original = Vec::with_capacity(50_000);
    for i in 0..100 {
        if i % 2 == 0 {
            original.extend(std::iter::repeat_n(0x42u8, 250));
        } else {
            original.extend((0..250u32).map(|j| ((j + i).wrapping_mul(KNUTH) >> 24) as u8));
        }
    }
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level}");
    }
}

#[test]
fn decompress_c_size_sweep() {
    for exp in 0..=17 {
        let size = 1usize << exp;
        for offset in [0, 1] {
            let s = size + offset;
            if s == 0 {
                continue;
            }
            let original: Vec<u8> = (0..s as u32)
                .map(|i| ((i.wrapping_mul(KNUTH)) >> 24) as u8)
                .collect();
            let compressed = zstd::encode_all(&original[..], 1).unwrap();
            let decompressed =
                zrip::decompress(&compressed).unwrap_or_else(|e| panic!("size {s}: {e}"));
            assert_eq!(decompressed, original, "size {s}");
        }
    }
}

#[test]
fn decompress_c_multiblock_frame() {
    let original: Vec<u8> = (0..200_000u32)
        .map(|i| ((i.wrapping_mul(KNUTH)) >> 24) as u8)
        .collect();
    for level in [1, 3, 9, 19] {
        let compressed = zstd::encode_all(&original[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, original, "level {level}");
    }
}

#[test]
fn decompress_c_large_multiblock() {
    let original: Vec<u8> = b"the quick brown fox "
        .iter()
        .cycle()
        .take(500_000)
        .copied()
        .collect();
    let compressed = zstd::encode_all(&original[..], 1).unwrap();
    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn decompress_c_long_literal_lengths() {
    let mut data = Vec::with_capacity(50_000);
    for i in 0..50 {
        data.extend(
            (0..500u32).map(|j| ((j.wrapping_add(i * 500).wrapping_mul(KNUTH)) >> 16) as u8),
        );
        data.extend(std::iter::repeat_n(0x42u8, 500));
    }
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_long_match_lengths() {
    let mut data = vec![0u8; 100];
    for i in 0..100u8 {
        data[i as usize] = i;
    }
    for _ in 0..500 {
        let chunk = data[..100].to_vec();
        data.extend_from_slice(&chunk);
    }
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_many_rep_offsets() {
    let mut data = Vec::with_capacity(50_000);
    let pattern_a: Vec<u8> = (0..50).map(|i| (i * 3) as u8).collect();
    let pattern_b: Vec<u8> = (0..50).map(|i| (i * 7 + 1) as u8).collect();
    for i in 0..500 {
        if i % 2 == 0 {
            data.extend_from_slice(&pattern_a);
        } else {
            data.extend_from_slice(&pattern_b);
        }
    }
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_offset_1_rle_like() {
    let mut data = Vec::with_capacity(50_000);
    data.push(0xAB);
    data.extend(std::iter::repeat_n(0xAB, 10_000));
    data.push(0xCD);
    data.extend(std::iter::repeat_n(0xCD, 10_000));
    data.extend(vec![0xAB, 0xCD].into_iter().cycle().take(10_000));
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_small_offset_overlapping_copy() {
    for off in 1..8usize {
        let mut data = Vec::with_capacity(10_000);
        for i in 0..off {
            data.push((i + 1) as u8);
        }
        while data.len() < 10_000 {
            let idx = data.len() - off;
            data.push(data[idx]);
        }
        let compressed = zstd::encode_all(&data[..], 1).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("off {off}: {e}"));
        assert_eq!(decompressed, data, "off {off}");
    }
}

#[test]
fn decompress_c_medium_offset_copy() {
    for off in [8, 15, 16, 24, 31] {
        let mut data: Vec<u8> = (0..off as u8).collect();
        while data.len() < 10_000 {
            let idx = data.len() - off;
            data.push(data[idx]);
        }
        let compressed = zstd::encode_all(&data[..], 1).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("off {off}: {e}"));
        assert_eq!(decompressed, data, "off {off}");
    }
}

#[test]
fn decompress_c_large_offset_avx_copy() {
    for off in [32, 64, 128, 256, 1024] {
        let mut data: Vec<u8> = (0..off).map(|i| (i % 251) as u8).collect();
        while data.len() < 20_000 {
            let idx = data.len() - off;
            data.push(data[idx]);
        }
        let compressed = zstd::encode_all(&data[..], 1).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("off {off}: {e}"));
        assert_eq!(decompressed, data, "off {off}");
    }
}

#[test]
fn decompress_c_single_symbol_huffman() {
    let data = vec![0x42u8; 10_000];
    for level in [1, 3, 9, 19] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_two_symbol_huffman() {
    let data: Vec<u8> = (0..10_000)
        .map(|i| if i % 3 == 0 { 0xAA } else { 0x55 })
        .collect();
    let compressed = zstd::encode_all(&data[..], 1).unwrap();
    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, data);
}

#[test]
fn decompress_c_skewed_distribution_huffman() {
    let data: Vec<u8> = (0..10_000u32)
        .map(|i| if i % 100 == 0 { 0xFF } else { 0x00 })
        .collect();
    let compressed = zstd::encode_all(&data[..], 1).unwrap();
    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, data);
}

#[test]
fn decompress_c_max_symbol_count_huffman() {
    let data: Vec<u8> = (0..10_000).map(|i| (i % 256) as u8).collect();
    let compressed = zstd::encode_all(&data[..], 1).unwrap();
    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, data);
}

#[test]
fn decompress_c_4stream_segment_boundary_sizes() {
    for output_size in [
        997, 998, 999, 1000, 1001, 1002, 1003, 4093, 4094, 4095, 4096, 4097, 255, 256, 257,
    ] {
        let data: Vec<u8> = (0..output_size)
            .map(|i| ((i as u32).wrapping_mul(KNUTH) >> 24) as u8)
            .collect();
        let compressed = zstd::encode_all(&data[..], 1).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("size {output_size}: {e}"));
        assert_eq!(decompressed, data, "size {output_size}");
    }
}

#[test]
fn decompress_c_predefined_fse_tables() {
    for size in [20, 50, 100, 200] {
        let data: Vec<u8> = b"abcabc".iter().cycle().take(size).copied().collect();
        let compressed = zstd::encode_all(&data[..], 1).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("size {size}: {e}"));
        assert_eq!(decompressed, data, "size {size}");
    }
}

#[test]
fn decompress_c_high_accuracy_fse_tables() {
    let data: Vec<u8> = (0..50_000u32)
        .map(|i| {
            let x = i.wrapping_mul(1_103_515_245).wrapping_add(12345);
            ((x >> 16) & 0xFF) as u8
        })
        .collect();
    for level in [15, 19, C_MAX_LEVEL] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_multiblock_back_references() {
    let pattern: Vec<u8> = (0..200).map(|i| (i % 251) as u8).collect();
    let mut data = Vec::new();
    for _ in 0..2000 {
        data.extend_from_slice(&pattern);
    }
    for level in [1, 3, 9] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_rle_fse_tables() {
    let data: Vec<u8> = vec![42u8; 50_000];
    for level in [1, 3, 6, 9] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decoded = zrip::decompress(&compressed)
            .unwrap_or_else(|e| panic!("zrip decode of C L{level} failed: {e}"));
        assert_eq!(decoded, data, "C zstd RLE FSE decode mismatch at L{level}");
    }
}

#[test]
fn decompress_c_all_22_levels() {
    let data: Vec<u8> = b"the quick brown fox jumps over the lazy dog. "
        .iter()
        .cycle()
        .take(20_000)
        .copied()
        .collect();
    for level in 1..=C_MAX_LEVEL {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

#[test]
fn decompress_c_negative_levels() {
    let data: Vec<u8> = b"abcdefghijklmnop"
        .iter()
        .cycle()
        .take(20_000)
        .copied()
        .collect();
    for level in [-7, -6, -5, -4, -3, -2, -1] {
        let compressed = zstd::encode_all(&data[..], level).unwrap();
        let decompressed =
            zrip::decompress(&compressed).unwrap_or_else(|e| panic!("level {level}: {e}"));
        assert_eq!(decompressed, data, "level {level}");
    }
}

// ===== Streaming interop =====

#[test]
fn streaming_encoder_c_decompress() {
    let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(10000).copied().collect();
    let mut encoder = zrip::FrameEncoder::new(Vec::new(), 1).unwrap();
    std::io::Write::write_all(&mut encoder, &original).unwrap();
    let compressed = encoder.finish().unwrap();
    let decompressed = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn streaming_encoder_chunked_c_decompress() {
    let original: Vec<u8> = b"the quick brown fox jumps over the lazy dog. "
        .iter()
        .cycle()
        .take(50_000)
        .copied()
        .collect();
    let mut encoder = zrip::FrameEncoder::new(Vec::new(), 3).unwrap();
    for chunk in original.chunks(1337) {
        std::io::Write::write_all(&mut encoder, chunk).unwrap();
    }
    let compressed = encoder.finish().unwrap();
    let decompressed = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn streaming_encoder_empty_c_decompress() {
    let encoder = zrip::FrameEncoder::new(Vec::new(), 1).unwrap();
    let compressed = encoder.finish().unwrap();
    let decompressed = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(decompressed, b"");
}

#[test]
fn streaming_encoder_all_levels_c_decompress() {
    let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(5000).copied().collect();
    for level in [-7, -5, -3, -1, 1, 2, 3, 4] {
        let mut encoder = zrip::FrameEncoder::new(Vec::new(), level).unwrap();
        std::io::Write::write_all(&mut encoder, &original).unwrap();
        let compressed = encoder.finish().unwrap();
        let decompressed = zstd::decode_all(&compressed[..])
            .unwrap_or_else(|e| panic!("level {level}: C decompress: {e}"));
        assert_eq!(decompressed, original, "level {level}");
    }
}

#[test]
fn streaming_encoder_header_has_bounded_no_fcs_window() {
    let original: Vec<u8> = b"ABCDEFGH".iter().cycle().take(10000).copied().collect();
    let mut encoder = zrip::FrameEncoder::new(Vec::new(), 1).unwrap();
    std::io::Write::write_all(&mut encoder, &original).unwrap();
    let compressed = encoder.finish().unwrap();

    let header = zrip::frame::header::parse_frame_header(&compressed).unwrap();
    assert!(!header.single_segment);
    assert_eq!(header.frame_content_size, None);
    assert_eq!(header.window_size, 1 << 19);
    assert!(header.content_checksum);

    let decompressed = zstd::decode_all(&compressed[..]).unwrap();
    assert_eq!(decompressed, original);
}

#[test]
fn frame_decoder_c_zstd_data() {
    use std::io::Read;
    let data: Vec<u8> = (0..50_000).map(|i| (i % 251) as u8).collect();
    let compressed = zstd::encode_all(&data[..], 3).unwrap();
    let mut decoder = zrip::FrameDecoder::new(&compressed[..]);
    let mut output = Vec::new();
    decoder.read_to_end(&mut output).unwrap();
    assert_eq!(output, data);
}

#[test]
fn streaming_decoder_multiframe_seq_tables_reset() {
    use std::io::Read;

    let data1 = b"The quick brown fox jumps over the lazy dog. ".repeat(500);
    let compressed1 = zstd::encode_all(data1.as_slice(), 9).unwrap();

    let data2 = b"Simple data repeated many times for testing. ".repeat(100);
    let compressed2 = zstd::encode_all(data2.as_slice(), 1).unwrap();

    let mut multi = compressed1.clone();
    multi.extend_from_slice(&compressed2);

    let mut decoder = zrip::FrameDecoder::new(multi.as_slice());
    let mut output = Vec::new();
    decoder.read_to_end(&mut output).unwrap();

    let mut expected = data1.clone();
    expected.extend_from_slice(&data2);
    assert_eq!(output, expected);
}

/// Pseudo-random bytes from xorshift64.
fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x >> 32) as u8
        })
        .collect()
}

/// The data repeats at almost one window back, for many windows.
/// `FrameDecoder` drops old history once per window, so matches have to
/// reach across each drop. C's streaming encoder finds few of these matches
/// at this window size, so the frame comes from the one-shot compressor.
#[test]
fn frame_decoder_c_matches_near_window_edge() {
    use std::io::Read;
    const WINDOW_LOG: u32 = 17;
    let chunk_len = (1 << WINDOW_LOG) - 3000;
    let mut chunk = noise(chunk_len, 1);
    let mut data = Vec::new();
    for i in 0..40 {
        for j in 0..8 {
            chunk[(i * 8 + j) * 104_729 % chunk_len] ^= 0xA5;
        }
        data.extend_from_slice(&chunk);
    }

    let mut compressor = zstd::bulk::Compressor::new(3).unwrap();
    compressor
        .set_parameter(zstd_safe::CParameter::WindowLog(WINDOW_LOG))
        .unwrap();
    let compressed = compressor.compress(&data).unwrap();
    let header = zrip::frame::header::parse_frame_header(&compressed).unwrap();
    assert_eq!(header.window_size, 1 << WINDOW_LOG);
    assert!(
        compressed.len() < data.len() / 8,
        "C found no far matches: {} -> {}",
        data.len(),
        compressed.len()
    );

    let mut decoder = zrip::FrameDecoder::new(compressed.as_slice());
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    assert_eq!(out.len(), data.len());
    assert!(out == data, "content mismatch");
}

#[test]
fn streaming_encoder_reset_c_zstd_interop() {
    use std::io::Write;
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    let mut encoder = zrip::FrameEncoder::with_dict(Vec::new(), 1, dict).unwrap();
    for sample in &samples[..5] {
        encoder.write_all(sample).unwrap();
        let compressed = encoder.reset(Vec::new()).unwrap();
        let mut c_dec =
            zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut c_dec, &mut out).unwrap();
        assert_eq!(&out, sample);
    }
}

// ===== Dictionary interop =====

/// Sizes cover the attached, snapshot, and multi-block dictionary paths.
#[test]
fn c_zstd_decodes_zrip_dict_frames_at_every_level() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);
    let text: Vec<u8> = (0..30u32)
        .flat_map(|round| {
            samples.iter().flat_map(move |sample| {
                let mut sample = sample.clone();
                sample.extend_from_slice(round.to_string().as_bytes());
                sample
            })
        })
        .collect();
    assert!(text.len() >= 200_000);

    for level in -7..=4 {
        let mut ctx = zrip::CompressContext::with_dict(level, dict.clone()).unwrap();
        for len in [100, 8192, 8193, 16385, 40_000, 200_000] {
            let input = &text[..len];
            let frame = ctx.compress(input).unwrap().into_owned();
            let mut c_dec =
                zstd::Decoder::with_prepared_dictionary(frame.as_slice(), &c_dict).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut c_dec, &mut out).unwrap();
            assert_eq!(out, input, "L{level} {len} B");
        }
    }
}

/// L-7 writes a dense block with the predefined sequence tables. A later
/// literal-heavy block, which takes the regular block encoder, must not
/// repeat the dictionary's tables after that.
#[test]
fn l7_dict_literal_heavy_block_after_predefined_block() {
    use std::io::Write;
    fn words(seed: u32, len: usize) -> Vec<u8> {
        const WORDS: [&[u8]; 8] = [
            b"alpha ",
            b"beta ",
            b"gamma ",
            b"delta ",
            b"epsilon ",
            b"zeta ",
            b"theta ",
            b"kappa ",
        ];
        let mut state = seed;
        let mut out = Vec::with_capacity(len + 8);
        while out.len() < len {
            state = state.wrapping_mul(KNUTH).wrapping_add(1);
            out.extend_from_slice(WORDS[(state >> 29) as usize]);
        }
        out.truncate(len);
        out
    }
    // A C-trained dictionary has FSE tables of its own, unlike zrip's.
    let samples: Vec<Vec<u8>> = (0..400).map(|i| words(i, 600)).collect();
    let dict_data = zstd::dict::from_samples(&samples, 16 * 1024).unwrap();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    let mut input = words(7, BLOCK);
    // Skewed letters with a few repeats: few matches and Huffman literals.
    let phrase = words(99, 200);
    let mut state = 1u32;
    let mut next_phrase = BLOCK + 4000;
    while input.len() < 2 * BLOCK {
        if input.len() >= next_phrase {
            input.extend_from_slice(&phrase);
            next_phrase = input.len() + 4000;
        }
        state = state.wrapping_mul(KNUTH).wrapping_add(1);
        input.push(
            b"aaaaaaaabbbbbbccccddddeeeeeeeeeeffgghhhiiiijkllmmnnooooppqrrsstu"
                [(state >> 26) as usize],
        );
    }
    input.truncate(2 * BLOCK);
    input.extend(words(11, BLOCK / 2));

    let one_shot = zrip::compress_with_dict(&input, -7, &dict).unwrap();
    let mut ctx = zrip::CompressContext::with_dict(-7, dict.clone()).unwrap();
    let context = ctx.compress(&input).unwrap().into_owned();
    let mut encoder = zrip::FrameEncoder::with_dict(Vec::new(), -7, dict.clone()).unwrap();
    encoder.write_all(&input).unwrap();
    let streamed = encoder.finish().unwrap();

    for (name, frame) in [
        ("one-shot", one_shot),
        ("context", context),
        ("stream", streamed),
    ] {
        let out = zrip::decompress_with_dict(&frame, &dict);
        assert!(
            out.as_deref() == Ok(&input[..]),
            "{name}: zrip: {:?}",
            out.err()
        );
        let mut c_dec = zstd::Decoder::with_prepared_dictionary(frame.as_slice(), &c_dict).unwrap();
        let mut out = Vec::new();
        let res = std::io::Read::read_to_end(&mut c_dec, &mut out);
        assert!(res.is_ok() && out == input, "{name}: C: {:?}", res.err());
    }
}

fn make_dict_samples() -> (Vec<Vec<u8>>, Vec<u8>) {
    let samples: Vec<Vec<u8>> = (0..100)
        .map(|i| {
            format!(r#"{{"id":{i},"name":"user_{i}","email":"user{i}@example.com","active":true}}"#)
                .into_bytes()
        })
        .collect();

    let mut concat = Vec::new();
    let mut sizes = Vec::new();
    for s in &samples {
        concat.extend_from_slice(s);
        sizes.push(s.len());
    }

    let mut dict_buf = vec![0u8; 16384];
    let dict_size =
        zstd_safe::train_from_buffer(&mut dict_buf, &concat, &sizes).expect("training failed");
    dict_buf.truncate(dict_size);
    (samples, dict_buf)
}

#[test]
fn parse_c_trained_dictionary() {
    let (_, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    assert_ne!(dict.id(), 0);
    assert_ne!(dict.content(), []);
    assert!(dict.rep_offsets()[0] > 0);
    assert!(dict.rep_offsets()[1] > 0);
    assert!(dict.rep_offsets()[2] > 0);
}

#[test]
fn decompress_c_with_dictionary() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();

    let c_dict = zstd::dict::EncoderDictionary::copy(&dict_data, 1);
    for sample in &samples[..10] {
        let mut encoder = zstd::Encoder::with_prepared_dictionary(Vec::new(), &c_dict).unwrap();
        std::io::Write::write_all(&mut encoder, sample).unwrap();
        let compressed = encoder.finish().unwrap();
        let decompressed = zrip::decompress_with_dict(&compressed, &dict)
            .unwrap_or_else(|e| panic!("dict decompress failed: {e}"));
        assert_eq!(&decompressed, sample);
    }
}

#[test]
fn decompress_with_dict_and_limit_rejects_oversized_concatenated_output() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let expected: Vec<u8> = samples[..2].concat();
    let mut stream = Vec::new();

    for sample in &samples[..2] {
        stream.extend_from_slice(&zrip::compress_with_dict(sample, 1, &dict).unwrap());
    }

    assert!(zrip::decompress_with_dict_and_limit(&stream, &dict, expected.len() - 1).is_err());
    assert_eq!(
        zrip::decompress_with_dict_and_limit(&stream, &dict, expected.len()).unwrap(),
        expected
    );
}

#[test]
fn roundtrip_dict_compress_c_decompress() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    for sample in &samples[..20] {
        let compressed = zrip::compress_with_dict(sample, 1, &dict).unwrap();
        let mut decoder =
            zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
        let mut decompressed = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
        assert_eq!(&decompressed, sample);
        let zrip_dec = zrip::decompress_with_dict(&compressed, &dict).unwrap();
        assert_eq!(&zrip_dec, sample);
    }
}

#[test]
fn dict_frame_header_matches_c_and_c_decompresses() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);
    let sample = &samples[0];

    let compressed = zrip::compress_with_dict(sample, 1, &dict).unwrap();
    let header = zrip::frame::header::parse_frame_header(&compressed).unwrap();
    // A frame its window covers is single-segment, as C zstd writes it.
    let c_frame = zstd::bulk::Compressor::with_dictionary(1, &dict_data)
        .unwrap()
        .compress(sample)
        .unwrap();
    let c_header = zrip::frame::header::parse_frame_header(&c_frame).unwrap();
    assert!(c_header.single_segment);
    assert_eq!(header.single_segment, c_header.single_segment);
    assert_eq!(header.frame_content_size, Some(sample.len() as u64));
    assert_eq!(header.dict_id, Some(dict.id()));
    assert!(header.window_size <= zrip::frame::MAX_WINDOW_SIZE);
    assert!(header.content_checksum);

    let mut decoder =
        zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
    let mut decompressed = Vec::new();
    std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
    assert_eq!(&decompressed, sample);
}

/// A reused dictionary decoder keeps the dictionary's tables over frames that
/// only repeat them, and restores them after frames that replace them.
#[test]
fn dict_decoder_restores_tables_frames_replaced() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let mut c = zstd::bulk::Compressor::with_dictionary(3, &dict_data).unwrap();
    // A few records with noise between repeat the dictionary's tables,
    // Huffman included. Long runs of eight letters build their own.
    let mut x = 0x2545_f491u32;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x
    };
    let mut records = |n: usize| -> Vec<u8> {
        let mut out = Vec::new();
        for s in samples.iter().cycle().take(n) {
            out.extend_from_slice(s);
            out.extend((0..8).map(|_| b'0' + (next() % 10) as u8));
        }
        out
    };
    let short = [records(4), records(4), records(4), records(4)];
    let mut letters = |n: usize| -> Vec<u8> { (0..n).map(|_| b'a' + (next() % 8) as u8).collect() };
    let inputs = [
        short[0].clone(),
        letters(5000),
        short[1].clone(),
        short[2].clone(),
        letters(9000),
        letters(3000),
        short[3].clone(),
    ];
    // Literals mode of the first block: 2 builds a table, 3 reuses one.
    let lits_mode = |frame: &[u8]| {
        let header = zrip::frame::header::parse_frame_header(frame).unwrap();
        frame[header.header_size + 3] & 3
    };
    let modes: Vec<u8> = inputs
        .iter()
        .map(|i| lits_mode(&c.compress(i).unwrap()))
        .collect();
    assert!(
        modes.windows(2).any(|w| w == [2, 3]),
        "no frame reuses the dictionary's table after one built its own: {modes:?}"
    );
    let mut ctx = zrip::DecompressContext::with_dict(dict.clone());
    let mut zctx = zrip::CompressContext::with_dict(3, dict).unwrap();
    for (i, input) in inputs.iter().enumerate() {
        let frame = c.compress(input).unwrap();
        assert!(*ctx.decompress(&frame).unwrap() == input[..], "C frame {i}");
        let frame = zctx.compress(input).unwrap().into_owned();
        assert!(
            *ctx.decompress(&frame).unwrap() == input[..],
            "zrip frame {i}"
        );
    }
}

/// The sequence table modes of each block, or `None` for a raw or RLE block
/// or a block without sequences.
fn sequence_modes(frame: &[u8]) -> Vec<Option<u8>> {
    let header = zrip::frame::header::parse_frame_header(frame).unwrap();
    let mut blocks = &frame[header.header_size..];
    let mut modes = Vec::new();
    loop {
        let h = u32::from_le_bytes([blocks[0], blocks[1], blocks[2], 0]);
        let (kind, size) = ((h >> 1) & 3, (h >> 3) as usize);
        modes.push(
            (kind == 2)
                .then(|| block_sequence_modes(&blocks[3..]))
                .flatten(),
        );
        blocks = &blocks[3 + if kind == 1 { 1 } else { size }..];
        if h & 1 == 1 {
            return modes;
        }
    }
}

/// The sequence table modes of compressed block `lits`, if it has
/// sequences.
fn block_sequence_modes(lits: &[u8]) -> Option<u8> {
    let (lits_type, size_format) = (lits[0] & 3, (lits[0] >> 2) & 3);
    let mut word = [0u8; 8];
    let n = lits.len().min(8);
    word[..n].copy_from_slice(&lits[..n]);
    let word = u64::from_le_bytes(word);
    let skip = if lits_type < 2 {
        // Raw or RLE: a 1 to 3 byte header, then the bytes or the one byte.
        let (len, size) = match size_format {
            0 | 2 => (1, (word >> 3) & 0x1f),
            1 => (2, (word >> 4) & 0xfff),
            _ => (3, (word >> 4) & 0xf_ffff),
        };
        len + if lits_type == 0 { size as usize } else { 1 }
    } else {
        // Compressed: a 3 to 5 byte header, then the compressed size.
        let (len, size) = match size_format {
            0 | 1 => (3, (word >> 14) & 0x3ff),
            2 => (4, (word >> 18) & 0x3fff),
            _ => (5, (word >> 22) & 0x3_ffff),
        };
        len + size as usize
    };
    let seqs = &lits[skip..];
    let count_len = match seqs[0] {
        0 => return None,
        1..128 => 1,
        128..=254 => 2,
        _ => 3,
    };
    Some(seqs[count_len])
}

/// A reused dictionary decoder reads each sequence table from the
/// dictionary, the predefined tables or a block's own, as each frame picks,
/// in any order.
#[test]
fn dict_decoder_switches_sequence_table_sources() {
    use std::io::Read;
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let mut c1 = zstd::bulk::Compressor::with_dictionary(1, &dict_data).unwrap();
    let mut c3 = zstd::bulk::Compressor::with_dictionary(3, &dict_data).unwrap();
    // zrip's fastest level repeats the dictionary's tables or writes the
    // predefined ones, whichever cost less: about half each here.
    let mut z = zrip::CompressContext::with_dict(-7, dict.clone()).unwrap();
    // Many matches of spread lengths and offsets build their own FSE tables.
    let mut x = 0x9e37_79b9u32;
    let mut next = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as usize
    };
    let mut matches = |n: usize| -> Vec<u8> {
        let mut out = b"seed".to_vec();
        while out.len() < n {
            let start = out.len() - 1 - next() % out.len().min(2000);
            for k in 0..4 + next() % 60 {
                out.push(out[start + k]);
            }
            for _ in 0..next() % 4 {
                out.push(b'a' + (next() % 26) as u8);
            }
        }
        out
    };
    let mut frames = Vec::new();
    for (i, sample) in samples.iter().enumerate() {
        let pair = [sample.clone(), samples[(i * 7 + 3) % samples.len()].clone()].concat();
        frames.push((c3.compress(sample).unwrap(), sample.clone()));
        frames.push((z.compress(sample).unwrap().into_owned(), sample.clone()));
        frames.push((c1.compress(&pair).unwrap(), pair));
        if i % 10 == 0 {
            let input = matches(16 * 1024);
            frames.push((c1.compress(&input).unwrap(), input));
        }
    }
    let modes: Vec<[u8; 3]> = frames
        .iter()
        .filter_map(|(f, _)| sequence_modes(f)[0])
        .map(|m| [m >> 6, (m >> 4) & 3, (m >> 2) & 3])
        .collect();
    let repeats = |m: &[u8; 3]| m.iter().map(|&x| usize::from(x == 3)).sum::<usize>();
    assert!(modes.iter().any(|m| repeats(m) == 3), "{modes:?}");
    assert!(
        modes.iter().any(|m| (1..3).contains(&repeats(m))),
        "{modes:?}"
    );
    assert!(modes.contains(&[0, 0, 0]), "{modes:?}");
    assert!(modes.contains(&[2, 2, 2]), "{modes:?}");

    let mut ctx = zrip::DecompressContext::with_dict(dict.clone());
    let mut buf = vec![0u8; 1 << 16];
    for (i, (frame, input)) in frames.iter().enumerate() {
        if i % 2 == 0 {
            assert!(*ctx.decompress(frame).unwrap() == input[..], "frame {i}");
        } else {
            let n = ctx.decompress_to_slice(frame, &mut buf).unwrap();
            assert!(buf[..n] == input[..], "frame {i}");
        }
    }
    let stream: Vec<u8> = frames.iter().flat_map(|(f, _)| f.clone()).collect();
    let mut out = Vec::new();
    zrip::FrameDecoder::with_dict(stream.as_slice(), dict)
        .read_to_end(&mut out)
        .unwrap();
    let inputs: Vec<u8> = frames.iter().flat_map(|(_, i)| i.clone()).collect();
    assert!(out == inputs);
}

/// JSON records of varied fields, `seed` picking them.
fn json_records(n: usize, seed: u32) -> Vec<Vec<u8>> {
    let mut x = seed.wrapping_mul(0x9e37_79b9) | 1;
    let mut next = move |n: u32| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x % n
    };
    let words = ["alpha", "beta", "gamma", "delta", "omega", "sigma", "kappa"];
    (0..n)
        .map(|_| {
            let mut r = format!(
                r#"{{"id":{},"user":"{}_{}","score":{}.{},"active":{},"tags":[""#,
                next(1_000_000),
                words[next(7) as usize],
                next(1000),
                next(100),
                next(100),
                next(2) == 1
            );
            let tags: Vec<&str> = (0..=next(4)).map(|_| words[next(7) as usize]).collect();
            r += &tags.join("\",\"");
            r += "\"],\"ts\":";
            r += &(1_700_000_000 + next(10_000_000)).to_string();
            r.push('}');
            r.into_bytes()
        })
        .collect()
}

/// zrip's fastest level repeats the sequence tables of a dictionary trained
/// on the data, from block to block, and C zstd decodes its frames.
#[test]
fn fastest_level_repeats_dictionary_sequence_tables() {
    let records = json_records(2000, 1);
    let sizes: Vec<usize> = records.iter().map(Vec::len).collect();
    let mut dict_data = vec![0u8; 4096];
    let n = zstd_safe::train_from_buffer(&mut dict_data, &records.concat(), &sizes).unwrap();
    dict_data.truncate(n);
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let mut z = zrip::CompressContext::with_dict(-7, dict.clone()).unwrap();
    let mut c = zstd::bulk::Decompressor::with_dictionary(&dict_data).unwrap();
    let mut ctx = zrip::DecompressContext::with_dict(dict);

    let messages: Vec<Vec<u8>> = (0..64).map(|i| json_records(8, 100 + i).concat()).collect();
    let mut repeats = 0;
    for (i, input) in messages.iter().enumerate() {
        let frame = z.compress(input).unwrap().into_owned();
        repeats += usize::from(sequence_modes(&frame)[0] == Some(0xfc));
        assert!(
            c.decompress(&frame, input.len()).unwrap() == *input,
            "message {i}"
        );
        assert!(*ctx.decompress(&frame).unwrap() == input[..], "message {i}");
    }
    assert!(repeats > 48, "{repeats} of 64 messages repeat the tables");

    let big = json_records(4000, 7).concat();
    let frame = z.compress(&big).unwrap().into_owned();
    let modes = sequence_modes(&frame);
    // Blocks repeat the tables until offsets past the dictionary's codes
    // take the predefined ones, and none repeats them after that.
    let repeated = modes.iter().take_while(|&&m| m == Some(0xfc)).count();
    assert!(repeated >= 2, "{modes:?}");
    assert!(!modes[repeated..].contains(&Some(0xfc)), "{modes:?}");
    assert!(c.decompress(&frame, big.len()).unwrap() == big);
    assert!(*ctx.decompress(&frame).unwrap() == big[..]);
}

/// A dictionary zrip trains holds sequence tables trained on the samples:
/// zrip's frames repeat them, at the fastest level too, and C zstd reads
/// the dictionary and the frames of both encoders.
#[cfg(feature = "dict_builder")]
#[test]
fn zrip_trained_dictionary_sequence_tables() {
    let records = json_records(2000, 3);
    let refs: Vec<&[u8]> = records.iter().map(Vec::as_slice).collect();
    let params = zrip::dict::fastcover::FastCoverParams::default();
    let content = zrip::dict::fastcover::select_segments(&refs, 4096, &params);
    let dict_data = zrip::dict::finalize::finalize_dictionary(&content, &refs, 4096);
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let mut c_dec = zstd::bulk::Decompressor::with_dictionary(&dict_data).unwrap();
    let mut z_dec = zrip::DecompressContext::with_dict(dict.clone());

    let messages: Vec<Vec<u8>> = (0..64).map(|i| json_records(8, 500 + i).concat()).collect();
    for level in [-7, 1, 3] {
        let mut z = zrip::CompressContext::with_dict(level, dict.clone()).unwrap();
        let mut repeats = 0;
        for (i, input) in messages.iter().enumerate() {
            let frame = z.compress(input).unwrap().into_owned();
            repeats += usize::from(sequence_modes(&frame)[0] == Some(0xfc));
            assert!(
                c_dec.decompress(&frame, input.len()).unwrap() == *input,
                "L{level} {i}"
            );
        }
        assert!(
            repeats > 56,
            "L{level}: {repeats} of 64 messages repeat the tables"
        );
    }
    for level in [-5, 1, 3] {
        let mut c = zstd::bulk::Compressor::with_dictionary(level, &dict_data).unwrap();
        for (i, input) in messages.iter().enumerate() {
            let frame = c.compress(input).unwrap();
            assert!(
                *z_dec.decompress(&frame).unwrap() == input[..],
                "C L{level} {i}"
            );
        }
    }
}

#[test]
fn compress_context_with_dict_c_cross_validate() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    let dict2 = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let mut ctx = zrip::CompressContext::with_dict(1, dict2).unwrap();
    for sample in &samples[..20] {
        let compressed = ctx.compress(sample).unwrap().to_vec();
        let mut decoder =
            zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
        let mut decompressed = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
        assert_eq!(&decompressed, sample);
        let zrip_dec = zrip::decompress_with_dict(&compressed, &dict).unwrap();
        assert_eq!(&zrip_dec, sample);
    }

    let mut ctx2 = zrip::CompressContext::new(1).unwrap();
    for sample in &samples[..20] {
        let compressed = ctx2.compress_with_dict(sample, &dict).unwrap().to_vec();
        let mut decoder =
            zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
        let mut decompressed = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
        assert_eq!(&decompressed, sample);
        let zrip_dec = zrip::decompress_with_dict(&compressed, &dict).unwrap();
        assert_eq!(&zrip_dec, sample);
    }
}

#[test]
fn compress_context_ad_hoc_dict_all_levels_c_cross_validate() {
    use std::io::Read;

    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    for level in [-7, -6, -5, -4, -3, -2, -1, 1, 2, 3, 4] {
        let mut ctx = zrip::CompressContext::new(level).unwrap();

        for sample in &samples[..10] {
            let compressed = ctx.compress_with_dict(sample, &dict).unwrap().to_vec();
            let mut decoder =
                zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
            let mut decompressed = Vec::new();
            decoder.read_to_end(&mut decompressed).unwrap();
            assert_eq!(&decompressed, sample, "L{level} C decode failed");

            let zrip_dec = zrip::decompress_with_dict(&compressed, &dict).unwrap();
            assert_eq!(&zrip_dec, sample, "L{level} zrip decode failed");
        }
    }
}

#[test]
fn compress_context_plain_after_ad_hoc_dict_c_cross_validate() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();

    for level in [-7, -3, 1, 4] {
        let mut ctx = zrip::CompressContext::new(level).unwrap();

        for (dict_sample, plain_sample) in samples[..10].iter().zip(samples[20..30].iter()) {
            let compressed = ctx.compress_with_dict(dict_sample, &dict).unwrap().to_vec();
            let zrip_dec = zrip::decompress_with_dict(&compressed, &dict).unwrap();
            assert_eq!(&zrip_dec, dict_sample, "L{level} dict decode failed");

            let plain = ctx.compress(plain_sample).unwrap().to_vec();
            let c_dec = zstd::decode_all(&plain[..]).unwrap();
            assert_eq!(&c_dec, plain_sample, "L{level} plain C decode failed");

            let zrip_dec = zrip::decompress(&plain).unwrap();
            assert_eq!(&zrip_dec, plain_sample, "L{level} plain zrip decode failed");
        }
    }
}

#[test]
fn prepared_dict_deterministic_output() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    for level in [1, 3] {
        let dict2 = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
        let mut ctx = zrip::CompressContext::with_dict(level, dict2).unwrap();

        for sample in &samples[..20] {
            let first = ctx.compress(sample).unwrap().to_vec();
            let second = ctx.compress(sample).unwrap().to_vec();
            assert_eq!(
                first, second,
                "L{level} non-deterministic prepared dict output"
            );

            let mut decoder =
                zstd::Decoder::with_prepared_dictionary(first.as_slice(), &c_dict).unwrap();
            let mut decompressed = Vec::new();
            std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
            assert_eq!(&decompressed, sample, "L{level} C decompress failed");

            let zrip_dec = zrip::decompress_with_dict(&first, &dict).unwrap();
            assert_eq!(&zrip_dec, sample, "L{level} zrip decompress failed");
        }
    }
}

#[test]
fn prepared_dict_compress_into_matches_compress() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);
    // Small samples take the attached or per-call prefix path; the large
    // input restores the prepared hash table snapshot.
    let large: Vec<u8> = samples
        .iter()
        .flatten()
        .copied()
        .cycle()
        .take(300_000)
        .collect();

    for level in [1, 3] {
        let mut ctx = zrip::CompressContext::with_dict(level, dict.clone()).unwrap();
        let mut ctx_into = zrip::CompressContext::with_dict(level, dict.clone()).unwrap();
        for input in samples[..20].iter().map(Vec::as_slice).chain([&large[..]]) {
            let expected = ctx.compress(input).unwrap().to_vec();
            let mut buf = vec![0u8; zrip::compress_bound(input.len())];
            let n = ctx_into.compress_into(input, &mut buf).unwrap();
            assert_eq!(&buf[..n], &expected[..], "L{level} len {}", input.len());
            assert_eq!(zrip::decompress_with_dict(&buf[..n], &dict).unwrap(), input);

            let mut decoder = zstd::Decoder::with_prepared_dictionary(&buf[..n], &c_dict).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut decoder, &mut out).unwrap();
            assert_eq!(out, input, "L{level} C decompress");
        }
    }
}

#[test]
fn prepared_dict_small_then_large_input() {
    // A small input takes the per-call prefix path, which resizes the hash
    // tables. A following large input must still restore the full snapshot.
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let large: Vec<u8> = samples
        .iter()
        .flatten()
        .copied()
        .cycle()
        .take(300_000)
        .collect();

    for level in [1, 2, 3, 4] {
        let mut ctx = zrip::CompressContext::with_dict(level, dict.clone()).unwrap();
        for input in [&samples[0][..], &large, &samples[1], &large] {
            let compressed = ctx.compress(input).unwrap().to_vec();
            assert_eq!(
                zrip::decompress_with_dict(&compressed, &dict).unwrap(),
                input,
                "L{level} len {}",
                input.len()
            );
        }
    }
}

#[test]
fn prepared_dict_matches_oneshot() {
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    for level in [1, 3] {
        let dict2 = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
        let mut ctx = zrip::CompressContext::with_dict(level, dict2).unwrap();

        for sample in &samples[..20] {
            let prepared = ctx.compress(sample).unwrap().to_vec();
            let oneshot = zrip::compress_with_dict(sample, level, &dict).unwrap();

            let mut dec =
                zstd::Decoder::with_prepared_dictionary(prepared.as_slice(), &c_dict).unwrap();
            let mut out = Vec::new();
            std::io::Read::read_to_end(&mut dec, &mut out).unwrap();
            assert_eq!(&out, sample, "L{level} prepared dict C decompress failed");

            let mut dec2 =
                zstd::Decoder::with_prepared_dictionary(oneshot.as_slice(), &c_dict).unwrap();
            let mut out2 = Vec::new();
            std::io::Read::read_to_end(&mut dec2, &mut out2).unwrap();
            assert_eq!(&out2, sample, "L{level} oneshot dict C decompress failed");
        }
    }
}

#[cfg(feature = "dict_builder")]
#[test]
fn fastcover_c_zstd_cross_validates() {
    let samples: Vec<Vec<u8>> = (0..200)
        .map(|i| {
            format!(
                r#"{{"ts":{},"level":"info","msg":"request processed","user_id":{},"latency_ms":{}}}"#,
                1_700_000_000 + i,
                i % 50,
                i * 3 + 10,
            )
            .into_bytes()
        })
        .collect();

    let mut concat = Vec::new();
    let mut sizes = Vec::new();
    for s in &samples {
        concat.extend_from_slice(s);
        sizes.push(s.len());
    }
    let mut dict_buf = vec![0u8; 8192];
    let dict_size =
        zstd_safe::train_from_buffer(&mut dict_buf, &concat, &sizes).expect("training failed");
    let dict_data = &dict_buf[..dict_size];

    let dict = zrip::dict::Dictionary::from_bytes(dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(dict_data);

    for level in [-1, 1, 3, 4] {
        for sample in &samples[100..120] {
            let compressed = zrip::compress_with_dict(sample, level, &dict).unwrap();
            let mut decoder =
                zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
            let mut decompressed = Vec::new();
            std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
            assert_eq!(&decompressed, sample, "level {level}");
            let zrip_dec = zrip::decompress_with_dict(&compressed, &dict).unwrap();
            assert_eq!(&zrip_dec, sample, "level {level} self-decode");
        }
    }
}

#[test]
fn streaming_encoder_dict_c_decompress() {
    use std::io::Write;
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    for level in [-1, 1, 3, 4] {
        for sample in &samples[..10] {
            let mut encoder =
                zrip::FrameEncoder::with_dict(Vec::new(), level, dict.clone()).unwrap();
            encoder.write_all(sample).unwrap();
            let compressed = encoder.finish().unwrap();

            let mut decoder =
                zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
            let mut decompressed = Vec::new();
            std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
            assert_eq!(
                &decompressed, sample,
                "L{level} streaming encoder dict -> C decompress mismatch"
            );
        }
    }
}

#[test]
fn c_compress_dict_streaming_decoder() {
    use std::io::Read;
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::EncoderDictionary::copy(&dict_data, 1);

    for sample in &samples[..10] {
        let mut encoder = zstd::Encoder::with_prepared_dictionary(Vec::new(), &c_dict).unwrap();
        std::io::Write::write_all(&mut encoder, sample).unwrap();
        let compressed = encoder.finish().unwrap();

        let mut decoder = zrip::FrameDecoder::with_dict(compressed.as_slice(), dict.clone());
        let mut decompressed = Vec::new();
        decoder.read_to_end(&mut decompressed).unwrap();
        assert_eq!(&decompressed, sample);
    }
}

#[test]
fn streaming_dict_multiblock_c_cross_validate() {
    use std::io::Write;
    let (_, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    let data: Vec<u8> = (0..200_000)
        .map(|i| {
            let pattern = b"{\"id\":1234,\"name\":\"user_test\",\"email\":\"test@example.com\"}";
            pattern[i % pattern.len()]
        })
        .collect();

    for level in [1, 3] {
        let mut encoder = zrip::FrameEncoder::with_dict(Vec::new(), level, dict.clone()).unwrap();
        encoder.write_all(&data).unwrap();
        let compressed = encoder.finish().unwrap();

        let mut decoder =
            zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
        let mut decompressed = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut decompressed).unwrap();
        assert_eq!(
            decompressed.len(),
            data.len(),
            "L{level} multiblock size mismatch"
        );
        assert_eq!(decompressed, data, "L{level} multiblock content mismatch");
    }
}

#[test]
fn streaming_dict_multiblock_reset_c_cross_validate() {
    use std::io::Write;
    let (_, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();
    let c_dict = zstd::dict::DecoderDictionary::copy(&dict_data);

    let data: Vec<u8> = (0..200_000)
        .map(|i| {
            let pattern = b"{\"id\":1234,\"name\":\"user_test\",\"email\":\"test@example.com\"}";
            pattern[i % pattern.len()]
        })
        .collect();

    let mut encoder = zrip::FrameEncoder::with_dict(Vec::new(), 1, dict.clone()).unwrap();
    for _ in 0..3 {
        encoder.write_all(&data).unwrap();
        let compressed = encoder.reset(Vec::new()).unwrap();
        let mut c_dec =
            zstd::Decoder::with_prepared_dictionary(compressed.as_slice(), &c_dict).unwrap();
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut c_dec, &mut out).unwrap();
        assert_eq!(out, data);
    }
}

/// Until the frame has produced a full window, matches may reach any
/// dictionary byte, even past the window (RFC 8878, section 5). Here the
/// dictionary plus the first block exceed the window, and the second block
/// copies bytes near the start of the dictionary.
#[test]
fn frame_decoder_c_dict_start_reachable_before_full_window() {
    use std::io::{Read, Write};
    const WINDOW_LOG: u32 = 18;
    let (_, mut dict_data) = make_dict_samples();
    let content_start = dict_data.len();
    dict_data.extend_from_slice(&noise(200_000, 2));
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();

    let mut data = noise(BLOCK, 3);
    data.extend_from_slice(&dict_data[content_start..content_start + 60_000]);
    data.extend_from_slice(&noise(20_000, 4));

    let mut encoder = zstd::Encoder::with_dictionary(Vec::new(), 3, &dict_data).unwrap();
    encoder.window_log(WINDOW_LOG).unwrap();
    encoder.write_all(&data).unwrap();
    let compressed = encoder.finish().unwrap();
    let header = zrip::frame::header::parse_frame_header(&compressed).unwrap();
    assert_eq!(header.window_size, 1 << WINDOW_LOG);
    assert!(
        compressed.len() < BLOCK + 40_000,
        "C did not match the dictionary: {} -> {}",
        data.len(),
        compressed.len()
    );

    let mut decoder = zrip::FrameDecoder::with_dict(compressed.as_slice(), dict);
    let mut out = Vec::new();
    decoder.read_to_end(&mut out).unwrap();
    assert_eq!(out.len(), data.len());
    assert!(out == data, "content mismatch");
}

#[test]
fn streaming_decoder_dict_mismatch_c_trained() {
    use std::io::Read;
    let (samples, dict_data) = make_dict_samples();
    let dict = zrip::dict::Dictionary::from_bytes(&dict_data).unwrap();

    let compressed = zrip::compress_with_dict(&samples[0], 1, &dict).unwrap();

    let mut decoder = zrip::FrameDecoder::new(compressed.as_slice());
    let mut out = Vec::new();
    let err = decoder.read_to_end(&mut out).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidData);

    let other_samples: Vec<Vec<u8>> = (0..100)
        .map(|i| format!("completely different data pattern {i} abcdefghijk").into_bytes())
        .collect();
    let mut concat2 = Vec::new();
    let mut sizes2 = Vec::new();
    for s in &other_samples {
        concat2.extend_from_slice(s);
        sizes2.push(s.len());
    }
    let mut dict_buf2 = vec![0u8; 16384];
    let dict_size2 =
        zstd_safe::train_from_buffer(&mut dict_buf2, &concat2, &sizes2).expect("training failed");
    let other_dict = zrip::dict::Dictionary::from_bytes(&dict_buf2[..dict_size2]).unwrap();

    if other_dict.id() != dict.id() {
        let mut decoder2 = zrip::FrameDecoder::with_dict(compressed.as_slice(), other_dict);
        let mut out2 = Vec::new();
        let err2 = decoder2.read_to_end(&mut out2).unwrap_err();
        assert_eq!(err2.kind(), std::io::ErrorKind::InvalidData);
    }
}

// ===== Skippable/concatenated frames with C zstd =====

#[test]
fn decompress_skippable_frame_before_c_data() {
    let payload = b"Hello, World!";
    let compressed = zstd::encode_all(&payload[..], 1).unwrap();

    let mut stream = Vec::new();
    stream.extend_from_slice(&0x184D_2A50_u32.to_le_bytes());
    stream.extend_from_slice(&(b"skip me".len() as u32).to_le_bytes());
    stream.extend_from_slice(b"skip me");
    stream.extend_from_slice(&compressed);

    let decoded = zrip::decompress(&stream).unwrap();
    assert_eq!(decoded, payload);
}

#[test]
fn decompress_skippable_frame_between_c_data_frames() {
    let p1 = b"frame one data here";
    let p2 = b"frame two data here";
    let c1 = zstd::encode_all(&p1[..], 1).unwrap();
    let c2 = zstd::encode_all(&p2[..], 1).unwrap();

    let mut stream = Vec::new();
    stream.extend_from_slice(&c1);
    stream.extend_from_slice(&0x184D_2A5F_u32.to_le_bytes());
    stream.extend_from_slice(&4u32.to_le_bytes());
    stream.extend_from_slice(b"skip");
    stream.extend_from_slice(&c2);

    let decoded = zrip::decompress(&stream).unwrap();
    let mut expected = Vec::new();
    expected.extend_from_slice(p1);
    expected.extend_from_slice(p2);
    assert_eq!(decoded, expected);
}

#[test]
fn decompress_concatenated_c_frames() {
    let data_a = b"hello world hello world";
    let data_b = b"foo bar baz foo bar baz";
    let mut buf = Vec::new();
    buf.extend_from_slice(&zstd::encode_all(&data_a[..], 1).unwrap());
    buf.extend_from_slice(&zstd::encode_all(&data_b[..], 1).unwrap());
    let decompressed = zrip::decompress(&buf).unwrap();
    let mut expected = Vec::new();
    expected.extend_from_slice(data_a);
    expected.extend_from_slice(data_b);
    assert_eq!(decompressed, expected);
}

// ===== Checksum with C zstd encoder =====

#[test]
fn checksum_validated_on_multiblock_c() {
    let data: Vec<u8> = b"checksum test data "
        .iter()
        .cycle()
        .take(200_000)
        .copied()
        .collect();
    let mut encoder = zstd::Encoder::new(Vec::new(), 1).unwrap();
    encoder.include_checksum(true).unwrap();
    std::io::Write::write_all(&mut encoder, &data).unwrap();
    let compressed = encoder.finish().unwrap();

    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(decompressed, data);

    let mut corrupted = compressed.clone();
    let len = corrupted.len();
    corrupted[len - 1] ^= 0x01;
    assert!(zrip::decompress(&corrupted).is_err());
}

#[test]
fn checksum_validated_on_small_frame_c() {
    let data = b"tiny";
    let mut encoder = zstd::Encoder::new(Vec::new(), 1).unwrap();
    encoder.include_checksum(true).unwrap();
    std::io::Write::write_all(&mut encoder, data).unwrap();
    let compressed = encoder.finish().unwrap();

    let decompressed = zrip::decompress(&compressed).unwrap();
    assert_eq!(&decompressed, data);
}

#[test]
fn one_shot_decodes_windows_above_streaming_cap() {
    use std::io::{Read, Write};
    let original: Vec<u8> = (0u32..200_000)
        .flat_map(|i| (i % 977).to_le_bytes())
        .collect();
    for window_log in [28, 30] {
        let mut enc = zstd::stream::Encoder::new(Vec::new(), 3).unwrap();
        enc.window_log(window_log).unwrap();
        enc.write_all(&original).unwrap();
        let frame = enc.finish().unwrap();
        let header = zrip::frame::header::parse_frame_header(&frame).unwrap();
        assert!(!header.single_segment);
        assert_eq!(header.window_size, 1 << window_log);

        assert_eq!(zrip::decompress(&frame).unwrap(), original);
        assert_eq!(
            zstd::bulk::decompress(&frame, original.len()).unwrap(),
            original
        );
        let mut ctx = zrip::DecompressContext::new();
        assert_eq!(&*ctx.decompress(&frame).unwrap(), &original[..]);
        assert!(zrip::decompress_with_limit(&frame, original.len() - 1).is_err());

        // Streaming keeps history, so it still caps the window.
        let mut out = Vec::new();
        assert!(
            zrip::FrameDecoder::new(&frame[..])
                .read_to_end(&mut out)
                .is_err()
        );
    }
}

#[test]
fn find_frame_compressed_size_matches_c() {
    let data: Vec<u8> = (0u32..60_000)
        .flat_map(|i| (i % 1311).to_le_bytes())
        .collect();
    let mut frames = Vec::new();
    for level in [1, 3, 19] {
        frames.push(zstd::bulk::compress(&data, level).unwrap());
        let mut enc = zstd::stream::Encoder::new(Vec::new(), level).unwrap();
        enc.include_checksum(true).unwrap();
        std::io::Write::write_all(&mut enc, &data).unwrap();
        frames.push(enc.finish().unwrap());
    }
    frames.push(zrip::compress(&data, 1).unwrap());
    frames.push(zrip::compress(&[], 1).unwrap());
    frames.push(zrip::compress(&vec![7u8; 300_000], 1).unwrap()); // RLE blocks
    frames.push(vec![0x5A, 0x2A, 0x4D, 0x18, 3, 0, 0, 0, 1, 2, 3]); // skippable

    let stream: Vec<u8> = frames.concat();
    let mut pos = 0;
    for frame in &frames {
        let c = zstd_safe::find_frame_compressed_size(&stream[pos..]).unwrap();
        assert_eq!(
            zrip::frame::find_frame_compressed_size(&stream[pos..]),
            Ok(c)
        );
        assert_eq!(c, frame.len());
        pos += c;
    }

    for frame in &frames {
        for cut in 0..frame.len() {
            assert_eq!(
                zrip::frame::find_frame_compressed_size(&frame[..cut]),
                Err(zrip::DecompressError::InputExhausted),
                "cut={cut}"
            );
        }
    }
    assert_eq!(
        zrip::frame::find_frame_compressed_size(b"not a zstd frame"),
        Err(zrip::DecompressError::BadMagic)
    );
    // A bad magic number fails before the header is complete.
    assert_eq!(
        zrip::frame::find_frame_compressed_size(b"hello"),
        Err(zrip::DecompressError::BadMagic)
    );
}

/// One context decodes many small C zstd frames that share a dictionary,
/// enough for it to build the dictionary's two-symbol Huffman rows, mixed
/// with frames that bring their own Huffman table. Every output matches, in
/// each kind of output buffer and when streaming.
#[test]
fn c_dict_frames_decode_in_one_context() {
    let line = |i: u32| {
        let h = i.wrapping_mul(2_654_435_761);
        format!(
            "{{\"id\":{i},\"user\":\"user_{:04x}\",\"action\":\"{}\",\"note\":\"{:x} {:o}\"}}\n",
            h >> 16,
            ["login", "logout", "purchase", "refund", "view"][(h % 5) as usize],
            h.wrapping_mul(31),
            h % 7919,
        )
    };
    let samples: Vec<Vec<u8>> = (0..2000).map(|i| line(i).into_bytes()).collect();
    let dict = zstd::dict::from_samples(&samples, 8192).unwrap();
    let zdict = zrip::Dictionary::from_bytes(&dict).unwrap();
    for level in [-5, 1, 3, 9] {
        let mut c = zstd::bulk::Compressor::with_dictionary(level, &dict).unwrap();
        let mut ctx = zrip::DecompressContext::with_dict(zdict.clone());
        let mut slices = zrip::DecompressContext::with_dict(zdict.clone());
        let mut push =
            zrip::FrameDecoder::with_dict(std::io::Cursor::new(Vec::new()), zdict.clone());
        for i in 0..600u32 {
            let mut data: Vec<u8> = (0..=i % 9)
                .flat_map(|k| line(100_000 + i * 16 + k).into_bytes())
                .collect();
            if i % 11 == 0 {
                // Other symbols: the frame brings its own table or none.
                data = data
                    .repeat(4)
                    .iter()
                    .map(|b| b.wrapping_mul(3) ^ (i as u8))
                    .collect();
            }
            data.truncate(data.len() - (i as usize * 7) % 60);
            let frame = c.compress(&data).unwrap();
            let what = format!("level {level}, message {i}, {} bytes", data.len());
            assert_eq!(ctx.decompress(&frame).unwrap(), &data[..], "{what}");
            let mut exact = vec![0u8; data.len()];
            assert_eq!(
                slices.decompress_to_slice(&frame, &mut exact),
                Ok(data.len()),
                "{what}"
            );
            assert_eq!(exact, data, "{what}");
            push.reset(std::io::Cursor::new(frame.clone()));
            let mut streamed = Vec::new();
            std::io::Read::read_to_end(&mut push, &mut streamed).unwrap();
            assert_eq!(streamed, data, "{what}");
            // Damage must fail or decode as it does without the rows.
            let mut bad = frame.clone();
            let at = 9 + (i as usize * 13) % (bad.len() - 9);
            bad[at] ^= 1 << (i % 8);
            let fresh = zrip::decompress_with_dict(&bad, &zdict);
            assert_eq!(
                ctx.decompress(&bad).map(|out| out.into_owned()),
                fresh,
                "{what}, byte {at}"
            );
        }
        // Large messages: blocks with many sequences, and blocks far from
        // the frame's start, which still copy from the dictionary.
        for lines in [100u32, 700, 4000] {
            let data: Vec<u8> = (0..lines)
                .flat_map(|k| line(900_000 + k).into_bytes())
                .collect();
            let frame = c.compress(&data).unwrap();
            let what = format!("level {level}, {} bytes", data.len());
            assert!(*ctx.decompress(&frame).unwrap() == data[..], "{what}");
            let mut exact = vec![0u8; data.len()];
            assert_eq!(
                slices.decompress_to_slice(&frame, &mut exact),
                Ok(data.len()),
                "{what}"
            );
            assert!(exact == data, "{what}");
            push.reset(std::io::Cursor::new(frame));
            let mut streamed = Vec::new();
            std::io::Read::read_to_end(&mut push, &mut streamed).unwrap();
            assert!(streamed == data, "{what}");
        }
    }
}
