//! The JPEGs of a Canon CR3 file and the orientation in its `CMT1` box.

use super::tiff::ifd0_orientation;
use super::{ByteOrder, EmbeddedJpeg, Source};
use std::io::{Read, Seek};

/// The `PRVW` box holds a 1620x1080 JPEG of about 1 MB.
const MAX_CR3_BOX_BYTES: u64 = 64 * 1024 * 1024;

/// A file of many small boxes ends the walk after this count. A CR3 file has 5 top-level boxes.
pub(super) const MAX_TOP_BOXES: usize = 1024;

/// The `PRVW` box (1620x1080) or the `THMB` box (160x120). The reader loads only the `moov` and
/// `uuid` boxes, never the sensor data in `mdat`.
pub(super) fn find_in_cr3<R: Read + Seek>(source: &mut Source<R>) -> Option<EmbeddedJpeg> {
    let mut offset = 0;
    let mut best: Option<EmbeddedJpeg> = None;
    let mut orientation = None;
    // A bad box ends the walk and keeps what it found before.
    for _ in 0..MAX_TOP_BOXES {
        let Some((size, head, tag)) = cr3_box_at(source, offset) else {
            break;
        };
        if matches!(&tag, b"moov" | b"uuid")
            && size <= MAX_CR3_BOX_BYTES
            && let Ok(body) = source.read_at(offset + head, size - head)
        {
            let body_offset = offset + head;
            for (tag, start, end) in child_boxes(&body, &[*b"PRVW", *b"THMB", *b"CMT1"]) {
                if tag == *b"CMT1" {
                    orientation = cmt1_orientation(&body[start..end]);
                    continue;
                }
                let found = cr3_jpeg_in(source, &body, body_offset, start, end);
                if let Some(found) = found
                    && best.is_none_or(|best| found.pixels() > best.pixels())
                {
                    best = Some(found);
                }
            }
        }
        offset += size;
    }
    best.map(|jpeg| EmbeddedJpeg {
        orientation: orientation.or(jpeg.orientation),
        ..jpeg
    })
}

/// The IFD0 orientation of a `CMT1` box. Only tag 0x112 counts: the Exif IFD lives in `CMT2`, so
/// a pointer to it (0x8769) in `CMT1` lies outside the box and must not fail the read.
fn cmt1_orientation(tiff: &[u8]) -> Option<u8> {
    ifd0_orientation(&mut Source::from_reader(std::io::Cursor::new(tiff)).ok()?)
}

/// The size, the header length and the tag of the box at `offset`. `None` for a box smaller
/// than its header or past the end.
fn cr3_box_at<R: Read + Seek>(source: &mut Source<R>, offset: u64) -> Option<(u64, u64, [u8; 4])> {
    let header = source.read_at(offset, 16).ok()?;
    let size = u64::from(ByteOrder::Big.u32(&header[0..4])?);
    let (size, head) = match size {
        0 => (source.len - offset, 8),
        1 => (u64::from_be_bytes(header[8..16].try_into().ok()?), 16),
        _ => (size, 8),
    };
    let tag = [header[4], header[5], header[6], header[7]];
    (size >= head && source.holds(offset, size)).then_some((size, head, tag))
}

/// The JPEG starts after a short header, within the first 64 bytes of the box body.
fn cr3_jpeg_in<R: Read + Seek>(
    source: &mut Source<R>,
    body: &[u8],
    body_offset: u64,
    start: usize,
    end: usize,
) -> Option<EmbeddedJpeg> {
    let jpeg_start = body[start..end.min(start + 64)]
        .windows(3)
        .position(|w| w == [0xFF, 0xD8, 0xFF])?;
    let file_offset = body_offset + u64::try_from(start + jpeg_start).ok()?;
    source.jpeg_at(file_offset, u64::try_from(end - start - jpeg_start).ok()?)
}

/// The bodies of the boxes with one of `tags`, found by name. The Canon `uuid` boxes have bytes
/// before their first child.
fn child_boxes(data: &[u8], tags: &[[u8; 4]]) -> Vec<([u8; 4], usize, usize)> {
    let mut found = Vec::new();
    let mut pos = 4;
    while pos + 4 <= data.len() {
        let tag = [data[pos], data[pos + 1], data[pos + 2], data[pos + 3]];
        if tags.contains(&tag)
            && let Some(size) = ByteOrder::Big.u32(&data[pos - 4..pos])
            && let Some(size) = usize::try_from(size).ok().filter(|s| *s >= 8)
            && let Some(end) = (pos - 4).checked_add(size).filter(|end| *end <= data.len())
        {
            found.push((tag, pos + 4, end));
            pos = end + 4;
            continue;
        }
        pos += 1;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::cmt1_orientation;

    /// A big-endian TIFF with IFD0 entries `(tag, kind, value)`, each with count 1.
    fn tiff(entries: &[(u16, u16, u32)]) -> Vec<u8> {
        let mut out = b"MM\0\x2a\0\0\0\x08".to_vec();
        out.extend_from_slice(&u16::try_from(entries.len()).unwrap().to_be_bytes());
        for &(tag, kind, value) in entries {
            out.extend_from_slice(&tag.to_be_bytes());
            out.extend_from_slice(&kind.to_be_bytes());
            out.extend_from_slice(&1_u32.to_be_bytes());
            let inline = if kind == 3 { value << 16 } else { value };
            out.extend_from_slice(&inline.to_be_bytes());
        }
        out.extend_from_slice(&[0; 4]);
        out
    }

    #[test]
    fn orientation_survives_an_exif_pointer_outside_the_box() {
        let cmt1 = tiff(&[(0x112, 3, 6), (0x8769, 4, 0x0010_0000)]);
        assert_eq!(cmt1_orientation(&cmt1), Some(6));
    }
}
