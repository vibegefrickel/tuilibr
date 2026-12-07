//! The color cubes of the terminal player: the HDR tone mapping and the SDR color conversion.
//!
//! The ffmpeg `lut3d` filter reads a cube and maps each frame into the terminal color space
//! (`ColorTarget`), as `decode::color` does for a still image. The terminal shows only SDR
//! pixels: an HLG or PQ signal goes to SDR in the target space. An SDR signal in the target
//! space needs no cube.

mod math;

/// The transfer curve of an HDR video, the same as of an HDR still.
pub use crate::pictures::decode::hdr::Curve as Hdr;
/// The primaries of a video or an animation, the same as of an HDR still.
pub use crate::pictures::decode::hdr::primaries::Primaries;

use crate::pictures::decode::color::{ColorTarget, SourceColor};
use crate::pictures::decode::hdr::primaries::{conversion, rgb_to_xyz};
use crate::pictures::decode::hdr::{HDR_PEAK_NITS, Peak};
use math::{convert_sdr, tone_map};
use moxcms::ColorProfile;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Once;

impl Hdr {
    /// `None` for an SDR `color_transfer` name.
    pub(in crate::pictures::motion) fn of_name(transfer: &str) -> Option<Self> {
        match transfer {
            "arib-std-b67" => Some(Self::Hlg),
            "smpte2084" => Some(Self::Pq),
            _ => None,
        }
    }
}

// The cube reads the signal of an SDR video or animation with the sRGB curve, as
// `decode::color` reads an untagged still image and a CICP image with a video curve.
impl Primaries {
    /// `None` for an unknown `color_primaries` name. The caller picks the default.
    pub(in crate::pictures::motion) fn of_name(name: &str) -> Option<Self> {
        match name {
            "bt709" => Some(Self::Bt709),
            "smpte170m" | "smpte240m" => Some(Self::Smpte170m),
            "bt470bg" => Some(Self::Bt470Bg),
            "smpte432" => Some(Self::DisplayP3),
            "smpte431" => Some(Self::DciP3),
            "bt2020" => Some(Self::Bt2020),
            _ => None,
        }
    }

    /// The primaries of an animation whose profile ffprobe does not report.
    ///
    /// `None` for a source without a cube, for example Adobe RGB.
    pub(in crate::pictures::motion) fn of_source_color(source: &SourceColor) -> Option<Self> {
        match source {
            SourceColor::Srgb => Some(Self::Bt709),
            SourceColor::DisplayP3 => Some(Self::DisplayP3),
            SourceColor::Cicp { primaries, .. } => Self::of_cicp(*primaries),
            SourceColor::Icc(data) => Self::of_source_color(&icc_known_space(data)?),
            SourceColor::AdobeRgb | SourceColor::PngGamma { .. } => None,
        }
    }

    /// The same source as in the cube, for `decode::color`.
    pub(in crate::pictures::motion) fn source_color(self) -> SourceColor {
        // The CICP code points of ITU-T H.273, with the sRGB curve (13).
        let cicp = |primaries| SourceColor::Cicp {
            primaries,
            transfer: 13,
        };
        match self {
            Self::Bt709 => SourceColor::Srgb,
            Self::Smpte170m => cicp(6),
            Self::Bt470Bg => cicp(5),
            Self::DisplayP3 => SourceColor::DisplayP3,
            Self::DciP3 => cicp(11),
            Self::Bt2020 => cicp(9),
        }
    }

    const fn file_part(self) -> &'static str {
        match self {
            Self::Bt709 => "bt709",
            Self::Smpte170m => "smpte170m",
            Self::Bt470Bg => "bt470bg",
            Self::DisplayP3 => "p3",
            Self::DciP3 => "dcip3",
            Self::Bt2020 => "bt2020",
        }
    }
}

/// sRGB, Display P3 or BT.2020 (CICP 9 with the sRGB curve) by the colorants of `data`. The
/// player has a color cube for each.
fn icc_known_space(data: &[u8]) -> Option<SourceColor> {
    let profile = ColorProfile::new_from_slice(data).ok()?;
    let close = |known: &ColorProfile| {
        let near = |a: moxcms::Xyzd, b: moxcms::Xyzd| {
            (a.x - b.x).abs() < 0.003 && (a.y - b.y).abs() < 0.003 && (a.z - b.z).abs() < 0.003
        };
        near(profile.red_colorant, known.red_colorant)
            && near(profile.green_colorant, known.green_colorant)
            && near(profile.blue_colorant, known.blue_colorant)
    };
    if close(&ColorProfile::new_srgb()) {
        Some(SourceColor::Srgb)
    } else if close(&ColorProfile::new_display_p3()) {
        Some(SourceColor::DisplayP3)
    } else if close(&ColorProfile::new_bt2020()) {
        Some(SourceColor::Cicp {
            primaries: 9,
            transfer: 13,
        })
    } else {
        None
    }
}

/// The signal that a cube converts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::pictures::motion) enum CubeSource {
    /// An SDR signal with the sRGB curve.
    Sdr(Primaries),
    /// An HLG signal with its primaries, for the 1000 nit reference display.
    Hlg(Primaries),
    /// A PQ signal with its primaries, rolled off to the peak of its HDR10 metadata.
    Pq(Primaries, Peak),
}

/// One cube from its source into the terminal target space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::pictures::motion) struct Cube {
    /// The signal of the video.
    pub(in crate::pictures::motion) source: CubeSource,
    /// The colour space of the terminal.
    pub(in crate::pictures::motion) target: ColorTarget,
}

impl Cube {
    /// `None` for an SDR video in the target space. `peak` is the HDR10 peak in nits.
    pub(in crate::pictures::motion) fn for_video(
        hdr: Option<Hdr>,
        peak: Option<f64>,
        primaries: Primaries,
        target: ColorTarget,
    ) -> Option<Self> {
        let source = match hdr {
            Some(Hdr::Hlg) => CubeSource::Hlg(primaries),
            Some(Hdr::Pq) => CubeSource::Pq(primaries, Peak::bucket(peak)),
            None if primaries == Primaries::of_target(target) => return None,
            None => CubeSource::Sdr(primaries),
        };
        Some(Self { source, target })
    }

    /// If the output of a cube changes, raise [`CUBE_VERSION`].
    fn file_name(self) -> String {
        let source = match self.source {
            CubeSource::Sdr(primaries) => format!("color-{}", primaries.file_part()),
            CubeSource::Hlg(primaries) => format!("tonemap-hlg-{}", primaries.file_part()),
            CubeSource::Pq(primaries, peak) => {
                format!("tonemap-pq{}-{}", peak.nits(), primaries.file_part())
            }
        };
        let target = match self.target {
            ColorTarget::DisplayP3 => "p3",
            ColorTarget::Srgb => "srgb",
        };
        format!("{source}-{target}-v{CUBE_VERSION}.cube")
    }

    /// The output per channel for one signal value per channel, both from 0 to 1.
    fn mapping(self) -> Box<dyn Fn([f64; 3]) -> [f64; 3]> {
        let target = Primaries::of_target(self.target);
        match self.source {
            CubeSource::Sdr(source) => {
                let matrix = conversion(source, target);
                Box::new(move |signal| convert_sdr(&matrix, signal))
            }
            CubeSource::Hlg(source) => hdr_mapping(Hdr::Hlg, HDR_PEAK_NITS, source, target),
            CubeSource::Pq(source, peak) => {
                hdr_mapping(Hdr::Pq, f64::from(peak.nits()), source, target)
            }
        }
    }

    /// An SDR cube runs on 8-bit pixels, an HDR cube on 16-bit pixels.
    pub(in crate::pictures::motion) const fn runs_in_8_bit(self) -> bool {
        matches!(self.source, CubeSource::Sdr(_))
    }

    /// ffmpeg parses the cube text at each start: 33 points cost about 42 ms, 17 points about
    /// 16 ms. The smooth SDR conversion stays within 1 level at 17 points.
    const fn size(self) -> u32 {
        if self.runs_in_8_bit() {
            SDR_LUT_SIZE
        } else {
            HDR_LUT_SIZE
        }
    }

    /// The cube in the `.cube` text format.
    pub(in crate::pictures::motion) fn text(self) -> String {
        let mapping = self.mapping();
        let size = self.size();
        let last = f64::from(size - 1);
        // `lut3d` truncates its 8-bit output. Half a level more makes the truncation round.
        let offset = if self.runs_in_8_bit() {
            0.5 / 255.0
        } else {
            0.0
        };
        let mut cube = format!("LUT_3D_SIZE {size}\n");
        // The red index runs fastest in a `.cube` file.
        for blue in 0..size {
            for green in 0..size {
                for red in 0..size {
                    let signal = [red, green, blue].map(|index| f64::from(index) / last);
                    let [r, g, b] = mapping(signal).map(|value| value + offset);
                    #[expect(
                        clippy::let_underscore_must_use,
                        reason = "a write to a String cannot fail"
                    )]
                    let _ = writeln!(cube, "{r:.6} {g:.6} {b:.6}");
                }
            }
        }
        cube
    }
}

/// The tone map of an HDR signal with the `source` primaries that rolls off to `peak` nits.
fn hdr_mapping(
    hdr: Hdr,
    peak: f64,
    source: Primaries,
    target: Primaries,
) -> Box<dyn Fn([f64; 3]) -> [f64; 3]> {
    let matrix = conversion(source, target);
    let luma = rgb_to_xyz(target)[1];
    let scene_luma = rgb_to_xyz(source)[1];
    Box::new(move |signal| tone_map(hdr, peak, &matrix, luma, scene_luma, signal))
}

const CUBE_VERSION: u32 = 5;
const SDR_LUT_SIZE: u32 = 17;
/// 33 points per channel, as in common `.cube` files.
const HDR_LUT_SIZE: u32 = 33;

/// The file of `cube` in the first of `dirs` that works.
///
/// If the file is missing, the module writes it. If the app cannot write to a directory or its
/// path holds filter graph syntax, the directory fails. Without a directory that works, the video
/// plays without the cube.
pub(in crate::pictures::motion) fn cube_file(dirs: &[&Path], cube: Cube) -> Option<PathBuf> {
    dirs.iter().find_map(|dir| cube_file_in(dir, cube))
}

fn cube_file_in(dir: &Path, cube: Cube) -> Option<PathBuf> {
    static SWEPT: Once = Once::new();
    cube_file_swept(dir, cube, &SWEPT)
}

/// `cube_file_in` with the mark `swept` of the one sweep of a session, so that a test has its own.
fn cube_file_swept(dir: &Path, cube: Cube, swept: &Once) -> Option<PathBuf> {
    let file = dir.join(cube.file_name());
    // The filter graph of ffmpeg reads these characters as syntax.
    let safe = file.to_str()?.chars().all(|character| {
        !character.is_control()
            && !matches!(character, '\\' | '\'' | ':' | ',' | ';' | '[' | ']' | '=')
    });
    if !safe {
        return None;
    }
    // The atomic write: a second app process or a parallel thumbnail job never reads half a cube.
    // The app reuses each file that exists, so the write syncs: a power loss leaves no cut cube.
    if file.is_file() {
        // A build with a new version can find all its cubes there, from another app. The old
        // cubes then go with the first cube of the session.
        swept.call_once(|| remove_old_cubes(dir));
    } else {
        crate::files::write_atomic(&file, cube.text().as_bytes(), None).ok()?;
        remove_old_cubes(dir);
    }
    Some(file)
}

/// Removes the cubes of an older `CUBE_VERSION` in `dir`. A new version writes new files, and no
/// app reads the old files again. A newer version stays for an app process of a later build, and
/// another `.cube` file in `dir` stays too.
fn remove_old_cubes(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let old = entry
            .file_name()
            .to_str()
            .and_then(cube_version)
            .is_some_and(|version| version < CUBE_VERSION);
        if old {
            #[expect(
                clippy::let_underscore_must_use,
                reason = "an old cube that stays is only disk space, the next new cube tries again"
            )]
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// The version of a cube file name of this module, as `5` in `color-bt709-p3-v5.cube`.
fn cube_version(name: &str) -> Option<u32> {
    if !(name.starts_with("color-") || name.starts_with("tonemap-")) {
        return None;
    }
    let (_, version) = name.strip_suffix(".cube")?.rsplit_once("-v")?;
    version.parse().ok()
}

#[cfg(test)]
mod tests;
