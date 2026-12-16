//! zrip-decode names zrip's decode API at zrip's paths, with zrip's own
//! types, so a crate that only decodes can depend on it alone.

use std::io::Read;

#[test]
fn zrip_paths_decode_with_zrip_types() {
    let data = b"decoded without the encoder ".repeat(8);
    let frame = zrip::compress(&data, 1).unwrap();

    let out = zrip_decode::decompress_with_limit(&frame, zrip_decode::SAFE_DECOMPRESS_LIMIT);
    assert_eq!(out.unwrap(), data);
    let err: zrip::DecompressError = zrip_decode::decompress_with_limit(&frame, 4).unwrap_err();
    assert_eq!(err, zrip_decode::DecompressError::OutputTooSmall);
    assert_eq!(
        zrip_decode::DEFAULT_DECOMPRESS_LIMIT,
        zrip::DEFAULT_DECOMPRESS_LIMIT
    );

    let mut ctx: zrip::DecompressContext = zrip_decode::DecompressContext::new();
    assert_eq!(&*ctx.decompress(&frame).unwrap(), &data[..]);

    let mut stream: zrip::FrameDecoder<&[u8]> = zrip_decode::FrameDecoder::new(&frame[..]);
    let mut streamed = Vec::new();
    stream.read_to_end(&mut streamed).unwrap();
    assert_eq!(streamed, data);

    assert_eq!(
        zrip_decode::frame::find_frame_compressed_size(&frame),
        Ok(frame.len())
    );

    let from_bytes: fn(&[u8]) -> Result<zrip::Dictionary, zrip::DecompressError> =
        zrip_decode::Dictionary::from_bytes;
    assert_eq!(
        from_bytes(b"not a dictionary").err(),
        Some(zrip_decode::error::DecompressError::InvalidDictionary)
    );
}
