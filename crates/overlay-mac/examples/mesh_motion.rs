//! Exercise the six native mesh projections with changing pose, arm and pulley.
//! Emit one fingerprint per pose before timing the 2× scene without hashing.
//! Compare fingerprints using the same toolchain and architecture.
#[cfg(all(target_os = "macos", feature = "software-mac"))]
#[path = "../../overlay-draw/examples/support/fixture.rs"]
mod fixture;
#[cfg(all(target_os = "macos", feature = "software-mac"))]
#[path = "../src/software/solids.rs"]
mod solids;

#[cfg(all(target_os = "macos", feature = "software-mac"))]
fn main() {
    use overlay_core::Point;
    use overlay_draw::{compose::MeshCompositor, Canvas, Compositor, LayerSpec};
    use std::{
        hash::{DefaultHasher, Hasher},
        time::Instant,
    };
    #[derive(Default)]
    struct Mesh {
        solids: solids::Solids,
        hash: DefaultHasher,
        verify: bool,
        scale: f64,
        count: usize,
    }
    impl Compositor for Mesh {
        fn meshes(&mut self) -> Option<&mut dyn MeshCompositor> {
            Some(self)
        }
        fn layer(&mut self, _: &LayerSpec, _: &mut dyn FnMut(&mut dyn Canvas)) {}
    }
    impl MeshCompositor for Mesh {
        fn mesh_layer(
            &mut self,
            spec: &LayerSpec,
            geometry: &'static [u8],
            origin: Point,
            unit: f64,
            paint: &mut dyn FnMut(&mut dyn Canvas),
        ) {
            if let Some(solids::Projection::Draw(img, b)) = self
                .solids
                .project(spec, geometry, origin, unit, self.scale, paint)
            {
                self.count += 1;
                if self.verify {
                    self.hash.write(&img.pixels);
                    for v in [b.x, b.y, b.width, b.height] {
                        self.hash.write_u64(v.to_bits());
                    }
                }
                std::hint::black_box(img);
            }
        }
    }
    let mut m = fixture::model();
    assert!(
        m.vinyl && m.record.now.is_none(),
        "run with MO_FLAG_vinyl=1 MO_CUE=0.38"
    );
    let mut c = Mesh::default();
    // This benchmark isolates mesh work. The live audio halo has its own probe.
    m.scribble.x = 0.;
    let mut times = Vec::with_capacity(300);
    for i in 0..400 {
        c.verify = i < 100;
        c.scale = if c.verify {
            [1., 1.375, 2., 3.1][i / 25]
        } else {
            2.
        };
        let t = i as f64 * 0.122;
        let amplitude = if c.verify { 34. } else { 4. };
        m.disc_angle = t;
        m.tilt_x.x = amplitude * t.sin();
        m.tilt_y.x = amplitude * (t * 0.41).cos();
        m.arm_travel.x = overlay_core::turntable::stylus(t.cos() * 0.5 + 0.5);
        m.arm_lift.x = (t.sin() + 1.) / 2.;
        m.bob.height = 2.5 * t.cos();
        c.count = 0;
        c.hash = DefaultHasher::new();
        let start = Instant::now();
        c.solids.begin(c.scale);
        overlay_draw::scene::draw_overlay(&m, &mut c, overlay_core::platform::window_size());
        assert_eq!(c.count, 6, "expected all six moving meshes");
        if c.verify {
            println!("{i} {} {:016x}", c.count, c.hash.finish());
        } else {
            times.push(start.elapsed().as_secs_f64() * 1e3);
        }
    }
    times.sort_by(f64::total_cmp);
    eprintln!(
        "mesh ms p50 {:.3} p95 {:.3} p99 {:.3}",
        times[149], times[284], times[296]
    );
}

#[cfg(not(all(target_os = "macos", feature = "software-mac")))]
fn main() {
    eprintln!("Use macOS with --no-default-features --features software-mac");
}
