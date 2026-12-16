//! Camera RAW, Photoshop, PDF, SVG and the other `ImageIO` formats through macOS `/usr/bin/sips`.
//!
//! sips writes an uncompressed TIFF into a temp file, and the `image` crate reads it. The TIFF
//! carries the EXIF orientation as its Orientation tag. `sips -Z` enlarges a small image too, so
//! the route reads the size first. The embedded JPEG of a RAW file corrects a develop that sips
//! does not turn or develops black.

use crate::pictures::decode::embedded_jpeg::{self, EmbeddedJpeg};
use crate::pictures::decode::extensions::{self, argument_path};
use crate::pictures::decode::raster::{add_file_color, decode_oriented, turn_fits, turns_quarter};
use crate::pictures::decode::{Decoded, MAX_PIXEL_BYTES};
use crate::pictures::names::{app_name, remove_stale_files};
use crate::pictures::resize::{scaled_down_size, scaled_up_to};
use crate::programs::output_within;
use image::metadata::Orientation;
use image::{DynamicImage, GenericImageView, GrayImage, ImageFormat, ImageReader, Luma, Rgba};
use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Once;
use std::time::Duration;

const SIPS: &str = "/usr/bin/sips";

/// A sips run that takes longer hangs, and the decode kills it.
const SIPS_TIMEOUT: Duration = Duration::from_secs(10);

/// A temp TIFF of a run that ended during a decode is older than this. The age is far above
/// `SIPS_TIMEOUT`, so the TIFF of a decode in another process stays.
const STALE_TIFF_AGE: Duration = Duration::from_secs(600);

/// sips draws the vector formats sharp at each size.
const VECTOR_EXTENSIONS: &[&str] = &["pdf", "svg"];

/// sips writes a vector image at 72 dpi by default: a letter page is only 612x792 px.
const VECTOR_ZOOM_SIDE: u32 = 4096;

/// The side of the gray pictures that decide a flip. 32x32 keeps the compare below 1 ms.
const COMPARE_SIDE: u32 = 32;

/// The samples per row and column of one gray cell.
const COMPARE_SAMPLES: u32 = 4;

/// The oriented candidate must come closer to the preview by this many gray levels (mean over
/// the picture). The tone of a develop differs from the preview in both candidates alike, so a
/// symmetric or flat picture gives a gap near 0 and keeps the develop as it is.
const FLIP_MARGIN: f32 = 2.0;

/// A covering embedded JPEG wins over sips.
///
/// The zoom has no target and gets the full image from sips, which the embedded JPEG corrects.
/// When sips fails, as for a camera that macOS does not know yet, the embedded JPEG shows at its
/// own size.
pub fn decode_with_preview(path: &Path, target: Option<(u32, u32)>) -> io::Result<Decoded> {
    let jpeg = embedded_jpeg::find(path);
    if let Some(image) = jpeg
        .as_ref()
        .zip(target)
        .and_then(|(jpeg, box_px)| embedded_jpeg::decode_covering(path, jpeg, box_px))
    {
        return Ok(image);
    }
    let developed = match (decode(path, target), &jpeg) {
        (Ok(developed), _) => developed,
        // The sips error stays: it says why the full image is missing.
        (Err(error), Some(jpeg)) => {
            return embedded_jpeg::decode(path, jpeg, target).or(Err(error));
        }
        (Err(error), None) => return Err(error),
    };
    Ok(match jpeg {
        Some(jpeg) => corrected(path, developed, &jpeg, target),
        None => developed,
    })
}

/// The embedded JPEG knows the orientation and shows a picture where sips develops black.
fn corrected(
    path: &Path,
    developed: Decoded,
    jpeg: &EmbeddedJpeg,
    target: Option<(u32, u32)>,
) -> Decoded {
    // A black PSD canvas is the real image. Only a RAW develop comes out black by mistake.
    if !extensions::has_extension(path, &["psd"]) && is_all_black(&developed.image) {
        // sips develops some RW2 files black, and a smaller picture beats a black one.
        return embedded_jpeg::decode(path, jpeg, target).unwrap_or(developed);
    }
    turned_like(path, developed, jpeg, target)
}

/// sips ignores the orientation of RAF and ARW files. A result with the turned aspect stays,
/// because sips turned it already. The aspect cannot show a flip or a square turn: the pixel
/// compare decides there.
fn turned_like(
    path: &Path,
    mut developed: Decoded,
    jpeg: &EmbeddedJpeg,
    target: Option<(u32, u32)>,
) -> Decoded {
    let size = (developed.image.width(), developed.image.height());
    let Some((exif, orientation)) = jpeg
        .orientation
        .and_then(|exif| Some((exif, Orientation::from_exif(exif)?)))
    else {
        return developed;
    };
    let turns = preview_turns(size, jpeg)
        || (extensions::has_extension(path, &["raf", "arw"])
            && aspect_is_blind(size, (jpeg.width, jpeg.height), exif)
            && flip_gap(path, &developed.image, jpeg, orientation)
                .is_some_and(|gap| gap > FLIP_MARGIN));
    if !turns {
        return developed;
    }
    // A quarter turn builds a second buffer. Above the limit, the upright embedded JPEG shows.
    if turns_quarter(orientation) && !turn_fits(&developed.image, target) {
        return embedded_jpeg::decode(path, jpeg, target).unwrap_or(developed);
    }
    developed.image.apply_orientation(orientation);
    developed
}

/// True when the aspect cannot tell whether sips applied the orientation.
fn aspect_is_blind(developed: (u32, u32), stored: (u32, u32), orientation: u8) -> bool {
    let square = |(width, height): (u32, u32)| width == height;
    (2..=4).contains(&orientation)
        || ((5..=8).contains(&orientation) && (square(developed) || square(stored)))
}

/// How much closer the oriented develop is to the small reference picture than the develop as
/// it is, in mean gray levels. `None` when the file has no usable reference.
fn flip_gap(
    path: &Path,
    developed: &DynamicImage,
    jpeg: &EmbeddedJpeg,
    orientation: Orientation,
) -> Option<f32> {
    let reference = embedded_jpeg::decode_reference(path, jpeg, (COMPARE_SIDE, COMPARE_SIDE))?;
    let reference = gray_thumbnail(&reference.image);
    let unoriented = gray_thumbnail(developed);
    let mut oriented = DynamicImage::ImageLuma8(unoriented.clone());
    oriented.apply_orientation(orientation);
    let oriented = oriented.into_luma8();
    Some(mean_difference(&unoriented, &reference) - mean_difference(&oriented, &reference))
}

/// A gray picture of `COMPARE_SIDE` squared pixels. It averages a grid of samples per cell
/// instead of a resize, because a resize of 40 MP reads every pixel.
fn gray_thumbnail(image: &DynamicImage) -> GrayImage {
    let at = |index, length| sample_position(index, COMPARE_SIDE * COMPARE_SAMPLES, length);
    GrayImage::from_fn(COMPARE_SIDE, COMPARE_SIDE, |cell_x, cell_y| {
        let mut sum = 0_u32;
        for sample_y in 0..COMPARE_SAMPLES {
            for sample_x in 0..COMPARE_SAMPLES {
                let x = at(cell_x * COMPARE_SAMPLES + sample_x, image.width());
                let y = at(cell_y * COMPARE_SAMPLES + sample_y, image.height());
                let [red, green, blue, _] = image.get_pixel(x, y).0;
                sum +=
                    (299 * u32::from(red) + 587 * u32::from(green) + 114 * u32::from(blue)) / 1000;
            }
        }
        Luma([u8::try_from(sum / (COMPARE_SAMPLES * COMPARE_SAMPLES)).unwrap_or(u8::MAX)])
    })
}

/// The center of sample `index` of `samples` along a side of `length` pixels. The math is in
/// `u64`, so a side above 16.8 M pixels does not overflow.
fn sample_position(index: u32, samples: u32, length: u32) -> u32 {
    let position = (u64::from(index) * 2 + 1) * u64::from(length) / (u64::from(samples) * 2);
    u32::try_from(position).unwrap_or(u32::MAX)
}

/// The mean absolute difference of two gray pictures of the same size, in gray levels.
fn mean_difference(left: &GrayImage, right: &GrayImage) -> f32 {
    let total: u64 = left
        .as_raw()
        .iter()
        .zip(right.as_raw())
        .map(|(&a, &b)| u64::from(a.abs_diff(b)))
        .sum();
    total as f32 / left.as_raw().len() as f32
}

/// True when `orientation` turns by 90 or 270 degrees and `developed` keeps the aspect of the
/// stored preview. A square size tells nothing about the turn.
fn misses_turn(developed: (u32, u32), stored: (u32, u32), orientation: u8) -> bool {
    let landscape = |(width, height): (u32, u32)| (width != height).then_some(width > height);
    (5..=8).contains(&orientation)
        && landscape(developed).is_some_and(|wide| landscape(stored) == Some(wide))
}

/// True when every color sample is 0. The alpha samples do not count.
fn is_all_black(image: &DynamicImage) -> bool {
    let color = image.color();
    let pixel = usize::from(color.bytes_per_pixel());
    let channels = usize::from(color.channel_count());
    let samples = if color.has_alpha() {
        pixel - pixel / channels
    } else {
        pixel
    };
    image
        .as_bytes()
        .chunks_exact(pixel)
        .all(|bytes| bytes.iter().take(samples).all(|&byte| byte == 0))
}

/// `target` is the grid or fullscreen box, and sips writes a copy that covers it. The zoom has
/// no target and gets the full image.
pub fn decode(path: &Path, target: Option<(u32, u32)>) -> io::Result<Decoded> {
    static SWEEP: Once = Once::new();
    let path = &argument_path(path);
    let max_side = requested_side(path, target)?.map(|side| side.to_string());
    let prefix = format!("{}-sips-", app_name());
    SWEEP.call_once(|| {
        remove_stale_files(&std::env::temp_dir(), &prefix, ".tiff", STALE_TIFF_AGE);
    });
    let tiff = tempfile::Builder::new()
        .prefix(&prefix)
        .suffix(".tiff")
        .tempfile()?;
    let mut args = vec![OsStr::new("-s"), OsStr::new("format"), OsStr::new("tiff")];
    if let Some(side) = &max_side {
        args.extend([OsStr::new("-Z"), OsStr::new(side)]);
    }
    args.extend([
        path.as_os_str(),
        OsStr::new("--out"),
        tiff.path().as_os_str(),
    ]);
    run(&args)?;
    let reader = ImageReader::open(tiff.path())?.with_guessed_format()?;
    let mut decoded = decode_oriented(reader, None, None, target)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    add_file_color(&mut decoded, tiff.path(), Some(ImageFormat::Tiff));
    if extensions::has_extension(path, &["pdf"]) {
        decoded.image = on_white(&decoded.image);
    }
    Ok(decoded)
}

/// `None` for the full image. The zoom (no target) asks for the size, so that the TIFF of sips
/// stays within `MAX_PIXEL_BYTES`.
fn requested_side(path: &Path, target: Option<(u32, u32)>) -> io::Result<Option<u32>> {
    let vector = extensions::has_extension(path, VECTOR_EXTENSIONS);
    let stored = match stored_size(path) {
        Ok(stored) => stored,
        // A raster zoom without a size runs as before: sips then reports its own error. A sips
        // that hangs on the size hangs on the decode too, so a time out stops here.
        Err(error) if target.is_none() && !vector && error.kind() != io::ErrorKind::TimedOut => {
            return Ok(None);
        }
        Err(error) => return Err(error),
    };
    Ok(match (target, vector) {
        (Some(target), false) => covering_side(stored, target),
        (Some(target), true) => {
            // The longest side that fills `target`, larger or smaller than the vector image.
            let (w, h) = scaled_up_to(stored, target);
            Some(w.max(h))
        }
        (None, true) => Some(capped_side(
            stored,
            stored.0.max(stored.1).max(VECTOR_ZOOM_SIDE),
        )),
        (None, false) => {
            let longest = stored.0.max(stored.1);
            let side = capped_side(stored, longest);
            (side < longest).then_some(side)
        }
    })
}

/// The longest side `side` of the output, lowered so that the peak of the decode of the whole
/// picture (the `stored` aspect) stays within `MAX_PIXEL_BYTES`. sips keeps the bit depth of the
/// source. The count is 12 bytes per pixel: the peak of a 16-bit RGBA TIFF, and of a 16-bit RGB
/// TIFF with a quarter turn, under `raster::peak_bytes`.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the floor of a positive value below `side` fits in `u32`"
)]
fn capped_side(stored: (u32, u32), side: u32) -> u32 {
    let longest = f64::from(stored.0.max(stored.1).max(1));
    let scale = f64::from(side) / longest;
    let bytes = f64::from(stored.0) * f64::from(stored.1) * 12.0 * scale * scale;
    let cap = MAX_PIXEL_BYTES as f64;
    if bytes <= cap {
        return side;
    }
    // Round down: a rounded-up side can end above the cap.
    let lowered = f64::from(side) * (cap / bytes).sqrt();
    (lowered.floor() as u32).max(1)
}

/// The route does not know the EXIF orientation. The side covers the stored and the turned
/// size. `None` when the full image is not larger than that side.
fn covering_side(stored: (u32, u32), target: (u32, u32)) -> Option<u32> {
    let longest = |(w, h): (u32, u32)| w.max(h);
    let fitted =
        |size: (u32, u32)| scaled_down_size(size, target).map_or_else(|| longest(size), longest);
    let side = fitted(stored).max(fitted((stored.1, stored.0)));
    (side < longest(stored)).then_some(side)
}

/// Black text on a transparent page needs white paper on a dark terminal.
fn on_white(image: &DynamicImage) -> DynamicImage {
    let mut page = image.to_rgba8();
    for Rgba([r, g, b, a]) in page.pixels_mut() {
        let alpha = u16::from(*a);
        let blend = |c: u8| {
            u8::try_from((u16::from(c) * alpha + 255 * (255 - alpha) + 127) / 255)
                .unwrap_or(u8::MAX)
        };
        (*r, *g, *b, *a) = (blend(*r), blend(*g), blend(*b), 255);
    }
    DynamicImage::ImageRgba8(page)
}

/// The stored size that sips reports, before the orientation. `None` when sips fails.
pub fn dimensions(path: &Path) -> Option<(u32, u32)> {
    stored_size(&argument_path(path)).ok()
}

/// The size of the fullscreen view. sips reports the stored size, before the orientation.
pub fn shown_dimensions(path: &Path) -> Option<(u32, u32)> {
    let size = dimensions(path)?;
    let turns = match embedded_jpeg::find(path) {
        Some(jpeg) => preview_turns(size, &jpeg),
        // sips turns the develop of an ORF by its IFD0 orientation.
        None => embedded_jpeg::container_orientation(path).is_some_and(|o| (5..=8).contains(&o)),
    };
    Some(if turns { (size.1, size.0) } else { size })
}

/// The size of a Panasonic RW2: the sensor borders of IFD0 (tags 4 to 7: top, left, bottom and
/// right). `None` for another file.
fn rw2_size(path: &Path) -> Option<(u32, u32)> {
    use crate::pictures::decode::tiff_ifd::{Source, read_ifd, tiff_order};
    if !extensions::has_extension(path, &["rw2"]) {
        return None;
    }
    let mut source = Source::open(path).ok()?;
    let (order, offset) = tiff_order(&mut source, 0)?;
    let ifd = read_ifd(&mut source, 0, offset, order)?;
    let border = |tag| ifd.scalar(tag, order);
    let width = border(7)?.checked_sub(border(5)?)?;
    let height = border(6)?.checked_sub(border(4)?)?;
    (width > 0 && height > 0).then_some((width, height))
}

/// True when sips missed the quarter turn that the embedded JPEG knows.
fn preview_turns(size: (u32, u32), jpeg: &EmbeddedJpeg) -> bool {
    jpeg.orientation
        .is_some_and(|orientation| misses_turn(size, (jpeg.width, jpeg.height), orientation))
}

/// The stored pixel size, before the EXIF orientation. A Panasonic RW2 gives it from its header:
/// sips reads no size of some RW2 files, after a wait of 5 s.
fn stored_size(path: &Path) -> io::Result<(u32, u32)> {
    if let Some(size) = rw2_size(path) {
        return Ok(size);
    }
    let args = [
        OsStr::new("-g"),
        OsStr::new("pixelWidth"),
        OsStr::new("-g"),
        OsStr::new("pixelHeight"),
        path.as_os_str(),
    ];
    let output = run(&args)?;
    parse_size(&String::from_utf8_lossy(&output.stdout)).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("sips reads no image size: {}", path.display()),
        )
    })
}

/// A PDF and an SVG have sizes in points with decimals (`pixelWidth: 612.000`). They round up.
/// sips writes `<nil>` for a file that it cannot read.
fn parse_size(stdout: &str) -> Option<(u32, u32)> {
    let value = |key: &str| {
        stdout.lines().find_map(|line| {
            let (name, value) = line.trim().split_once(':')?;
            (name == key).then(|| pixels(value.trim()))?
        })
    };
    Some((value("pixelWidth")?, value("pixelHeight")?))
}

/// `None` for `<nil>`, zero, a negative or a huge value.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the condition keeps the value in 1..=u32::MAX"
)]
fn pixels(value: &str) -> Option<u32> {
    let value = value.parse::<f64>().ok()?.ceil();
    (value >= 1.0 && value <= f64::from(u32::MAX)).then_some(value as u32)
}

/// A failure returns the exit status and stderr.
fn run(args: &[&OsStr]) -> io::Result<Output> {
    run_with_limit(Path::new(SIPS), args, SIPS_TIMEOUT)
}

/// sips can hang on a file that it cannot read, so `program` gets `limit`, and then a kill.
fn run_with_limit(program: &Path, args: &[&OsStr], limit: Duration) -> io::Result<Output> {
    let mut command = Command::new(program);
    command.args(args);
    let output = output_within(command, limit)?;
    if output.status.success() {
        return Ok(output);
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("sips failed ({}): {}", output.status, stderr.trim()),
    ))
}

#[cfg(test)]
mod tests;
