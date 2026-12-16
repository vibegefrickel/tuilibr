//! The `image` route, with libjpeg-turbo for JPEG, and the EXIF orientation.

#[cfg(feature = "turbo")]
use super::turbo::{decode_jpeg_turbo, is_jpeg};
use crate::pictures::decode;
use crate::pictures::decode::Decoded;
use crate::pictures::decode::color::{self, SourceColor};
use crate::pictures::resize::{rgb_resize_is_fastest, scaled_down_size};
use exif::{In, Tag};
use image::error::{ParameterError, ParameterErrorKind};
use image::metadata::Orientation;
use image::{ColorType, DynamicImage, ImageDecoder, ImageError, ImageFormat, ImageReader};
use std::io;
use std::path::Path;

/// A JPEG inside a RAW or PSD file, scaled down to `target`. `container_orientation` wins over
/// the EXIF of the JPEG, as on the turbo path.
#[cfg(all(feature = "sips", target_os = "macos"))]
pub fn decode_jpeg_bytes(
    data: &[u8],
    target: Option<(u32, u32)>,
    container_orientation: Option<u8>,
) -> io::Result<Decoded> {
    #[cfg(feature = "turbo")]
    match super::turbo::decode_jpeg_turbo_bytes(data, target, container_orientation) {
        Ok(image) => return Ok(image),
        // The `image` fallback decodes at full size, without the caps of the turbo route.
        Err(error) if error.kind() == io::ErrorKind::QuotaExceeded => return Err(error),
        Err(_) => {}
    }
    decode_bytes_with_image(data, target, container_orientation)
}

/// The `image` fallback of `decode_jpeg_bytes`, with the JPEG color tags of the turbo path.
#[cfg(all(feature = "sips", target_os = "macos"))]
fn decode_bytes_with_image(
    data: &[u8],
    target: Option<(u32, u32)>,
    container_orientation: Option<u8>,
) -> io::Result<Decoded> {
    let reader = ImageReader::new(io::Cursor::new(data))
        .with_guessed_format()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let jpeg = reader.format() == Some(ImageFormat::Jpeg);
    let override_with = container_orientation.and_then(Orientation::from_exif);
    decode_oriented(
        reader,
        override_with,
        jpeg.then(|| color::jpeg_color(data)),
        target,
    )
    .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// The shown size from the header, after the EXIF orientation. `open` takes the format from the
/// extension first, because TGA has no magic bytes.
pub fn header_dimensions(path: &Path) -> Option<(u32, u32)> {
    if let Some(size) = std::fs::File::open(path).ok().and_then(jpeg_head_size) {
        return Some(size);
    }
    let reader = ImageReader::open(path).ok()?.with_guessed_format().ok()?;
    if jpeg_above_cap(reader.format(), path) {
        return None;
    }
    let mut decoder = reader.into_decoder().ok()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    // A broken EXIF block keeps the stored size.
    let turned = decoder.orientation().is_ok_and(turns_quarter);
    Some(if turned {
        (height, width)
    } else {
        (width, height)
    })
}

/// True for JPEG data in a file above `MAX_PIXEL_BYTES`. The JPEG decoder of `image` reads the
/// whole file into memory, whatever the extension says.
fn jpeg_above_cap(format: Option<ImageFormat>, path: &Path) -> bool {
    format == Some(ImageFormat::Jpeg)
        && std::fs::metadata(path).is_ok_and(|meta| meta.len() > decode::MAX_PIXEL_BYTES)
}

/// The JPEG decoder of `image` reads the whole file. The SOF and the EXIF block of a camera JPEG
/// come within the first 256 KB.
const JPEG_HEAD_BYTES: u64 = 256 * 1024;

/// The shown size of a JPEG from its first `JPEG_HEAD_BYTES`. `None` for other data, for a
/// lossless or arithmetic JPEG and for a SOF after the head: the `image` path reads these.
fn jpeg_head_size(mut reader: impl io::Read) -> Option<(u32, u32)> {
    use io::Read;
    let mut head = vec![0; 3];
    reader.read_exact(&mut head).ok()?;
    if head != [0xFF, 0xD8, 0xFF] {
        return None;
    }
    reader.take(JPEG_HEAD_BYTES).read_to_end(&mut head).ok()?;
    let (width, height) = color::jpeg_size(&head)?;
    let turned = orientation_from_bytes(&head)
        .and_then(Orientation::from_exif)
        .is_some_and(turns_quarter);
    Some(if turned {
        (height, width)
    } else {
        (width, height)
    })
}

/// The orientations that turn the picture by a quarter and swap its sides.
pub(super) const fn turns_quarter(orientation: Orientation) -> bool {
    matches!(
        orientation,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    )
}

pub(super) fn decode_raster(path: &Path, target: Option<(u32, u32)>) -> io::Result<Decoded> {
    // libjpeg-turbo rejects some JPEG variants that `image` accepts. If the fallback fails too,
    // the error names both.
    #[cfg(feature = "turbo")]
    let turbo_error = if is_jpeg(path) {
        match decode_jpeg_turbo(path, target) {
            Ok(img) => return Ok(img),
            // The `image` fallback decodes at full size, without the caps of the turbo route.
            Err(error) if error.kind() == io::ErrorKind::QuotaExceeded => return Err(error),
            Err(error) => Some(error),
        }
    } else {
        None
    };

    let reader = ImageReader::open(path)
        .map_err(|e| io::Error::new(io::ErrorKind::NotFound, e))?
        .with_guessed_format()
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let format = reader.format();
    if jpeg_above_cap(format, path) {
        return Err(io::Error::new(
            io::ErrorKind::QuotaExceeded,
            "the JPEG file is larger than 512 MB",
        ));
    }

    match decode_oriented(reader, None, None, target) {
        Ok(mut decoded) => {
            add_file_color(&mut decoded, path, format);
            Ok(decoded)
        }
        Err(fallback_error) => {
            #[cfg(feature = "turbo")]
            if let Some(turbo_error) = turbo_error {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "failed to decode image (libjpeg-turbo: {turbo_error}; image: {fallback_error})"
                    ),
                ));
            }
            Err(io::Error::new(io::ErrorKind::InvalidData, fallback_error))
        }
    }
}

/// The one decode path of `image`. `orientation` wins over the EXIF of the decoder, else the
/// decode applies that EXIF orientation. `color` holds the color of a JPEG, read from its tags,
/// else the decoder gives it. A float image (EXR, HDR) maps to 8 bit. The allocation limit of
/// `ImageReader::decode` applies in each case. An image without pixels is an error, because the
/// color conversion and the Kitty layer need a width and a height. `target` is the box of the
/// fit, `None` for the zoom: it decides whether the fit copies the picture into RGBA.
pub(crate) fn decode_oriented<R: io::BufRead + io::Seek>(
    reader: ImageReader<R>,
    orientation: Option<Orientation>,
    color: Option<SourceColor>,
    target: Option<(u32, u32)>,
) -> image::ImageResult<Decoded> {
    let mut decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(ImageError::Parameter(ParameterError::from_kind(
            ParameterErrorKind::Generic("the image has no pixels".to_owned()),
        )));
    }
    // A broken EXIF block must not stop the decode of the pixels.
    let orientation =
        orientation.unwrap_or_else(|| decoder.orientation().unwrap_or(Orientation::NoTransforms));
    let color = color.unwrap_or_else(|| icc_color(&mut decoder));
    let turned = turns_quarter(orientation);
    let shown = if turned {
        (height, width)
    } else {
        (width, height)
    };
    let rgba = rgba_copy(decoder.color_type(), shown, target);
    image::Limits::default().reserve(peak_bytes(decoder.total_bytes(), rgba, turned))?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(Decoded {
        image: decode::tonemap::to_display(img),
        color,
        opaque: false,
        peak: None,
    })
}

/// The most bytes that a decode holds at one time. `decoded` is the buffer of the decoder. The
/// fit for the screen copies a buffer of another layout into `rgba` bytes while the decoded one
/// lives. A quarter turn builds a second decoded buffer before the first one goes.
pub(super) fn peak_bytes(decoded: u64, rgba: Option<u64>, turned: bool) -> u64 {
    let fit = decoded.saturating_add(rgba.unwrap_or(0));
    if turned {
        fit.max(decoded.saturating_mul(2))
    } else {
        fit
    }
}

/// The bytes of the 8-bit RGBA copy that the fit makes of a picture of `color` and of `size`
/// (as shown), for the box `target`. RGBA needs no copy. The grid keeps RGB at a downscale of 2x
/// or more, the rule of `DecodedImage::fit_within`. The zoom (`None`) copies RGB into RGBA.
fn rgba_copy(color: ColorType, size: (u32, u32), target: Option<(u32, u32)>) -> Option<u64> {
    let keeps_rgb =
        || target.is_some_and(|box_px| rgb_resize_is_fastest(size, scaled_down_size(size, box_px)));
    match color {
        ColorType::Rgba8 => None,
        ColorType::Rgb8 if keeps_rgb() => None,
        _ => Some((u64::from(size.0) * u64::from(size.1)).saturating_mul(4)),
    }
}

/// True when the allocation limit allows the quarter turn of `image` and its fit into `target`.
#[cfg(feature = "sips")]
pub(super) fn turn_fits(image: &DynamicImage, target: Option<(u32, u32)>) -> bool {
    let decoded = u64::try_from(image.as_bytes().len()).unwrap_or(u64::MAX);
    let rgba = rgba_copy(image.color(), (image.height(), image.width()), target);
    image::Limits::default()
        .reserve(peak_bytes(decoded, rgba, true))
        .is_ok()
}

/// The color data that `image` does not read: the PNG `cICP`, `sRGB`, `gAMA` and `cHRM`
/// chunks, the TIFF ICC profile and the JPEG Adobe RGB mark.
pub fn add_file_color(decoded: &mut Decoded, path: &Path, format: Option<ImageFormat>) {
    match format {
        Some(ImageFormat::Png) => {
            if let Some(color) = color::png_color(path) {
                decoded.color = color;
            }
            // An `iCCP` profile with a PQ `cicp` tag is PQ too.
            if decode::hdr::is_pq(&decoded.color) {
                decoded.peak = color::png_peak(path);
            }
        }
        Some(ImageFormat::Tiff) if decoded.color == SourceColor::Srgb => {
            if let Some(icc) = color::tiff_icc_profile(path) {
                decoded.color = SourceColor::icc(icc);
            }
        }
        Some(ImageFormat::Jpeg)
            if decoded.color == SourceColor::Srgb
                && jpeg_header(path).is_some_and(|header| color::exif_marks_adobe_rgb(&header)) =>
        {
            decoded.color = SourceColor::AdobeRgb;
        }
        _ => {}
    }
}

/// The APP segments with the EXIF block come within the first 128 KB.
fn jpeg_header(path: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut header = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(128 * 1024)
        .read_to_end(&mut header)
        .ok()?;
    Some(header)
}

/// If the profile block is broken, the image is sRGB and the decode goes on.
fn icc_color(decoder: &mut impl ImageDecoder) -> SourceColor {
    decoder
        .icc_profile()
        .ok()
        .flatten()
        .map_or(SourceColor::Srgb, SourceColor::icc)
}

/// The orientation (1 to 8) of JPEG bytes in memory. libjpeg-turbo ignores it.
pub fn orientation_from_bytes(data: &[u8]) -> Option<u8> {
    let exif = exif::Reader::new()
        .read_from_container(&mut io::Cursor::new(data))
        .ok()?;
    let field = exif.get_field(Tag::Orientation, In::PRIMARY)?;
    let orientation = u8::try_from(field.value.get_uint(0)?).ok()?;
    (1..=8).contains(&orientation).then_some(orientation)
}

#[cfg(test)]
mod tests {
    use super::{
        JPEG_HEAD_BYTES, add_file_color, decode_oriented, decode_raster, header_dimensions,
        jpeg_head_size, peak_bytes, rgba_copy,
    };
    use crate::pictures::decode::color::{SourceColor, jpeg_with_color_space};
    use crate::pictures::test_support::{fixture, test_dir};
    use image::{ImageFormat, ImageReader};
    use std::path::Path;

    /// JPEG data under a PNG name, above the cap: no route reads the whole file.
    #[test]
    fn a_jpeg_above_the_cap_is_refused_under_any_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("big.png");
        // A JPEG start without a SOF, so the head walk gives no size.
        std::fs::write(&path, [0xFF, 0xD8, 0xFF, 0xE0, 0, 16]).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_len(crate::pictures::decode::MAX_PIXEL_BYTES + 1)
            .unwrap();
        let error = decode_raster(&path, None).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::QuotaExceeded);
        assert_eq!(header_dimensions(&path), None);
    }

    #[test]
    fn a_gray_image_counts_its_samples_and_its_rgba_copy() {
        // 11000 x 11000 gray samples and their RGBA copy live at the same time: 605 MB.
        let gray: u64 = 11_000 * 11_000;
        let peak = peak_bytes(gray, Some(gray * 4), false);
        assert_eq!(peak, gray * 5);
        assert!(image::Limits::default().reserve(peak).is_err());
        // The turn of the gray samples is smaller than the fit, so the turn changes nothing.
        assert_eq!(peak_bytes(gray, Some(gray * 4), true), peak);
    }

    #[test]
    fn an_rgb_picture_counts_its_rgba_copy_only_where_the_fit_makes_one() {
        use image::ColorType;
        // A 100 MP RGB panorama: 300 MB of samples.
        let size = (12_500, 8000);
        let rgb: u64 = 12_500 * 8000 * 3;
        // The grid keeps RGB at a downscale of 2x or more: 300 MB, within the limit.
        let grid = rgba_copy(ColorType::Rgb8, size, Some((400, 300)));
        assert_eq!(grid, None);
        image::Limits::default()
            .reserve(peak_bytes(rgb, grid, false))
            .unwrap();
        // The zoom copies RGB into RGBA: 700 MB.
        let zoom = rgba_copy(ColorType::Rgb8, size, None);
        assert_eq!(zoom, Some(12_500 * 8000 * 4));
        assert!(
            image::Limits::default()
                .reserve(peak_bytes(rgb, zoom, false))
                .is_err()
        );
        // A box close to the picture size makes the fit copy RGB into RGBA too.
        assert!(rgba_copy(ColorType::Rgb8, size, Some((10_000, 7000))).is_some());
        assert_eq!(rgba_copy(ColorType::Rgba8, size, None), None);
        assert!(rgba_copy(ColorType::L8, size, Some((400, 300))).is_some());
    }

    #[test]
    fn a_quarter_turn_counts_its_second_buffer() {
        // 300 MB of RGBA fit the limit of 512 MiB one time, not two times.
        let bytes = 300_000_000;
        let one = peak_bytes(bytes, None, false);
        assert_eq!(one, bytes);
        image::Limits::default().reserve(one).unwrap();
        let turned = peak_bytes(bytes, None, true);
        assert_eq!(turned, bytes * 2);
        assert!(image::Limits::default().reserve(turned).is_err());
        // A 16-bit picture turns 8 bytes per pixel, more than the fit to RGBA adds.
        assert_eq!(peak_bytes(bytes, Some(bytes / 2), true), bytes * 2);
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const BLACK: [u8; 4] = [0, 0, 0, 255];
    const GRAY: [u8; 4] = [200, 200, 200, 255];

    /// The middle pixels of the left and right halves of a 32x16 fixture of `tests/fixtures/png`.
    fn halves(name: &str) -> ([u8; 4], [u8; 4]) {
        let decoded = decode_raster(&fixture(&format!("png/{name}")), None)
            .unwrap()
            .image
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (32, 16), "{name}");
        (decoded.get_pixel(8, 8).0, decoded.get_pixel(24, 8).0)
    }

    #[test]
    fn opaque_png_layouts_keep_colors() {
        for name in ["rgb16.png", "palette.png", "interlaced.png"] {
            assert_eq!(halves(name), (RED, BLUE), "{name}");
        }
        for name in ["gray8.png", "gray16.png"] {
            assert_eq!(halves(name), (BLACK, GRAY), "{name}");
        }
    }

    #[test]
    fn png_transparent_half_stays() {
        for (name, left) in [
            ("rgba8.png", RED),
            ("rgba16.png", RED),
            ("palette-trns.png", RED),
            ("gray-alpha.png", BLACK),
        ] {
            let (opaque, transparent) = halves(name);
            assert_eq!(opaque, left, "{name}");
            assert_eq!(transparent[3], 0, "{name}");
        }
    }

    /// A GIF with a logical screen of 0 x 16 pixels and one frame of 1 x 1 pixel.
    const EMPTY_GIF: [u8; 35] = [
        b'G', b'I', b'F', b'8', b'9', b'a', 0, 0, 16, 0, 0x80, 0, 0, 0, 0, 0, 255, 255, 255, 0x2C,
        0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 0x01, 0, 0x3B,
    ];

    #[test]
    fn an_image_without_pixels_is_an_error() {
        let dir = test_dir();
        let path = dir.path().join("empty.gif");
        std::fs::write(&path, EMPTY_GIF).unwrap();
        let error = decode_raster(&path, None).unwrap_err();
        assert!(error.to_string().contains("no pixels"), "{error}");
        assert_eq!(header_dimensions(&path), None);
    }

    #[test]
    fn png_orientation_6_decodes_upright() {
        let decoded = decode_raster(&fixture("png/orientation-6.png"), None)
            .unwrap()
            .image
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (16, 32));
        assert_eq!(decoded.get_pixel(8, 4).0, RED);
        assert_eq!(decoded.get_pixel(8, 27).0, BLUE);
    }

    #[test]
    fn file_color_reads_tiff_and_jpeg_tags() {
        let open = |path: &Path| {
            let reader = ImageReader::open(path).unwrap().with_guessed_format();
            decode_oriented(reader.unwrap(), None, None, None).unwrap()
        };
        let dir = test_dir();
        let jpeg = dir.path().join("adobe.jpg");
        std::fs::write(&jpeg, jpeg_with_color_space(0xFFFF, "R03")).unwrap();
        let mut decoded = open(&jpeg);
        assert_eq!(decoded.color, SourceColor::Srgb);
        add_file_color(&mut decoded, &jpeg, Some(ImageFormat::Jpeg));
        assert_eq!(decoded.color, SourceColor::AdobeRgb);

        let mut missing = open(&jpeg);
        let gone = Path::new("/nonexistent/pictures/a.jpg");
        add_file_color(&mut missing, gone, Some(ImageFormat::Jpeg));
        assert_eq!(missing.color, SourceColor::Srgb);

        let tiff = fixture("color/p3-icc.tiff");
        let mut decoded = open(&tiff);
        add_file_color(&mut decoded, &tiff, Some(ImageFormat::Tiff));
        assert!(
            matches!(decoded.color, SourceColor::Icc(_)),
            "{:?}",
            decoded.color
        );
    }

    #[cfg(all(feature = "sips", target_os = "macos"))]
    #[test]
    fn jpeg_bytes_fall_back_to_image() {
        use super::decode_jpeg_bytes;
        let png = std::fs::read(fixture("png/orientation-6.png")).unwrap();
        let own = decode_jpeg_bytes(&png, Some((8, 8)), None).unwrap().image;
        assert_eq!((own.width(), own.height()), (16, 32), "the EXIF of the PNG");
        let container = decode_jpeg_bytes(&png, None, Some(1)).unwrap().image;
        assert_eq!(
            (container.width(), container.height()),
            (32, 16),
            "the container wins"
        );
        decode_jpeg_bytes(b"no image", None, None).unwrap_err();
    }

    #[cfg(all(feature = "sips", target_os = "macos"))]
    #[test]
    fn jpeg_bytes_with_huge_header_size_fail() {
        use super::decode_bytes_with_image;
        let mut jpeg = jpeg_with_color_space(1, "R98");
        let sof = jpeg.windows(2).position(|m| m == [0xFF, 0xC0]).unwrap();
        // 65500 x 65500 pixels.
        jpeg[sof + 5..sof + 9].copy_from_slice(&[0xFF, 0xDC, 0xFF, 0xDC]);
        let error = decode_bytes_with_image(&jpeg, None, None).unwrap_err();
        assert!(
            error.to_string().to_lowercase().contains("limit"),
            "{error}"
        );
    }

    #[cfg(all(feature = "sips", target_os = "macos"))]
    #[test]
    fn jpeg_bytes_read_the_adobe_rgb_mark() {
        use super::decode_bytes_with_image;
        let adobe = jpeg_with_color_space(0xFFFF, "R03");
        let decoded = decode_bytes_with_image(&adobe, None, None).unwrap();
        assert_eq!(decoded.color, SourceColor::AdobeRgb);
    }

    /// A reader that fails when the read goes past the head.
    struct PastTheHead;

    impl std::io::Read for PastTheHead {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("the read goes past the JPEG head"))
        }
    }

    #[test]
    fn jpeg_size_reads_only_the_head() {
        let jpeg = jpeg_with_color_space(1, "R98");
        let mut head = jpeg[..jpeg.windows(2).position(|m| m == [0xFF, 0xDA]).unwrap()].to_vec();
        head.resize(usize::try_from(JPEG_HEAD_BYTES).unwrap() + 3, 0);
        let reader = std::io::Read::chain(std::io::Cursor::new(head), PastTheHead);
        assert_eq!(jpeg_head_size(reader), Some((8, 8)));
        let png = std::fs::read(fixture("png/orientation-6.png")).unwrap();
        assert_eq!(jpeg_head_size(&png[..]), None, "the image path reads a PNG");
    }
}
