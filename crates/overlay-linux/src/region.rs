//! The window's input region: the parts of the overlay that catch clicks. It is sampled from the core's own
//! hit test, so what you can click is exactly what the core thinks is the record (plus its deck, or the tab
//! when tucked), whatever shape that is right now. Plain geometry, so it is tested on every OS.

/// A rectangle in window pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cell {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// Samples `hit(x, y)` (window pixels, y down) on a grid of `step` pixels at each cell's centre, and returns the
/// cells it said yes to, merged into as few rectangles as it can: runs along a row, then equal runs stacked.
pub fn sample(width: i32, height: i32, step: i32, hit: impl Fn(f64, f64) -> bool) -> Vec<Cell> {
    let step = step.max(1);
    let mut rows: Vec<Vec<(i32, i32)>> = Vec::new(); // per row: (x, width) runs
    let mut y = 0;
    while y < height {
        let h = step.min(height - y);
        let cy = f64::from(y) + f64::from(h) / 2.0;
        let mut runs: Vec<(i32, i32)> = Vec::new();
        let mut x = 0;
        while x < width {
            let w = step.min(width - x);
            if hit(f64::from(x) + f64::from(w) / 2.0, cy) {
                match runs.last_mut() {
                    Some((rx, rw)) if *rx + *rw == x => *rw += w,
                    _ => runs.push((x, w)),
                }
            }
            x += step;
        }
        rows.push(runs);
        y += step;
    }

    // Stack identical runs from consecutive rows into one rectangle.
    let mut out: Vec<Cell> = Vec::new();
    let mut open: Vec<Cell> = Vec::new();
    for (i, runs) in rows.iter().enumerate() {
        let top = i as i32 * step;
        let h = step.min(height - top);
        let mut next: Vec<Cell> = Vec::new();
        for &(x, w) in runs {
            if let Some(pos) = open.iter().position(|c| c.x == x && c.width == w) {
                let mut c = open.swap_remove(pos);
                c.height += h;
                next.push(c);
            } else {
                next.push(Cell { x, y: top, width: w, height: h });
            }
        }
        out.append(&mut open);
        open = next;
    }
    out.append(&mut open);
    out.sort_by_key(|c| (c.y, c.x));
    out
}

/// The cells covering `width` x `height` pixels whole.
pub fn whole(width: i32, height: i32) -> Vec<Cell> {
    vec![Cell { x: 0, y: 0, width, height }]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(cells: &[Cell], x: f64, y: f64) -> bool {
        cells.iter().any(|c| x >= f64::from(c.x) && x < f64::from(c.x + c.width) && y >= f64::from(c.y) && y < f64::from(c.y + c.height))
    }

    #[test]
    fn nothing_hit_is_an_empty_region() {
        assert!(sample(100, 60, 4, |_, _| false).is_empty());
    }

    #[test]
    fn everything_hit_is_one_rectangle() {
        assert_eq!(sample(100, 60, 4, |_, _| true), whole(100, 60));
        // A size that doesn't divide by the step still ends exactly at the edge.
        assert_eq!(sample(101, 59, 4, |_, _| true), whole(101, 59));
    }

    #[test]
    fn a_disc_becomes_strips_that_cover_its_inside() {
        let (cx, cy, r) = (330.0, 180.0, 84.0);
        let hit = |x: f64, y: f64| (x - cx).hypot(y - cy) < r;
        let cells = sample(660, 360, 4, hit);
        assert!(cells.len() < 80, "{} rectangles", cells.len());
        for (x, y) in [(330.0, 180.0), (260.0, 150.0), (400.0, 220.0), (330.0, 100.0)] {
            assert!(covered(&cells, x, y), "{x},{y}");
        }
        for (x, y) in [(10.0, 10.0), (650.0, 350.0), (330.0, 5.0), (150.0, 180.0)] {
            assert!(!covered(&cells, x, y), "{x},{y}");
        }
        // The edge is off by less than a cell.
        for deg in (0..360).step_by(15) {
            let a = f64::from(deg).to_radians();
            let inside = (cx + (r - 6.0) * a.cos(), cy + (r - 6.0) * a.sin());
            let outside = (cx + (r + 6.0) * a.cos(), cy + (r + 6.0) * a.sin());
            assert!(covered(&cells, inside.0, inside.1));
            assert!(!covered(&cells, outside.0, outside.1));
        }
    }

    /// The deck swings round the record, so the region has to follow it.
    #[test]
    fn a_rotating_deck_moves_the_region() {
        let (cx, cy) = (330.0, 180.0);
        // A 200 x 40 bar through the centre, turned by `angle`.
        let bar = |angle: f64| {
            move |x: f64, y: f64| {
                let (dx, dy) = (x - cx, y - cy);
                let (c, s) = (angle.cos(), angle.sin());
                let (u, v) = (dx * c + dy * s, -dx * s + dy * c);
                u.abs() < 100.0 && v.abs() < 20.0
            }
        };
        let flat = sample(660, 360, 4, bar(0.0));
        let turned = sample(660, 360, 4, bar(std::f64::consts::FRAC_PI_2));
        assert!(covered(&flat, 420.0, 180.0) && !covered(&flat, 330.0, 90.0));
        assert!(covered(&turned, 330.0, 90.0) && !covered(&turned, 420.0, 180.0));
        let diagonal = sample(660, 360, 4, bar(std::f64::consts::FRAC_PI_4));
        assert!(covered(&diagonal, 330.0 + 50.0, 180.0 + 50.0) && covered(&diagonal, 330.0 - 50.0, 180.0 - 50.0));
        assert!(!covered(&diagonal, 330.0 + 50.0, 180.0 - 50.0));
    }

    #[test]
    fn disjoint_shapes_stay_separate() {
        // Two blocks, as the record and a deck standing apart.
        let hit = |x: f64, y: f64| (x < 40.0 && y < 40.0) || (x > 100.0 && y > 100.0);
        let cells = sample(160, 160, 8, hit);
        assert_eq!(cells.len(), 2);
        assert!(!covered(&cells, 70.0, 70.0));
    }
}
