//! Fail-closed container-level metadata scrubber for JPEG, PNG, WebP, and GIF (`SEC-W52-M01`,
//! `MIN-W52-03`): zero pixel re-encode, positive allowlists, multi-scan JPEG + EOI truncation,
//! preserving only minimal 26-byte TIFF `0x0112` when `orient in 2..=8`.

use crate::transport::TransportError;

use super::exif_sanitize::{StrippedContainer, parse_tiff_orientation};
use super::gif_strip::{bad, req, strip_gif, u16_at, usize_at};

const PNG_SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
const ALLOW_PNG: &[&[u8]] = &[
    b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"sBIT", b"bKGD",
    b"pHYs", b"acTL", b"fcTL", b"fdAT",
];
const ALLOW_WEBP: &[&[u8; 4]] = &[b"VP8 ", b"VP8L", b"VP8X", b"ALPH", b"ANIM", b"ANMF"];

/// Fail-closed container metadata scrubber for JPEG, PNG, WebP, and GIF.
pub fn strip_container_metadata_bytes(bytes: &[u8]) -> Result<StrippedContainer, TransportError> {
    let ((bytes, orientation), mime_type, extension) = if bytes.starts_with(&[0xFF, 0xD8]) {
        (strip_jpeg(bytes)?, "image/jpeg", "jpg")
    } else if bytes.starts_with(&PNG_SIG) {
        (strip_png(bytes)?, "image/png", "png")
    } else if bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        (strip_webp(bytes)?, "image/webp", "webp")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        ((strip_gif(bytes)?, None), "image/gif", "gif")
    } else {
        return Err(bad("unsupported image container for metadata strip"));
    };
    Ok(StrippedContainer {
        bytes,
        mime_type,
        extension,
        orientation,
    })
}

fn strip_jpeg(bytes: &[u8]) -> Result<(Vec<u8>, Option<u16>), TransportError> {
    let (mut kept, mut pos, mut orient, mut saw_eoi) =
        (Vec::with_capacity(bytes.len()), 2_usize, None, false);
    while pos < bytes.len() {
        if bytes.get(pos) != Some(&0xFF) {
            return Err(bad("malformed JPEG marker stream"));
        }
        while bytes.get(pos) == Some(&0xFF) {
            pos = req(pos.checked_add(1), "jpg ovf")?;
        }
        let marker = *req(bytes.get(pos), "truncated JPEG marker")?;
        pos = req(pos.checked_add(1), "jpg ovf")?;
        match marker {
            0xD9 => {
                kept.extend_from_slice(&[0xFF, 0xD9]);
                saw_eoi = true;
                break;
            }
            0x01 | 0xD0..=0xD7 => kept.extend_from_slice(&[0xFF, marker]),
            0x00 | 0xD8 => return Err(bad("unexpected JPEG marker in stream")),
            0xDA => pos = copy_jpeg_sos_ecs(bytes, pos, &mut kept)?,
            _ => pos = filter_jpeg_seg(bytes, pos, marker, &mut orient, &mut kept)?,
        }
    }
    if !saw_eoi {
        return Err(bad("JPEG missing EOI marker"));
    }
    let preserved = orient.filter(|o| (2..=8).contains(o));
    let mut out = Vec::with_capacity(kept.len().saturating_add(40));
    out.extend_from_slice(&[0xFF, 0xD8]);
    if let Some(o) = preserved {
        out.extend_from_slice(&[0xFF, 0xE1, 0x00, 34]);
        out.extend_from_slice(b"Exif\0\0");
        out.extend_from_slice(&min_tiff_orient(o));
    }
    out.extend_from_slice(&kept);
    Ok((out, preserved))
}

fn copy_jpeg_sos_ecs(
    bytes: &[u8],
    pos: usize,
    kept: &mut Vec<u8>,
) -> Result<usize, TransportError> {
    let len = usize::from(req(
        u16_at(bytes, pos, true).filter(|&l| l >= 2),
        "sos len",
    )?);
    let end = req(pos.checked_add(len), "sos ovf")?;
    kept.extend_from_slice(&[0xFF, 0xDA]);
    kept.extend_from_slice(req(bytes.get(pos..end), "sos trunc")?);
    let (ecs_start, mut p) = (end, end);
    loop {
        let b = *req(bytes.get(p), "JPEG scan truncated before EOI")?;
        if b != 0xFF {
            p = req(p.checked_add(1), "ecs ovf")?;
            continue;
        }
        let next = *req(bytes.get(p.saturating_add(1)), "JPEG truncated after 0xFF")?;
        if next == 0x00 {
            p = req(p.checked_add(2), "ecs ovf")?;
            continue;
        }
        let ff_start = p;
        while bytes.get(p) == Some(&0xFF) {
            p = req(p.checked_add(1), "ecs ovf")?;
        }
        let m = *req(bytes.get(p), "JPEG truncated marker after scan")?;
        if m == 0x00 {
            return Err(bad("malformed 0xFF fill before 0x00 in JPEG scan"));
        }
        if (0xD0..=0xD7).contains(&m) {
            p = req(p.checked_add(1), "ecs ovf")?;
            continue;
        }
        kept.extend_from_slice(req(bytes.get(ecs_start..ff_start), "ecs slice")?);
        return Ok(ff_start);
    }
}

fn filter_jpeg_seg(
    bytes: &[u8],
    pos: usize,
    marker: u8,
    orient: &mut Option<u16>,
    kept: &mut Vec<u8>,
) -> Result<usize, TransportError> {
    let len = usize::from(req(
        u16_at(bytes, pos, true).filter(|&l| l >= 2),
        "jpg len",
    )?);
    let end = req(pos.checked_add(len), "jpg ovf")?;
    let seg = req(bytes.get(pos..end), "jpg trunc")?;
    if marker == 0xE1 {
        if orient.is_none()
            && let Some(p) = seg.get(2..).filter(|p| p.starts_with(b"Exif\0\0"))
        {
            *orient = parse_tiff_orientation(p);
        }
    } else if marker == 0xE0 {
        if seg.get(2..7) == Some(b"JFIF\0") && seg.len() >= 16 {
            kept.extend_from_slice(&[0xFF, 0xE0, 0x00, 0x10]);
            kept.extend_from_slice(req(seg.get(2..14), "jfif hdr")?);
            kept.extend_from_slice(&[0x00, 0x00]);
        }
    } else if !(0xE2..=0xEF).contains(&marker) && marker != 0xFE {
        kept.extend_from_slice(&[0xFF, marker]);
        kept.extend_from_slice(seg);
    }
    Ok(end)
}

fn strip_png(b: &[u8]) -> Result<(Vec<u8>, Option<u16>), TransportError> {
    let (mut chunks, mut pos, mut orient, mut saw_iend) = (Vec::new(), 8_usize, None, false);
    let mut idx = 0_usize;
    while pos < b.len() {
        let len = req(usize_at(b, pos, true), "png len")?;
        let end = req(
            pos.checked_add(len).and_then(|v| v.checked_add(12)),
            "png ovf",
        )?;
        let c = req(b.get(pos..end), "png trunc")?;
        let ct = req(c.get(4..8), "png type")?;
        let d_end = req(8_usize.checked_add(len), "png body ovf")?;
        let data = req(c.get(8..d_end), "png body")?;
        if idx == 0 && ct != b"IHDR" {
            return Err(bad("PNG must begin with IHDR"));
        }
        if ct == b"eXIf" && orient.is_none() {
            orient = parse_tiff_orientation(data);
        }
        if ALLOW_PNG.contains(&ct) {
            chunks.push(c);
        }
        idx = idx.saturating_add(1);
        pos = end;
        if ct == b"IEND" {
            saw_iend = true;
            break;
        }
    }
    if !saw_iend || chunks.is_empty() {
        return Err(bad("PNG missing IEND"));
    }
    let preserved = orient.filter(|o| (2..=8).contains(o));
    let mut out = PNG_SIG.to_vec();
    for (i, c) in chunks.into_iter().enumerate() {
        out.extend_from_slice(c);
        if i == 0
            && let Some(o) = preserved
        {
            out.extend_from_slice(&min_png_exif(o));
        }
    }
    Ok((out, preserved))
}

fn strip_webp(b: &[u8]) -> Result<(Vec<u8>, Option<u16>), TransportError> {
    let sz = req(usize_at(b, 4, false).filter(|&s| s >= 4), "webp sz")?;
    let riff_end = req(8_usize.checked_add(sz), "webp ovf")?;
    if riff_end > b.len() {
        return Err(bad("webp RIFF truncated"));
    }
    let (mut chunks, mut pos, mut orient, mut has_img) = (Vec::new(), 12_usize, None, false);
    while pos < riff_end {
        let h_end = req(pos.checked_add(8), "webp hdr ovf")?;
        let h = req(b.get(pos..h_end).filter(|_| h_end <= riff_end), "webp hdr")?;
        let cc: [u8; 4] = req(h.get(..4).and_then(|s| s.try_into().ok()), "webp 4cc")?;
        let clen = req(usize_at(h, 4, false), "webp len")?;
        let end = req(h_end.checked_add(clen), "webp ovf")?;
        let data = req(b.get(h_end..end).filter(|_| end <= riff_end), "webp trunc")?;
        if &cc == b"EXIF" && orient.is_none() {
            orient = parse_tiff_orientation(data);
        }
        if ALLOW_WEBP.contains(&&cc) {
            has_img |= matches!(&cc, b"VP8 " | b"VP8L" | b"ANMF");
            chunks.push((cc, data.to_vec()));
        }
        pos = req(end.checked_add(clen & 1), "webp pad ovf")?.min(riff_end);
    }
    if !has_img {
        return Err(bad("WebP missing image bitstream chunk"));
    }
    let preserved = orient.filter(|o| (2..=8).contains(o));
    for (cc, data) in &mut chunks {
        if cc == b"VP8X" {
            if data.len() != 10 {
                return Err(bad("malformed WebP VP8X chunk"));
            }
            if let Some(flags) = data.first_mut() {
                *flags = (*flags & !0x2C) | if preserved.is_some() { 0x08 } else { 0x00 };
            }
        }
    }
    if let Some(o) = preserved {
        chunks.push((*b"EXIF", min_tiff_orient(o).to_vec()));
    }
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    for (cc, data) in chunks {
        let len = req(u32::try_from(data.len()).ok(), "webp > u32")?;
        out.extend_from_slice(&cc);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&data);
        if data.len() & 1 == 1 {
            out.push(0);
        }
    }
    let riff = req(u32::try_from(out.len().saturating_sub(8)).ok(), "webp")?;
    if let Some(slot) = out.get_mut(4..8) {
        slot.copy_from_slice(&riff.to_le_bytes());
    }
    Ok((out, preserved))
}

fn min_tiff_orient(o: u16) -> [u8; 26] {
    let [hi, lo] = o.to_be_bytes();
    [
        b'M', b'M', 0, 42, 0, 0, 0, 8, 0, 1, 1, 0x12, 0, 3, 0, 0, 0, 1, hi, lo, 0, 0, 0, 0, 0, 0,
    ]
}

fn min_png_exif(o: u16) -> Vec<u8> {
    let mut b = b"eXIf".to_vec();
    b.extend_from_slice(&min_tiff_orient(o));
    let mut out = 26_u32.to_be_bytes().to_vec();
    out.extend_from_slice(&b);
    out.extend_from_slice(&crc32_ieee(&b).to_be_bytes());
    out
}

fn crc32_ieee(data: &[u8]) -> u32 {
    !data.iter().fold(u32::MAX, |mut c, &b| {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 * (c & 1));
        }
        c
    })
}
