//! Points, vectors and rectangles in screen points.
//!
//! Coordinates throughout are global screen points with the origin at the bottom left and y growing upward
//! (the macOS convention). Adapters for y-down systems (X11, Wayland) flip at their boundary.

use std::ops::{Add, Mul, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vector {
    pub dx: f64,
    pub dy: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

pub const fn pt(x: f64, y: f64) -> Point {
    Point { x, y }
}

pub const fn vec2(dx: f64, dy: f64) -> Vector {
    Vector { dx, dy }
}

impl Point {
    pub const ZERO: Point = pt(0.0, 0.0);
    pub fn distance(self, o: Point) -> f64 {
        (self.x - o.x).hypot(self.y - o.y)
    }
}

impl Vector {
    pub const ZERO: Vector = vec2(0.0, 0.0);
    pub fn length(self) -> f64 {
        self.dx.hypot(self.dy)
    }
}

impl Sub for Point {
    type Output = Vector;
    fn sub(self, o: Point) -> Vector {
        vec2(self.x - o.x, self.y - o.y)
    }
}

impl Add<Vector> for Point {
    type Output = Point;
    fn add(self, v: Vector) -> Point {
        pt(self.x + v.dx, self.y + v.dy)
    }
}

impl Mul<f64> for Vector {
    type Output = Vector;
    fn mul(self, k: f64) -> Vector {
        vec2(self.dx * k, self.dy * k)
    }
}

impl Size {
    pub const ZERO: Size = Size { width: 0.0, height: 0.0 };
    pub const fn new(width: f64, height: f64) -> Size {
        Size { width, height }
    }
}

impl Rect {
    pub const ZERO: Rect = Rect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };

    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Rect {
        Rect { x, y, width, height }
    }

    pub fn from_center(c: Point, size: Size) -> Rect {
        Rect::new(c.x - size.width / 2.0, c.y - size.height / 2.0, size.width, size.height)
    }

    pub fn min_x(&self) -> f64 {
        self.x
    }
    pub fn max_x(&self) -> f64 {
        self.x + self.width
    }
    pub fn min_y(&self) -> f64 {
        self.y
    }
    pub fn max_y(&self) -> f64 {
        self.y + self.height
    }
    pub fn mid_x(&self) -> f64 {
        self.x + self.width / 2.0
    }
    pub fn mid_y(&self) -> f64 {
        self.y + self.height / 2.0
    }
    pub fn center(&self) -> Point {
        pt(self.mid_x(), self.mid_y())
    }
    pub fn origin(&self) -> Point {
        pt(self.x, self.y)
    }
    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }

    /// Half-open, like CGRect.contains.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.min_x() && p.x < self.max_x() && p.y >= self.min_y() && p.y < self.max_y()
    }

    pub fn inset(&self, dx: f64, dy: f64) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.width - 2.0 * dx, self.height - 2.0 * dy)
    }

    /// How far `p` is from the rectangle; zero inside it.
    pub fn distance_to(&self, p: Point) -> f64 {
        let dx = (self.min_x() - p.x).max(0.0).max(p.x - self.max_x());
        let dy = (self.min_y() - p.y).max(0.0).max(p.y - self.max_y());
        dx.hypot(dy)
    }
}
