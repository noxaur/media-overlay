//! Bake and verify an offscreen, fixed-pose animation for scripts/retained_cycle.m.
//! This fixture holds the light, arm and controls still and isolates the two
//! periodic motions at 60 Hz. It is never used for live playback.
#[path = "../../overlay-draw/examples/support/fixture.rs"]
mod fixture;
use overlay_core::{platform::window_size, Deck};

use overlay_draw::scene::draw_overlay;
use overlay_gpu::{Output, Presented, Renderer};
use std::time::Instant;

// The record turns once in 300 frames. The pulley turns 100/11 times as fast.
const PERIODS: [usize; 2] = [300, 33];

struct Span {
    offset: usize,
    len: usize,
}
fn write_atlas(file: &str) {
    let mut m = fixture::model();
    assert!(m.vinyl && m.picture_disc, "set MO_FLAG_vinyl=1 and MO_PICTURE=1");
    m.scribble.x = 0.;
    m.dock = overlay_core::Dock::Mounted;
    m.deck_angle.x = std::f64::consts::FRAC_PI_2;
    let size = window_size();
    let mut r = Renderer::new().unwrap();
    let start = Instant::now();
    let tilt = (m.tilt_x.x, m.tilt_y.x);
    let mut draw = |i: usize, live: bool| {
        m.t = i as f64 / 60.;
        m.disc_angle = Deck::OMEGA * m.t;
        if live {
            m.tilt_x.x = tilt.0 + 1.6 * (m.t * 0.31).sin() + 0.9 * ((m.t * 0.73 + 1.3).sin() - 1.3_f64.sin());
            m.tilt_y.x = tilt.1
                + 1.6 * ((m.t * 0.27 + 2.1).sin() - 2.1_f64.sin())
                + 0.9 * ((m.t * 0.61 + 0.4).sin() - 0.4_f64.sin());
        }
        let Some(Presented::Pixels(img)) = r
            .frame(size, 2., &Output::Pixels, |c| {
                draw_overlay(&m, c, size);
                true
            })
            .unwrap()
        else {
            panic!()
        };
        img
    };
    let first = draw(0, false);
    let w = first.width as usize;
    let h = first.height as usize;
    assert_eq!((w, h), (1320, 720));
    let mut change = vec![false; w * h];
    let mut short = vec![false; w * h];
    // A pixel that changes after exactly one record turn belongs to the pulley.
    // Check every pulley phase to include infrequent highlights.
    for i in 0..PERIODS[1] {
        let a = if i == 0 { first.clone() } else { draw(i, false) };
        let b = draw(i + PERIODS[0], false);
        for (p, (x, y)) in a
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .zip(b.pixels.as_chunks::<4>().0)
            .enumerate()
        {
            short[p] |= x != y;
        }
    }
    for i in 1..=PERIODS[0] {
        let img = draw(i, false);
        for (p, (a, b)) in first
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .zip(img.pixels.as_chunks::<4>().0)
            .enumerate()
        {
            change[p] |= a != b;
        }
    }
    // Store only runs of changing pixels. The static background owns all other pixels.
    let mut spans = [vec![], vec![]];
    for y in 0..h {
        let mut x = 0;
        while x < w {
            let p = y * w + x;
            if !change[p] {
                x += 1;
                continue;
            }
            let group = usize::from(short[p]);
            let mut end = x + 1;
            while end < w && change[y * w + end] && usize::from(short[y * w + end]) == group {
                end += 1;
            }
            spans[group].push(Span {
                offset: p * 4,
                len: (end - x) * 4,
            });
            x = end;
        }
    }
    let mut f = std::io::BufWriter::new(std::fs::File::create_new(file).unwrap());
    use std::io::Write;
    f.write_all(&(w * h * 4).to_le_bytes()).unwrap();
    f.write_all(&first.pixels).unwrap();
    for (group, period) in PERIODS.into_iter().enumerate() {
        let rows = &spans[group];
        println!(
            "period {period} spans {} bytes {}",
            rows.len(),
            rows.iter().map(|r| r.len).sum::<usize>() * period
        );
        f.write_all(&rows.len().to_le_bytes()).unwrap();
        for s in rows {
            f.write_all(&s.offset.to_le_bytes()).unwrap();
            f.write_all(&s.len.to_le_bytes()).unwrap();
        }
        for i in 0..period {
            let img = if i == 0 { first.clone() } else { draw(i, false) };
            for s in rows {
                f.write_all(&img.pixels[s.offset..s.offset + s.len]).unwrap();
            }
        }
    }
    f.flush().unwrap();
    drop(f);
    println!("bake {:?}", start.elapsed());
    let mut atlas = Atlas::load(file);
    let mut bad = 0;
    let mut changed = 0;
    for i in 300..3600 {
        let img = draw(i, false);
        let out = atlas.render(i);
        if out != &img.pixels[..] {
            bad += 1;
            changed += out.iter().zip(img.pixels.iter()).filter(|(a, b)| a != b).count();
        }
    }
    println!("frames with differences={bad}/3300 differing bytes={changed}");
    assert_eq!(bad, 0, "the fixture cannot be replayed losslessly");

    // A mounted deck stays put, but the surface still responds to the normal.
    // Measure invalidation even with audio, controls and wall clock held fixed.
    let mut invalid = 0;
    let mut changed_pixels = 0;
    for i in 0..300 {
        let img = draw(i, true);
        let out = atlas.render(i);
        let differences = out
            .chunks_exact(4)
            .zip(img.pixels.chunks_exact(4))
            .filter(|(a, b)| a != b)
            .count();
        invalid += usize::from(differences != 0);
        changed_pixels += differences;
    }
    println!("mounted with drift: {invalid}/300 invalid frames, {changed_pixels} differing pixels");
}
struct Strip {
    rows: Vec<Span>,
    step: usize,
    period: usize,
    bytes: Vec<u8>,
}
struct Atlas {
    base: Vec<u8>,
    strips: Vec<Strip>,
}
impl Atlas {
    fn load(file: &str) -> Self {
        use std::io::Read;
        let mut f = std::io::BufReader::new(std::fs::File::open(file).unwrap());
        let num = |f: &mut std::io::BufReader<std::fs::File>| {
            let mut x = [0u8; std::mem::size_of::<usize>()];
            f.read_exact(&mut x).unwrap();
            usize::from_le_bytes(x)
        };
        let mut base = vec![0; num(&mut f)];
        f.read_exact(&mut base).unwrap();
        let mut strips = vec![];
        for period in PERIODS {
            let rows: Vec<_> = (0..num(&mut f))
                .map(|_| Span {
                    offset: num(&mut f),
                    len: num(&mut f),
                })
                .collect();
            let step = rows.iter().map(|s| s.len).sum::<usize>();
            let mut bytes = vec![0; period * step];
            f.read_exact(&mut bytes).unwrap();
            strips.push(Strip {
                rows,
                bytes,
                step,
                period,
            });
        }
        Self { base, strips }
    }
    fn render(&mut self, i: usize) -> &[u8] {
        for st in &self.strips {
            let mut src = (i % st.period) * st.step;
            for s in &st.rows {
                self.base[s.offset..s.offset + s.len].copy_from_slice(&st.bytes[src..src + s.len]);
                src += s.len;
            }
        }
        &self.base
    }
}
fn main() {
    let file = std::env::args().nth(1).expect("pass a new atlas file path");
    write_atlas(&file);
}
