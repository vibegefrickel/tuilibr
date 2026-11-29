//! The color of a JPEG file: its marker segments, its ICC profile and the Adobe RGB mark.

#[cfg(any(feature = "turbo", all(feature = "sips", target_os = "macos"), test))]
use super::SourceColor;

/// The ICC profile, else Adobe RGB by the EXIF mark, else sRGB. Cameras in the Adobe RGB mode
/// often write only the EXIF mark.
#[cfg(any(feature = "turbo", all(feature = "sips", target_os = "macos"), test))]
pub fn jpeg_color(data: &[u8]) -> SourceColor {
    if let Some(icc) = jpeg_icc_profile(data) {
        return SourceColor::icc(icc);
    }
    if exif_marks_adobe_rgb(data) {
        SourceColor::AdobeRgb
    } else {
        SourceColor::Srgb
    }
}

/// The DCF mark: `ColorSpace` 0xFFFF (uncalibrated) and the interoperability index `R03`.
pub fn exif_marks_adobe_rgb(data: &[u8]) -> bool {
    let Ok(exif) = exif::Reader::new().read_from_container(&mut std::io::Cursor::new(data)) else {
        return false;
    };
    let uncalibrated = exif
        .get_field(exif::Tag::ColorSpace, exif::In::PRIMARY)
        .and_then(|field| field.value.get_uint(0))
        == Some(0xFFFF);
    let option_file = exif
        .get_field(exif::Tag::InteroperabilityIndex, exif::In::PRIMARY)
        .is_some_and(|field| {
            matches!(&field.value, exif::Value::Ascii(values)
                if values.first().is_some_and(|value| value.starts_with(b"R03")))
        });
    uncalibrated && option_file
}

/// The segments up to the first SOS, as `(marker, payload)`. The SOS is the last item, because
/// the entropy-coded data follows it. The walk skips the 0xFF fill bytes and the markers without
/// a length. A cut segment yields one `None` and ends the walk.
fn jpeg_segments(data: &[u8]) -> impl Iterator<Item = Option<(u8, &[u8])>> {
    let mut pos = if data.starts_with(&[0xFF, 0xD8]) {
        2
    } else {
        data.len()
    };
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let marker = loop {
            let &[0xFF, marker, ..] = data.get(pos..)? else {
                return None;
            };
            match marker {
                0xFF => pos += 1,
                0x01 | 0xD0..=0xD8 => pos += 2,
                0xD9 => return None,
                _ => break marker,
            }
        };
        // SOS starts the entropy-coded data.
        done = marker == 0xDA;
        let &[length_high, length_low] = data.get(pos + 2..pos + 4)? else {
            return None;
        };
        let length = usize::from(u16::from_be_bytes([length_high, length_low]));
        let segment = data.get(pos + 4..pos + 2 + length);
        done |= segment.is_none();
        pos += 2 + length;
        Some(segment.map(|segment| (marker, segment)))
    })
}

/// The SOF size of JPEG bytes, without a decode. `None` for no JPEG, for a lossless JPEG (SOF3, the sensor data of a DNG or CR2) and for an
/// arithmetic one.
pub fn jpeg_size(data: &[u8]) -> Option<(u32, u32)> {
    for segment in jpeg_segments(data) {
        let (marker, payload) = segment?;
        match marker {
            // The payload of a SOF: the precision, the height, the width.
            0xC0..=0xC2 => {
                let &[_, height_high, height_low, width_high, width_low, ..] = payload else {
                    return None;
                };
                let height = u32::from(u16::from_be_bytes([height_high, height_low]));
                let width = u32::from(u16::from_be_bytes([width_high, width_low]));
                return (width > 0 && height > 0).then_some((width, height));
            }
            // The other SOF markers: lossless, hierarchical, arithmetic.
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
            _ => {}
        }
    }
    None
}

/// libjpeg-turbo holds the DCT coefficients of the whole image when the first scan lists fewer
/// components than the frame, as for a progressive JPEG. `true` when the walk cannot tell.
#[cfg(feature = "turbo")]
pub(crate) fn jpeg_multi_scan(data: &[u8]) -> bool {
    let mut frame_components = None;
    for segment in jpeg_segments(data) {
        let Some((marker, payload)) = segment else {
            return true;
        };
        match (marker, payload) {
            // The payload of a SOF: the precision, the height, the width, the component count.
            (0xC0..=0xC2, &[_, _, _, _, _, count, ..]) => frame_components = Some(count),
            (0xDA, &[count, ..]) => return frame_components.is_none_or(|frame| count < frame),
            _ => {}
        }
    }
    true
}

/// The bytes of the DCT coefficients that libjpeg-turbo holds for a multi-scan JPEG. Each
/// component has its own sampled size in blocks of 64 coefficients at 2 bytes, padded to whole
/// MCUs (`jdinput.c` and `jdcoefct.c`). `None` when the walk cannot read a SOF0, SOF1 or SOF2, or
/// when a sampling factor is outside 1 to 4.
#[cfg(feature = "turbo")]
pub(crate) fn jpeg_coefficient_bytes(data: &[u8]) -> Option<u64> {
    let payload = jpeg_segments(data)
        .map_while(|segment| segment)
        .find_map(|(marker, payload)| matches!(marker, 0xC0..=0xC2).then_some(payload))?;
    // The payload of a SOF: the precision, the height, the width, the component count, then
    // per component the id, the sampling factors (H in the high nibble, V in the low) and Tq.
    let [
        _,
        height_high,
        height_low,
        width_high,
        width_low,
        count,
        components @ ..,
    ] = payload
    else {
        return None;
    };
    let height = u64::from(u16::from_be_bytes([*height_high, *height_low]));
    let width = u64::from(u16::from_be_bytes([*width_high, *width_low]));
    let factors: Vec<(u64, u64)> = components
        .as_chunks::<3>()
        .0
        .get(..usize::from(*count))?
        .iter()
        .map(|&[_, hv, _]| (u64::from(hv >> 4), u64::from(hv & 0x0F)))
        .collect();
    let valid = |factor: u64| (1..=4).contains(&factor);
    if factors.iter().any(|&(h, v)| !valid(h) || !valid(v)) {
        return None;
    }
    let h_max = factors.iter().map(|&(h, _)| h).max()?;
    let v_max = factors.iter().map(|&(_, v)| v).max()?;
    let blocks = |(h, v): (u64, u64)| {
        let wide = (width * h).div_ceil(h_max * 8).next_multiple_of(h);
        let tall = (height * v).div_ceil(v_max * 8).next_multiple_of(v);
        wide * tall
    };
    Some(factors.into_iter().map(blocks).sum::<u64>() * 128)
}

/// The `ICC_PROFILE` APP2 segments in sequence order. A profile above 64 KB spans several.
/// `None` when a segment is missing.
#[cfg(any(feature = "turbo", all(feature = "sips", target_os = "macos"), test))]
pub(crate) fn jpeg_icc_profile(data: &[u8]) -> Option<Vec<u8>> {
    const SIGNATURE: &[u8] = b"ICC_PROFILE\0";
    let mut chunks: Vec<(u8, u8, &[u8])> = Vec::new();
    for segment in jpeg_segments(data) {
        let (marker, segment) = segment?;
        if marker == 0xE2
            && let Some(rest) = segment.strip_prefix(SIGNATURE)
            && let [sequence, count, chunk @ ..] = rest
        {
            chunks.push((*sequence, *count, chunk));
        }
    }
    chunks.sort_by_key(|&(sequence, _, _)| sequence);
    let count = chunks.first()?.1;
    let complete = usize::from(count) == chunks.len()
        && chunks
            .iter()
            .zip(1..)
            .all(|(&(sequence, total, _), expected)| sequence == expected && total == count);
    complete.then(|| {
        chunks
            .iter()
            .flat_map(|&(_, _, chunk)| chunk)
            .copied()
            .collect()
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::{exif_marks_adobe_rgb, jpeg_color, jpeg_icc_profile, jpeg_segments};
    use crate::pictures::decode::color::{ColorTarget, SourceColor, convert};
    use crate::pictures::decode::hdr::Peak;
    use crate::pictures::test_support::fixture;
    use image::{Rgba, RgbaImage};

    /// The APP2 `chunks` as (sequence, count, bytes).
    fn jpeg_with_icc(chunks: &[(u8, u8, &[u8])]) -> Vec<u8> {
        let mut data = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0];
        for &(sequence, count, chunk) in chunks {
            let length = u16::try_from(2 + 12 + 2 + chunk.len()).unwrap();
            data.extend([0xFF, 0xE2]);
            data.extend(length.to_be_bytes());
            data.extend(b"ICC_PROFILE\0");
            data.extend([sequence, count]);
            data.extend(chunk);
        }
        data.extend([0xFF, 0xDA, 0, 2, 0xFF, 0xD9]);
        data
    }

    #[test]
    fn split_icc_joins_in_order() {
        let data = jpeg_with_icc(&[(2, 2, b"world"), (1, 2, b"hello ")]);
        assert_eq!(jpeg_icc_profile(&data).unwrap(), b"hello world");
        let missing = jpeg_with_icc(&[(1, 2, b"hello ")]);
        assert_eq!(jpeg_icc_profile(&missing), None);
        assert_eq!(jpeg_icc_profile(&jpeg_with_icc(&[])), None);
        assert_eq!(jpeg_icc_profile(&[0xFF, 0xD8, 0xFF]), None, "a cut file");
    }

    #[test]
    fn split_icc_matches_one_segment() {
        let data = std::fs::read(fixture("color/p3-icc.jpg")).unwrap();
        let icc = jpeg_icc_profile(&data).unwrap();
        let (first, second) = icc.split_at(icc.len() / 2);
        let split = jpeg_with_icc(&[(1, 2, first), (2, 2, second)]);
        assert_eq!(jpeg_icc_profile(&split).unwrap(), icc);
    }

    /// A JPEG whose EXIF holds `color_space` and `index`, for the Adobe RGB tests.
    pub fn jpeg_with_color_space(color_space: u16, index: &str) -> Vec<u8> {
        use exif::experimental::Writer;
        use exif::{Field, In, Tag, Value};
        use image::ImageEncoder;
        let fields = [
            Field {
                tag: Tag::ColorSpace,
                ifd_num: In::PRIMARY,
                value: Value::Short(vec![color_space]),
            },
            Field {
                tag: Tag::InteroperabilityIndex,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![index.as_bytes().to_vec()]),
            },
        ];
        let mut writer = Writer::new();
        for field in &fields {
            writer.push_field(field);
        }
        let mut exif = std::io::Cursor::new(Vec::new());
        writer.write(&mut exif, true).unwrap();
        let mut jpeg = Vec::new();
        let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90);
        encoder.set_exif_metadata(exif.into_inner()).unwrap();
        encoder
            .write_image(&[200; 8 * 8 * 3], 8, 8, image::ExtendedColorType::Rgb8)
            .unwrap();
        jpeg
    }

    #[test]
    fn adobe_rgb_mark_converts() {
        let adobe = jpeg_with_color_space(0xFFFF, "R03");
        assert!(exif_marks_adobe_rgb(&adobe));
        assert_eq!(jpeg_color(&adobe), SourceColor::AdobeRgb);
        let srgb = jpeg_with_color_space(1, "R98");
        assert!(!exif_marks_adobe_rgb(&srgb));
        assert_eq!(jpeg_color(&srgb), SourceColor::Srgb);
        let uncalibrated_only = jpeg_with_color_space(0xFFFF, "R98");
        assert!(
            !exif_marks_adobe_rgb(&uncalibrated_only),
            "R03 is the mark of Adobe RGB"
        );
        assert!(!exif_marks_adobe_rgb(&[0xFF, 0xD8, 0xFF]), "a cut file");

        // Adobe RGB green is more saturated than sRGB or P3 green. The conversion lowers its red.
        let tone = RgbaImage::from_pixel(1, 1, Rgba([60, 160, 60, 255]));
        for target in [ColorTarget::Srgb, ColorTarget::DisplayP3] {
            let converted = convert(tone.clone(), &SourceColor::AdobeRgb, target, Peak::DEFAULT);
            let [red, green, _, _] = converted.get_pixel(0, 0).0;
            assert!(red < 40 && green > 150, "{target:?}: {red} {green}");
        }
        let gray = RgbaImage::from_pixel(1, 1, Rgba([128, 128, 128, 255]));
        let converted = convert(
            gray,
            &SourceColor::AdobeRgb,
            ColorTarget::Srgb,
            Peak::DEFAULT,
        );
        let [red, green, blue, _] = converted.get_pixel(0, 0).0;
        assert!(
            red.abs_diff(green) <= 1 && green.abs_diff(blue) <= 1,
            "gray stays gray"
        );
    }

    #[test]
    fn fill_bytes_before_a_marker_keep_the_segments() {
        let data = std::fs::read(fixture("color/p3-icc.jpg")).unwrap();
        let mut padded = vec![0xFF, 0xD8, 0xFF, 0xFF, 0xFF];
        padded.extend(&data[2..]);
        assert!(matches!(jpeg_color(&padded), SourceColor::Icc(_)));
        assert_eq!(jpeg_icc_profile(&padded), jpeg_icc_profile(&data));
        assert_eq!(jpeg_segments(b"\x89PNG").count(), 0, "no SOI");
    }
}
