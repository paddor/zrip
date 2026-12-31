//! Sizes of generated columns of 8-byte values, compared with C zstd.
//!
//! No Silesia file holds such arrays, so the corpus benchmarks and charts
//! would not show it if the search for them (`records.rs` in zrip-encode)
//! stopped working.
#![cfg(feature = "std")]

/// Values per column: 160 KB, as in a Parquet page.
const COUNT: usize = 20_000;

/// SplitMix64.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % n
    }
}

/// 2024-01-01, in microseconds.
const DAY: u64 = 1_704_067_200_000_000;

/// The levels whose search looks for such arrays.
const LEVELS: [i32; 4] = [-2, -1, 1, 2];

/// Asserts that zrip's frame at each of [`LEVELS`] is at most `limits`
/// percent of the size of C zstd's. The limits lie about 2 points above the
/// sizes when this test was written, and below those without the search.
fn assert_size(name: &str, limits: [usize; 4], mut value: impl FnMut(&mut Rng) -> u64) {
    let mut rng = Rng(1);
    let column: Vec<u8> = (0..COUNT)
        .flat_map(|_| value(&mut rng).to_le_bytes())
        .collect();
    for (level, percent) in LEVELS.into_iter().zip(limits) {
        let frame = zrip::compress(&column, level).unwrap();
        assert_eq!(zstd::decode_all(&frame[..]).unwrap(), column);
        assert_eq!(zrip::decompress(&frame).unwrap(), column);
        let c = zstd::bulk::compress(&column, level).unwrap().len();
        assert!(
            frame.len() * 100 <= c * percent,
            "{name}, level {level}: {} bytes are {}% of C zstd's {c}, over {percent}%",
            frame.len(),
            frame.len() * 100 / c,
        );
    }
}

#[test]
fn whole_seconds_within_a_day() {
    assert_size("seconds", [106, 104, 84, 97], |rng| {
        DAY + rng.below(86_400) * 1_000_000
    });
}

#[test]
fn sorted_microseconds() {
    let mut now = DAY;
    assert_size("sorted", [102; 4], |rng| {
        now += rng.below(100_000);
        now
    });
}

#[test]
fn pointers() {
    assert_size("pointers", [94, 99, 93, 96], |rng| {
        0x7f3a_0000_0000 + rng.below(1 << 26) * 16
    });
}

#[test]
fn ids_from_a_pool() {
    let mut rng = Rng(2);
    let pool: Vec<u64> = (0..5_000).map(|_| (1 << 48) + rng.below(1 << 34)).collect();
    assert_size("pool", [113, 85, 98, 101], |rng| {
        pool[rng.below(5_000) as usize]
    });
}
