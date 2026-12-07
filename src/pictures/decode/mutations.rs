//! The parsers of the picture headers against damaged files: each fixture with cut, flipped and
//! overwritten bytes. A parser must answer `None` or an error, never panic.
//!
//! The run is the same in each test run: the seed is fixed. `<APP>_TEST_MUTATIONS=<count>` sets
//! the count of damaged copies per fixture, for a longer run by hand.

use crate::pictures::decode::{EmbeddedThumbnail, color, decode_image_with_hint};
use crate::pictures::names::test_variable;
use crate::pictures::test_support::fixture;
use std::hint::black_box;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;

/// The damaged copies of each fixture in a plain test run.
const MUTATIONS: usize = 12;

/// A small fixed-seed generator: the test needs the same bytes in each run, not good randomness.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, limit: usize) -> usize {
        usize::try_from(self.next() % limit.max(1) as u64).unwrap_or(0)
    }
}

/// One damaged copy of `bytes`: a cut, flipped bytes, or a size field with an extreme value.
fn damaged(bytes: &[u8], random: &mut XorShift) -> Vec<u8> {
    let mut copy = bytes.to_vec();
    match random.below(4) {
        0 => copy.truncate(random.below(bytes.len())),
        1 => {
            for _ in 0..=random.below(8) {
                let at = random.below(copy.len());
                if let Some(byte) = copy.get_mut(at) {
                    *byte ^= 1 << random.below(8);
                }
            }
        }
        2 => {
            let value: [u8; 4] = match random.below(3) {
                0 => [0xFF; 4],
                1 => [0; 4],
                _ => u32::try_from(random.next() >> 32)
                    .unwrap_or(0)
                    .to_be_bytes(),
            };
            // The headers sit at the start: most damage goes there.
            let at = random.below(copy.len().min(4096));
            for (offset, byte) in value.into_iter().enumerate() {
                if let Some(slot) = copy.get_mut(at + offset) {
                    *slot = byte;
                }
            }
        }
        _ => {
            let from = random.below(copy.len());
            let length = random.below(copy.len() - from).min(1024);
            let chunk = copy.get(from..from + length).unwrap_or_default().to_vec();
            let at = random.below(copy.len());
            copy.splice(at..at, chunk);
        }
    }
    copy
}

/// The header parsers of a file with the extension of `path`. The full decode reaches the
/// parsers of the `turbo` route.
fn parse_headers(path: &Path, bytes: &[u8]) {
    black_box(crate::pictures::decode::dimensions(path));
    #[cfg(feature = "heic")]
    black_box(crate::pictures::decode::heif_boxes::HeifItems::read(path));
    #[cfg(all(feature = "sips", target_os = "macos"))]
    {
        black_box(crate::pictures::decode::embedded_jpeg::find(path));
        black_box(crate::pictures::decode::embedded_jpeg::container_orientation(path));
    }
    black_box(color::png_color(path));
    black_box(color::png_peak(path));
    black_box(color::tiff_icc_profile(path));
    black_box(color::jpeg_color(bytes));
    black_box(color::jpeg_size(bytes));
    black_box(color::exif_marks_adobe_rgb(bytes));
}

/// Each fixture, damaged `count` times, under `name` with the extension that picks the route.
/// The full decode runs for the formats that do not need sips.
fn run(count: usize) -> Vec<String> {
    let seeds: &[(&str, &[&str], bool)] = &[
        ("color/p3-icc.jpg", &["jpg"], true),
        ("color/adobe-rgb-icc.jpg", &["jpg"], true),
        ("color/p3-icc.png", &["png"], true),
        ("hdr/pq-4000.png", &["png"], true),
        ("color/p3-icc.heic", &["heic", "cr3"], true),
        ("hdr/pq-4000-thumb.heic", &["heic"], true),
        ("color/p3-nclx.avif", &["avif"], true),
        ("color/p3-icc.webp", &["webp"], true),
        ("jxl/jpeg-orientation-6.jxl", &["jxl"], true),
        ("anim.gif", &["gif"], true),
        (
            "color/p3-icc.tiff",
            &["dng", "nef", "orf", "arw", "psd"],
            false,
        ),
    ];
    let dir = tempfile::tempdir().expect("temp folder");
    let mut random = XorShift(0x9E37_79B9_7F4A_7C15);
    let mut panics = Vec::new();
    for &(name, extensions, decode) in seeds {
        let bytes = std::fs::read(fixture(name)).expect("fixture");
        for round in 0..count {
            let copy = damaged(&bytes, &mut random);
            for extension in extensions {
                let path = dir.path().join(format!("damaged.{extension}"));
                std::fs::write(&path, &copy).expect("write");
                let parsed = panic::catch_unwind(AssertUnwindSafe(|| {
                    parse_headers(&path, &copy);
                    if decode {
                        drop(decode_image_with_hint(&path, None, EmbeddedThumbnail::Deny));
                    }
                }));
                if let Err(payload) = parsed {
                    let text = payload
                        .downcast_ref::<String>()
                        .cloned()
                        .or_else(|| {
                            payload
                                .downcast_ref::<&str>()
                                .map(|text| (*text).to_owned())
                        })
                        .unwrap_or_default();
                    panics.push(format!("{name} as .{extension}, round {round}: {text}"));
                }
            }
        }
    }
    panics
}

#[test]
fn damaged_files_never_panic() {
    let count = std::env::var(test_variable("MUTATIONS"))
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(MUTATIONS);
    let panics = run(count);
    assert!(
        panics.is_empty(),
        "{} panics:\n{}",
        panics.len(),
        panics.join("\n")
    );
}
