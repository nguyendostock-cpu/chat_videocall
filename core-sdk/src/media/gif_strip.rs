//! Fail-closed GIF87a/89a block scrubber (`SEC-W52-M01`): scans blocks strictly up to the
//! first `0x3B` Trailer, drops trailing bytes, keeps only `0x2C`, `0x21 0xF9`, and
//! `NETSCAPE2.0`/`ANIMEXTS1.0` (`0x21 0xFF`), and strips `Comment` (`0x21 0xFE`),
//! `XMP DataXMP`, `Plain Text` (`0x21 0x01`), and unknown extensions.

use crate::transport::{CoreErrorCode, TransportError};

pub(super) fn strip_gif(bytes: &[u8]) -> Result<Vec<u8>, TransportError> {
    let packed = *req(bytes.get(..13).and_then(|h| h.get(10)), "gif header trunc")?;
    let mut pos = 13_usize;
    if packed & 0x80 != 0 {
        let gct = 3_usize << (usize::from(packed & 0x07) + 1);
        pos = req(pos.checked_add(gct), "gif gct ovf")?;
    }
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(req(bytes.get(..pos), "gif gct trunc")?);
    let mut saw_trailer = false;

    while let Some(&intro) = bytes.get(pos) {
        match intro {
            0x3B => {
                out.push(0x3B);
                saw_trailer = true;
                break;
            }
            0x2C => pos = copy_image_block(bytes, pos, &mut out)?,
            0x21 => pos = filter_extension_block(bytes, pos, &mut out)?,
            _ => return Err(bad("malformed GIF block introducer")),
        }
    }
    if !saw_trailer {
        return Err(bad("GIF missing trailer 0x3B"));
    }
    Ok(out)
}

fn copy_image_block(bytes: &[u8], pos: usize, out: &mut Vec<u8>) -> Result<usize, TransportError> {
    let desc_end = req(pos.checked_add(10), "gif desc ovf")?;
    let lct = *req(
        bytes.get(pos..desc_end).and_then(|d| d.get(9)),
        "gif desc trunc",
    )?;
    let mut p = desc_end;
    if lct & 0x80 != 0 {
        let lct_sz = 3_usize << (usize::from(lct & 0x07) + 1);
        p = req(p.checked_add(lct_sz), "gif lct ovf")?;
    }
    let _min = *req(bytes.get(p), "gif lzw min code trunc")?;
    let end = skip_sub_blocks(bytes, req(p.checked_add(1), "gif lzw ovf")?)?;
    out.extend_from_slice(req(bytes.get(pos..end), "gif img slice")?);
    Ok(end)
}

fn filter_extension_block(
    bytes: &[u8],
    pos: usize,
    out: &mut Vec<u8>,
) -> Result<usize, TransportError> {
    let label = *req(bytes.get(pos.saturating_add(1)), "gif ext label")?;
    let body = req(pos.checked_add(2), "gif ext ovf")?;
    let end = skip_sub_blocks(bytes, body)?;
    let keep = label == 0xF9
        || (label == 0xFF
            && bytes.get(body) == Some(&11)
            && matches!(
                bytes.get(body.saturating_add(1)..body.saturating_add(12)),
                Some(b"NETSCAPE2.0" | b"ANIMEXTS1.0")
            ));
    if keep {
        out.extend_from_slice(req(bytes.get(pos..end), "gif ext slice")?);
    }
    Ok(end)
}

fn skip_sub_blocks(bytes: &[u8], mut pos: usize) -> Result<usize, TransportError> {
    loop {
        let sz = usize::from(*req(bytes.get(pos), "gif sub-block trunc")?);
        pos = req(pos.checked_add(1), "gif sub ovf")?;
        if sz == 0 {
            return Ok(pos);
        }
        pos = req(pos.checked_add(sz), "gif sub ovf")?;
        if pos > bytes.len() {
            return Err(bad("gif sub-block exceeds input"));
        }
    }
}

pub(super) fn u16_at(d: &[u8], o: usize, be: bool) -> Option<u16> {
    let v = u16::from_be_bytes(d.get(o..o.checked_add(2)?)?.try_into().ok()?);
    Some(if be { v } else { v.swap_bytes() })
}

pub(super) fn u32_at(d: &[u8], o: usize, be: bool) -> Option<u32> {
    let v = u32::from_be_bytes(d.get(o..o.checked_add(4)?)?.try_into().ok()?);
    Some(if be { v } else { v.swap_bytes() })
}

pub(super) fn usize_at(d: &[u8], o: usize, be: bool) -> Option<usize> {
    usize::try_from(u32_at(d, o, be)?).ok()
}

pub(super) fn req<T>(v: Option<T>, msg: &str) -> Result<T, TransportError> {
    v.ok_or_else(|| bad(msg))
}

pub(super) fn bad(msg: &str) -> TransportError {
    TransportError::new(CoreErrorCode::InvalidInput, msg)
}
