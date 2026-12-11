//! Tiny PNG, JPEG and WebP files built in code for the profile picture tests, valid or broken on purpose.
//!
//! The PNGs decode (stored deflate, real CRCs), so a browser can draw them;
//! the JPEG and WebP files are valid in every structure the server reads
//! (markers, chunks, sizes) but carry placeholder image data.

/// The PNG signature.
const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + byte as u32) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// One PNG chunk: length, type, data, CRC over type and data.
pub fn png_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32).to_be_bytes().to_vec();
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut covered = kind.to_vec();
    covered.extend_from_slice(data);
    out.extend_from_slice(&crc32(&covered).to_be_bytes());
    out
}

/// A zlib stream of `raw` in stored (uncompressed) deflate blocks.
fn zlib_stored(raw: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut blocks = raw.chunks(65_535).peekable();
    if blocks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xFF, 0xFF]);
    }
    while let Some(block) = blocks.next() {
        out.push(u8::from(blocks.peek().is_none()));
        let len = block.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(block);
    }
    out.extend_from_slice(&adler32(raw).to_be_bytes());
    out
}

fn ihdr(width: u32, height: u32, colour: u8) -> Vec<u8> {
    let mut data = width.to_be_bytes().to_vec();
    data.extend_from_slice(&height.to_be_bytes());
    data.extend_from_slice(&[8, colour, 0, 0, 0]);
    png_chunk(b"IHDR", &data)
}

/// The image data of a `width` x `height` grey picture (one byte a pixel),
/// a gradient so it is not one flat colour.
fn grey_idat(width: u32, height: u32) -> Vec<u8> {
    let mut raw = Vec::with_capacity(((width + 1) * height) as usize);
    for y in 0..height {
        raw.push(0);
        for x in 0..width {
            raw.push(((x + y) % 256) as u8);
        }
    }
    png_chunk(b"IDAT", &zlib_stored(&raw))
}

/// A decodable grey PNG of `width` x `height`, with `before_idat` chunks
/// (already framed by `png_chunk`) between the header and the image data.
pub fn png_with(width: u32, height: u32, before_idat: &[Vec<u8>]) -> Vec<u8> {
    png_coloured(width, height, 0, before_idat)
}

/// As `png_with`, its header naming colour type `colour` (2 RGB, 3 palette,
/// 4 grey with alpha, 6 RGBA). Only the grey one decodes: the server reads
/// no pixel.
pub fn png_coloured(width: u32, height: u32, colour: u8, before_idat: &[Vec<u8>]) -> Vec<u8> {
    let mut out = PNG_SIGNATURE.to_vec();
    out.extend(ihdr(width, height, colour));
    for chunk in before_idat {
        out.extend_from_slice(chunk);
    }
    out.extend(grey_idat(width, height));
    out.extend(png_chunk(b"IEND", &[]));
    out
}

/// A decodable grey PNG.
pub fn png(width: u32, height: u32) -> Vec<u8> {
    png_with(width, height, &[])
}

/// A 64 x 64 PNG made exactly `total` bytes long by an `IDAT` of filler
/// (the server reads no pixel, so only its size matters).
pub fn png_of_length(total: usize) -> Vec<u8> {
    let frame = PNG_SIGNATURE.len() + 25 + 12 + 12;
    let mut out = PNG_SIGNATURE.to_vec();
    out.extend(ihdr(64, 64, 0));
    out.extend(png_chunk(b"IDAT", &vec![0x5A; total - frame]));
    out.extend(png_chunk(b"IEND", &[]));
    assert_eq!(out.len(), total);
    out
}

/// One JPEG marker segment with its length.
pub fn jpeg_segment(marker: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0xFF, marker];
    out.extend_from_slice(&((data.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(data);
    out
}

/// A frame header (`SOFn`) of one grey component.
pub fn jpeg_sof(marker: u8, width: u16, height: u16) -> Vec<u8> {
    let mut data = vec![8];
    data.extend_from_slice(&height.to_be_bytes());
    data.extend_from_slice(&width.to_be_bytes());
    data.extend_from_slice(&[1, 1, 0x11, 0]);
    jpeg_segment(marker, &data)
}

/// A baseline JFIF JPEG: SOI, APP0 JFIF, DQT, `frames` (the frame headers,
/// in order), DHT, one scan with a stuffed `FF 00` and a restart marker in
/// its data, EOI.
pub fn jpeg_with(frames: &[Vec<u8>], extra: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xD8];
    out.extend(jpeg_segment(
        0xE0,
        &[b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0],
    ));
    for segment in extra {
        out.extend_from_slice(segment);
    }
    let mut table = vec![0];
    table.extend(std::iter::repeat_n(1u8, 64));
    out.extend(jpeg_segment(0xDB, &table));
    for frame in frames {
        out.extend_from_slice(frame);
    }
    let mut huffman = vec![0x00];
    huffman.extend_from_slice(&[0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    huffman.push(0);
    out.extend(jpeg_segment(0xC4, &huffman));
    out.extend(jpeg_segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
    out.extend_from_slice(&[0x12, 0x34, 0xFF, 0x00, 0x56, 0xFF, 0xD0, 0x78]);
    out.extend_from_slice(&[0xFF, 0xD9]);
    out
}

/// A baseline JPEG of `width` x `height`.
pub fn jpeg(width: u16, height: u16) -> Vec<u8> {
    jpeg_with(&[jpeg_sof(0xC0, width, height)], &[])
}

/// One RIFF chunk, padded to an even length.
pub fn webp_chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = kind.to_vec();
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(data);
    if data.len() % 2 == 1 {
        out.push(0);
    }
    out
}

/// A RIFF WEBP file around `chunks` (already framed).
pub fn webp_file(chunks: &[Vec<u8>]) -> Vec<u8> {
    let body: Vec<u8> = chunks.concat();
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&((body.len() + 4) as u32).to_le_bytes());
    out.extend_from_slice(b"WEBP");
    out.extend(body);
    out
}

/// A lossless frame (`VP8L`) of `width` x `height`.
pub fn vp8l(width: u32, height: u32) -> Vec<u8> {
    let bits = (width - 1) | ((height - 1) << 14);
    let mut data = vec![0x2F];
    data.extend_from_slice(&bits.to_le_bytes());
    data.extend_from_slice(&[0x00, 0x11, 0x22]);
    webp_chunk(b"VP8L", &data)
}

/// A lossy key frame (`VP8 `) of `width` x `height`.
pub fn vp8(width: u16, height: u16) -> Vec<u8> {
    let mut data = vec![0x10, 0x02, 0x00, 0x9D, 0x01, 0x2A];
    data.extend_from_slice(&width.to_le_bytes());
    data.extend_from_slice(&height.to_le_bytes());
    data.extend_from_slice(&[0x01, 0x02, 0x03, 0x04]);
    webp_chunk(b"VP8 ", &data)
}

/// An extended-format header (`VP8X`) with `flags` and a canvas.
pub fn vp8x(flags: u8, width: u32, height: u32) -> Vec<u8> {
    let mut data = vec![flags, 0, 0, 0];
    data.extend_from_slice(&(width - 1).to_le_bytes()[..3]);
    data.extend_from_slice(&(height - 1).to_le_bytes()[..3]);
    webp_chunk(b"VP8X", &data)
}

/// A simple lossless WebP of `width` x `height`.
pub fn webp(width: u32, height: u32) -> Vec<u8> {
    webp_file(&[vp8l(width, height)])
}

/// An ICC colour profile of `len` bytes (at least 40) with the header a
/// reader checks: its own length first, `acsp` at byte 36.
pub fn icc_profile(len: usize) -> Vec<u8> {
    let mut profile = vec![0x42; len];
    profile[..4].copy_from_slice(&(len as u32).to_be_bytes());
    profile[36..40].copy_from_slice(b"acsp");
    profile
}

/// A JPEG colour profile segment (APP2 `ICC_PROFILE`): part `seq` of
/// `count`, carrying `profile`.
pub fn jpeg_icc_of(seq: u8, count: u8, profile: &[u8]) -> Vec<u8> {
    let mut data = b"ICC_PROFILE\0".to_vec();
    data.extend_from_slice(&[seq, count]);
    data.extend_from_slice(profile);
    jpeg_segment(0xE2, &data)
}

/// A JPEG colour profile segment with a well-formed profile of `len` bytes.
pub fn jpeg_icc(seq: u8, count: u8, len: usize) -> Vec<u8> {
    jpeg_icc_of(seq, count, &icc_profile(len))
}

/// A WebP colour profile chunk (`ICCP`) with a well-formed profile of `len` bytes.
pub fn webp_iccp(len: usize) -> Vec<u8> {
    webp_chunk(b"ICCP", &icc_profile(len))
}
