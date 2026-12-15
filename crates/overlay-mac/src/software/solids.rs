// Project indexed Solstice hardware in software. Keep a shared four-sample depth
// buffer through all meshes in a frame. The label and other planes stay in CA.
use overlay_core::geom::{Point, Rect};
use overlay_draw::{Canvas, Image, LayerSpec};
use overlay_raster::{shade::Level, RasterCanvas};
use std::collections::HashMap;

type V = [f32; 3];
fn sub(a: V, b: V) -> V {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn dot(a: V, b: V) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn norm(v: V) -> V {
    let k = 1. / dot(v, v).sqrt().max(1e-15);
    v.map(|x| x * k)
}
fn cross(a: V, b: V) -> V {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let s = ((x - a) / (b - a)).clamp(0., 1.);
    s * s * (3. - 2. * s)
}
#[derive(Clone, Copy, Default)]
struct Vertex {
    local: V,
    view: V,
    screen: V,
    iw: f32,
    mat: i16,
}
pub enum Projection {
    Retained,
    Draw(Image, Rect),
}

#[derive(PartialEq)]
struct Key {
    spec: LayerSpec,
    geometry: (*const u8, usize),
    origin: Point,
    unit: f64,
    scale: f64,
}

struct Cached {
    key: Key,
    first: usize,
    width: usize,
    depth: Vec<[f32; 4]>,
}

#[derive(Default)]
pub struct Solids {
    previous: Vec<Cached>,
    matched: usize,
    drawing: bool,
    count: usize,
    depth: Vec<[f32; 4]>,
    width: usize,
    height: usize,
    dirty: Vec<std::ops::Range<usize>>,
    plates: HashMap<&'static str, (Option<u64>, f64, Level)>,
    vertices: Vec<Vertex>,
    color: Vec<[[u8; 4]; 4]>,
}
impl Solids {
    pub fn begin(&mut self, scale: f64) {
        let size = overlay_core::platform::window_size();
        self.previous.truncate(self.count);
        self.count = 0;
        self.matched = 0;
        self.drawing = false;
        self.width = (size.width * scale).ceil() as usize;
        self.height = (size.height * scale).ceil() as usize;
    }
    pub fn project(
        &mut self,
        s: &LayerSpec,
        data: &'static [u8],
        origin: Point,
        unit: f64,
        scale: f64,
        paint: &mut dyn FnMut(&mut dyn Canvas),
    ) -> Option<Projection> {
        // A later layer can be occluded by any earlier mesh. Reuse only an
        // identical prefix, restoring its depth once, on the first cache miss.
        let key = Key {
            spec: s.clone(),
            geometry: (data.as_ptr(), data.len()),
            origin,
            unit,
            scale,
        };
        let same = s.content_key.is_some()
            && self
                .previous
                .get(self.count)
                .is_some_and(|old| old.key == key);
        if !self.drawing {
            if same && !self.previous[self.count].depth.is_empty() {
                self.matched += 1;
                self.count += 1;
                return Some(Projection::Retained);
            }
            self.drawing = true;
            // A transparent window can be much larger than the hardware. Only
            // clear rows touched by the last depth pass, including restored
            // snapshots. Absolute offsets remain valid across scale changes
            // because clearing precedes resizing the allocation.
            for range in self.dirty.drain(..) {
                self.depth[range].fill([f32::NEG_INFINITY; 4]);
            }
            self.depth
                .resize(self.width * self.height, [f32::NEG_INFINITY; 4]);
            self.dirty.resize(self.height, 0..0);
            for old in &self.previous[..self.matched] {
                for (row, src) in old.depth.chunks_exact(old.width).enumerate() {
                    let start = old.first + row * self.width;
                    self.depth[start..start + old.width].copy_from_slice(src);
                    include(
                        &mut self.dirty[start / self.width],
                        start..start + old.width,
                    );
                }
            }
        }
        let b = s.bounds;
        let density = scale
            * if b.width.max(b.height) * scale * 1.5 <= 2048. {
                1.5
            } else {
                1.
            };
        if self
            .plates
            .get(s.id)
            .is_none_or(|(k, d, _)| s.content_key.is_none() || *k != s.content_key || *d != density)
        {
            let mut c = RasterCanvas::new(b.width, b.height, density);
            c.translate(-b.x, -b.y);
            paint(&mut c);
            let img = c.into_image();
            self.plates.insert(
                s.id,
                (
                    s.content_key,
                    density,
                    Level {
                        w: img.width as usize,
                        h: img.height as usize,
                        px: img.pixels,
                    },
                ),
            );
        }
        let plate = &self.plates[s.id].2;
        let n = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        let (bytes, indices) = data[4..].split_at(n * 8);
        let m = s.transform.m.map(|row| row.map(|x| x as f32));
        let mut low = [f32::INFINITY; 2];
        let mut high = [f32::NEG_INFINITY; 2];
        self.vertices.clear();
        for v in bytes.chunks_exact(8) {
            let a = v.as_chunks::<2>().0;
            let local: V =
                std::array::from_fn(|k| i16::from_le_bytes(a[k]) as f32 * (0.01 * unit as f32));
            let x = local[0] + origin.x as f32;
            let y = local[1] + origin.y as f32;
            let h = |k: usize| x * m[0][k] + y * m[1][k] + local[2] * m[2][k] + m[3][k];
            let view: V = std::array::from_fn(h);
            let iw = 1. / h(3);
            let screen = [
                view[0] * iw * scale as f32,
                view[1] * iw * scale as f32,
                view[2] * iw,
            ];
            for j in 0..2 {
                low[j] = low[j].min(screen[j]);
                high[j] = high[j].max(screen[j]);
            }
            self.vertices.push(Vertex {
                local,
                view,
                screen,
                iw,
                mat: i16::from_le_bytes(a[3]),
            });
        }
        let [x0, y0] = low.map(|x| x.floor().max(0.) as usize);
        let x1 = (high[0].ceil() as usize).min(self.width);
        let y1 = (high[1].ceil() as usize).min(self.height);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        let w = x1 - x0;
        let h = y1 - y0;
        for y in y0..y1 {
            include(&mut self.dirty[y], y * self.width + x0..y * self.width + x1);
        }
        self.color.clear();
        self.color.resize(w * h, [[0; 4]; 4]);
        let light = norm([-0.55, -0.72, 0.65]);
        let half = norm([light[0], light[1], light[2] + 1.]);
        for tri in indices.chunks_exact(6) {
            let vertex = |i| self.vertices[u16::from_le_bytes([tri[i], tri[i + 1]]) as usize];
            let (a, bv, c) = (vertex(0), vertex(2), vertex(4));
            let d = sub(bv.screen, a.screen);
            let e = sub(c.screen, a.screen);
            let det = d[0] * e[1] - d[1] * e[0];
            if det.abs() < 1e-8 {
                continue;
            }
            let inv = 1. / det;
            // No sample lies closer than 1/8 pixel to a pixel edge.
            // Leave a margin for f32 rounding at shared triangle boundaries.
            let begin = |k: usize| {
                (a.screen[k].min(bv.screen[k]).min(c.screen[k]) + 0.124).floor() as usize
            };
            let end =
                |k: usize| (a.screen[k].max(bv.screen[k]).max(c.screen[k]) - 0.124).ceil() as usize;
            let xs = begin(0).max(x0)..end(0).min(x1);
            let ys = begin(1).max(y0)..end(1).min(y1);
            if xs.is_empty() || ys.is_empty() {
                continue;
            }
            let mat = a.mat;
            let mut lighting = None;
            for y in ys {
                // Intersect each half-plane with the row, conservatively including
                // the complete footprint of the four samples.
                let fy = y as f32 + 0.5 - a.screen[1];
                let mut left = xs.start;
                let mut right = xs.end;
                if xs.len() > 12 {
                    let mut cut = |slope: f32, dy: f32, intercept: f32| {
                        let limit = a.screen[0] - (intercept + dy * fy + dy.abs() * 0.5) / slope;
                        if slope > 0. {
                            left = left.max((limit - 0.01).floor() as usize);
                        }
                        if slope < 0. {
                            right = right.min((limit + 0.01).ceil() as usize);
                        }
                    };
                    cut(e[1] * inv, -e[0] * inv, 0.);
                    cut(-d[1] * inv, d[0] * inv, 0.);
                    cut((d[1] - e[1]) * inv, (e[0] - d[0]) * inv, 1.);
                }
                for x in left..right {
                    let z = &mut self.depth[y * self.width + x];
                    let fx = x as f32 + 0.5 - a.screen[0];
                    let u = (fx * e[1] - fy * e[0]) * inv;
                    let v = (fy * d[0] - fx * d[1]) * inv;
                    let du = [-0.125 * e[1] + 0.375 * e[0], 0.375 * e[1] + 0.125 * e[0]];
                    let dv = [0.125 * d[1] - 0.375 * d[0], -0.375 * d[1] - 0.125 * d[0]];
                    let us = [
                        u + du[0] * inv,
                        u + du[1] * inv,
                        u - du[1] * inv,
                        u - du[0] * inv,
                    ];
                    let vs = [
                        v + dv[0] * inv,
                        v + dv[1] * inv,
                        v - dv[1] * inv,
                        v - dv[0] * inv,
                    ];
                    let depth: [f32; 4] =
                        std::array::from_fn(|j| a.screen[2] + us[j] * d[2] + vs[j] * e[2]);
                    let keep: [bool; 4] = std::array::from_fn(|j| {
                        (us[j] >= 0.) & (vs[j] >= 0.) & (us[j] + vs[j] <= 1.) & (depth[j] >= z[j])
                    });
                    if !keep.into_iter().any(|b| b) {
                        continue;
                    }
                    // Most triangles are subpixel. Evaluate lighting only when
                    // a sample passes both coverage and depth.
                    let (face, side) = *lighting.get_or_insert_with(|| {
                        let normal = |u: V, v: V| norm(cross(u, v)).map(|x| x * det.signum());
                        let face = normal(sub(bv.local, a.local), sub(c.local, a.local))[2];
                        let n = normal(sub(bv.view, a.view), sub(c.view, a.view));
                        let diffuse = dot(n, light).max(0.);
                        let gloss = dot(n, half).max(0.).powi(24);
                        let metal = [0.72, 0.74, 0.77];
                        let side = match mat {
                            3 => [0.065 + 0.055 * diffuse; 3],
                            4 => metal.map(|x| x * (0.8 + 0.35 * diffuse)),
                            5 => metal.map(|x| x * (0.36 + 0.61 * diffuse) + gloss * 0.4),
                            _ => match mat {
                                1 => [0.43, 0.245, 0.135],
                                2 => metal,
                                _ => [0.15, 0.15, 0.16],
                            }
                            .map(|x| {
                                x * (0.43 + 0.66 * diffuse)
                                    + gloss * if mat == 2 { 0.45 } else { 0.08 }
                            }),
                        };
                        (face, side)
                    });
                    if mat == 6 && face < 0.5 {
                        continue;
                    }
                    let px = &mut self.color[(y - y0) * w + x - x0];
                    // Same shading frequency as a four-sample MSAA render pass.
                    let mut rgba = [side[0], side[1], side[2], 1.];
                    if !(3..=5).contains(&mat) && face > 0.1 {
                        let (s, t, r) = ((1. - u - v) * a.iw, u * bv.iw, v * c.iw);
                        let coord = |k: usize, offset: f64| {
                            ((s * a.local[k] + t * bv.local[k] + r * c.local[k]) / (s + t + r)
                                + offset as f32)
                                * density as f32
                        };
                        let top =
                            plate.bilinear(coord(0, origin.x - b.x), coord(1, origin.y - b.y));
                        if mat == 6 {
                            if top[3] < 0.01 {
                                continue;
                            }
                            rgba = top;
                        } else {
                            let weight = smooth(0.1, 0.75, face) * smooth(0.05, 0.75, top[3]);
                            for k in 0..3 {
                                rgba[k] += weight * (top[k] / top[3].max(0.05) - rgba[k]);
                            }
                        }
                    }
                    let rgb = rgba.map(|c| (c * 255. + 0.5) as u8);
                    if mat != 6 && keep == [true; 4] {
                        *z = depth;
                        *px = [rgb; 4];
                        continue;
                    }
                    for j in 0..4 {
                        if !keep[j] {
                            continue;
                        }
                        z[j] = depth[j];
                        if mat != 6 {
                            px[j] = rgb;
                        } else {
                            let prev = px[j];
                            px[j] = std::array::from_fn(|k| {
                                (rgba[k] * 255. + prev[k] as f32 * (1. - rgba[3]) + 0.5) as u8
                            });
                        }
                    }
                }
            }
        }
        let mut data = vec![0; w * h * 4];
        for (out, pixel) in data.as_chunks_mut::<4>().0.iter_mut().zip(&self.color) {
            *out = resolve(*pixel);
        }
        // Only allocate depth snapshots for poses seen twice. During free
        // motion the pose changes every frame and copying would waste bandwidth.
        let mut cached = Cached {
            key,
            first: y0 * self.width + x0,
            width: w,
            depth: Vec::new(),
        };
        if same {
            cached.depth = std::mem::take(&mut self.previous[self.count].depth);
            cached.depth.clear();
            cached.depth.reserve(w * h);
            for y in y0..y1 {
                cached
                    .depth
                    .extend_from_slice(&self.depth[y * self.width + x0..y * self.width + x1]);
            }
        }
        if self.count < self.previous.len() {
            self.previous[self.count] = cached;
        } else {
            self.previous.push(cached);
        }
        self.count += 1;
        Some(Projection::Draw(
            Image::from_premultiplied(w as u32, h as u32, data),
            Rect::new(
                x0 as f64 / scale,
                y0 as f64 / scale,
                w as f64 / scale,
                h as f64 / scale,
            ),
        ))
    }
}

fn include(row: &mut std::ops::Range<usize>, span: std::ops::Range<usize>) {
    if row.start == row.end {
        *row = span;
    } else {
        row.start = row.start.min(span.start);
        row.end = row.end.max(span.end);
    }
}

// Sum four RGBA samples in parallel. Each channel needs ten bits, so
// separate adjacent bytes into independent 16-bit lanes before adding.
#[inline]
fn resolve(samples: [[u8; 4]; 4]) -> [u8; 4] {
    const MASK: u64 = 0x00ff_00ff_00ff_00ff;
    let mut sum = 0x0002_0002_0002_0002_u64;
    for sample in samples {
        let p = u32::from_le_bytes(sample) as u64;
        sum += (p | (p << 24)) & MASK;
    }
    let channels = (sum >> 2) & MASK;
    ((channels | (channels >> 24)) as u32).to_le_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    use overlay_draw::Transform3D;

    #[test]
    fn resolve_rounds_each_channel_without_carrying_into_its_neighbours() {
        for value in 0..=255u8 {
            let samples = [
                [value, 255, 0, 255],
                [255, value, 0, 255],
                [0, 255, value, 255],
                [1, 2, 3, value],
            ];
            let reference = std::array::from_fn(|k| {
                ((samples.iter().map(|p| p[k] as u16).sum::<u16>() + 2) / 4) as u8
            });
            assert_eq!(resolve(samples), reference);
        }
    }

    // One triangle covering the top left half of an 8 x 8 square, material 3.
    static TRIANGLE: &[u8] = &[
        3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 3, 0, 32, 3, 0, 0, 0, 0, 3, 0, 0, 0, 32, 3, 0, 0, 3, 0, 0, 0,
        1, 0, 2, 0,
    ];

    fn draw(solids: &mut Solids, id: &'static str, z: f64) -> Projection {
        let spec = LayerSpec::new(id, Rect::new(27., 13., 8., 8.))
            .transform(Transform3D::translate(0., 0., z))
            .key(0);
        solids
            .project(&spec, TRIANGLE, spec.bounds.center(), 1., 1., &mut |_| {})
            .unwrap()
    }

    #[test]
    fn moving_and_resized_meshes_match_a_fresh_depth_buffer() {
        let mut scene = Solids::default();
        for scale in [1., 1., 1., 2., 0.75, 1.] {
            for offset in [0., 0., 0., 16., -1., 65., 0.] {
                let mut fresh = Solids::default();
                scene.begin(scale);
                fresh.begin(scale);
                for (id, dx, z) in [("front", offset, 2.), ("back", 0., 1.)] {
                    let spec = LayerSpec::new(id, Rect::new(27., 13., 8., 8.))
                        .transform(Transform3D::translate(dx, 0., z))
                        .key(0);
                    let project = |s: &mut Solids| {
                        s.project(
                            &spec,
                            TRIANGLE,
                            spec.bounds.center(),
                            1.,
                            scale,
                            &mut |_| {},
                        )
                        .unwrap()
                    };
                    let Projection::Draw(expected, _) = project(&mut fresh) else {
                        panic!()
                    };
                    if let Projection::Draw(actual, _) = project(&mut scene) {
                        assert_eq!(expected.pixels, actual.pixels);
                    }
                }
            }
        }
    }

    #[test]
    fn retained_mesh_occludes_a_moving_mesh_until_it_passes_in_front() {
        let mut scene = Solids::default();
        for _ in 0..2 {
            scene.begin(1.);
            let Projection::Draw(image, bounds) = draw(&mut scene, "front", 2.) else {
                panic!()
            };
            assert_eq!(bounds, Rect::new(31., 17., 8., 8.));
            assert_eq!(image.pixels[3], 255);
            assert!(image.pixels.chunks_exact(4).any(|p| p[3] == 128));
            let Projection::Draw(back, _) = draw(&mut scene, "moving", 0.) else {
                panic!()
            };
            assert!(back.pixels.iter().all(|&v| v == 0));
        }
        scene.begin(1.);
        assert!(matches!(
            draw(&mut scene, "front", 2.),
            Projection::Retained
        ));
        let Projection::Draw(behind, _) = draw(&mut scene, "moving", 1.) else {
            panic!()
        };
        assert_eq!(behind.pixels[3], 0);
        scene.begin(1.);
        assert!(matches!(
            draw(&mut scene, "front", 2.),
            Projection::Retained
        ));
        let Projection::Draw(ahead, _) = draw(&mut scene, "moving", 3.) else {
            panic!()
        };
        assert_eq!(ahead.pixels[3], 255);
        scene.begin(1.);
        let Projection::Draw(alone, _) = draw(&mut scene, "moving", 3.) else {
            panic!()
        };
        assert_eq!(alone.pixels, ahead.pixels);
    }
}
