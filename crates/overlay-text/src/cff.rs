//! PostScript outlines: `CFF ` (Type 2 charstrings, including CID-keyed fonts with FDSelect) and
//! `CFF2` (with `blend` for variations). Hints are read past and ignored; the result is a path of
//! cubic curves at 1 unit = 1 em, y down.

use overlay_core::geom::pt;
use overlay_draw::Path;

use crate::reader::{tail, u16_at, Reader};
use crate::sfnt::Face;
use crate::var::ItemStore;

const MAX_SUBR_DEPTH: u32 = 10;
const MAX_OPS: usize = 200_000;

/// An INDEX: `count` objects whose bytes are addressed by an offset array.
#[derive(Clone, Copy, Debug, Default)]
struct Index {
    count: u32,
    off_size: u8,
    offsets: usize,
    data: usize,
}

impl Index {
    /// Reads an INDEX at `pos`; returns it and the position just after it.
    fn parse(t: &[u8], pos: usize, cff2: bool) -> Option<(Index, usize)> {
        let mut r = Reader::at(t, pos)?;
        let count = if cff2 { r.u32()? } else { r.u16()? as u32 };
        if count == 0 {
            return Some((Index::default(), r.pos()));
        }
        let off_size = r.u8()?;
        if !(1..=4).contains(&off_size) {
            return None;
        }
        let offsets = r.pos();
        let table = (count as usize).checked_add(1)?.checked_mul(off_size as usize)?;
        let data = offsets.checked_add(table)?.checked_sub(1)?;
        let mut last = Reader::at(t, offsets + count as usize * off_size as usize)?;
        let end = data.checked_add(last.uint(off_size)? as usize)?;
        Some((Index { count, off_size, offsets, data }, end))
    }

    fn get<'a>(&self, t: &'a [u8], i: u32) -> Option<&'a [u8]> {
        if i >= self.count {
            return None;
        }
        let mut r = Reader::at(t, self.offsets + i as usize * self.off_size as usize)?;
        let a = r.uint(self.off_size)? as usize;
        let b = r.uint(self.off_size)? as usize;
        if a == 0 || b < a {
            return None;
        }
        t.get(self.data + a..self.data + b)
    }

    fn bias(&self) -> i32 {
        match self.count {
            0..1240 => 107,
            1240..33900 => 1131,
            _ => 32768,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct FontDict {
    subrs: Index,
    vsindex: u16,
}

/// Where everything lives inside the `CFF `/`CFF2` table.
#[derive(Clone, Debug)]
pub struct Cff {
    cff2: bool,
    charstrings: Index,
    global_subrs: Index,
    fds: Vec<FontDict>,
    fd_select: Option<usize>,
    /// Charstring units to ems (FontMatrix's x scale).
    scale: f64,
    vstore: Option<usize>,
}

type Dict = Vec<(u16, Vec<f64>)>;

fn parse_dict(d: &[u8]) -> Option<Dict> {
    let mut r = Reader::new(d);
    let mut out = Vec::new();
    let mut operands = Vec::new();
    while let Some(b0) = r.u8() {
        match b0 {
            0..=21 => {
                let op = if b0 == 12 { 1200 + r.u8()? as u16 } else { b0 as u16 };
                out.push((op, std::mem::take(&mut operands)));
            }
            22..=27 => {
                // CFF2 operators that may appear in Private DICTs (vsindex 22, blend 23); vstore is 24.
                out.push((b0 as u16, std::mem::take(&mut operands)));
            }
            28 => operands.push(r.i16()? as f64),
            29 => operands.push(r.i32()? as f64),
            30 => operands.push(real(&mut r)?),
            32..=246 => operands.push(b0 as f64 - 139.0),
            247..=250 => operands.push(((b0 as f64 - 247.0) * 256.0) + r.u8()? as f64 + 108.0),
            251..=254 => operands.push(-((b0 as f64 - 251.0) * 256.0) - r.u8()? as f64 - 108.0),
            _ => return None,
        }
        if operands.len() > 513 {
            return None;
        }
    }
    Some(out)
}

fn real(r: &mut Reader) -> Option<f64> {
    let mut s = String::new();
    'outer: loop {
        let b = r.u8()?;
        for nib in [b >> 4, b & 0xf] {
            match nib {
                0..=9 => s.push((b'0' + nib) as char),
                0xa => s.push('.'),
                0xb => s.push('E'),
                0xc => s.push_str("E-"),
                0xe => s.push('-'),
                0xf => break 'outer,
                _ => {}
            }
        }
        if s.len() > 64 {
            return None;
        }
    }
    Some(s.parse().unwrap_or(0.0))
}

fn get(dict: &Dict, op: u16) -> Option<&[f64]> {
    dict.iter().find(|e| e.0 == op).map(|e| e.1.as_slice())
}

impl Cff {
    pub fn parse(face: &Face) -> Option<Cff> {
        if let Some(t) = face.table(b"CFF ") {
            Cff::parse_cff1(t, face.units_per_em)
        } else {
            Cff::parse_cff2(face.table(b"CFF2")?, face.units_per_em)
        }
    }

    fn private(t: &[u8], top: &Dict, cff2: bool) -> Option<FontDict> {
        let p = get(top, 18)?;
        if p.len() < 2 {
            return None;
        }
        let (size, off) = (p[0] as usize, p[1] as usize);
        let dict = parse_dict(crate::reader::slice(t, off, size)?)?;
        let subrs = match get(&dict, 19).and_then(|v| v.first()) {
            Some(&rel) => Index::parse(t, off + rel as usize, cff2).map(|i| i.0).unwrap_or_default(),
            None => Index::default(),
        };
        let vsindex = get(&dict, 22).and_then(|v| v.first()).map(|&v| v as u16).unwrap_or(0);
        Some(FontDict { subrs, vsindex })
    }

    fn finish(t: &[u8], top: &Dict, charstrings: Index, global_subrs: Index, cff2: bool, upem: u16) -> Option<Cff> {
        let fds = match get(top, 1236).and_then(|v| v.first()) {
            Some(&off) => {
                let (fd_index, _) = Index::parse(t, off as usize, cff2)?;
                (0..fd_index.count.min(256))
                    .map(|i| fd_index.get(t, i).and_then(parse_dict).and_then(|d| Cff::private(t, &d, cff2)).unwrap_or_default())
                    .collect()
            }
            None => vec![Cff::private(t, top, cff2).unwrap_or_default()],
        };
        let scale = get(top, 1207).and_then(|m| m.first().copied()).filter(|&s| s > 0.0 && s < 1.0).unwrap_or(1.0 / upem as f64);
        Some(Cff {
            cff2,
            charstrings,
            global_subrs,
            fds,
            fd_select: get(top, 1237).and_then(|v| v.first()).map(|&v| v as usize),
            scale,
            vstore: get(top, 24).and_then(|v| v.first()).map(|&v| v as usize),
        })
    }

    fn parse_cff1(t: &[u8], upem: u16) -> Option<Cff> {
        let hdr = *t.get(2)? as usize;
        let (_names, next) = Index::parse(t, hdr, false)?;
        let (tops, next) = Index::parse(t, next, false)?;
        let (_strings, next) = Index::parse(t, next, false)?;
        let (global_subrs, _) = Index::parse(t, next, false)?;
        let top = parse_dict(tops.get(t, 0)?)?;
        let cs = *get(&top, 17)?.first()? as usize;
        let (charstrings, _) = Index::parse(t, cs, false)?;
        Cff::finish(t, &top, charstrings, global_subrs, false, upem)
    }

    fn parse_cff2(t: &[u8], upem: u16) -> Option<Cff> {
        let hdr = *t.get(2)? as usize;
        let top_len = u16_at(t, 3)? as usize;
        let top = parse_dict(crate::reader::slice(t, hdr, top_len)?)?;
        let (global_subrs, _) = Index::parse(t, hdr + top_len, true)?;
        let cs = *get(&top, 17)?.first()? as usize;
        let (charstrings, _) = Index::parse(t, cs, true)?;
        Cff::finish(t, &top, charstrings, global_subrs, true, upem)
    }

    fn fd_for(&self, t: &[u8], gid: u16) -> usize {
        let Some(off) = self.fd_select else { return 0 };
        (|| {
            let mut r = Reader::at(t, off)?;
            match r.u8()? {
                0 => {
                    r.skip(gid as usize)?;
                    Some(r.u8()? as usize)
                }
                3 => {
                    let n = r.u16()?;
                    let mut first = r.u16()?;
                    for _ in 0..n {
                        let fd = r.u8()?;
                        let next = r.u16()?;
                        if gid >= first && gid < next {
                            return Some(fd as usize);
                        }
                        first = next;
                    }
                    None
                }
                4 => {
                    let n = r.u32()?;
                    let mut first = r.u32()?;
                    for _ in 0..n.min(65536) {
                        let fd = r.u16()?;
                        let next = r.u32()?;
                        if (gid as u32) >= first && (gid as u32) < next {
                            return Some(fd as usize);
                        }
                        first = next;
                    }
                    None
                }
                _ => None,
            }
        })()
        .unwrap_or(0)
    }

    /// The outline of `gid` at 1 unit = 1 em, y down.
    pub fn outline(&self, t: &[u8], gid: u16, coords: &[i16]) -> Option<Path> {
        let code = self.charstrings.get(t, gid as u32)?;
        let fd = self.fds.get(self.fd_for(t, gid)).copied().unwrap_or_default();
        let store = self.vstore.and_then(|o| tail(t, o + 2)).and_then(ItemStore::new);
        let mut m = Machine {
            t,
            cff: self,
            local: fd.subrs,
            stack: Vec::with_capacity(48),
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_done: self.cff2,
            open: false,
            path: Path::new(),
            scale: self.scale,
            ops: 0,
            store,
            coords,
            scalars: None,
            vsindex: fd.vsindex,
        };
        m.run(code, 0)?;
        if m.open {
            m.path.close();
        }
        Some(m.path)
    }
}

struct Machine<'a> {
    t: &'a [u8],
    cff: &'a Cff,
    local: Index,
    stack: Vec<f64>,
    x: f64,
    y: f64,
    stems: usize,
    width_done: bool,
    open: bool,
    path: Path,
    scale: f64,
    ops: usize,
    store: Option<ItemStore<'a>>,
    coords: &'a [i16],
    scalars: Option<Vec<f32>>,
    vsindex: u16,
}

#[derive(PartialEq)]
enum Flow {
    Continue,
    Return,
    End,
}

impl Machine<'_> {
    fn p(&self, x: f64, y: f64) -> overlay_core::geom::Point {
        pt(x * self.scale, -y * self.scale)
    }

    fn move_to(&mut self, dx: f64, dy: f64) {
        if self.open {
            self.path.close();
        }
        self.x += dx;
        self.y += dy;
        let p = self.p(self.x, self.y);
        self.path.move_to(p);
        self.open = true;
    }

    fn line_to(&mut self, dx: f64, dy: f64) {
        if !self.open {
            self.move_to(0.0, 0.0);
        }
        self.x += dx;
        self.y += dy;
        let p = self.p(self.x, self.y);
        self.path.line_to(p);
    }

    #[allow(clippy::too_many_arguments)]
    fn curve_to(&mut self, dx1: f64, dy1: f64, dx2: f64, dy2: f64, dx3: f64, dy3: f64) {
        if !self.open {
            self.move_to(0.0, 0.0);
        }
        let (x1, y1) = (self.x + dx1, self.y + dy1);
        let (x2, y2) = (x1 + dx2, y1 + dy2);
        self.x = x2 + dx3;
        self.y = y2 + dy3;
        let (a, b, c) = (self.p(x1, y1), self.p(x2, y2), self.p(self.x, self.y));
        self.path.curve_to(a, b, c);
    }

    /// Drops a leading width operand the first time a stack-clearing operator sees an odd one out.
    fn take_width(&mut self, extra: bool) {
        if !self.width_done {
            self.width_done = true;
            if extra && !self.stack.is_empty() {
                self.stack.remove(0);
            }
        }
    }

    fn blend(&mut self) -> Option<()> {
        let n = self.stack.pop()? as usize;
        if self.scalars.is_none() {
            self.scalars = Some(self.store.map(|s| s.scalars(self.vsindex, self.coords)).unwrap_or_default());
        }
        let scalars = self.scalars.as_ref()?;
        let k = scalars.len();
        let total = n.checked_mul(k + 1)?;
        if total > self.stack.len() {
            return None;
        }
        let base = self.stack.len() - total;
        for i in 0..n {
            let mut v = self.stack[base + i];
            for (j, s) in scalars.iter().enumerate() {
                v += self.stack[base + n + i * k + j] * *s as f64;
            }
            self.stack[base + i] = v;
        }
        self.stack.truncate(base + n);
        Some(())
    }

    fn run(&mut self, code: &[u8], depth: u32) -> Option<Flow> {
        if depth > MAX_SUBR_DEPTH {
            return None;
        }
        let mut r = Reader::new(code);
        while let Some(b0) = r.u8() {
            self.ops += 1;
            if self.ops > MAX_OPS || self.stack.len() > 513 {
                return None;
            }
            let s = &mut self.stack;
            match b0 {
                28 => s.push(r.i16()? as f64),
                32..=246 => s.push(b0 as f64 - 139.0),
                247..=250 => s.push((b0 as f64 - 247.0) * 256.0 + r.u8()? as f64 + 108.0),
                251..=254 => s.push(-(b0 as f64 - 251.0) * 256.0 - r.u8()? as f64 - 108.0),
                255 => s.push(r.i32()? as f64 / 65536.0),
                1 | 3 | 18 | 23 => {
                    let odd = s.len() % 2 == 1;
                    self.take_width(odd);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                }
                19 | 20 => {
                    let odd = s.len() % 2 == 1;
                    self.take_width(odd);
                    self.stems += self.stack.len() / 2;
                    self.stack.clear();
                    r.skip(self.stems.div_ceil(8))?;
                }
                21 => {
                    let extra = s.len() > 2;
                    self.take_width(extra);
                    let (dx, dy) = (*self.stack.first()?, *self.stack.get(1)?);
                    self.move_to(dx, dy);
                    self.stack.clear();
                }
                22 | 4 => {
                    let extra = s.len() > 1;
                    self.take_width(extra);
                    let d = *self.stack.first()?;
                    if b0 == 22 {
                        self.move_to(d, 0.0)
                    } else {
                        self.move_to(0.0, d)
                    }
                    self.stack.clear();
                }
                5 => {
                    let a = std::mem::take(&mut self.stack);
                    for c in a.as_chunks::<2>().0.iter() {
                        self.line_to(c[0], c[1]);
                    }
                }
                6 | 7 => {
                    let a = std::mem::take(&mut self.stack);
                    let mut horizontal = b0 == 6;
                    for &d in &a {
                        if horizontal {
                            self.line_to(d, 0.0)
                        } else {
                            self.line_to(0.0, d)
                        }
                        horizontal = !horizontal;
                    }
                }
                8 => {
                    let a = std::mem::take(&mut self.stack);
                    for c in a.as_chunks::<6>().0.iter() {
                        self.curve_to(c[0], c[1], c[2], c[3], c[4], c[5]);
                    }
                }
                24 => {
                    let a = std::mem::take(&mut self.stack);
                    if a.len() < 8 {
                        continue;
                    }
                    let curves = (a.len() - 2) / 6;
                    for c in a[..curves * 6].as_chunks::<6>().0.iter() {
                        self.curve_to(c[0], c[1], c[2], c[3], c[4], c[5]);
                    }
                    self.line_to(a[curves * 6], a[curves * 6 + 1]);
                }
                25 => {
                    let a = std::mem::take(&mut self.stack);
                    if a.len() < 8 {
                        continue;
                    }
                    let lines = (a.len() - 6) / 2;
                    for c in a[..lines * 2].as_chunks::<2>().0.iter() {
                        self.line_to(c[0], c[1]);
                    }
                    let c = &a[lines * 2..];
                    self.curve_to(c[0], c[1], c[2], c[3], c[4], c[5]);
                }
                26 | 27 => {
                    let a = std::mem::take(&mut self.stack);
                    let (mut first, rest) = if a.len() % 4 == 1 { (a[0], &a[1..]) } else { (0.0, &a[..]) };
                    for c in rest.as_chunks::<4>().0.iter() {
                        if b0 == 26 {
                            self.curve_to(first, c[0], c[1], c[2], 0.0, c[3]);
                        } else {
                            self.curve_to(c[0], first, c[1], c[2], c[3], 0.0);
                        }
                        first = 0.0;
                    }
                }
                30 | 31 => {
                    let a = std::mem::take(&mut self.stack);
                    let mut horizontal = b0 == 31;
                    let mut i = 0;
                    while i + 4 <= a.len() {
                        let last = if a.len() - i == 5 { a[i + 4] } else { 0.0 };
                        if horizontal {
                            self.curve_to(a[i], 0.0, a[i + 1], a[i + 2], last, a[i + 3]);
                        } else {
                            self.curve_to(0.0, a[i], a[i + 1], a[i + 2], a[i + 3], last);
                        }
                        i += 4;
                        horizontal = !horizontal;
                    }
                }
                10 | 29 => {
                    let idx = self.stack.pop()? as i32;
                    let (index, global) = if b0 == 10 { (self.local, false) } else { (self.cff.global_subrs, true) };
                    let _ = global;
                    let i = idx.checked_add(index.bias())?;
                    let sub = index.get(self.t, u32::try_from(i).ok()?)?;
                    if self.run(sub, depth + 1)? == Flow::End {
                        return Some(Flow::End);
                    }
                }
                11 => return Some(Flow::Return),
                14 => {
                    if !self.cff.cff2 {
                        let extra = s.len() == 1 || s.len() == 5;
                        self.take_width(extra);
                        if self.open {
                            self.path.close();
                            self.open = false;
                        }
                        return Some(Flow::End);
                    }
                }
                15 => {
                    self.vsindex = self.stack.pop()? as u16;
                    self.scalars = None;
                }
                16 => self.blend()?,
                12 => {
                    let b1 = r.u8()?;
                    let a = std::mem::take(&mut self.stack);
                    match b1 {
                        35 if a.len() >= 12 => {
                            self.curve_to(a[0], a[1], a[2], a[3], a[4], a[5]);
                            self.curve_to(a[6], a[7], a[8], a[9], a[10], a[11]);
                        }
                        34 if a.len() >= 7 => {
                            self.curve_to(a[0], 0.0, a[1], a[2], a[3], 0.0);
                            self.curve_to(a[4], 0.0, a[5], -a[2], a[6], 0.0);
                        }
                        36 if a.len() >= 9 => {
                            self.curve_to(a[0], a[1], a[2], a[3], a[4], 0.0);
                            self.curve_to(a[5], 0.0, a[6], a[7], a[8], -(a[1] + a[3] + a[7]));
                        }
                        37 if a.len() >= 11 => {
                            let dx: f64 = a[0] + a[2] + a[4] + a[6] + a[8];
                            let dy: f64 = a[1] + a[3] + a[5] + a[7] + a[9];
                            let (dx6, dy6) = if dx.abs() > dy.abs() { (a[10], -dy) } else { (-dx, a[10]) };
                            self.curve_to(a[0], a[1], a[2], a[3], a[4], a[5]);
                            self.curve_to(a[6], a[7], a[8], a[9], dx6, dy6);
                        }
                        _ => {}
                    }
                }
                _ => {
                    // Reserved or unsupported operator: drop the operands.
                    self.stack.clear();
                }
            }
        }
        Some(Flow::Continue)
    }
}

/// The CFF outline of `gid` (parsing the table once per face).
pub(crate) fn outline(face: &Face, gid: u16, coords: &[i16]) -> Option<Path> {
    let cff = face.cff.get_or_init(|| Cff::parse(face)).as_ref()?;
    let t = face.table(if cff.cff2 { b"CFF2" } else { b"CFF " })?;
    cff.outline(t, gid, coords)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dict_operands() {
        // 139 → 0, 0xf7 0x00 → 108, 28 0x01 0x00 → 256, op 17.
        let d = parse_dict(&[139, 0xf7, 0x00, 28, 0x01, 0x00, 17]).unwrap();
        assert_eq!(d, vec![(17, vec![0.0, 108.0, 256.0])]);
        let d = parse_dict(&[30, 0x1a, 0x25, 0xff, 12, 7]).unwrap();
        assert_eq!(d[0].0, 1207);
        assert!((d[0].1[0] - 1.25).abs() < 1e-9);
    }

    /// Runs a bare charstring with no subroutines.
    fn run(code: &[u8]) -> Path {
        let cff = Cff {
            cff2: false,
            charstrings: Index::default(),
            global_subrs: Index::default(),
            fds: vec![],
            fd_select: None,
            scale: 0.001,
            vstore: None,
        };
        let mut m = Machine {
            t: &[],
            cff: &cff,
            local: Index::default(),
            stack: vec![],
            x: 0.0,
            y: 0.0,
            stems: 0,
            width_done: false,
            open: false,
            path: Path::new(),
            scale: 0.001,
            ops: 0,
            store: None,
            coords: &[],
            scalars: None,
            vsindex: 0,
        };
        m.run(code, 0).unwrap();
        m.path
    }

    fn n(v: i32) -> Vec<u8> {
        if (-107..=107).contains(&v) {
            vec![(v + 139) as u8]
        } else {
            let b = (v as i16).to_be_bytes();
            vec![28, b[0], b[1]]
        }
    }

    #[test]
    fn width_moveto_lines_and_curves() {
        use overlay_draw::PathEl;
        // width 500, rmoveto 100 0, hlineto 200, vlineto 300, rrcurveto, endchar.
        let mut code = vec![];
        for v in [500, 100, 0] {
            code.extend(n(v));
        }
        code.push(21);
        code.extend(n(200));
        code.push(6);
        code.extend(n(300));
        code.push(7);
        for v in [0, 10, 0, 10, -10, 0] {
            code.extend(n(v));
        }
        code.push(8);
        code.push(14);
        let p = run(&code);
        assert_eq!(p.els[0], PathEl::MoveTo(pt(0.1, -0.0)));
        assert_eq!(p.els[1], PathEl::LineTo(pt(0.3, -0.0)));
        assert_eq!(p.els[2], PathEl::LineTo(pt(0.3, -0.3)));
        assert!(matches!(p.els[3], PathEl::CubicTo(..)));
        assert_eq!(p.els[4], PathEl::Close);
    }

    #[test]
    fn hintmask_skips_mask_bytes() {
        // Two stems (width 9 first), hintmask with one mask byte, then rmoveto and endchar.
        let mut code = vec![];
        for v in [9, 10, 20, 30, 40] {
            code.extend(n(v));
        }
        code.push(18);
        code.push(19);
        code.push(0xff); // mask byte, must not be read as an operator
        code.extend(n(5));
        code.extend(n(5));
        code.push(21);
        code.extend(n(10));
        code.push(6);
        code.push(14);
        let p = run(&code);
        assert_eq!(p.els.len(), 3);
    }

    #[test]
    fn garbage_does_not_panic() {
        let mut seed = 12345u32;
        for _ in 0..2000 {
            let code: Vec<u8> = (0..64)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect();
            let _ = parse_dict(&code);
            let cff = Cff { cff2: false, charstrings: Index::default(), global_subrs: Index::default(), fds: vec![], fd_select: None, scale: 0.001, vstore: None };
            let mut m = Machine {
                t: &[],
                cff: &cff,
                local: Index::default(),
                stack: vec![],
                x: 0.0,
                y: 0.0,
                stems: 0,
                width_done: false,
                open: false,
                path: Path::new(),
                scale: 0.001,
                ops: 0,
                store: None,
                coords: &[],
                scalars: None,
                vsindex: 0,
            };
            let _ = m.run(&code, 0);
        }
    }
}
