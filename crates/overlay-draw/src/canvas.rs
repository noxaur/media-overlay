//! The one drawing interface every scene is written against, implemented by `overlay-gpu` on Vulkan
//! (platform free: on macOS through MoltenVK).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use overlay_core::geom::{Point, Rect};

use crate::paint::{Affine, BlendMode, Color, FillRule, Paint, Path, Shadow, StrokeStyle};

#[derive(Clone, Debug, PartialEq)]
pub enum FontFamily {
    /// San Francisco on macOS, the desktop's UI font elsewhere.
    System,
    /// SF Pro Rounded on macOS.
    Rounded,
    /// Excalifont, the settings window's hand-drawn face (shipped with the app; `assets/Excalifont-Regular.ttf`).
    Hand,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: FontFamily,
    pub size: f64,
    /// CSS-style weight: 400 regular, 500 medium, 600 semibold, 700 bold.
    pub weight: u16,
    /// Digits all the same width, so a running clock doesn't jiggle.
    pub monospaced_digits: bool,
}

impl Font {
    pub fn system(size: f64, weight: u16) -> Font {
        Font { family: FontFamily::System, size, weight, monospaced_digits: false }
    }
    pub fn rounded(size: f64, weight: u16) -> Font {
        Font { family: FontFamily::Rounded, size, weight, monospaced_digits: false }
    }
    pub fn hand(size: f64) -> Font {
        Font { family: FontFamily::Hand, size, weight: 400, monospaced_digits: false }
    }
    pub fn mono_digits(mut self) -> Font {
        self.monospaced_digits = true;
        self
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TextMetrics {
    /// Advance width of the whole run.
    pub width: f64,
    /// Above the baseline (positive).
    pub ascent: f64,
    /// Below the baseline (positive).
    pub descent: f64,
}

/// Decoded pixels: premultiplied RGBA, 8 bits per channel, rows top to bottom.
/// Backends turn it into a native image once and cache that by `id`.
#[derive(Clone)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<Vec<u8>>,
    /// Unique per distinct pixel buffer.
    pub id: u64,
}

static NEXT_IMAGE_ID: AtomicU64 = AtomicU64::new(1);

impl Image {
    pub fn from_premultiplied(width: u32, height: u32, pixels: Vec<u8>) -> Image {
        assert_eq!(pixels.len(), (width * height * 4) as usize);
        Image { width, height, pixels: Arc::new(pixels), id: NEXT_IMAGE_ID.fetch_add(1, Ordering::Relaxed) }
    }

    /// From straight (non-premultiplied) RGBA.
    pub fn from_straight(width: u32, height: u32, mut pixels: Vec<u8>) -> Image {
        for px in pixels.as_chunks_mut::<4>().0.iter_mut() {
            let a = px[3] as u32;
            if a < 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
        Image::from_premultiplied(width, height, pixels)
    }

    /// Decodes PNG, JPEG, GIF, WebP, BMP or TIFF bytes (cover art).
    pub fn decode(bytes: &[u8]) -> Option<Image> {
        let img = image::load_from_memory(bytes).ok()?.to_rgba8();
        let (w, h) = img.dimensions();
        Some(Image::from_straight(w, h, img.into_raw()))
    }

    /// Straight RGBA, for writing PNGs.
    pub fn to_straight(&self) -> Vec<u8> {
        let mut out = self.pixels.as_ref().clone();
        for px in out.as_chunks_mut::<4>().0.iter_mut() {
            let a = px[3] as u32;
            if a > 0 && a < 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
                }
            }
        }
        out
    }

    pub fn write_png(&self, path: &std::path::Path) -> std::io::Result<()> {
        image::save_buffer(path, &self.to_straight(), self.width, self.height, image::ExtendedColorType::Rgba8)
            .map_err(std::io::Error::other)
    }
}

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Image#{}({}x{})", self.id, self.width, self.height)
    }
}

/// A 2D drawing surface. Coordinates are points, origin top left, y down.
///
/// State (transform, clip, alpha, blend mode, shadow) is saved and restored by `save`/`restore`, and
/// `begin_layer`/`end_layer` (which also save and restore).
pub trait Canvas {
    fn save(&mut self);
    fn restore(&mut self);

    /// Pre-multiplies the current transform: `t` applies to what is drawn after, before the existing transform.
    fn concat(&mut self, t: Affine);

    fn clip(&mut self, path: &Path, rule: FillRule);
    /// Clips to everything outside `path` (filled with `rule`).
    fn clip_out(&mut self, path: &Path, rule: FillRule) {
        let mut all = Path::rect(Rect::new(-1e5, -1e5, 2e5, 2e5));
        // The big rectangle wound the other way round from any shape, so with even-odd the shape is a hole.
        all.add_path(path);
        let _ = rule;
        self.clip(&all, FillRule::EvenOdd);
    }
    fn fill(&mut self, path: &Path, rule: FillRule, paint: &Paint);
    fn stroke(&mut self, path: &Path, style: &StrokeStyle, paint: &Paint);

    /// Multiplies the alpha of everything drawn after (until `restore`).
    fn set_alpha(&mut self, alpha: f64);
    fn set_blend_mode(&mut self, mode: BlendMode);
    /// A shadow under each thing drawn after, or none.
    fn set_shadow(&mut self, shadow: Option<Shadow>);

    /// Starts an offscreen group (SwiftUI's `compositingGroup`): what's drawn until `end_layer` is
    /// composited as one image with `alpha` and `blend`.
    fn begin_layer(&mut self, alpha: f64, blend: BlendMode);
    fn end_layer(&mut self);

    /// `begin_layer`, for a group that only covers `bounds` (scene points): backends can allocate just that much.
    fn begin_layer_in(&mut self, alpha: f64, blend: BlendMode, bounds: Rect) {
        let _ = bounds;
        self.begin_layer(alpha, blend)
    }

    /// `path` filled with `color` and blurred by `radius` points (SwiftUI's `.blur(radius:)` on a shape).
    /// Draws what `draw` draws as one picture the canvas may keep and stamp again whenever the same `key`
    /// lands the same way (same transform, to within whole pixels). `key` must change whenever the drawing
    /// would, and `bounds` (in current user space) must hold all of it. The picture is drawn on its own
    /// transparent pixels and then composited with the current alpha, blend mode, shadow and clip, like a layer.
    fn cached(&mut self, key: u64, bounds: Rect, draw: &mut dyn FnMut(&mut dyn Canvas));

    fn fill_blurred(&mut self, path: &Path, color: Color, radius: f64);

    /// Draws `image` stretched into `dst`.
    fn draw_image(&mut self, image: &Image, dst: Rect);

    fn measure_text(&mut self, text: &str, font: &Font) -> TextMetrics;
    /// One line of text with its baseline starting at `origin`.
    fn draw_text(&mut self, text: &str, font: &Font, origin: Point, color: Color);

    /// Draws `draw` offscreen into a transparent `width`×`height` point image at this canvas's pixel scale,
    /// so a costly drawing that rarely changes can be cached and stamped each frame. None when the backend can't.
    fn snapshot(&mut self, width: f64, height: f64, draw: &mut dyn FnMut(&mut dyn Canvas)) -> Option<Image> {
        let _ = (width, height, draw);
        None
    }

    /// Backing pixels per point (2 on Retina), for detail that should match the screen.
    fn pixel_scale(&self) -> f64 {
        1.0
    }

    // Conveniences.

    fn translate(&mut self, x: f64, y: f64) {
        self.concat(Affine::translate(x, y))
    }
    fn scale(&mut self, sx: f64, sy: f64) {
        self.concat(Affine::scale(sx, sy))
    }
    /// Clockwise on screen.
    fn rotate(&mut self, angle: f64) {
        self.concat(Affine::rotate(angle))
    }
    fn fill_path(&mut self, path: &Path, paint: impl Into<Paint>)
    where
        Self: Sized,
    {
        self.fill(path, FillRule::NonZero, &paint.into())
    }
}

/// `canvas.fill` with the usual non-zero rule.
pub fn fill(c: &mut dyn Canvas, p: &Path, paint: impl Into<Paint>) {
    c.fill(p, FillRule::NonZero, &paint.into());
}

/// `stroke(_, with:, lineWidth:)`: butt caps, miter joins.
pub fn stroke(c: &mut dyn Canvas, p: &Path, width: f64, paint: impl Into<Paint>) {
    c.stroke(p, &StrokeStyle::new(width), &paint.into());
}

/// Text that fits: shrinks the font down to `min_scale` of its size to fit `max_width`, then truncates with "…".
pub fn fit_text(canvas: &mut dyn Canvas, text: &str, font: &Font, max_width: f64, min_scale: f64) -> (String, Font) {
    let w = canvas.measure_text(text, font).width;
    if w <= max_width {
        return (text.to_string(), font.clone());
    }
    // Widths don't scale linearly with size (SF switches optical sizes as it shrinks): close in on the fit.
    let mut f = font.clone();
    let mut width = w;
    for _ in 0..6 {
        let next = (f.size * max_width / width * 0.995).max(font.size * min_scale);
        if (next - f.size).abs() < 0.01 {
            break;
        }
        f.size = next;
        width = canvas.measure_text(text, &f).width;
        if width <= max_width {
            return (text.to_string(), f);
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let s: String = chars[..mid].iter().collect::<String>() + "…";
        if canvas.measure_text(&s, &f).width <= max_width {
            lo = mid
        } else {
            hi = mid - 1
        }
    }
    (chars[..lo].iter().collect::<String>().trim_end().to_string() + "…", f)
}
