//! How a new colour combines with what's already there, on premultiplied colours.
//! The separable modes follow the W3C compositing spec; the rest are Porter–Duff.

use overlay_draw::BlendMode;

use crate::shade::Rgba;

/// `src` over `dst` with `mode`, before coverage (see `blend_cov`).
#[inline]
pub fn blend(mode: BlendMode, s: Rgba, d: Rgba) -> Rgba {
    let (sa, da) = (s[3], d[3]);
    match mode {
        BlendMode::Normal => {
            let k = 1.0 - sa;
            [s[0] + d[0] * k, s[1] + d[1] * k, s[2] + d[2] * k, sa + da * k]
        }
        BlendMode::PlusLighter => [(s[0] + d[0]).min(1.0), (s[1] + d[1]).min(1.0), (s[2] + d[2]).min(1.0), (sa + da).min(1.0)],
        BlendMode::DestinationIn => [d[0] * sa, d[1] * sa, d[2] * sa, da * sa],
        BlendMode::DestinationOut => {
            let k = 1.0 - sa;
            [d[0] * k, d[1] * k, d[2] * k, da * k]
        }
        BlendMode::SourceAtop => {
            let k = 1.0 - sa;
            [s[0] * da + d[0] * k, s[1] * da + d[1] * k, s[2] * da + d[2] * k, da]
        }
        BlendMode::Copy => s,
        BlendMode::Multiply => {
            let (ks, kd) = (1.0 - da, 1.0 - sa);
            let f = |c: usize| s[c] * ks + d[c] * kd + s[c] * d[c];
            [f(0), f(1), f(2), sa + da - sa * da]
        }
        BlendMode::Screen => [s[0] + d[0] - s[0] * d[0], s[1] + d[1] - s[1] * d[1], s[2] + d[2] - s[2] * d[2], sa + da - sa * da],
        _ => {
            // B(cs, cd) on unpremultiplied colours, weighted by both alphas.
            let b: fn(f32, f32) -> f32 = match mode {
                BlendMode::Overlay => |cs, cd| hard_light(cd, cs),
                BlendMode::Darken => |cs, cd| cs.min(cd),
                BlendMode::Lighten => |cs, cd| cs.max(cd),
                BlendMode::ColorDodge => |cs, cd| {
                    if cd <= 0.0 {
                        0.0
                    } else if cs >= 1.0 {
                        1.0
                    } else {
                        (cd / (1.0 - cs)).min(1.0)
                    }
                },
                BlendMode::SoftLight => soft_light,
                _ => hard_light,
            };
            let (ks, kd) = (1.0 - da, 1.0 - sa);
            let un = |c: f32, a: f32| if a > 0.0 { (c / a).min(1.0) } else { 0.0 };
            let f = |c: usize| s[c] * ks + d[c] * kd + sa * da * b(un(s[c], sa), un(d[c], da));
            [f(0), f(1), f(2), sa + da - sa * da]
        }
    }
}

fn hard_light(cs: f32, cd: f32) -> f32 {
    if cs <= 0.5 {
        cd * 2.0 * cs
    } else {
        let s = 2.0 * cs - 1.0;
        cd + s - cd * s
    }
}

fn soft_light(cs: f32, cd: f32) -> f32 {
    if cs <= 0.5 {
        cd - (1.0 - 2.0 * cs) * cd * (1.0 - cd)
    } else {
        let dd = if cd <= 0.25 { ((16.0 * cd - 12.0) * cd + 4.0) * cd } else { cd.sqrt() };
        cd + (2.0 * cs - 1.0) * (dd - cd)
    }
}

/// `blend`, applied to the fraction `cov` of the pixel: the rest keeps what was there.
#[inline]
pub fn blend_cov(mode: BlendMode, s: Rgba, d: Rgba, cov: f32) -> Rgba {
    if mode == BlendMode::Normal {
        let s = [s[0] * cov, s[1] * cov, s[2] * cov, s[3] * cov];
        let k = 1.0 - s[3];
        return [s[0] + d[0] * k, s[1] + d[1] * k, s[2] + d[2] * k, s[3] + d[3] * k];
    }
    let b = blend(mode, s, d);
    [d[0] + (b[0] - d[0]) * cov, d[1] + (b[1] - d[1]) * cov, d[2] + (b[2] - d[2]) * cov, d[3] + (b[3] - d[3]) * cov]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normal_is_source_over() {
        let b = blend(BlendMode::Normal, [0.5, 0.0, 0.0, 0.5], [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(b, [0.5, 0.0, 0.5, 1.0]);
    }

    #[test]
    fn multiply_with_white_keeps_the_colour() {
        let b = blend(BlendMode::Multiply, [1.0, 1.0, 1.0, 1.0], [0.2, 0.4, 0.6, 1.0]);
        assert!((b[0] - 0.2).abs() < 1e-6 && (b[2] - 0.6).abs() < 1e-6);
    }

    #[test]
    fn screen_with_black_keeps_the_colour() {
        let b = blend(BlendMode::Screen, [0.0, 0.0, 0.0, 1.0], [0.2, 0.4, 0.6, 1.0]);
        assert!((b[1] - 0.4).abs() < 1e-6);
    }

    #[test]
    fn partial_coverage_mixes_toward_the_original() {
        let b = blend_cov(BlendMode::Copy, [1.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 1.0], 0.25);
        assert_eq!(b, [0.25, 0.0, 0.75, 1.0]);
    }
}
