//! Checks an uploaded picture against an allowlist of PNG, JPEG and WebP structure, without decoding a pixel.
//!
//! It reads what a browser's decoder reads first: the one frame header and
//! the file's size, and it allows only the listed chunks or markers, each
//! at most once, in its place and of its own size. That keeps metadata out
//! (Exif, XMP, IPTC, comments, text chunks, a PNG or a large or malformed
//! colour profile, animation, a second header, trailing bytes are refused,
//! not stripped, so the bytes stored are the bytes checked) and bounds what
//! a decoder does with the file: a square of at most 512 px a side at
//! 4 bytes a pixel is a 1 MiB decode. One small colour profile in a WebP or
//! JPEG is taken: a browser's canvas export always writes one. The bytes
//! inside the image data (IDAT, a scan, a VP8 frame) are not inspected and
//! can carry anything; what makes that harmless is how a picture is served
//! (its stored image type, `nosniff`, a sandboxing policy) and that it is
//! drawn only as an image. Profile pictures use it today (`docs/concepts.md`, "Full name
//! and profile icon"); chat images may later.

/// The picture formats the allowlist knows, by the type a blob is stored as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PictureKind {
    Png,
    Jpeg,
    Webp,
}

impl PictureKind {
    pub(crate) fn mime(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
        }
    }
}

/// The largest picture file, in bytes.
pub(crate) const PICTURE_MAX_BYTES: usize = 256 * 1024;
/// The largest colour profile a picture may carry, in bytes: the one a
/// browser's canvas export writes into a WebP or JPEG fits.
pub(crate) const PICTURE_MAX_PROFILE: usize = 4096;
/// The shortest and longest side, in pixels.
pub(crate) const PICTURE_MIN_SIDE: u32 = 64;
pub(crate) const PICTURE_MAX_SIDE: u32 = 512;

/// Why a picture was refused. Each says one sentence a person can act on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PictureRefusal {
    /// Not a PNG, JPEG or WebP file.
    NotAPicture,
    /// More than `PICTURE_MAX_BYTES`.
    TooLarge,
    /// Width and height differ.
    NotSquare,
    /// A side outside `PICTURE_MIN_SIDE..=PICTURE_MAX_SIDE`.
    WrongSize,
    /// An animated picture.
    Animated,
    /// Anything outside the allowlist: metadata, a colour profile, text,
    /// a second header, an unlisted chunk or marker, bytes after the end.
    Extra,
    /// The structure is broken or cut short.
    Malformed,
}

impl PictureRefusal {
    pub(crate) fn sentence(self) -> &'static str {
        match self {
            Self::NotAPicture => "a profile picture is a PNG, JPEG or WebP file",
            Self::TooLarge => "a profile picture is at most 256 KiB",
            Self::NotSquare => "a profile picture is square: crop it to equal width and height",
            Self::WrongSize => "a profile picture is 64 to 512 pixels a side",
            Self::Animated => "a profile picture is still: animated pictures are not taken",
            Self::Extra => {
                "the picture carries more than the image (metadata, text, a colour profile over \
                 4 KiB or trailing bytes): export it again without metadata"
            }
            Self::Malformed => "the picture file is damaged or cut short: export it again",
        }
    }
}

/// The format of `bytes` when it passes every check, else why it does not.
pub(crate) fn check_picture(bytes: &[u8]) -> Result<PictureKind, PictureRefusal> {
    if bytes.len() > PICTURE_MAX_BYTES {
        return Err(PictureRefusal::TooLarge);
    }
    let (kind, (width, height)) = if bytes.starts_with(PNG_SIGNATURE) {
        (PictureKind::Png, png_size(bytes)?)
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        (PictureKind::Jpeg, jpeg_size(bytes)?)
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        (PictureKind::Webp, webp_size(bytes)?)
    } else {
        return Err(PictureRefusal::NotAPicture);
    };
    if width != height {
        return Err(PictureRefusal::NotSquare);
    }
    if !(PICTURE_MIN_SIDE..=PICTURE_MAX_SIDE).contains(&width) {
        return Err(PictureRefusal::WrongSize);
    }
    Ok(kind)
}

const PNG_SIGNATURE: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// A big-endian `u32` at `at`, or `Malformed` past the end.
fn be32(bytes: &[u8], at: usize) -> Result<u32, PictureRefusal> {
    bytes
        .get(at..at.checked_add(4).ok_or(PictureRefusal::Malformed)?)
        .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(PictureRefusal::Malformed)
}

fn le32(bytes: &[u8], at: usize) -> Result<u32, PictureRefusal> {
    bytes
        .get(at..at.checked_add(4).ok_or(PictureRefusal::Malformed)?)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        .ok_or(PictureRefusal::Malformed)
}

fn be16(bytes: &[u8], at: usize) -> Result<u16, PictureRefusal> {
    bytes
        .get(at..at.checked_add(2).ok_or(PictureRefusal::Malformed)?)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or(PictureRefusal::Malformed)
}

fn le24(bytes: &[u8], at: usize) -> Result<u32, PictureRefusal> {
    bytes
        .get(at..at.checked_add(3).ok_or(PictureRefusal::Malformed)?)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], 0]))
        .ok_or(PictureRefusal::Malformed)
}

/// PNG: the signature, `IHDR` at byte 8 with length 13 and only once, then
/// only the listed chunks, each ancillary one at most once and of its own
/// size (`sRGB` 1, `gAMA` 4, `pHYs` 9, `PLTE` whole colours up to 768,
/// `tRNS` 2 for grey, 6 for RGB, at most one per palette colour, none with
/// an alpha channel), at least one `IDAT`, and the file ends at `IEND`.
/// A colour profile (`iCCP`) is compressed and is refused.
/// An APNG's `acTL`/`fcTL` are animation; every other chunk is extra.
fn png_size(bytes: &[u8]) -> Result<(u32, u32), PictureRefusal> {
    const ALLOWED: &[&[u8; 4]] = &[
        b"IHDR", b"PLTE", b"tRNS", b"IDAT", b"IEND", b"sRGB", b"gAMA", b"pHYs",
    ];
    let mut at = PNG_SIGNATURE.len();
    let mut size = None;
    let mut image_data = false;
    let mut seen: Vec<&[u8]> = Vec::new();
    // The IHDR colour type, and how many colours the palette holds.
    let mut colour = 0u8;
    let mut palette = 0usize;
    loop {
        let length = be32(bytes, at)? as usize;
        let kind = bytes.get(at + 4..at + 8).ok_or(PictureRefusal::Malformed)?;
        let data = at + 8;
        let end = data
            .checked_add(length)
            .and_then(|end| end.checked_add(4))
            .ok_or(PictureRefusal::Malformed)?;
        if end > bytes.len() {
            return Err(PictureRefusal::Malformed);
        }
        if kind == b"acTL" || kind == b"fcTL" || kind == b"fdAT" {
            return Err(PictureRefusal::Animated);
        }
        if !ALLOWED.iter().any(|allowed| &allowed[..] == kind) {
            return Err(PictureRefusal::Extra);
        }
        match kind {
            b"IHDR" => {
                if at != PNG_SIGNATURE.len() || length != 13 || size.is_some() {
                    return Err(PictureRefusal::Extra);
                }
                size = Some((be32(bytes, data)?, be32(bytes, data + 4)?));
                colour = *bytes.get(data + 9).ok_or(PictureRefusal::Malformed)?;
            }
            _ if size.is_none() => return Err(PictureRefusal::Malformed),
            b"IDAT" => image_data = true,
            b"PLTE" | b"tRNS" | b"sRGB" | b"gAMA" | b"pHYs" => {
                // Each once, and no longer than its content: a listed
                // chunk carries no payload past the image.
                let fits = match kind {
                    b"PLTE" => length > 0 && length <= 768 && length.is_multiple_of(3),
                    // One grey or RGB sample, or one alpha per palette
                    // colour; an image with an alpha channel takes none.
                    b"tRNS" => match colour {
                        0 => length == 2,
                        2 => length == 6,
                        3 => length > 0 && length <= palette,
                        _ => false,
                    },
                    b"sRGB" => length == 1,
                    b"gAMA" => length == 4,
                    _ => length == 9,
                };
                if !fits || seen.contains(&kind) {
                    return Err(PictureRefusal::Extra);
                }
                seen.push(kind);
                if kind == b"PLTE" {
                    palette = length / 3;
                }
            }
            b"IEND" => {
                if length != 0 || !image_data {
                    return Err(PictureRefusal::Malformed);
                }
                if end != bytes.len() {
                    return Err(PictureRefusal::Extra);
                }
                return size.ok_or(PictureRefusal::Malformed);
            }
            _ => {}
        }
        at = end;
    }
}

/// JPEG: SOI, then only one APP0 of exactly the 14 bytes of a JFIF header
/// with no thumbnail, at most one colour profile (APP2 `ICC_PROFILE`, part 1
/// of 1, shaped as `colour_profile` says), both before the frame header,
/// DQT, DHT, DRI of its two bytes, exactly one
/// SOF0 or SOF2 with a non-zero height before the first scan, at most 16
/// scans (RSTn inside them), and the file ends at EOI. Any other SOFn is a
/// frame header a decoder might read instead; any other APPn or a comment
/// is extra.
fn jpeg_size(bytes: &[u8]) -> Result<(u32, u32), PictureRefusal> {
    const MAX_SCANS: usize = 16;
    let mut at = 2;
    let mut size: Option<(u32, u32)> = None;
    let mut scans = 0usize;
    let (mut jfif, mut profile) = (false, false);
    loop {
        if bytes.get(at) != Some(&0xFF) {
            return Err(PictureRefusal::Malformed);
        }
        // Fill bytes before a marker.
        while bytes.get(at) == Some(&0xFF) {
            at += 1;
        }
        let marker = *bytes.get(at).ok_or(PictureRefusal::Malformed)?;
        at += 1;
        match marker {
            0xD9 => {
                if size.is_none() || scans == 0 {
                    return Err(PictureRefusal::Malformed);
                }
                if at != bytes.len() {
                    return Err(PictureRefusal::Extra);
                }
                return size.ok_or(PictureRefusal::Malformed);
            }
            // SOI again, RSTn or TEM outside a scan, or a zero "marker".
            0x00 | 0x01 | 0xD0..=0xD8 => return Err(PictureRefusal::Malformed),
            _ => {}
        }
        let length = be16(bytes, at)? as usize;
        if length < 2 {
            return Err(PictureRefusal::Malformed);
        }
        let data = at + 2;
        let end = at + length;
        if end > bytes.len() {
            return Err(PictureRefusal::Malformed);
        }
        let segment = &bytes[data..end];
        match marker {
            // The JFIF header and the colour profile come before the frame
            // header, where a decoder reads them.
            0xE0 | 0xE2 if size.is_some() => return Err(PictureRefusal::Extra),
            0xE0 => {
                // `JFIF\0`, version, units, two densities, and a 0 x 0 thumbnail.
                if jfif || segment.len() != 14 || !segment.starts_with(b"JFIF\0") {
                    return Err(PictureRefusal::Extra);
                }
                if segment[12] != 0 || segment[13] != 0 {
                    return Err(PictureRefusal::Extra);
                }
                jfif = true;
            }
            0xE2 => {
                // `ICC_PROFILE\0`, this part's number and the count of parts.
                let header = b"ICC_PROFILE\0".len() + 2;
                let whole = segment.get(12..14) == Some(&[1, 1][..]);
                if profile
                    || !segment.starts_with(b"ICC_PROFILE\0")
                    || !whole
                    || !colour_profile(segment.get(header..).unwrap_or_default())
                {
                    return Err(PictureRefusal::Extra);
                }
                profile = true;
            }
            // A restart interval is two bytes.
            0xDD if segment.len() != 2 => return Err(PictureRefusal::Extra),
            0xDB | 0xC4 | 0xDD => {}
            0xC0 | 0xC2 => {
                if size.is_some() || scans > 0 {
                    return Err(PictureRefusal::Extra);
                }
                // P, Y, X, Nf, then three bytes per component.
                let components = *segment.get(5).ok_or(PictureRefusal::Malformed)? as usize;
                if !(1..=4).contains(&components) || segment.len() != 6 + 3 * components {
                    return Err(PictureRefusal::Malformed);
                }
                let height = be16(segment, 1)? as u32;
                let width = be16(segment, 3)? as u32;
                if height == 0 || width == 0 {
                    return Err(PictureRefusal::Malformed);
                }
                size = Some((width, height));
            }
            0xDA => {
                if size.is_none() {
                    return Err(PictureRefusal::Malformed);
                }
                scans += 1;
                if scans > MAX_SCANS {
                    return Err(PictureRefusal::Extra);
                }
                at = scan_end(bytes, end)?;
                continue;
            }
            // Every other SOFn (C1, C3, C5-C7, C9-CB, CD-CF), JPG, DAC, DNL,
            // DHP, EXP, APP1-APP15, COM and the reserved markers.
            _ => return Err(PictureRefusal::Extra),
        }
        at = end;
    }
}

/// Where the entropy-coded data of a scan starting at `at` ends: the next
/// marker that is not a stuffed `FF 00`, a restart marker or fill.
fn scan_end(bytes: &[u8], mut at: usize) -> Result<usize, PictureRefusal> {
    loop {
        let found = bytes
            .get(at..)
            .and_then(|rest| rest.iter().position(|&b| b == 0xFF))
            .ok_or(PictureRefusal::Malformed)?;
        at += found;
        let mut next = at + 1;
        while bytes.get(next) == Some(&0xFF) {
            next += 1;
        }
        match bytes.get(next) {
            None => return Err(PictureRefusal::Malformed),
            Some(0x00) | Some(0xD0..=0xD7) => at = next + 1,
            Some(_) => return Ok(next - 1),
        }
    }
}

/// WebP: `RIFF` size `WEBP` and the file ends at the RIFF size; chunks only
/// VP8, VP8L, VP8X, at most one ALPH and at most one ICCP (a colour profile
/// of `PICTURE_MAX_PROFILE` bytes at most, right after the VP8X that
/// announces it); exactly one image chunk; a VP8X canvas equal to the frame
/// and with no animation, Exif or XMP flag.
fn webp_size(bytes: &[u8]) -> Result<(u32, u32), PictureRefusal> {
    let riff = le32(bytes, 4)? as usize;
    let total = riff.checked_add(8).ok_or(PictureRefusal::Malformed)?;
    if total > bytes.len() {
        return Err(PictureRefusal::Malformed);
    }
    if total != bytes.len() {
        return Err(PictureRefusal::Extra);
    }
    let mut at = 12;
    let mut canvas: Option<(u32, u32)> = None;
    let mut frame: Option<(u32, u32)> = None;
    let mut first = true;
    // The VP8X header announces a colour profile; one was found; an ALPH was found.
    let (mut announced, mut profile, mut alpha) = (false, false, false);
    while at < total {
        let kind = bytes.get(at..at + 4).ok_or(PictureRefusal::Malformed)?;
        let length = le32(bytes, at + 4)? as usize;
        let data = at + 8;
        let end = data.checked_add(length).ok_or(PictureRefusal::Malformed)?;
        if end > total {
            return Err(PictureRefusal::Malformed);
        }
        let chunk = &bytes[data..end];
        match kind {
            b"ANIM" | b"ANMF" => return Err(PictureRefusal::Animated),
            b"VP8X" => {
                if !first || chunk.len() != 10 {
                    return Err(PictureRefusal::Malformed);
                }
                let flags = chunk[0];
                if flags & 0x02 != 0 {
                    return Err(PictureRefusal::Animated);
                }
                // Alpha (0x10) and a colour profile (0x20) only: Exif, XMP
                // and the reserved bits are refused.
                if flags & !0x30 != 0 {
                    return Err(PictureRefusal::Extra);
                }
                announced = flags & 0x20 != 0;
                canvas = Some((le24(chunk, 4)? + 1, le24(chunk, 7)? + 1));
            }
            b"ICCP" => {
                // Right after the header that announces it, once, and small.
                if !announced || profile || alpha || frame.is_some() {
                    return Err(PictureRefusal::Extra);
                }
                if !colour_profile(chunk) {
                    return Err(PictureRefusal::Extra);
                }
                profile = true;
            }
            b"ALPH" => {
                if canvas.is_none() || frame.is_some() {
                    return Err(PictureRefusal::Malformed);
                }
                if alpha {
                    return Err(PictureRefusal::Extra);
                }
                alpha = true;
            }
            b"VP8 " | b"VP8L" => {
                if frame.is_some() {
                    return Err(PictureRefusal::Extra);
                }
                frame = Some(if kind == b"VP8 " {
                    vp8_size(chunk)?
                } else {
                    vp8l_size(chunk)?
                });
            }
            _ => return Err(PictureRefusal::Extra),
        }
        first = false;
        // Chunks are padded to an even length.
        at = end + (length & 1);
    }
    if at != total {
        return Err(PictureRefusal::Malformed);
    }
    let frame = frame.ok_or(PictureRefusal::Malformed)?;
    if announced && !profile {
        return Err(PictureRefusal::Malformed);
    }
    if canvas.is_some_and(|canvas| canvas != frame) {
        return Err(PictureRefusal::Extra);
    }
    Ok(frame)
}

/// Whether `profile` is shaped like an ICC colour profile a reader takes:
/// at least its 128-byte header, at most `PICTURE_MAX_PROFILE` bytes, its
/// own length first (big-endian) and the signature `acsp` at byte 36.
fn colour_profile(profile: &[u8]) -> bool {
    profile.len() >= 128
        && profile.len() <= PICTURE_MAX_PROFILE
        && be32(profile, 0).is_ok_and(|length| length as usize == profile.len())
        && profile.get(36..40) == Some(&b"acsp"[..])
}

/// A lossy key frame's size: the frame tag, the start code `9D 01 2A`, then
/// 14-bit width and height.
fn vp8_size(chunk: &[u8]) -> Result<(u32, u32), PictureRefusal> {
    let tag = *chunk.first().ok_or(PictureRefusal::Malformed)?;
    if tag & 0x01 != 0 || chunk.get(3..6) != Some(&[0x9D, 0x01, 0x2A][..]) {
        return Err(PictureRefusal::Malformed);
    }
    let size = chunk.get(6..10).ok_or(PictureRefusal::Malformed)?;
    let width = u16::from_le_bytes([size[0], size[1]]);
    let height = u16::from_le_bytes([size[2], size[3]]);
    Ok(((width & 0x3FFF) as u32, (height & 0x3FFF) as u32))
}

/// A lossless frame's size: the signature `2F`, then 14-bit width-1 and
/// height-1, an alpha bit and a version of 0.
fn vp8l_size(chunk: &[u8]) -> Result<(u32, u32), PictureRefusal> {
    if chunk.first() != Some(&0x2F) {
        return Err(PictureRefusal::Malformed);
    }
    let bits = le32(chunk, 1)?;
    if bits >> 29 != 0 {
        return Err(PictureRefusal::Malformed);
    }
    Ok(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
}
