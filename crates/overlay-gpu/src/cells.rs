//! Paths to cells: how the fill shader gets exact area coverage without a stencil or MSAA.
//!
//! A shape's outline (straight segments in device pixels) is cut into a grid of `CELL_W × CELL_H` cells.
//! Each cell lists the segments that cross it, clipped to its band of rows, and carries, per row, the
//! winding of every segment that lies wholly to its left (the "backdrop"). A pixel's coverage is then its
//! backdrop plus each listed segment's exact share of the pixel's area (see `seg_area` in `fill.frag`), so
//! a pixel deep inside a shape does no work at all, and one on an edge looks only at the few segments near
//! it. Cells with nothing in them are left out.

use crate::flatten::Poly;
use crate::irect::IRect;

use crate::frame::{CellRec, Data, NONE};

pub const CELL_W: i32 = 32;
pub const CELL_H: i32 = 16;

/// Where a binned shape's cells are: a `cols × rows` grid from `(x0, y0)`, starting at `first` in the
/// frame's cells.
#[derive(Clone, Copy, Debug)]
pub struct Grid {
    pub x0: i32,
    pub y0: i32,
    pub cols: u32,
    pub rows: u32,
    pub first: u32,
    /// The pixels the grid stands for exactly (its last cells reach past it).
    pub area: IRect,
}

impl Grid {
    pub fn cell_origin(&self, i: u32) -> (i32, i32) {
        (self.x0 + (i % self.cols) as i32 * CELL_W, self.y0 + (i / self.cols) as i32 * CELL_H)
    }
}

/// The device bounds of `polys`.
pub fn bounds(polys: &[Poly]) -> IRect {
    IRect::covering(polys.iter().flat_map(|p| p.pts.iter().copied()))
}

/// One segment, oriented as drawn.
#[derive(Clone, Copy)]
struct Seg {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Seg {
    fn x_at(&self, y: f64) -> f64 {
        self.x0 + (self.x1 - self.x0) * (y - self.y0) / (self.y1 - self.y0)
    }

    /// The part with y in `lo..hi`, still oriented as drawn.
    fn clip_y(&self, lo: f64, hi: f64) -> Option<Seg> {
        // Most ribbon edges fit in one band. Keep the original endpoints
        // instead of reconstructing both with a division.
        if self.y0 == self.y1 {
            return None;
        }
        if self.y0 >= lo && self.y0 <= hi && self.y1 >= lo && self.y1 <= hi {
            return Some(*self);
        }
        let (ya, yb) = (self.y0.min(self.y1), self.y0.max(self.y1));
        let (a, b) = (ya.max(lo), yb.min(hi));
        if b <= a {
            return None;
        }
        let (pa, pb) = ((self.x_at(a), a), (self.x_at(b), b));
        Some(if self.y0 <= self.y1 { Seg { x0: pa.0, y0: pa.1, x1: pb.0, y1: pb.1 } } else { Seg { x0: pb.0, y0: pb.1, x1: pa.0, y1: pa.1 } })
    }
}

/// What `bin` works in, kept between shapes so it allocates only when a shape is bigger than any before.
#[derive(Default)]
pub struct Scratch {
    pairs: Vec<(u32, [f32; 4])>,
    delta: Vec<f32>,
    counts: Vec<u32>,
}

/// Index short edge lists by scanline for animated outlines. Preserve the original
/// summation order and use the exact same f32 endpoints as the fragment shader.
/// A long list uses the general path, so even self-intersections are never truncated.
pub fn index_rows(data: &mut Data, cell: u32, y: i32) {
    let c = &mut data.cells[cell as usize];
    if !(4..=32).contains(&c.seg_count) {
        return;
    }
    // Toggle each edge at the first included row and just past the last.
    // The extra slot handles edges ending at the bottom of the cell.
    let mut changes = [0u32; CELL_H as usize + 1];
    let first = c.seg_off as usize;
    for (i, &[_, a, _, b]) in data.segs[first..first + c.seg_count as usize].iter().enumerate() {
        let lo = (a.min(b).floor() as i32 - y).clamp(0, CELL_H) as usize;
        let hi = (a.max(b).ceil() as i32 - y).clamp(0, CELL_H) as usize;
        changes[lo] ^= 1 << i;
        changes[hi] ^= 1 << i;
    }
    c.rows = data.words.len() as u32;
    let mut active = 0;
    let rows = &mut changes[..CELL_H as usize];
    for mask in rows.iter_mut() {
        active ^= *mask;
        *mask = active;
    }
    data.words.extend_from_slice(rows);
}

/// Bins `polys` (each closed implicitly) over `region`. With `all`, the grid covers the whole region (a
/// blend that also changes what lies outside the shape needs every pixel); otherwise only where the shape
/// is. Returns None when there's nothing to draw.
pub fn bin(polys: &[Poly], region: IRect, all: bool, out: &mut Data) -> Option<Grid> {
    if region.is_empty() {
        return None;
    }
    let area = if all { region } else { bounds(polys).intersect(&region) };
    if area.is_empty() {
        return None;
    }
    let cols = (area.width() + CELL_W - 1) / CELL_W;
    let rows = (area.height() + CELL_H - 1) / CELL_H;
    let (ax0, ay0) = (area.x0 as f64, area.y0 as f64);
    let (ax1, ay1) = (area.x1 as f64, area.y1 as f64);
    let ncell = (cols * rows) as usize;

    // Segments per cell, and per band each row's winding change at each column boundary.
    let Scratch { pairs, delta, counts } = &mut out.scratch;
    pairs.clear();
    counts.clear();
    counts.resize(ncell + 1, 0);
    delta.clear();
    delta.resize((rows * (cols + 1) * CELL_H) as usize, 0.0);
    let mut add_backdrop = |band: i32, col: i32, s: &Seg| {
        if col > cols - 1 {
            return;
        }
        let col = col.max(0);
        let by0 = ay0 + (band * CELL_H) as f64;
        let sign = if s.y1 > s.y0 { 1.0 } else { -1.0 };
        let (ya, yb) = (s.y0.min(s.y1), s.y0.max(s.y1));
        let r0 = ((ya - by0).floor() as i32).max(0);
        let r1 = ((yb - by0).ceil() as i32).min(CELL_H);
        if r0 >= r1 {
            return;
        }
        let start = ((band * (cols + 1) + col) * CELL_H) as usize;
        let covered = &mut delta[start + r0 as usize..start + r1 as usize];
        if covered.len() == 1 {
            covered[0] += (sign * (yb - ya)) as f32;
            return;
        }
        // clip_y has already clipped the segment to this band. Only its first
        // and last rows can have fractional height. Keep their subtraction in f64.
        let last = covered.len() - 1;
        covered[0] += (sign * (by0 + r0 as f64 + 1.0 - ya)) as f32;
        covered[last] += (sign * (yb - (by0 + (r1 - 1) as f64))) as f32;
        for value in &mut covered[1..last] {
            *value += sign as f32;
        }
    };

    let mut push = |s: Seg| {
        // Most short ribbon edges lie inside one cell and need no clipping.
        let (xmin, xmax) = (s.x0.min(s.x1), s.x0.max(s.x1));
        let (ymin, ymax) = (s.y0.min(s.y1), s.y0.max(s.y1));
        if xmin >= ax0 && xmax > ax0 && xmax < ax1 && ymin >= ay0 && ymax <= ay1 {
            let band = ((ymin - ay0) / CELL_H as f64) as i32;
            let col = ((xmin - ax0) / CELL_W as f64) as i32;
            if ymax <= ay0 + ((band + 1) * CELL_H) as f64 && xmax < ax0 + ((col + 1) * CELL_W) as f64 {
                let cell = (band * cols + col) as u32;
                counts[cell as usize + 1] += 1;
                pairs.push((cell, [s.x0 as f32, s.y0 as f32, s.x1 as f32, s.y1 as f32]));
                add_backdrop(band, col + 1, &s);
                return;
            }
        }
        // Rows outside the area never show; the part right of it adds nothing to any pixel in it.
        let Some(s) = s.clip_y(ay0, ay1) else { return };
        // The part left of the area covers every pixel in it fully: lay it along the area's left edge.
        let parts: [Option<Seg>; 2] = if s.x0.min(s.x1) >= ax0 {
            [Some(s), None]
        } else if s.x0.max(s.x1) <= ax0 {
            [Some(Seg { x0: ax0, x1: ax0, ..s }), None]
        } else {
            let t = (ax0 - s.x0) / (s.x1 - s.x0);
            let ym = s.y0 + (s.y1 - s.y0) * t;
            let a = Seg { x0: s.x0, y0: s.y0, x1: ax0, y1: ym };
            let b = Seg { x0: ax0, y0: ym, x1: s.x1, y1: s.y1 };
            let flat = |q: Seg| if q.x0 < ax0 || q.x1 < ax0 { Seg { x0: ax0, x1: ax0, ..q } } else { q };
            [Some(flat(a)), Some(flat(b))]
        };
        for s in parts.into_iter().flatten() {
            if s.y0 == s.y1 || s.x0.min(s.x1) >= ax1 {
                continue;
            }
            let (ya, yb) = (s.y0.min(s.y1), s.y0.max(s.y1));
            let b0 = (((ya - ay0) / CELL_H as f64).floor() as i32).max(0);
            let b1 = (((yb - ay0) / CELL_H as f64).ceil() as i32).min(rows);
            for band in b0..b1 {
                let by0 = ay0 + (band * CELL_H) as f64;
                let Some(q) = s.clip_y(by0, by0 + CELL_H as f64) else { continue };
                let (xmin, xmax) = (q.x0.min(q.x1), q.x0.max(q.x1));
                if xmax <= ax0 {
                    // Wholly left of every pixel: only a backdrop.
                    add_backdrop(band, 0, &q);
                    continue;
                }
                let c0 = (((xmin - ax0) / CELL_W as f64).floor() as i32).clamp(0, cols - 1);
                let c1 = (((xmax - ax0) / CELL_W as f64).floor() as i32).clamp(0, cols - 1);
                // The GPU reads f32 endpoints. Keep winding calculations in f64.
                let endpoints = [q.x0 as f32, q.y0 as f32, q.x1 as f32, q.y1 as f32];
                for c in c0..=c1 {
                    let cell = (band * cols + c) as u32;
                    counts[cell as usize + 1] += 1;
                    pairs.push((cell, endpoints));
                }
                add_backdrop(band, c1 + 1, &q);
            }
        }
    };

    for p in polys {
        let n = p.pts.len();
        if n < 2 {
            continue;
        }
        for (a, b) in p.pts.iter().zip(p.pts[1..].iter().chain(&p.pts[..1])) {
            if a.y != b.y && a.x.is_finite() && a.y.is_finite() && b.x.is_finite() && b.y.is_finite() {
                push(Seg { x0: a.x, y0: a.y, x1: b.x, y1: b.y });
            }
        }
    }

    // Each cursor starts at the first segment for its cell. Advancing it
    // during the stable scatter leaves the end offsets for the cell records.
    let mut next = 0;
    for cursor in &mut counts[1..] {
        let count = *cursor;
        *cursor = next;
        next += count;
    }
    let seg_base = out.segs.len() as u32;
    out.segs.resize(out.segs.len() + pairs.len(), [0.0; 4]);
    for &(cell, endpoints) in pairs.iter() {
        let cursor = &mut counts[cell as usize + 1];
        out.segs[(seg_base + *cursor) as usize] = endpoints;
        *cursor += 1;
    }

    let first = out.cells.len() as u32;
    let mut row = [0.0f32; CELL_H as usize];
    for band in 0..rows {
        row.fill(0.0);
        for col in 0..cols {
            let d = ((band * (cols + 1) + col) * CELL_H) as usize;
            let change = &delta[d..d + CELL_H as usize];
            let mut any = false;
            for (v, add) in row.iter_mut().zip(change) {
                *v += *add;
                any |= v.abs() > 1e-6;
            }
            let backdrop = if any {
                let at = out.words.len() as u32;
                out.words.extend(row.iter().map(|v| v.to_bits()));
                at
            } else {
                NONE
            };
            let i = (band * cols + col) as usize;
            out.cells.push(CellRec { seg_off: seg_base + counts[i], seg_count: counts[i + 1] - counts[i], backdrop, rows: NONE });
        }
    }
    Some(Grid { x0: area.x0, y0: area.y0, cols: cols as u32, rows: rows as u32, first, area })
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay_core::geom::pt;

    #[test]
    fn row_masks_include_both_directions_and_all_32_bits() {
        let mut data = Data::default();
        data.segs = vec![[0., 22., 1., 23.]; 33];
        data.segs[0] = [0., 21.5, 1., 20.];
        data.segs[31] = [0., 20.75, 1., 22.25];
        data.cells.push(CellRec { seg_off: 0, seg_count: 32, backdrop: NONE, rows: NONE });
        data.words.push(123);
        index_rows(&mut data, 0, 20);
        assert_eq!(data.cells[0].rows, 1);
        assert_eq!(&data.words[1..5], &[0x80000001, 0x80000001, 0xfffffffe, 0]);
        data.cells.push(CellRec { seg_off: 0, seg_count: 33, backdrop: NONE, rows: NONE });
        index_rows(&mut data, 1, 20);
        assert_eq!(data.cells[1].rows, NONE);
    }

    #[test]
    fn edge_masks_match_scanline_intersections_at_cell_boundaries() {
        let mut data = Data::default();
        let top = -7;
        for lo in -2..=CELL_H + 1 {
            for hi in lo..=CELL_H + 2 {
                let a = (top + lo) as f32;
                let b = (top + hi) as f32;
                data.segs = vec![[0., a, 1., b], [1., b, 0., a], [0., a + 0.25, 1., b + 0.5], [1., b - 0.5, 0., a - 0.75]];
                data.cells = vec![CellRec { seg_off: 0, seg_count: 4, backdrop: NONE, rows: NONE }];
                data.words.clear();
                index_rows(&mut data, 0, top);
                for (r, &bits) in data.words.iter().enumerate() {
                    let y = (top + r as i32) as f32;
                    for (i, &[_, start, _, end]) in data.segs.iter().enumerate() {
                        let overlaps = start.min(end) < y + 1.0 && start.max(end) > y;
                        assert_eq!(bits & (1 << i) != 0, overlaps, "edge {start}..{end} at {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn backdrop_keeps_fractional_end_rows_across_bands_in_both_directions() {
        for (top, bottom) in [(-2.75, -2.25), (-2.25, -1.75), (-2.75, 13.0), (-2.5, 32.75)] {
            let mut rect = poly(&[(0., top), (97., top), (97., bottom), (0., bottom)]);
            for _ in 0..2 {
                let mut data = Data::default();
                let grid = bin(std::slice::from_ref(&rect), IRect::new(-4, -3, 100, 36), true, &mut data).unwrap();
                for y in -3..36 {
                    let height = (bottom.min(y as f64 + 1.0) - top.max(y as f64)).max(0.0);
                    assert_eq!(coverage(&data, &grid, 46, y), height as f32);
                }
                rect.pts.reverse();
            }
        }
    }

    /// Coverage of pixel (px, py) as the shader works it out.
    fn coverage(d: &Data, g: &Grid, px: i32, py: i32) -> f32 {
        let (dx, dy) = (px - g.x0, py - g.y0);
        if dx < 0 || dy < 0 {
            return 0.0;
        }
        let (col, row) = (dx / CELL_W, dy / CELL_H);
        if col as u32 >= g.cols || row as u32 >= g.rows {
            return 0.0;
        }
        let c = d.cells[(g.first + row as u32 * g.cols + col as u32) as usize];
        let mut w = if c.backdrop == NONE { 0.0 } else { f32::from_bits(d.words[(c.backdrop + (dy % CELL_H) as u32) as usize]) };
        let g_ = |u: f32| if u <= 0.0 { u } else if u >= 1.0 { 0.5 } else { u - 0.5 * u * u };
        for s in &d.segs[c.seg_off as usize..(c.seg_off + c.seg_count) as usize] {
            let (mut a, mut b, mut dir) = ((s[0], s[1]), (s[2], s[3]), 1.0);
            if a.1 > b.1 {
                std::mem::swap(&mut a, &mut b);
                dir = -1.0;
            }
            let (ya, yb) = (a.1.max(py as f32), b.1.min(py as f32 + 1.0));
            if yb <= ya {
                continue;
            }
            let k = (b.0 - a.0) / (b.1 - a.1);
            let ua = a.0 + k * (ya - a.1) - px as f32;
            let ub = a.0 + k * (yb - a.1) - px as f32;
            let (lo, hi) = (ua.min(ub), ua.max(ub));
            let h = yb - ya;
            let area = if hi <= 0.0 {
                h
            } else if lo >= 1.0 {
                0.0
            } else if hi - lo < 1e-5 {
                h * (1.0 - 0.5 * (lo + hi)).clamp(0.0, 1.0)
            } else {
                h * (g_(hi) - g_(lo)) / (hi - lo)
            };
            w += dir * area;
        }
        w.abs().min(1.0)
    }

    fn poly(pts: &[(f64, f64)]) -> Poly {
        Poly { pts: pts.iter().map(|&(x, y)| pt(x, y)).collect(), closed: true }
    }

    #[test]
    fn a_rectangle_covers_exactly_its_area() {
        let mut d = Data::default();
        let r = poly(&[(10.25, 5.5), (90.75, 5.5), (90.75, 40.0), (10.25, 40.0)]);
        let g = bin(&[r], IRect::new(0, 0, 200, 100), false, &mut d).unwrap();
        let mut total = 0.0f64;
        for y in 0..100 {
            for x in 0..200 {
                total += coverage(&d, &g, x, y) as f64;
            }
        }
        let want = (90.75 - 10.25) * (40.0 - 5.5);
        assert!((total - want).abs() < 0.05, "{total} vs {want}");
        assert!((coverage(&d, &g, 50, 20) - 1.0).abs() < 1e-5);
        assert!((coverage(&d, &g, 10, 20) - 0.75).abs() < 1e-5);
        assert!((coverage(&d, &g, 50, 5) - 0.5).abs() < 1e-5);
    }

    #[test]
    fn a_shape_reaching_left_of_the_region_keeps_its_winding() {
        let mut d = Data::default();
        let tri = poly(&[(-50.0, 0.0), (60.0, 30.0), (-50.0, 60.0)]);
        let g = bin(&[tri], IRect::new(0, 0, 100, 100), false, &mut d).unwrap();
        assert!((coverage(&d, &g, 1, 30) - 1.0).abs() < 1e-5);
        assert!(coverage(&d, &g, 70, 30) < 1e-5);
    }

    #[test]
    fn a_circle_has_its_area() {
        let mut d = Data::default();
        let n = 256;
        let pts: Vec<(f64, f64)> =
            (0..n).map(|i| i as f64 / n as f64 * std::f64::consts::TAU).map(|a| (100.0 + 70.0 * a.cos(), 90.0 + 70.0 * a.sin())).collect();
        let g = bin(&[poly(&pts)], IRect::new(0, 0, 300, 300), false, &mut d).unwrap();
        let mut total = 0.0f64;
        for y in 0..300 {
            for x in 0..300 {
                total += coverage(&d, &g, x, y) as f64;
            }
        }
        let want = 0.5 * n as f64 * 70.0 * 70.0 * (std::f64::consts::TAU / n as f64).sin();
        assert!((total - want).abs() < 0.5, "{total} vs {want}");
    }
}
