//! Turning outlines into coverage: exact area coverage per pixel, from straight edges.
//!
//! Every edge adds the area it sweeps to the pixel cells it crosses (a "cell" holds a signed delta). Sorting
//! the cells and summing them along each row gives each pixel's winding-weighted coverage, which is constant
//! between cells. So a row comes out as a few short spans at the edges and one long span in between, and
//! the cost grows with the outline's length, not its area.

use overlay_draw::FillRule;

/// A rectangle of whole pixels, `x0..x1` × `y0..y1` (half open).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl IRect {
    pub const EMPTY: IRect = IRect { x0: 0, y0: 0, x1: 0, y1: 0 };

    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> IRect {
        IRect { x0, y0, x1, y1 }
    }

    pub fn width(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }

    pub fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub fn intersect(&self, o: &IRect) -> IRect {
        let r = IRect::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1));
        if r.is_empty() {
            IRect::EMPTY
        } else {
            r
        }
    }

    pub fn outset(&self, d: i32) -> IRect {
        IRect::new(self.x0 - d, self.y0 - d, self.x1 + d, self.y1 + d)
    }

    pub fn offset(&self, dx: i32, dy: i32) -> IRect {
        IRect::new(self.x0 + dx, self.y0 + dy, self.x1 + dx, self.y1 + dy)
    }

    pub fn union(&self, o: &IRect) -> IRect {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        IRect::new(self.x0.min(o.x0), self.y0.min(o.y0), self.x1.max(o.x1), self.y1.max(o.y1))
    }

    /// The whole pixels touched by a box in device space.
    pub fn covering(x0: f64, y0: f64, x1: f64, y1: f64) -> IRect {
        let c = |v: f64| v.clamp(-1e7, 1e7);
        IRect::new(c(x0).floor() as i32, c(y0).floor() as i32, c(x1).ceil() as i32, c(y1).ceil() as i32)
    }
}

#[derive(Clone, Copy)]
struct Cell {
    /// Row in the high half, column in the low half, both relative to the clip's corner.
    key: u32,
    delta: f32,
}

/// Collects edges, then sweeps them into spans of coverage. Reused between shapes to keep its buffer.
#[derive(Default)]
pub struct Rasterizer {
    cells: Vec<Cell>,
    /// Scratch for sorting: cells bucketed by row.
    sorted: Vec<Cell>,
    counts: Vec<u32>,
    clip: IRect,
}

impl Rasterizer {
    pub fn new() -> Rasterizer {
        Rasterizer::default()
    }

    /// Starts a new shape. Only pixels inside `clip` are produced (it may be at most 65535 pixels wide or tall).
    pub fn reset(&mut self, clip: IRect) {
        self.cells.clear();
        let w = clip.width().min(65_534);
        let h = clip.height().min(65_534);
        self.clip = IRect::new(clip.x0, clip.y0, clip.x0 + w, clip.y0 + h);
    }

    pub fn clip(&self) -> IRect {
        self.clip
    }

    #[inline]
    fn push(&mut self, row: i32, col: i32, delta: f32) {
        if delta == 0.0 {
            return;
        }
        let r = (row - self.clip.y0) as u32;
        let c = (col - self.clip.x0) as u32;
        let key = (r << 16) | c;
        // Short segments of a flattened curve often land in the cell the last one did.
        if let Some(last) = self.cells.last_mut() {
            if last.key == key {
                last.delta += delta;
                return;
            }
        }
        self.cells.push(Cell { key, delta });
    }

    /// Adds an edge from `(x0, y0)` to `(x1, y1)`, in device pixels.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        if y0 == y1 || !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
            return;
        }
        let (x0, y0, x1, y1, dir) = if y0 < y1 { (x0, y0, x1, y1, 1.0) } else { (x1, y1, x0, y0, -1.0) };
        let (cy0, cy1) = (self.clip.y0 as f32, self.clip.y1 as f32);
        if y1 <= cy0 || y0 >= cy1 || self.clip.is_empty() {
            return;
        }
        let dxdy = (x1 - x0) / (y1 - y0);
        let ys = y0.max(cy0);
        let ye = y1.min(cy1);
        let mut row = ys.floor() as i32;
        let mut ya = ys;
        while ya < ye {
            let yb = ((row + 1) as f32).min(ye);
            let xa = x0 + (ya - y0) * dxdy;
            let xb = x0 + (yb - y0) * dxdy;
            self.piece(row, xa, xb, (yb - ya) * dir);
            row += 1;
            ya = yb;
        }
    }

    /// The part of an edge inside one row, `dy` tall (signed by direction).
    fn piece(&mut self, row: i32, xa: f32, xb: f32, dy: f32) {
        // Left of the clip only the edge's height matters (it covers everything to its right); right of it, nothing.
        let (lo, hi) = (self.clip.x0 as f32, self.clip.x1 as f32);
        // An edge crossing the clip's side is split there, each part keeping its share of the height.
        for side in [lo, hi] {
            if (xa - side) * (xb - side) < 0.0 {
                let t = (side - xa) / (xb - xa);
                self.piece(row, xa, side, dy * t);
                self.piece(row, side, xb, dy * (1.0 - t));
                return;
            }
        }
        let xa = xa.clamp(lo, hi);
        let xb = xb.clamp(lo, hi);
        let (u0, u1) = if xa <= xb { (xa, xb) } else { (xb, xa) };
        let c0 = u0.floor() as i32;
        if u1 <= (c0 + 1) as f32 {
            let mid = (u0 + u1) * 0.5 - c0 as f32;
            self.push(row, c0, dy * (1.0 - mid));
            self.push(row, c0 + 1, dy * mid);
            return;
        }
        let w = u1 - u0;
        let c1 = u1.ceil() as i32 - 1;
        // Each column's share goes partly to its own cell and partly to the next; the next column's own
        // part lands in that same cell, so the two are added before pushing.
        let mut carry = 0.0;
        for c in c0..=c1 {
            let s = u0.max(c as f32);
            let e = u1.min((c + 1) as f32);
            let d = dy * (e - s).max(0.0) / w;
            let mid = (s + e) * 0.5 - c as f32;
            self.push(row, c, carry + d * (1.0 - mid));
            carry = d * mid;
        }
        self.push(row, c1 + 1, carry);
    }

    /// Orders the cells by row, then column: a counting sort on the row, then a small sort within each row.
    fn sort(&mut self) {
        let rows = self.clip.height() as usize + 1;
        self.counts.clear();
        self.counts.resize(rows + 1, 0);
        for c in &self.cells {
            self.counts[(c.key >> 16) as usize + 1] += 1;
        }
        for i in 1..=rows {
            self.counts[i] += self.counts[i - 1];
        }
        self.sorted.clear();
        self.sorted.resize(self.cells.len(), Cell { key: 0, delta: 0.0 });
        let mut next = self.counts.clone();
        for c in &self.cells {
            let r = (c.key >> 16) as usize;
            self.sorted[next[r] as usize] = *c;
            next[r] += 1;
        }
        for r in 0..rows {
            let (a, b) = (self.counts[r] as usize, self.counts[r + 1] as usize);
            let row = &mut self.sorted[a..b];
            if row.len() <= 24 {
                // Rows are short and nearly in order already: insertion sort wins.
                for i in 1..row.len() {
                    let c = row[i];
                    let mut j = i;
                    while j > 0 && row[j - 1].key > c.key {
                        row[j] = row[j - 1];
                        j -= 1;
                    }
                    row[j] = c;
                }
            } else {
                row.sort_unstable_by_key(|c| c.key);
            }
        }
    }

    /// Hands each run of equal coverage to `span(y, x0, x1, coverage)`, rows top to bottom, left to right.
    pub fn sweep(&mut self, rule: FillRule, mut span: impl FnMut(i32, i32, i32, f32)) {
        self.sort();
        let cells = &self.sorted;
        let n = cells.len();
        let width = self.clip.width() as u32;
        let (ox, oy) = (self.clip.x0, self.clip.y0);
        let mut i = 0;
        while i < n {
            let row = cells[i].key >> 16;
            let mut acc = 0.0f32;
            while i < n && cells[i].key >> 16 == row {
                let key = cells[i].key;
                while i < n && cells[i].key == key {
                    acc += cells[i].delta;
                    i += 1;
                }
                let x = key & 0xFFFF;
                if x >= width {
                    // Past the right edge; the rest of the row is too.
                    while i < n && cells[i].key >> 16 == row {
                        i += 1;
                    }
                    break;
                }
                let next = if i < n && cells[i].key >> 16 == row { (cells[i].key & 0xFFFF).min(width) } else { width };
                let c = coverage(acc, rule);
                if c > 0.5 / 255.0 && next > x {
                    span(row as i32 + oy, x as i32 + ox, next as i32 + ox, if c > 1.0 - 0.5 / 255.0 { 1.0 } else { c });
                }
            }
        }
    }

    /// Coverage for every pixel of the clip, row by row (`width × height` values).
    pub fn sweep_dense(&mut self, rule: FillRule) -> Vec<f32> {
        let w = self.clip.width() as usize;
        let h = self.clip.height() as usize;
        // Every pixel is wanted, so the cells go straight into a grid and get summed along each row.
        let mut out = vec![0.0f32; w * h];
        for c in &self.cells {
            let (r, x) = ((c.key >> 16) as usize, (c.key & 0xFFFF) as usize);
            if r < h && x < w {
                out[r * w + x] += c.delta;
            }
        }
        for row in out.chunks_exact_mut(w.max(1)) {
            let mut acc = 0.0;
            for v in row.iter_mut() {
                acc += *v;
                let c = coverage(acc, rule);
                *v = if c < 0.5 / 255.0 { 0.0 } else if c > 1.0 - 0.5 / 255.0 { 1.0 } else { c };
            }
        }
        out
    }
}

#[inline]
fn coverage(acc: f32, rule: FillRule) -> f32 {
    let a = acc.abs();
    match rule {
        FillRule::NonZero => a.min(1.0),
        FillRule::EvenOdd => {
            let m = a % 2.0;
            if m > 1.0 {
                2.0 - m
            } else {
                m
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(r: &mut Rasterizer, x: f32, y: f32, s: f32, ccw: bool) {
        let mut pts = [(x, y), (x + s, y), (x + s, y + s), (x, y + s)];
        if ccw {
            pts.reverse();
        }
        for i in 0..4 {
            let (a, b) = (pts[i], pts[(i + 1) % 4]);
            r.line(a.0, a.1, b.0, b.1);
        }
    }

    fn dense(r: &mut Rasterizer, rule: FillRule) -> Vec<f32> {
        r.sweep_dense(rule)
    }

    #[test]
    fn a_pixel_aligned_square_is_solid_inside_and_empty_outside() {
        let mut r = Rasterizer::new();
        r.reset(IRect::new(0, 0, 10, 10));
        square(&mut r, 2.0, 2.0, 4.0, false);
        let d = dense(&mut r, FillRule::NonZero);
        assert_eq!(d[3 * 10 + 3], 1.0);
        assert_eq!(d[3 * 10 + 6], 0.0);
        assert_eq!(d[10 + 3], 0.0);
        assert_eq!(d.iter().sum::<f32>(), 16.0);
    }

    #[test]
    fn half_pixels_get_half_coverage() {
        let mut r = Rasterizer::new();
        r.reset(IRect::new(0, 0, 10, 10));
        square(&mut r, 2.5, 2.0, 4.0, true);
        let d = dense(&mut r, FillRule::NonZero);
        assert!((d[3 * 10 + 2] - 0.5).abs() < 1e-5);
        assert!((d[3 * 10 + 6] - 0.5).abs() < 1e-5);
        assert!((d.iter().sum::<f32>() - 16.0).abs() < 1e-4);
    }

    #[test]
    fn a_diagonal_edge_covers_by_area() {
        // The triangle (0,0) (4,0) (0,4): pixels on the diagonal are half covered.
        let mut r = Rasterizer::new();
        r.reset(IRect::new(0, 0, 4, 4));
        r.line(0.0, 0.0, 4.0, 0.0);
        r.line(4.0, 0.0, 0.0, 4.0);
        r.line(0.0, 4.0, 0.0, 0.0);
        let d = dense(&mut r, FillRule::NonZero);
        assert!((d.iter().sum::<f32>() - 8.0).abs() < 1e-4);
        for k in 0..4 {
            assert!((d[k * 4 + (3 - k)] - 0.5).abs() < 1e-5, "{d:?}");
        }
    }

    #[test]
    fn even_odd_leaves_a_hole_and_nonzero_fills_it() {
        let mut r = Rasterizer::new();
        r.reset(IRect::new(0, 0, 10, 10));
        square(&mut r, 0.0, 0.0, 10.0, false);
        square(&mut r, 3.0, 3.0, 4.0, false);
        let eo = dense(&mut r, FillRule::EvenOdd);
        assert_eq!(eo[5 * 10 + 5], 0.0);
        assert_eq!(eo[10 + 1], 1.0);
        let mut r = Rasterizer::new();
        r.reset(IRect::new(0, 0, 10, 10));
        square(&mut r, 0.0, 0.0, 10.0, false);
        square(&mut r, 3.0, 3.0, 4.0, false);
        assert_eq!(dense(&mut r, FillRule::NonZero)[5 * 10 + 5], 1.0);
    }

    #[test]
    fn shapes_left_of_the_clip_still_cover_to_their_right() {
        let mut r = Rasterizer::new();
        r.reset(IRect::new(5, 0, 10, 4));
        square(&mut r, -20.0, 0.0, 27.5, false);
        let d = dense(&mut r, FillRule::NonZero);
        assert_eq!(d[0], 1.0);
        assert!((d[2] - 0.5).abs() < 1e-5);
        assert_eq!(d[3], 0.0);
    }

    #[test]
    fn interior_comes_out_as_one_long_span() {
        let mut r = Rasterizer::new();
        r.reset(IRect::new(0, 0, 100, 1));
        square(&mut r, 0.5, 0.0, 99.0, false);
        let mut spans = Vec::new();
        r.sweep(FillRule::NonZero, |y, a, b, c| spans.push((y, a, b, c)));
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert_eq!((spans[1].1, spans[1].2, spans[1].3), (1, 99, 1.0));
    }
}
