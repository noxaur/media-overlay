//! Every dream pressing through the GPU renderer, as contact sheets.
//!   cargo run --release -p overlay-gpu --example dream -- [out-prefix]
//! writes <prefix>-styles.png (each style in its best state), <prefix>-states.png (one style, MO_DREAM,
//! default badge, in every state) and <prefix>-mix.png (each style half-way through its transition).
//! MO_TIME sets the shaders' clock (default 3.0).

use overlay_core::geom::pt;
use overlay_draw::scene::dream::{draw_pressing, state, style, Pressing, STATES, STYLES};
use overlay_draw::Canvas;
use overlay_gpu::Renderer;

const CELL: f64 = 220.0;
const COLS: usize = 7;

fn sheet(r: &mut Renderer, path: &str, n: usize, each: impl Fn(usize) -> Pressing) {
    let rows = n.div_ceil(COLS);
    let img = r
        .render_image(CELL * COLS as f64, CELL * rows as f64, 2.0, |c: &mut dyn Canvas| {
            for i in 0..n {
                let ctr = pt(CELL * ((i % COLS) as f64 + 0.5), CELL * ((i / COLS) as f64 + 0.5));
                draw_pressing(c, &each(i), ctr, CELL * 0.45);
            }
        })
        .unwrap_or_else(|e| panic!("{e}"));
    img.write_png(std::path::Path::new(path)).expect("png");
    println!("wrote {path}");
}

fn main() {
    let prefix = std::env::args().nth(1).unwrap_or_else(|| "/tmp/dream".into());
    let time: f64 = std::env::var("MO_TIME").ok().and_then(|t| t.parse().ok()).unwrap_or(3.0);
    let mut r = Renderer::new().unwrap_or_else(|e| panic!("{e}"));
    println!("{}", r.device_name());
    let at = |p: Pressing| Pressing { time, spin: 0.4, ..p };

    sheet(&mut r, &format!("{prefix}-styles.png"), STYLES.len(), |i| at(Pressing::new(&STYLES[i])));

    let one = style(&std::env::var("MO_DREAM").unwrap_or_else(|_| "badge".into())).unwrap_or(&STYLES[0]);
    sheet(&mut r, &format!("{prefix}-states.png"), STATES.len(), |i| at(Pressing { state: &STATES[i], ..Pressing::new(one) }));

    sheet(&mut r, &format!("{prefix}-mix.png"), STYLES.len(), |i| {
        let p = Pressing::new(&STYLES[i]);
        let from = if p.state.id == "unknown" { state("idle") } else { state("unknown") };
        at(Pressing { from, mix: 0.5, ..p })
    });
}
