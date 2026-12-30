//! Turns the slider values into the matrix and the curve the driver takes.

use std::collections::BTreeMap;

use crate::settings::{Part, SLIDERS, slider_by_key};

type Matrix = [[f64; 3]; 3];

/// Share of red, green and blue in the lightness of a color (Rec. 709).
const LIGHTNESS: [f64; 3] = [0.2126, 0.7152, 0.0722];

/// Slider values by key; a missing one is normal.
pub type Values = BTreeMap<String, f64>;

fn value(values: &Values, key: &str) -> f64 {
    let normal = slider_by_key(key).map_or(0.0, |s| s.normal);
    values.get(key).copied().unwrap_or(normal)
}

fn is_normal(values: &Values, part: Part) -> bool {
    SLIDERS.iter().filter(|s| s.part == part).all(|s| value(values, s.key) == s.normal)
}

/// The content of the driver's `CTM` property, or `None` when nothing changes.
pub fn matrix(values: &Values) -> Option<Vec<u8>> {
    if is_normal(values, Part::Matrix) {
        return None;
    }
    let m = combined(values);
    Some(m.iter().flatten().flat_map(|v| fixed_point(*v).to_ne_bytes()).collect())
}

/// The content of the driver's `DEGAMMA_LUT` property with `size` entries, or
/// `None` when nothing changes.
pub fn curve(values: &Values, size: usize) -> Option<Vec<u8>> {
    if is_normal(values, Part::Curve) || size < 2 {
        return None;
    }
    let mut out = Vec::with_capacity(size * 8);
    for i in 0..size {
        let level = curve_point(values, i as f64 / (size - 1) as f64);
        let entry = (level * 65535.0).round() as u16;
        // Red, green and blue must be equal; the fourth value is reserved.
        for v in [entry, entry, entry, 0] {
            out.extend(v.to_ne_bytes());
        }
    }
    Some(out)
}

fn curve_point(values: &Values, x: f64) -> f64 {
    let curved = x.powf(1.0 / value(values, "gamma"));
    let spread = (curved - 0.5) * value(values, "contrast") / 100.0 + 0.5;
    (spread + value(values, "brightness") / 100.0).clamp(0.0, 1.0)
}

fn combined(values: &Values) -> Matrix {
    let color = multiply(
        &hue(value(values, "hue")),
        &saturation(value(values, "saturation") / 100.0),
    );
    let white = white_balance(value(values, "warmth"), value(values, "tint") / 100.0);
    std::array::from_fn(|r| std::array::from_fn(|c| white[r] * color[r][c]))
}

/// Sign and magnitude with 32 fractional bits, as `struct drm_color_ctm` wants.
fn fixed_point(v: f64) -> u64 {
    let magnitude = (v.abs() * (1u64 << 32) as f64).round() as u64;
    if v < 0.0 && magnitude > 0 { magnitude | 1 << 63 } else { magnitude }
}

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|i| a[r][i] * b[i][c]).sum()))
}

fn saturation(s: f64) -> Matrix {
    std::array::from_fn(|r| {
        std::array::from_fn(|c| (1.0 - s) * LIGHTNESS[c] + if r == c { s } else { 0.0 })
    })
}

/// Turns the colors around the gray axis and keeps gray and lightness as they are.
fn hue(degrees: f64) -> Matrix {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let [lr, lg, lb] = LIGHTNESS;
    let red = [-lr, -lg, 1.0 - lb];
    let blue = [lr - 1.0, lg, lb];
    // Chosen so that the lightness of the sine part is zero in every column.
    let green: [f64; 3] = std::array::from_fn(|c| -(lr * red[c] + lb * blue[c]) / lg);
    let sine = [red, green, blue];
    std::array::from_fn(|r| {
        std::array::from_fn(|c| {
            let gray = LIGHTNESS[c];
            let own = if r == c { 1.0 } else { 0.0 };
            gray + cos * (own - gray) + sin * sine[r][c]
        })
    })
}

/// Factors for red, green and blue. None is above 1, so white never clips.
fn white_balance(kelvin: f64, tint: f64) -> [f64; 3] {
    let (now, neutral) = (black_body(kelvin), black_body(6500.0));
    let mut gains: [f64; 3] = std::array::from_fn(|i| {
        // The matrix works on encoded values, the light is linear.
        (now[i] / neutral[i]).max(0.0).powf(1.0 / 2.2)
    });
    let strength = 0.3 * tint.abs();
    if tint > 0.0 {
        gains[1] *= 1.0 - strength;
    } else {
        gains[0] *= 1.0 - strength;
        gains[2] *= 1.0 - strength;
    }
    let highest = gains.iter().copied().fold(f64::MIN, f64::max);
    gains.map(|g| g / highest)
}

/// Linear sRGB of a glowing body, from the cubic approximation of the
/// Planckian locus by Kim et al. (valid from 1667 to 25000 K).
fn black_body(kelvin: f64) -> [f64; 3] {
    let t = 1000.0 / kelvin;
    let x = if kelvin <= 4000.0 {
        -0.2661239 * t.powi(3) - 0.2343589 * t.powi(2) + 0.8776956 * t + 0.179910
    } else {
        -3.0258469 * t.powi(3) + 2.1070379 * t.powi(2) + 0.2226347 * t + 0.240390
    };
    let y = if kelvin <= 2222.0 {
        -1.1063814 * x.powi(3) - 1.34811020 * x.powi(2) + 2.18555832 * x - 0.20219683
    } else if kelvin <= 4000.0 {
        -0.9549476 * x.powi(3) - 1.37418593 * x.powi(2) + 2.09137015 * x - 0.16748867
    } else {
        3.0817580 * x.powi(3) - 5.87338670 * x.powi(2) + 3.75112997 * x - 0.37001483
    };
    let (cx, cz) = (x / y, (1.0 - x - y) / y);
    [
        3.2406 * cx - 1.5372 - 0.4986 * cz,
        -0.9689 * cx + 1.8758 + 0.0415 * cz,
        0.0557 * cx - 0.2040 + 1.0570 * cz,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(pairs: &[(&str, f64)]) -> Values {
        pairs.iter().map(|(k, v)| (k.to_string(), *v)).collect()
    }

    fn apply(m: &Matrix, rgb: [f64; 3]) -> [f64; 3] {
        std::array::from_fn(|r| (0..3).map(|c| m[r][c] * rgb[c]).sum())
    }

    fn close(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-9)
    }

    fn entries(curve: &[u8]) -> Vec<[u16; 4]> {
        curve
            .chunks(8)
            .map(|e| std::array::from_fn(|i| u16::from_ne_bytes([e[i * 2], e[i * 2 + 1]])))
            .collect()
    }

    #[test]
    fn normal_values_give_nothing() {
        let v = with(&[("saturation", 100.0), ("hue", 0.0), ("gamma", 1.0)]);
        assert_eq!(matrix(&v), None);
        assert_eq!(curve(&v, 129), None);
    }

    #[test]
    fn each_part_only_reacts_to_its_own_sliders() {
        let v = with(&[("saturation", 150.0)]);
        assert!(matrix(&v).is_some() && curve(&v, 129).is_none());
        let v = with(&[("contrast", 80.0)]);
        assert!(matrix(&v).is_none() && curve(&v, 129).is_some());
    }

    #[test]
    fn zero_saturation_is_gray() {
        let out = apply(&combined(&with(&[("saturation", 0.0)])), [0.9, 0.2, 0.4]);
        assert!(close(out, [out[0]; 3]));
    }

    #[test]
    fn saturation_and_hue_keep_gray_and_lightness() {
        for (s, h) in [(0.0, 0.0), (160.0, 0.0), (100.0, 90.0), (200.0, -135.0)] {
            let m = combined(&with(&[("saturation", s), ("hue", h)]));
            assert!(close(apply(&m, [0.5; 3]), [0.5; 3]), "{s} {h}");
            let rgb = [0.7, 0.3, 0.5];
            let light = |c: [f64; 3]| -> f64 { c.iter().zip(LIGHTNESS).map(|(a, b)| a * b).sum() };
            assert!((light(apply(&m, rgb)) - light(rgb)).abs() < 1e-9, "{s} {h}");
        }
    }

    #[test]
    fn warm_is_less_blue_and_cool_is_less_red() {
        let warm = white_balance(3000.0, 0.0);
        assert!(warm[0] == 1.0 && warm[1] < 1.0 && warm[2] < warm[1]);
        let cool = white_balance(10000.0, 0.0);
        assert!(cool[2] == 1.0 && cool[0] < cool[1]);
        assert!(close(white_balance(6500.0, 0.0), [1.0; 3]));
    }

    #[test]
    fn warmth_changes_evenly_across_the_formula_seam() {
        let mut last = white_balance(3000.0, 0.0)[2];
        for k in (3100..=6500).step_by(100) {
            let blue = white_balance(k as f64, 0.0)[2];
            assert!(blue > last && blue - last < 0.03, "{k} K: {last} to {blue}");
            last = blue;
        }
    }

    #[test]
    fn tint_moves_between_green_and_magenta() {
        let magenta = white_balance(6500.0, 1.0);
        assert!(magenta[1] < magenta[0] && magenta[0] == 1.0);
        let green = white_balance(6500.0, -1.0);
        assert!(green[1] == 1.0 && green[0] < 1.0 && green[2] < 1.0);
    }

    #[test]
    fn fixed_point_uses_a_sign_bit() {
        assert_eq!(fixed_point(1.0), 1 << 32);
        assert_eq!(fixed_point(-0.5), (1 << 63) | (1 << 31));
        assert_eq!(fixed_point(-0.0), 0);
    }

    #[test]
    fn curve_never_falls_and_has_equal_channels_at_every_extreme() {
        for b in [-50.0, 0.0, 50.0] {
            for c in [50.0, 100.0, 150.0] {
                for g in [0.5, 1.0, 2.0] {
                    let v = with(&[("brightness", b), ("contrast", c), ("gamma", g)]);
                    let Some(bytes) = curve(&v, 129) else { continue };
                    let e = entries(&bytes);
                    assert_eq!(e.len(), 129);
                    assert!(e.windows(2).all(|w| w[0][0] <= w[1][0]));
                    assert!(e.iter().all(|x| x[0] == x[1] && x[1] == x[2] && x[3] == 0));
                }
            }
        }
    }

    #[test]
    fn the_window_stays_readable_at_every_extreme() {
        for b in [-50.0, 50.0] {
            for c in [50.0, 150.0] {
                for g in [0.5, 2.0] {
                    let v = with(&[("brightness", b), ("contrast", c), ("gamma", g)]);
                    let (black, white) = (curve_point(&v, 0.0), curve_point(&v, 1.0));
                    assert!(white >= 0.25 && white - black >= 0.2, "{v:?}: {black} {white}");
                }
            }
        }
    }
}
