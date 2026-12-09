//! The GPU renderer against the reference pictures, one drawing feature at a time (see `common::cases`).
//! Each case must come out within a few levels of 8 bits: edges differ a little (the reference worked
//! coverage out to its own precision) and gradients are dithered differently.
//!
//! `MO_PARITY_OUT=dir` writes what the GPU drew for each case, for looking at; `MO_BLESS=1` makes it the
//! new reference.

mod common;

use common::cases::{cases, H, SCALE, W};
use common::{compare, reference, renderer};

#[test]
fn parity() {
    let mut r = renderer();
    let mut failed = Vec::new();
    for case in cases() {
        let gpu = r.render_image(W, H, SCALE, |c| (case.draw)(c)).expect("gpu render");
        if let Ok(dir) = std::env::var("MO_PARITY_OUT") {
            gpu.write_png(std::path::Path::new(&format!("{dir}/{}-gpu.png", case.name))).unwrap();
        }
        let want = reference(&case.name, &gpu);
        let (mean, max, off) = compare(&gpu, &want, 24);
        let px = (gpu.width * gpu.height) as usize;
        eprintln!("{}: mean {mean:.3}, max {max}, {off} of {px} pixels off by more than 24", case.name);
        if mean > case.mean_limit {
            failed.push(format!("{}: mean difference {mean:.3} > {}", case.name, case.mean_limit));
        }
        // Only along edges may a pixel differ by much, and edges are a small part of any case here.
        if off * 50 > px {
            failed.push(format!("{}: {off} pixels differ by more than 24 levels", case.name));
        }
    }
    assert!(failed.is_empty(), "{}", failed.join("\n"));
}
