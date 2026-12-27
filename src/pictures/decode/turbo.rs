//! The libjpeg-turbo decode with its DCT scaling.

use crate::pictures::decode::color::{jpeg_coefficient_bytes, jpeg_color, jpeg_multi_scan};
use crate::pictures::decode::extensions;
use crate::pictures::decode::raster::{peak_bytes, turns_quarter};
use crate::pictures::decode::{Decoded, MAX_PIXEL_BYTES, reserve_pixels};
use crate::pictures::resize::{rgb_resize_is_fastest, scaled_down_size};
use image::metadata::Orientation;
use image::{DynamicImage, RgbImage, RgbaImage};
use std::io;
use std::path::Path;

pub(super) fn is_jpeg(path: &Path) -> bool {
    extensions::has_extension(path, extensions::JPEG_EXTENSIONS)
}

/// A side that libjpeg-turbo reports as `u32`. A JPEG side is at most 65535, so the cap never
/// applies.
fn side_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// The scales with SIMD code in libjpeg-turbo (NEON IDCTs of 8x8, 4x4 and 2x2). The other scales
/// run in plain C: 5/8 to 7/8 take 1.1 to 1.6 times the full decode (12 MP, Apple Silicon), and
/// 3/8 is slower than 1/2 (measured 2026-11-03).
const FAST_SCALES: [(usize, usize); 4] = [(1, 8), (2, 8), (4, 8), (8, 8)];

/// The smallest fast DCT scale whose decode covers the fit of the image into the box. The fit
/// keeps the aspect, so only the fit size counts, not the whole box. The decode is never smaller
/// than the fit, so no upscale follows.
fn pick_scaling_factor(
    orig_w: usize,
    orig_h: usize,
    target_w: u32,
    target_h: u32,
) -> turbojpeg::ScalingFactor {
    let Some((fit_w, fit_h)) =
        scaled_down_size((side_u32(orig_w), side_u32(orig_h)), (target_w, target_h))
    else {
        return turbojpeg::ScalingFactor::ONE;
    };
    FAST_SCALES
        .iter()
        .map(|&(num, denom)| turbojpeg::ScalingFactor::new(num, denom))
        .find(|factor| {
            factor.scale(orig_w) >= fit_w as usize && factor.scale(orig_h) >= fit_h as usize
        })
        .unwrap_or(turbojpeg::ScalingFactor::ONE)
}

/// A file above the cap has the kind `QuotaExceeded`, so the raster route skips the `image`
/// fallback: that fallback reads the whole file.
pub(super) fn decode_jpeg_turbo(path: &Path, target: Option<(u32, u32)>) -> io::Result<Decoded> {
    if std::fs::metadata(path)?.len() > MAX_PIXEL_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::QuotaExceeded,
            "the JPEG file is larger than 512 MB",
        ));
    }
    let data = std::fs::read(path)?;
    decode_jpeg_turbo_bytes(&data, target, None)
}

/// `container_orientation` (of a RAW file) wins over the EXIF of the JPEG.
pub(super) fn decode_jpeg_turbo_bytes(
    data: &[u8],
    target: Option<(u32, u32)>,
    container_orientation: Option<u8>,
) -> io::Result<Decoded> {
    let mut decompressor = turbojpeg::Decompressor::new()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;

    let header = decompressor
        .read_header(data)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let coefficients = reserve_multi_scan(&mut decompressor, &header, data)?;

    // libjpeg-turbo ignores the EXIF orientation.
    let orientation = container_orientation
        .or_else(|| crate::pictures::decode::raster::orientation_from_bytes(data))
        .and_then(Orientation::from_exif);
    let target = target.map(|box_px| turned_target(box_px, orientation));
    let scaling = match target {
        Some((tw, th)) if tw > 0 && th > 0 && !header.is_lossless => {
            pick_scaling_factor(header.width, header.height, tw, th)
        }
        _ => turbojpeg::ScalingFactor::ONE,
    };

    if scaling != turbojpeg::ScalingFactor::ONE {
        decompressor
            .set_scaling_factor(scaling)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    }

    // libjpeg-turbo writes RGB and RGBA at the same speed, so the resize picks the layout. RGB is
    // faster without a resize or for a downscale to 1/2 or less. Else RGBA without the alpha
    // multiply is faster.
    let scaled = header.scaled(scaling);
    let size = (side_u32(scaled.width), side_u32(scaled.height));
    let rgb =
        target.is_some_and(|box_px| rgb_resize_is_fastest(size, scaled_down_size(size, box_px)));
    let turned = orientation.is_some_and(turns_quarter);
    let mut img = decompress(&mut decompressor, data, scaled, rgb, turned, coefficients)?;
    if let Some(orientation) = orientation {
        img.apply_orientation(orientation);
    }
    Ok(Decoded {
        image: img,
        color: jpeg_color(data),
        opaque: true,
        peak: None,
    })
}

fn decompress(
    decompressor: &mut turbojpeg::Decompressor,
    data: &[u8],
    scaled: turbojpeg::DecompressHeader,
    rgb: bool,
    turned: bool,
    coefficients: u64,
) -> io::Result<DynamicImage> {
    let format = if rgb {
        turbojpeg::PixelFormat::RGB
    } else {
        turbojpeg::PixelFormat::RGBA
    };
    let pitch = scaled.width * format.size();
    let bytes = scaled.height.saturating_mul(pitch);
    // The header sets the size: a small file can claim 65500 x 65500 pixels. The fit for the
    // screen takes the RGB or RGBA buffer as it is. libjpeg-turbo holds the `coefficients` of a
    // multi-scan JPEG while it writes this buffer.
    let decoded = u64::try_from(bytes).unwrap_or(u64::MAX);
    reserve_pixels(peak_bytes(decoded, None, turned).saturating_add(coefficients)).map_err(
        |e| {
            if coefficients > 0 {
                io::Error::new(io::ErrorKind::QuotaExceeded, e)
            } else {
                e
            }
        },
    )?;
    let mut image = turbojpeg::Image {
        pixels: vec![0u8; bytes],
        width: scaled.width,
        pitch,
        height: scaled.height,
        format,
    };
    decompressor
        .decompress(data, image.as_deref_mut())
        .map_err(|e| decompress_error(&e))?;
    let (w, h) = (side_u32(image.width), side_u32(image.height));
    let image = if rgb {
        RgbImage::from_raw(w, h, image.pixels).map(DynamicImage::ImageRgb8)
    } else {
        RgbaImage::from_raw(w, h, image.pixels).map(DynamicImage::ImageRgba8)
    };
    image.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid image dimensions"))
}

/// The scan limit of a multi-scan JPEG. An encoder writes about 10 scans. A crafted file with
/// thousands of tiny scans keeps libjpeg-turbo busy for minutes.
const MAX_SCANS: u32 = 500;

/// Refuse a multi-scan JPEG (progressive, or with a first scan that lists fewer components than
/// the frame) before libjpeg-turbo allocates its DCT coefficients. libjpeg-turbo holds them for
/// the whole image at the sampled size of each component, at any DCT scale. The refusal has the
/// kind `QuotaExceeded`, and the raster route then skips the `image` fallback: that fallback
/// decodes at full size, without these caps. The result is the coefficient bytes, 0 for one
/// interleaved scan.
fn reserve_multi_scan(
    decompressor: &mut turbojpeg::Decompressor,
    header: &turbojpeg::DecompressHeader,
    data: &[u8],
) -> io::Result<u64> {
    let Some(bytes) = multi_scan_bytes(header, data) else {
        return Ok(0);
    };
    reserve_pixels(bytes).map_err(|e| io::Error::new(io::ErrorKind::QuotaExceeded, e))?;
    decompressor
        .set_scan_limit(MAX_SCANS)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(bytes)
}

/// The coefficient bytes of a multi-scan JPEG. `None` for one interleaved scan, which needs no
/// coefficients of the whole image. When the SOF walk fails, the estimate takes 2 bytes per
/// sample of each component at full size.
fn multi_scan_bytes(header: &turbojpeg::DecompressHeader, data: &[u8]) -> Option<u64> {
    if !header.is_progressive && !jpeg_multi_scan(data) {
        return None;
    }
    Some(jpeg_coefficient_bytes(data).unwrap_or_else(|| {
        let components: u64 = match header.colorspace {
            turbojpeg::Colorspace::Gray => 1,
            turbojpeg::Colorspace::CMYK | turbojpeg::Colorspace::YCCK => 4,
            _ => 3,
        };
        let samples = u64::try_from(header.width.saturating_mul(header.height)).unwrap_or(u64::MAX);
        samples.saturating_mul(components).saturating_mul(2)
    }))
}

/// The scan limit refusal has the kind `QuotaExceeded`, as the coefficient refusal has. The other
/// errors have the kind `InvalidData`.
fn decompress_error(error: &turbojpeg::Error) -> io::Error {
    let text = error.to_string();
    // shortcut: libjpeg-turbo names the scan limit only in its text ("... has more than 500
    // scans"). Use an error code when turbojpeg gives one.
    let kind = if text.contains("more than") && text.contains("scans") {
        io::ErrorKind::QuotaExceeded
    } else {
        io::ErrorKind::InvalidData
    };
    io::Error::new(kind, text)
}

/// A quarter turn swaps the box sides. The DCT scaling keeps enough pixels for the turned
/// picture.
const fn turned_target(target: (u32, u32), orientation: Option<Orientation>) -> (u32, u32) {
    match orientation {
        Some(orientation) if turns_quarter(orientation) => (target.1, target.0),
        _ => target,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG with zeros after it: the file is above the cap, and the data is a valid image.
    fn oversized_jpeg(dir: &Path) -> std::path::PathBuf {
        let path = dir.join("x.jpg");
        RgbImage::new(8, 8).save(&path).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(MAX_PIXEL_BYTES + 1).unwrap();
        path
    }

    #[test]
    fn a_file_above_the_cap_is_refused_before_the_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = oversized_jpeg(dir.path());
        let error = decode_jpeg_turbo(&path, None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::QuotaExceeded);
        assert!(error.to_string().contains("512 MB"), "{error}");
    }

    #[test]
    fn the_image_route_skips_the_file_after_the_refusal() {
        let dir = tempfile::tempdir().unwrap();
        let path = oversized_jpeg(dir.path());
        let error = crate::pictures::decode::raster::decode_raster(&path, None).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::QuotaExceeded);
        assert!(error.to_string().contains("512 MB"), "{error}");
    }

    /// A JPEG of 16 x 16 pixels whose SOF marker claims `side` x `side`.
    fn jpeg_claiming(side: u16, progressive: bool) -> Vec<u8> {
        jpeg_claiming_sampled((side, side), turbojpeg::Subsamp::None, progressive)
    }

    /// A JPEG of 16 x 16 pixels with the chroma sampling `subsamp`, whose SOF marker claims
    /// `width` x `height`.
    fn jpeg_claiming_sampled(
        (width, height): (u16, u16),
        subsamp: turbojpeg::Subsamp,
        progressive: bool,
    ) -> Vec<u8> {
        let pixels = vec![128u8; 16 * 16 * 3];
        let image = turbojpeg::Image {
            pixels: pixels.as_slice(),
            width: 16,
            pitch: 16 * 3,
            height: 16,
            format: turbojpeg::PixelFormat::RGB,
        };
        let mut compressor = turbojpeg::Compressor::new().unwrap();
        compressor.set_progressive(progressive).unwrap();
        compressor.set_subsamp(subsamp).unwrap();
        let mut data = compressor.compress_to_vec(image).unwrap();
        // SOF: FF C0 or FF C2, the length (2), the precision (1), the height (2), the width (2).
        let marker = if progressive { 0xC2 } else { 0xC0 };
        let sof = data
            .windows(2)
            .position(|pair| pair == [0xFF, marker])
            .unwrap();
        let ([h_high, h_low], [w_high, w_low]) = (height.to_be_bytes(), width.to_be_bytes());
        data[sof + 5..sof + 9].copy_from_slice(&[h_high, h_low, w_high, w_low]);
        data
    }

    /// The first SOS lists only the first component, so the scans do not interleave.
    fn one_component_first_scan(mut data: Vec<u8>) -> Vec<u8> {
        let sos = data
            .windows(2)
            .position(|pair| pair == [0xFF, 0xDA])
            .unwrap();
        let length = usize::from(u16::from_be_bytes([data[sos + 2], data[sos + 3]]));
        let (component, tables) = (data[sos + 5], data[sos + 6]);
        let scan = [0xFF, 0xDA, 0, 8, 1, component, tables, 0, 63, 0];
        data.splice(sos..sos + 2 + length, scan);
        data
    }

    fn error_kind(result: io::Result<Decoded>) -> Option<io::ErrorKind> {
        result.err().map(|error| error.kind())
    }

    #[test]
    fn a_progressive_jpeg_reserves_its_coefficients_at_full_size() {
        // The 1/8 scale gives 2500 x 2500 pixels (19 MB), but the coefficients take 2.4 GB.
        let data = jpeg_claiming(20_000, true);
        let header = turbojpeg::Decompressor::new()
            .unwrap()
            .read_header(&data)
            .unwrap();
        assert!(header.is_progressive);
        assert_eq!((header.width, header.height), (20_000, 20_000));
        let Err(error) = decode_jpeg_turbo_bytes(&data, Some((64, 64)), None) else {
            panic!("the decode of 20000 x 20000 coefficients passed");
        };
        assert_eq!(error.kind(), io::ErrorKind::QuotaExceeded);
        assert_eq!(
            error.to_string(),
            reserve_pixels(u64::MAX).unwrap_err().to_string()
        );
    }

    #[test]
    fn a_subsampled_progressive_jpeg_reserves_its_sampled_coefficients() {
        // 13000 x 7000 at 4:2:0: luma 1626 x 876 blocks, each chroma 813 x 438 blocks, 128 bytes
        // per block. The full-size estimate of 546 MB is above the cap.
        let data = jpeg_claiming_sampled((13_000, 7_000), turbojpeg::Subsamp::Sub2x2, true);
        let header = turbojpeg::Decompressor::new()
            .unwrap()
            .read_header(&data)
            .unwrap();
        let bytes = multi_scan_bytes(&header, &data).unwrap();
        assert_eq!(bytes, (1626 * 876 + 2 * 813 * 438) * 128);
        reserve_pixels(bytes).unwrap();
        // 4:4:4 keeps 2 bytes per sample of each component.
        let data = jpeg_claiming(12_000, true);
        assert_eq!(jpeg_coefficient_bytes(&data), Some(12_000 * 12_000 * 3 * 2));
    }

    #[test]
    fn the_reserve_adds_the_coefficients_to_the_pixels() {
        // 13000 x 7000 at 4:2:0: the coefficients take 273 MB and the RGBA zoom 364 MB. Each one
        // passes the cap alone, and libjpeg-turbo holds both at the same time.
        let data = jpeg_claiming_sampled((13_000, 7_000), turbojpeg::Subsamp::Sub2x2, true);
        let result = decode_jpeg_turbo_bytes(&data, None, None);
        assert_eq!(error_kind(result), Some(io::ErrorKind::QuotaExceeded));
    }

    #[test]
    fn the_coefficient_refusal_skips_the_image_fallback() {
        // 12000 x 12000: the coefficients take 864 MB, above the cap. The full-size output of the
        // `image` fallback takes 432 MB and passes its own reserve.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("x.jpg");
        std::fs::write(&path, jpeg_claiming(12_000, true)).unwrap();
        let result = crate::pictures::decode::raster::decode_raster(&path, Some((64, 64)));
        assert_eq!(error_kind(result), Some(io::ErrorKind::QuotaExceeded));
    }

    #[test]
    fn a_sequential_jpeg_with_separate_scans_reserves_its_coefficients() {
        let interleaved = jpeg_claiming(20_000, false);
        let separate = one_component_first_scan(interleaved.clone());
        let result = decode_jpeg_turbo_bytes(&separate, Some((64, 64)), None);
        assert_eq!(error_kind(result), Some(io::ErrorKind::QuotaExceeded));
        // One interleaved scan needs no coefficients of the whole image.
        let result = decode_jpeg_turbo_bytes(&interleaved, Some((64, 64)), None);
        assert_ne!(error_kind(result), Some(io::ErrorKind::QuotaExceeded));
    }

    #[test]
    fn the_scan_limit_refusal_has_the_quota_kind() {
        let data = jpeg_claiming(16, true);
        let mut decompressor = turbojpeg::Decompressor::new().unwrap();
        decompressor.set_scan_limit(1).unwrap();
        let mut image = turbojpeg::Image {
            pixels: vec![0u8; 16 * 16 * 3],
            width: 16,
            pitch: 16 * 3,
            height: 16,
            format: turbojpeg::PixelFormat::RGB,
        };
        let error = decompressor
            .decompress(&data, image.as_deref_mut())
            .unwrap_err();
        let error = decompress_error(&error);
        assert_eq!(error.kind(), io::ErrorKind::QuotaExceeded, "{error}");
    }

    #[test]
    fn a_small_progressive_jpeg_decodes() {
        let decoded = decode_jpeg_turbo_bytes(&jpeg_claiming(16, true), None, None).unwrap();
        assert_eq!(decoded.image.width(), 16);
    }

    fn picked(orig: (usize, usize), target: (u32, u32)) -> (usize, usize) {
        let factor = pick_scaling_factor(orig.0, orig.1, target.0, target.1);
        (factor.scale(orig.0), factor.scale(orig.1))
    }

    #[test]
    fn same_aspect_takes_the_smallest_covering_fast_scale() {
        // 4000x3000 into 1500x1125: 3/8 covers it, but 1/2 is the next fast scale.
        assert_eq!(picked((4000, 3000), (1500, 1125)), (2000, 1500));
        assert_eq!(picked((4000, 3000), (500, 375)), (500, 375));
        assert_eq!(picked((4000, 3000), (2100, 1575)), (4000, 3000));
    }

    #[test]
    fn wider_box_needs_only_the_fit() {
        // The fit of 4000x3000 into 2400x600 is 800x600: 1/4 gives 1000x750. A pick for the whole
        // box (2400 wide) takes the full size.
        assert_eq!(picked((4000, 3000), (2400, 600)), (1000, 750));
    }

    #[test]
    fn taller_box_needs_only_the_fit() {
        // The fit of 4000x3000 into 1000x3000 is 1000x750: 1/4 gives 1000x750.
        assert_eq!(picked((4000, 3000), (1000, 3000)), (1000, 750));
    }

    #[test]
    fn only_fast_scales_are_picked() {
        for box_w in (50..4100).step_by(97) {
            let factor = pick_scaling_factor(4000, 3000, box_w, 3000);
            assert!(
                FAST_SCALES.contains(&(factor.num() * 8 / factor.denom(), 8)),
                "{box_w}: {}/{}",
                factor.num(),
                factor.denom()
            );
        }
    }

    #[test]
    fn quarter_turn_swaps_the_box_before_the_pick() {
        // Stored 4000x3000 with orientation 6 shows 3000x4000. The box 1000x3000 turns to
        // 3000x1000 for the stored picture. Its fit is 1333x1000, so the pick is 1/2.
        let turned = turned_target((1000, 3000), Orientation::from_exif(6));
        assert_eq!(turned, (3000, 1000));
        assert_eq!(picked((4000, 3000), turned), (2000, 1500));
        // An upright picture in the same box fits 1000x750 and takes 1/4.
        let upright = turned_target((1000, 3000), Orientation::from_exif(1));
        assert_eq!(picked((4000, 3000), upright), (1000, 750));
    }

    #[test]
    fn small_image_and_big_box_stay_whole() {
        assert_eq!(picked((800, 600), (4000, 4000)), (800, 600));
    }

    #[test]
    fn never_smaller_than_the_fit() {
        for (orig_w, orig_h) in [(4032, 3024), (3024, 4032), (1999, 1001), (5000, 5000)] {
            for box_w in (50..5200).step_by(137) {
                for box_h in (50..5200).step_by(211) {
                    let Some((fit_w, fit_h)) = scaled_down_size((orig_w, orig_h), (box_w, box_h))
                    else {
                        continue;
                    };
                    let (w, h) = picked((orig_w as usize, orig_h as usize), (box_w, box_h));
                    assert!(
                        w >= fit_w as usize && h >= fit_h as usize,
                        "{orig_w}x{orig_h} into {box_w}x{box_h} gave {w}x{h}, fit {fit_w}x{fit_h}"
                    );
                }
            }
        }
    }

    #[cfg(all(feature = "sips", target_os = "macos"))]
    #[test]
    fn decode_of_a_rotated_jpeg_covers_the_turned_fit() {
        // Stored 400x300, orientation 6 shows 300x400. Box 150x400 fits to 150x200.
        use crate::pictures::test_support::{solid_jpeg, with_exif_orientation};
        let jpeg = with_exif_orientation(&solid_jpeg(400, 300, [10, 200, 30]), 6);
        let decoded = decode_jpeg_turbo_bytes(&jpeg, Some((150, 400)), None).unwrap();
        let (w, h) = (decoded.image.width(), decoded.image.height());
        assert!(w >= 150 && h >= 200, "{w}x{h}");
        assert!(h > w, "turned upright: {w}x{h}");
        assert!(w < 300, "scaled down: {w}x{h}");
    }

    #[test]
    fn huge_header_size_fails_before_the_allocation() {
        let mut jpeg = crate::pictures::decode::color::jpeg_with_color_space(1, "R98");
        let sof = jpeg.windows(2).position(|m| m == [0xFF, 0xC0]).unwrap();
        // 65500 x 65500 pixels: 17 GB of RGBA.
        jpeg[sof + 5..sof + 9].copy_from_slice(&[0xFF, 0xDC, 0xFF, 0xDC]);
        let error = decode_jpeg_turbo_bytes(&jpeg, None, None).unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains("limit"),
            "{error}"
        );
    }
}
