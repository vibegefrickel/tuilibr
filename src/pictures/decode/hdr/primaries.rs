//! The primaries of a source and of the targets, and the matrices between them. The HDR stills
//! and the video cubes share this math.

use crate::pictures::decode::color::ColorTarget;

/// The primaries of a source. The video cubes and the HDR stills convert with the same matrices.
///
/// All but DCI-P3 have the white point D65.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Primaries {
    /// BT.709 and sRGB. An untagged stream counts as BT.709.
    #[default]
    Bt709,
    /// BT.601 for 525 lines (SMPTE 170M and 240M, SMPTE C): NTSC video.
    Smpte170m,
    /// BT.601 for 625 lines (BT.470 BG, EBU): PAL video.
    Bt470Bg,
    /// Display P3 (SMPTE EG 432-1).
    DisplayP3,
    /// DCI-P3 (SMPTE RP 431-2): the P3 primaries with the DCI white point.
    DciP3,
    /// BT.2020. The HDR curves always use these primaries.
    Bt2020,
}

impl Primaries {
    /// The primaries of a CICP code of ITU-T H.273, for the stills and the animations alike.
    /// `None` for an unknown code.
    pub(in crate::pictures) const fn of_cicp(primaries: u8) -> Option<Self> {
        match primaries {
            1 => Some(Self::Bt709),
            5 => Some(Self::Bt470Bg),
            6 | 7 => Some(Self::Smpte170m),
            9 => Some(Self::Bt2020),
            11 => Some(Self::DciP3),
            12 => Some(Self::DisplayP3),
            _ => None,
        }
    }

    /// The primaries of the terminal color space.
    pub(in crate::pictures) const fn of_target(target: ColorTarget) -> Self {
        match target {
            ColorTarget::DisplayP3 => Self::DisplayP3,
            ColorTarget::Srgb => Self::Bt709,
        }
    }

    /// The CIE xy chromaticities of red, green and blue.
    const fn chromaticities(self) -> [[f64; 2]; 3] {
        match self {
            Self::Bt709 => [[0.64, 0.33], [0.30, 0.60], [0.15, 0.06]],
            Self::Smpte170m => [[0.630, 0.340], [0.310, 0.595], [0.155, 0.070]],
            Self::Bt470Bg => [[0.64, 0.33], [0.29, 0.60], [0.15, 0.06]],
            Self::DisplayP3 | Self::DciP3 => [[0.680, 0.320], [0.265, 0.690], [0.150, 0.060]],
            Self::Bt2020 => [[0.708, 0.292], [0.170, 0.797], [0.131, 0.046]],
        }
    }

    const fn white(self) -> [f64; 2] {
        match self {
            Self::DciP3 => [0.314, 0.351],
            _ => D65,
        }
    }
}

const D65: [f64; 2] = [0.3127, 0.3290];

/// A 3x3 matrix in rows.
pub(in crate::pictures) type Matrix = [[f64; 3]; 3];

/// The product of `matrix` and the column `vector`.
pub(in crate::pictures) fn apply(matrix: &Matrix, vector: [f64; 3]) -> [f64; 3] {
    matrix.map(|row| row[0] * vector[0] + row[1] * vector[1] + row[2] * vector[2])
}

fn multiply(left: &Matrix, right: &Matrix) -> Matrix {
    left.map(|row| {
        [0, 1, 2].map(|column| {
            row[0] * right[0][column] + row[1] * right[1][column] + row[2] * right[2][column]
        })
    })
}

fn cross(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    [
        left[1] * right[2] - left[2] * right[1],
        left[2] * right[0] - left[0] * right[2],
        left[0] * right[1] - left[1] * right[0],
    ]
}

/// The matrices of real primaries are never singular.
fn invert(matrix: &Matrix) -> Matrix {
    let [first, second, third] = *matrix;
    let columns = [
        cross(second, third),
        cross(third, first),
        cross(first, second),
    ];
    let determinant =
        first[0] * columns[0][0] + first[1] * columns[0][1] + first[2] * columns[0][2];
    [0, 1, 2].map(|row| columns.map(|column| column[row] / determinant))
}

/// CIE XYZ of a chromaticity at Y = 1.
fn xyz([x, y]: [f64; 2]) -> [f64; 3] {
    [x / y, 1.0, (1.0 - x - y) / y]
}

/// Linear RGB to CIE XYZ, with white at Y = 1.
pub(in crate::pictures) fn rgb_to_xyz(primaries: Primaries) -> Matrix {
    let [red, green, blue] = primaries.chromaticities().map(xyz);
    let columns = [0, 1, 2].map(|row| [red[row], green[row], blue[row]]);
    let scale = apply(&invert(&columns), xyz(primaries.white()));
    columns.map(|row| [0, 1, 2].map(|column| row[column] * scale[column]))
}

/// The Bradford cone response matrix, as in the ICC profiles that `decode::color` reads.
const BRADFORD: Matrix = [
    [0.8951, 0.2664, -0.1614],
    [-0.7502, 1.7135, 0.0367],
    [0.0389, -0.0685, 1.0296],
];

fn adaptation(source: [f64; 2], target: [f64; 2]) -> Matrix {
    let (from, to) = (apply(&BRADFORD, xyz(source)), apply(&BRADFORD, xyz(target)));
    let gains = [0, 1, 2].map(|row| {
        let mut line = [0.0; 3];
        line[row] = to[row] / from[row];
        line
    });
    multiply(&invert(&BRADFORD), &multiply(&gains, &BRADFORD))
}

/// Linear RGB of `source` to linear RGB of `target`, white to white.
pub(in crate::pictures) fn conversion(source: Primaries, target: Primaries) -> Matrix {
    let adapted = multiply(
        &adaptation(source.white(), target.white()),
        &rgb_to_xyz(source),
    );
    multiply(&invert(&rgb_to_xyz(target)), &adapted)
}

#[cfg(test)]
mod tests {
    use super::{Primaries, conversion, multiply, rgb_to_xyz};

    #[test]
    fn primaries_give_known_matrices() {
        let to_bt709 = conversion(Primaries::Bt2020, Primaries::Bt709);
        let expected = [
            [1.6605, -0.5876, -0.0728],
            [-0.1246, 1.1329, -0.0083],
            [-0.0182, -0.1006, 1.1187],
        ];
        for (row, expected) in to_bt709.iter().zip(expected) {
            for (value, expected) in row.iter().zip(expected) {
                assert!((value - expected).abs() < 1e-4, "{to_bt709:?}");
            }
        }
        let luma = rgb_to_xyz(Primaries::Bt709)[1];
        assert!((luma[0] - 0.2126).abs() < 1e-4 && (luma[1] - 0.7152).abs() < 1e-4);
        let round_trip = multiply(
            &conversion(Primaries::DisplayP3, Primaries::Bt709),
            &conversion(Primaries::Bt709, Primaries::DisplayP3),
        );
        for (row, line) in round_trip.iter().enumerate() {
            for (column, value) in line.iter().enumerate() {
                let identity = if row == column { 1.0 } else { 0.0 };
                assert!((value - identity).abs() < 1e-9);
            }
        }
    }
}
