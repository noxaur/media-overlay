//! One reusable real DFT per analyzer. Never called from the capture callback.
use overlay_core::{analyzer::Spectrum, Analyzer};
use std::{ffi::c_void, ptr::NonNull};

const N: usize = Analyzer::N;
const HALF: usize = N / 2;

#[repr(C)]
struct Split {
    re: *mut f32,
    im: *mut f32,
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vDSP_DFT_zrop_CreateSetup(prev: *mut c_void, n: usize, direction: i32) -> *mut c_void;
    fn vDSP_DFT_DestroySetup(setup: *mut c_void);
    fn vDSP_ctoz(input: *const f32, stride: isize, out: *const Split, step: isize, count: usize);
    fn vDSP_DFT_Execute(
        setup: *mut c_void,
        even: *const f32,
        odd: *const f32,
        re: *mut f32,
        im: *mut f32,
    );
    fn vDSP_zvabs(input: *const Split, stride: isize, out: *mut f32, step: isize, count: usize);
}

struct Transform {
    setup: NonNull<c_void>,
    even: [f32; HALF],
    odd: [f32; HALF],
    re: [f32; HALF],
    im: [f32; HALF],
}

pub fn create() -> Option<Box<dyn Spectrum>> {
    let setup = NonNull::new(unsafe { vDSP_DFT_zrop_CreateSetup(std::ptr::null_mut(), N, 1) })?;
    Some(Box::new(Transform {
        setup,
        even: [0.; HALF],
        odd: [0.; HALF],
        re: [0.; HALF],
        im: [0.; HALF],
    }))
}

impl Drop for Transform {
    fn drop(&mut self) {
        unsafe { vDSP_DFT_DestroySetup(self.setup.as_ptr()) }
    }
}

impl Spectrum for Transform {
    fn magnitudes(&mut self, input: &[f32], out: &mut [f32]) {
        assert_eq!(input.len(), N);
        assert_eq!(out.len(), HALF);
        let split = Split {
            re: self.even.as_mut_ptr(),
            im: self.odd.as_mut_ptr(),
        };
        let bins = Split {
            re: self.re.as_mut_ptr(),
            im: self.im.as_mut_ptr(),
        };
        // Each pair of input samples becomes one split complex value. Both
        // buffers have HALF lanes and the setup is exclusive to this analyzer.
        unsafe {
            vDSP_ctoz(input.as_ptr(), 2, &split, 1, HALF);
            vDSP_DFT_Execute(self.setup.as_ptr(), split.re, split.im, bins.re, bins.im);
            vDSP_zvabs(&bins, 1, out.as_mut_ptr(), 1, HALF);
        }
        // vDSP packs Nyquist into the imaginary part of DC.
        out[0] = self.re[0].abs();
    }
}

#[test]
fn matches_portable_spectrum() {
    use overlay_core::analyzer::Fft;
    let mut reference = Fft::new(N);
    let mut accelerated = create().unwrap();
    let mut seed = 42u32;
    for frame in 0..100 {
        let input: [f32; N] = std::array::from_fn(|i| match frame {
            0 => 0.,
            1 => 1.,
            2 => {
                if i % 2 == 0 {
                    1.
                } else {
                    -1.
                }
            }
            3 => (i == 1) as u8 as f32,
            _ => {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                seed as i32 as f32 / i32::MAX as f32
            }
        });
        let mut a = [0.; HALF];
        let mut b = [0.; HALF];
        reference.magnitudes(&input, &mut a);
        accelerated.magnitudes(&input, &mut b);
        for (x, y) in a.into_iter().zip(b) {
            assert!((x - y).abs() < 0.0002, "{x} vs {y}");
        }
    }
}

#[test]
fn analyzer_preserves_live_response_across_rate_changes_and_silence() {
    struct Input {
        samples: [f32; N],
        rate: f64,
    }
    impl overlay_core::AudioSource for Input {
        fn sample_rate(&self) -> f64 {
            self.rate
        }
        fn latest_samples(&self, out: &mut [f32]) {
            out.copy_from_slice(&self.samples);
        }
    }
    let mut source = Input {
        samples: [0.; N],
        rate: 48000.,
    };
    let mut reference = Analyzer::new();
    let mut accelerated = Analyzer::with_spectrum(Some(create().unwrap()));
    for frame in 0..600 {
        if frame == 300 {
            source.rate = 44100.;
        }
        for (i, x) in source.samples.iter_mut().enumerate() {
            let t = (i + frame * 800) as f64 / source.rate;
            *x = if frame % 100 < 8 {
                0.
            } else {
                (0.18 * (t * 431.).sin() + 0.07 * (t * 3110.).sin() + 0.02 * (t * t * 1900.).cos())
                    as f32
            };
        }
        reference.update(&source, 1. / 60.);
        accelerated.update(&source, 1. / 60.);
        assert_eq!(reference.silent, accelerated.silent);
        assert_eq!(reference.wave, accelerated.wave);
        assert_eq!(reference.level, accelerated.level);
        for (a, b) in reference.bands.iter().zip(accelerated.bands) {
            assert!((a - b).abs() < 0.00002, "frame {frame}: {a} vs {b}");
        }
        assert!((reference.bass - accelerated.bass).abs() < 0.00002);
        assert!((reference.onset - accelerated.onset).abs() < 0.00002);
    }
}
