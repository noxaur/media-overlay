//! A Gaussian blur of a coverage mask, as three box blurs (within a percent of the real thing, and its cost
//! doesn't grow with the radius). Blurred shapes and shadows are one colour, so only coverage needs blurring.

/// Box widths whose passes add up to a Gaussian of `sigma` (the "boxes for Gauss" recipe).
fn box_sizes(sigma: f64, passes: usize) -> Vec<usize> {
    let n = passes as f64;
    let ideal = (12.0 * sigma * sigma / n + 1.0).sqrt();
    let mut lower = ideal.floor() as usize;
    if lower.is_multiple_of(2) {
        lower = lower.saturating_sub(1).max(1);
    }
    let upper = lower + 2;
    let l = lower as f64;
    let m = ((12.0 * sigma * sigma - n * l * l - 4.0 * n * l - 3.0 * n) / (-4.0 * l - 4.0)).round().max(0.0) as usize;
    (0..passes).map(|i| if i < m { lower } else { upper }).collect()
}

/// Blurs `data` (`w × h`, row by row) in place. Outside counts as empty.
pub fn gaussian(data: &mut [f32], w: usize, h: usize, sigma: f64) {
    if w == 0 || h == 0 || sigma < 0.2 {
        return;
    }
    let mut scratch = vec![0.0f32; data.len()];
    if sigma < 3.0 {
        // Small blurs (soft edges, contact shadows) would show the boxes' rounding: the real curve, applied
        // directly. Only pixels near a change in the input need it, so flat areas are copied.
        let r = (sigma * 3.0).ceil() as usize;
        let mut k: Vec<f32> = (0..=2 * r).map(|i| (-((i as f64 - r as f64).powi(2)) / (2.0 * sigma * sigma)).exp() as f32).collect();
        let sum: f32 = k.iter().sum();
        k.iter_mut().for_each(|v| *v /= sum);
        for y in 0..h {
            convolve(&data[y * w..(y + 1) * w], &mut scratch[y * w..(y + 1) * w], &k);
        }
        convolve_rows(&scratch, data, w, h, &k);
        return;
    }
    for size in box_sizes(sigma, 3) {
        let r = size / 2;
        for y in 0..h {
            box_line(&data[y * w..(y + 1) * w], &mut scratch[y * w..(y + 1) * w], r);
        }
        box_rows(&scratch, data, w, h, r);
    }
}

/// The vertical pass of `convolve`: each output row is a weighted sum of whole rows, so it runs along
/// memory (and in vector registers). Empty rows are skipped.
fn convolve_rows(src: &[f32], dst: &mut [f32], w: usize, h: usize, k: &[f32]) {
    let r = k.len() / 2;
    let empty: Vec<bool> = src.chunks_exact(w).map(|row| row.iter().all(|v| *v == 0.0)).collect();
    for y in 0..h {
        let out = &mut dst[y * w..(y + 1) * w];
        out.fill(0.0);
        for (j, &kj) in k.iter().enumerate() {
            let Some(sy) = (y + j).checked_sub(r) else { continue };
            if sy >= h || empty[sy] {
                continue;
            }
            for (o, v) in out.iter_mut().zip(&src[sy * w..(sy + 1) * w]) {
                *o += kj * v;
            }
        }
    }
}

/// One vertical box blur of radius `r`, a row at a time with running column sums.
fn box_rows(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize) {
    let k = 1.0 / (2 * r + 1) as f32;
    let mut sums = vec![0.0f32; w];
    for y in 0..=r.min(h - 1) {
        for (s, v) in sums.iter_mut().zip(&src[y * w..(y + 1) * w]) {
            *s += v;
        }
    }
    for y in 0..h {
        for (o, s) in dst[y * w..(y + 1) * w].iter_mut().zip(&sums) {
            *o = s * k;
        }
        if y + r + 1 < h {
            for (s, v) in sums.iter_mut().zip(&src[(y + r + 1) * w..(y + r + 2) * w]) {
                *s += v;
            }
        }
        if y >= r {
            for (s, v) in sums.iter_mut().zip(&src[(y - r) * w..(y - r + 1) * w]) {
                *s -= v;
            }
        }
    }
}

/// `src` convolved with the symmetric kernel `k` (odd length, centred). Where the input is flat for the
/// kernel's whole reach the output is that same value, so only stretches near a change are convolved.
fn convolve(src: &[f32], dst: &mut [f32], k: &[f32]) {
    let n = src.len();
    let r = k.len() / 2;
    dst.copy_from_slice(src);
    // Outside the line counts as empty, so its ends are changes too when they aren't.
    let at = |i: usize| if i == 0 || i > n { 0.0 } else { src[i - 1] };
    let mut done = 0usize;
    for i in 0..=n {
        // A change between pixel i - 1 and pixel i?
        if at(i) == at(i + 1) {
            continue;
        }
        let lo = i.saturating_sub(r + 1).max(done);
        let hi = (i + r).min(n);
        for x in lo..hi {
            let (a, b) = (x.saturating_sub(r), (x + r).min(n - 1));
            dst[x] = (a..=b).map(|j| src[j] * k[j + r - x]).sum();
        }
        done = done.max(hi);
    }
}

/// One box blur of radius `r` along a line.
fn box_line(src: &[f32], dst: &mut [f32], r: usize) {
    let n = src.len();
    let k = 1.0 / (2 * r + 1) as f32;
    let mut sum: f32 = src[..=r.min(n - 1)].iter().sum();
    for x in 0..n {
        dst[x] = sum * k;
        if x + r + 1 < n {
            sum += src[x + r + 1];
        }
        if x >= r {
            sum -= src[x - r];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_boxes_match_the_variance() {
        for sigma in [3.0, 4.0, 10.0] {
            let var: f64 = box_sizes(sigma, 3).iter().map(|&s| ((s * s) as f64 - 1.0) / 12.0).sum();
            assert!((var.sqrt() - sigma).abs() / sigma < 0.1, "{sigma}: {}", var.sqrt());
        }
    }

    #[test]
    fn the_sparse_kernel_matches_a_full_one() {
        let k: Vec<f32> = [1.0, 4.0, 6.0, 4.0, 1.0].iter().map(|v| v / 16.0).collect();
        let src = [0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 0.5, 0.0, 0.0, 0.0, 0.0, 1.0];
        let mut fast = [0.0f32; 14];
        convolve(&src, &mut fast, &k);
        for x in 0..14usize {
            let full: f32 = (0..14usize).filter(|j| j.abs_diff(x) <= 2).map(|j| src[j] * k[j + 2 - x]).sum();
            assert!((fast[x] - full).abs() < 1e-6, "{x}: {} vs {full}", fast[x]);
        }
    }

    #[test]
    fn a_blur_keeps_the_total() {
        let (w, h) = (40, 40);
        let mut d = vec![0.0f32; w * h];
        for y in 15..25 {
            for x in 15..25 {
                d[y * w + x] = 1.0;
            }
        }
        gaussian(&mut d, w, h, 3.0);
        let total: f32 = d.iter().sum();
        assert!((total - 100.0).abs() < 0.5, "{total}");
        assert!(d[20 * w + 12] > 0.05);
    }
}
