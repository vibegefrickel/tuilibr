//! The bounded reads and the IFD walk of a TIFF container. The walk serves the ICC profile of a
//! TIFF and, with `sips`, the embedded JPEGs of the RAW files.
#![cfg_attr(
    not(all(feature = "sips", target_os = "macos")),
    expect(
        dead_code,
        reason = "only the embedded JPEG code reads the rest of each IFD"
    )
)]

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// A full-size preview of a 45 MP camera is 20 MB.
const MAX_READ_BYTES: u64 = 128 * 1024 * 1024;

/// A maker note IFD has a few hundred entries.
const MAX_IFD_ENTRIES: u16 = 1024;

/// A file with its length, for bounded reads.
pub(super) struct Source<R> {
    reader: R,
    pub(super) len: u64,
}

impl Source<File> {
    /// A file for bounded reads.
    pub(super) fn open(path: &Path) -> io::Result<Self> {
        Self::from_reader(File::open(path)?)
    }
}

impl<R: Read + Seek> Source<R> {
    /// The bytes of a reader, for example of a part of a file in memory.
    pub(super) fn from_reader(mut reader: R) -> io::Result<Self> {
        let len = reader.seek(SeekFrom::End(0))?;
        Ok(Self { reader, len })
    }

    /// True when the range lies inside the file.
    pub(super) fn holds(&self, offset: u64, length: u64) -> bool {
        offset
            .checked_add(length)
            .is_some_and(|end| end <= self.len)
    }

    /// A range outside the file is an error.
    pub(super) fn read_at(&mut self, offset: u64, length: u64) -> io::Result<Vec<u8>> {
        if !self.holds(offset, length) || length > MAX_READ_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the embedded data lies outside the file",
            ));
        }
        let count =
            usize::try_from(length).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        self.reader.seek(SeekFrom::Start(offset))?;
        let mut data = vec![0; count];
        self.reader.read_exact(&mut data)?;
        Ok(data)
    }
}

/// The byte order of a TIFF header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ByteOrder {
    Little,
    Big,
}

impl ByteOrder {
    pub(super) fn u16(self, bytes: &[u8]) -> Option<u16> {
        let pair = [*bytes.first()?, *bytes.get(1)?];
        Some(match self {
            Self::Little => u16::from_le_bytes(pair),
            Self::Big => u16::from_be_bytes(pair),
        })
    }

    pub(super) fn u32(self, bytes: &[u8]) -> Option<u32> {
        let quad = [
            *bytes.first()?,
            *bytes.get(1)?,
            *bytes.get(2)?,
            *bytes.get(3)?,
        ];
        Some(match self {
            Self::Little => u32::from_le_bytes(quad),
            Self::Big => u32::from_be_bytes(quad),
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Entry {
    tag: u16,
    pub(super) kind: u16,
    pub(super) count: u32,
    value: [u8; 4],
}

impl Entry {
    const SHORT: u16 = 3;
    pub(super) const LONG: u16 = 4;
    pub(super) const UNDEFINED: u16 = 7;
    pub(super) const IFD: u16 = 13;

    /// The value of a SHORT or LONG entry with count 1.
    pub(super) fn scalar(&self, order: ByteOrder) -> Option<u32> {
        if self.count != 1 {
            return None;
        }
        match self.kind {
            Self::SHORT => order.u16(&self.value).map(u32::from),
            Self::LONG | Self::IFD => order.u32(&self.value),
            _ => None,
        }
    }

    /// The data offset of an entry larger than its 4 value bytes.
    pub(super) fn data_offset(&self, order: ByteOrder) -> Option<u32> {
        order.u32(&self.value)
    }
}

pub(super) struct Ifd {
    entries: Vec<Entry>,
    pub(super) next: u32,
}

impl Ifd {
    pub(super) fn get(&self, tag: u16) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.tag == tag)
    }

    pub(super) fn scalar(&self, tag: u16, order: ByteOrder) -> Option<u32> {
        self.get(tag)?.scalar(order)
    }

    /// The Orientation tag (0x112), only a valid EXIF value.
    pub(super) fn orientation(&self, order: ByteOrder) -> Option<u8> {
        self.scalar(0x112, order)
            .and_then(|o| u8::try_from(o).ok())
            .filter(|o| (1..=8).contains(o))
    }
}

/// The byte order and the IFD0 offset. The magic is 42 for TIFF and DNG, `RO` and `RS` for
/// Olympus ORF and 85 for Panasonic RW2.
pub(super) fn tiff_order<R: Read + Seek>(
    source: &mut Source<R>,
    base: u64,
) -> Option<(ByteOrder, u32)> {
    let header = source.read_at(base, 8).ok()?;
    let order = match &header[0..2] {
        b"II" => ByteOrder::Little,
        b"MM" => ByteOrder::Big,
        _ => return None,
    };
    let magic = order.u16(&header[2..4])?;
    if !matches!(magic, 42 | 0x4F52 | 0x5352 | 0x55) {
        return None;
    }
    Some((order, order.u32(&header[4..8])?))
}

pub(super) fn read_ifd<R: Read + Seek>(
    source: &mut Source<R>,
    base: u64,
    offset: u32,
    order: ByteOrder,
) -> Option<Ifd> {
    let start = base.checked_add(u64::from(offset))?;
    let count = order.u16(&source.read_at(start, 2).ok()?)?;
    if count == 0 || count > MAX_IFD_ENTRIES {
        return None;
    }
    let body = source.read_at(start + 2, u64::from(count) * 12 + 4).ok()?;
    let entries = body
        .as_chunks::<12>()
        .0
        .iter()
        .take(usize::from(count))
        .filter_map(|chunk| {
            Some(Entry {
                tag: order.u16(&chunk[0..2])?,
                kind: order.u16(&chunk[2..4])?,
                count: order.u32(&chunk[4..8])?,
                value: [chunk[8], chunk[9], chunk[10], chunk[11]],
            })
        })
        .collect();
    let next = order.u32(&body[usize::from(count) * 12..])?;
    Some(Ifd { entries, next })
}
