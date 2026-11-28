//! The color math of the cubes: the SDR conversion and the tone map. The primaries matrices
//! and the transfer curves come from `decode::hdr`.

use super::Hdr;
use crate::pictures::decode::hdr::primaries::{Matrix, apply};
use crate::pictures::decode::hdr::{HDR_PEAK_NITS, SDR_WHITE_NITS};

fn srgb_to_linear(value: f64) -> f64 {
    if value <= 0.040_45 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(value: f64) -> f64 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// A color outside the target clips per channel, as in `decode::color`.
pub(super) fn convert_sdr(matrix: &Matrix, signal: [f64; 3]) -> [f64; 3] {
    apply(matrix, signal.map(srgb_to_linear)).map(|value| linear_to_srgb(value.clamp(0.0, 1.0)))
}

/// Display light in nits for one HDR signal value per channel. `scene_luma` is the Y row of the
/// source primaries.
fn hdr_nits(hdr: Hdr, scene_luma: [f64; 3], signal: [f64; 3]) -> [f64; 3] {
    match hdr {
        Hdr::Hlg => {
            // The inverse OETF to scene light, then the OOTF of a 1000 nit display (gamma 1.2).
            let scene = signal.map(|value| Hdr::Hlg.light(value));
            let luma =
                scene_luma[0] * scene[0] + scene_luma[1] * scene[1] + scene_luma[2] * scene[2];
            let gain = HDR_PEAK_NITS * luma.max(0.0).powf(0.2);
            scene.map(|value| value * gain)
        }
        Hdr::Pq => signal.map(|value| Hdr::Pq.light(value)),
    }
}

/// One SDR output value per channel (gamma 2.4) in the target primaries. `luma` is the Y row
/// of the target, `scene_luma` the Y row of the source.
///
/// The highlights roll off with an extended Reinhard curve on the luminance, which reaches
/// white at `peak` nits, and the hue stays. A color outside the target moves toward its gray of
/// the same luminance.
pub(super) fn tone_map(
    hdr: Hdr,
    peak: f64,
    matrix: &Matrix,
    luma: [f64; 3],
    scene_luma: [f64; 3],
    signal: [f64; 3],
) -> [f64; 3] {
    let nits = hdr_nits(hdr, scene_luma, signal);
    let mut linear = apply(matrix, nits).map(|value| value / SDR_WHITE_NITS);
    let luminance = luma[0] * linear[0] + luma[1] * linear[1] + luma[2] * linear[2];
    if luminance > 0.0 {
        let peak = peak / SDR_WHITE_NITS;
        let scale = (1.0 + luminance / (peak * peak)) / (1.0 + luminance);
        linear = linear.map(|value| value * scale);
        let mapped = luminance * scale;
        let low = linear[0].min(linear[1]).min(linear[2]);
        if low < 0.0 {
            let toward_gray = -low / (mapped - low);
            linear = linear.map(|value| value + (mapped - value) * toward_gray);
        }
    }
    // A channel above white (a saturated highlight, or PQ above the peak) scales the whole
    // color down. The clip keeps the hue.
    let high = linear[0].max(linear[1]).max(linear[2]);
    if high > 1.0 {
        linear = linear.map(|value| value / high);
    }
    linear.map(|value| value.clamp(0.0, 1.0).powf(1.0 / 2.4))
}
