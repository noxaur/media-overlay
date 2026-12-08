//! The Unicode properties layout needs, kept small: ignorable and emoji characters, scripts,
//! a simplified bidirectional algorithm, bracket mirroring, and Arabic joining types.

/// Characters that never draw on their own: variation selectors, joiners, bidi controls, tags.
pub fn is_ignorable(c: char) -> bool {
    let u = c as u32;
    matches!(u,
        0x00AD | 0x034F | 0x061C | 0x115F | 0x1160 | 0x17B4 | 0x17B5 | 0x180B..=0x180F
        | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFE00..=0xFE0F | 0xFEFF
        | 0xE0000..=0xE0FFF)
        || u < 0x20
        || (0x7F..0xA0).contains(&u)
}

/// Parts of emoji sequences that belong with the emoji before them: joiners, variation
/// selectors, skin tones, tags, the keycap mark, and regional indicators (flags).
pub fn is_emoji_component(c: char) -> bool {
    matches!(c as u32, 0x200D | 0xFE0E | 0xFE0F | 0x20E3 | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F | 0x1F1E6..=0x1F1FF)
}

/// Characters shown as emoji unless asked otherwise (a pragmatic subset of Emoji_Presentation).
pub fn is_emoji_presentation(c: char) -> bool {
    matches!(c as u32,
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD..=0x25FE | 0x2614..=0x2615
        | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA..=0x26AB | 0x26BD..=0x26BE
        | 0x26C4..=0x26C5 | 0x26CE | 0x26D4 | 0x26EA | 0x26F2..=0x26F3 | 0x26F5 | 0x26FA | 0x26FD
        | 0x2705 | 0x270A..=0x270B | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757
        | 0x2795..=0x2797 | 0x27B0 | 0x27BF | 0x2B1B..=0x2B1C | 0x2B50 | 0x2B55
        | 0x1F004 | 0x1F0CF | 0x1F18E | 0x1F191..=0x1F19A | 0x1F1E6..=0x1F1FF | 0x1F201
        | 0x1F21A | 0x1F22F | 0x1F232..=0x1F236 | 0x1F238..=0x1F23A | 0x1F250..=0x1F251
        | 0x1F300..=0x1F320 | 0x1F32D..=0x1F335 | 0x1F337..=0x1F37C | 0x1F37E..=0x1F393
        | 0x1F3A0..=0x1F3CA | 0x1F3CF..=0x1F3D3 | 0x1F3E0..=0x1F3F0 | 0x1F3F4 | 0x1F3F8..=0x1F43E
        | 0x1F440 | 0x1F442..=0x1F4FC | 0x1F4FF..=0x1F53D | 0x1F54B..=0x1F54E | 0x1F550..=0x1F567
        | 0x1F57A | 0x1F595..=0x1F596 | 0x1F5A4 | 0x1F5FB..=0x1F64F | 0x1F680..=0x1F6C5 | 0x1F6CC
        | 0x1F6D0..=0x1F6D2 | 0x1F6D5..=0x1F6D7 | 0x1F6DC..=0x1F6DF | 0x1F6EB..=0x1F6EC
        | 0x1F6F4..=0x1F6FC | 0x1F7E0..=0x1F7EB | 0x1F7F0 | 0x1F90C..=0x1F93A | 0x1F93C..=0x1F945
        | 0x1F947..=0x1F9FF | 0x1FA70..=0x1FAFF)
}

/// Combining marks (the common blocks), which attach to the character before them.
pub fn is_combining(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x05BF | 0x05C1..=0x05C2 | 0x05C4..=0x05C5
        | 0x05C7 | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06DC | 0x06DF..=0x06E4
        | 0x06E7..=0x06E8 | 0x06EA..=0x06ED | 0x0711 | 0x0730..=0x074A | 0x08D3..=0x08E1 | 0x08E3..=0x08FF
        | 0x0900..=0x0903 | 0x093A..=0x093C | 0x093E..=0x094F | 0x0951..=0x0957 | 0x0962..=0x0963
        | 0x0981..=0x0983 | 0x09BC | 0x09BE..=0x09CD | 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E
        | 0x0EB1 | 0x0EB4..=0x0EBC | 0x0EC8..=0x0ECD | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF
        | 0x20D0..=0x20FF | 0x302A..=0x302F | 0x3099..=0x309A | 0xFE20..=0xFE2F)
}

/// The OpenType script tag for a run, from its first character with a definite script.
pub fn script_of(chars: impl Iterator<Item = char>) -> [u8; 4] {
    for c in chars {
        let tag: &[u8; 4] = match c as u32 {
            0x41..=0x5A | 0x61..=0x7A | 0xC0..=0x24F | 0x1E00..=0x1EFF | 0x2C60..=0x2C7F | 0xA720..=0xA7FF => b"latn",
            0x370..=0x3FF | 0x1F00..=0x1FFF => b"grek",
            0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => b"cyrl",
            0x530..=0x58F => b"armn",
            0x590..=0x5FF | 0xFB1D..=0xFB4F => b"hebr",
            0x600..=0x6FF | 0x750..=0x77F | 0x8A0..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => b"arab",
            0x700..=0x74F => b"syrc",
            0x7C0..=0x7FF => b"nko ",
            0x900..=0x97F => b"dev2",
            0x980..=0x9FF => b"bng2",
            0xE00..=0xE7F => b"thai",
            0x10A0..=0x10FF => b"geor",
            0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => b"hang",
            0x3040..=0x30FF | 0x31F0..=0x31FF => b"kana",
            0x2E80..=0x2FDF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x3FFFF => b"hani",
            _ => continue,
        };
        return *tag;
    }
    *b"DFLT"
}

// MARK: bidi

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bidi {
    L,
    R,
    /// Digits.
    En,
    /// Combining marks: take the class before them.
    Nsm,
    /// Spaces, punctuation and symbols.
    N,
}

fn is_rtl(u: u32) -> bool {
    matches!(u, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

fn bidi_class(c: char) -> Bidi {
    let u = c as u32;
    if c.is_ascii_digit() || matches!(u, 0x0660..=0x0669 | 0x06F0..=0x06F9 | 0xFF10..=0xFF19) {
        Bidi::En
    } else if is_combining(c) {
        Bidi::Nsm
    } else if is_rtl(u) {
        if c.is_alphabetic() {
            Bidi::R
        } else {
            Bidi::N
        }
    } else if c.is_alphabetic() {
        Bidi::L
    } else {
        Bidi::N
    }
}

/// Embedding levels for one line (even: left to right, odd: right to left), following the
/// paragraph direction of the first strong character. A simplification of UAX #9 without
/// explicit embeddings: digits after right-to-left text stay left to right, neutrals take the
/// direction around them, and combining marks follow their base.
pub fn bidi_levels(chars: &[char]) -> Vec<u8> {
    let classes: Vec<Bidi> = chars.iter().map(|&c| bidi_class(c)).collect();
    let base_rtl = classes.iter().find(|c| matches!(c, Bidi::L | Bidi::R)) == Some(&Bidi::R);
    if !base_rtl && !classes.contains(&Bidi::R) {
        return vec![0; chars.len()];
    }
    // Resolve marks and digits to strong-like directions: Some(true) = right to left.
    let mut dir: Vec<Option<bool>> = Vec::with_capacity(chars.len());
    let mut digit_after_rtl: Vec<bool> = vec![false; chars.len()];
    let mut last_strong_rtl = base_rtl;
    for (i, &c) in classes.iter().enumerate() {
        let d = match c {
            Bidi::L => {
                last_strong_rtl = false;
                Some(false)
            }
            Bidi::R => {
                last_strong_rtl = true;
                Some(true)
            }
            // Digits read left to right but count as right-to-left context after RTL letters.
            Bidi::En => {
                digit_after_rtl[i] = last_strong_rtl;
                Some(last_strong_rtl)
            }
            Bidi::Nsm => dir.last().copied().flatten(),
            Bidi::N => None,
        };
        dir.push(d);
    }
    // Neutrals: the surrounding direction when both sides agree, else the paragraph's.
    let n = chars.len();
    let mut i = 0;
    while i < n {
        if dir[i].is_some() {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && dir[i].is_none() {
            i += 1;
        }
        let before = if start == 0 { base_rtl } else { dir[start - 1].unwrap_or(base_rtl) };
        let after = if i == n { base_rtl } else { dir[i].unwrap_or(base_rtl) };
        let d = if before == after { before } else { base_rtl };
        for slot in &mut dir[start..i] {
            *slot = Some(d);
        }
    }
    (0..n)
        .map(|i| {
            let rtl = dir[i].unwrap_or(base_rtl);
            if classes[i] == Bidi::En && digit_after_rtl[i] {
                2
            } else if rtl {
                1
            } else if base_rtl {
                2
            } else {
                0
            }
        })
        .collect()
}

/// Visual order of items with embedding `levels`: from the highest level down to the lowest odd
/// level, reverse every run at that level or above.
pub fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let Some(&max) = levels.iter().max() else { return order };
    let min_odd = levels.iter().copied().filter(|l| l % 2 == 1).min().unwrap_or(max + 1);
    let mut level = max;
    while level >= min_odd && level > 0 {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let start = i;
                while i < order.len() && levels[order[i]] >= level {
                    i += 1;
                }
                order[start..i].reverse();
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    order
}

/// The mirrored bracket for right-to-left text.
pub fn mirror(c: char) -> char {
    match c {
        '(' => ')',
        ')' => '(',
        '[' => ']',
        ']' => '[',
        '{' => '}',
        '}' => '{',
        '<' => '>',
        '>' => '<',
        '«' => '»',
        '»' => '«',
        '‹' => '›',
        '›' => '‹',
        _ => c,
    }
}

// MARK: Arabic joining

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Joining {
    /// Doesn't join.
    U,
    /// Joins to the character before it only (alef, dal, reh, waw…).
    R,
    /// Joins on both sides.
    D,
    /// Causes joining (tatweel, ZWJ).
    C,
    /// Transparent (marks).
    T,
}

pub fn joining(c: char) -> Joining {
    let u = c as u32;
    if is_combining(c) {
        return Joining::T;
    }
    match u {
        0x200D | 0x0640 | 0x07FA => Joining::C,
        0x0622..=0x0625 | 0x0627 | 0x0629 | 0x062F..=0x0632 | 0x0648 | 0x0671..=0x0673 | 0x0675..=0x0677
        | 0x0688..=0x0699 | 0x06C0 | 0x06C3..=0x06CB | 0x06CD | 0x06CF | 0x06D2..=0x06D3 | 0x06D5
        | 0x06EE..=0x06EF | 0x0759..=0x075B | 0x076B..=0x076C | 0x0771 | 0x0773..=0x0774 | 0x0778..=0x0779
        | 0x08AA..=0x08AC | 0x08AE | 0x08B1..=0x08B2 | 0x08B9 => Joining::R,
        0x0710 | 0x0715..=0x0719 | 0x071E | 0x0728 | 0x072A | 0x072C | 0x072F | 0x074D => Joining::R,
        0x0620 | 0x0626 | 0x0628 | 0x062A..=0x062E | 0x0633..=0x063F | 0x0641..=0x0647 | 0x0649..=0x064A
        | 0x066E..=0x066F | 0x0678..=0x0687 | 0x069A..=0x06BF | 0x06C1..=0x06C2 | 0x06CC | 0x06CE
        | 0x06D0..=0x06D1 | 0x06FA..=0x06FC | 0x06FF | 0x0750..=0x077F | 0x08A0..=0x08C7 => Joining::D,
        0x0712..=0x072F | 0x074E..=0x074F => Joining::D,
        0x07CA..=0x07EA => Joining::D,
        _ => Joining::U,
    }
}

/// Positional form masks (`layout::MASK_*`) for each character of a run in logical order.
pub fn joining_forms(chars: &[char]) -> Vec<u32> {
    use crate::layout::{MASK_FINA, MASK_INIT, MASK_ISOL, MASK_MEDI};
    let types: Vec<Joining> = chars.iter().map(|&c| joining(c)).collect();
    let mut out = vec![0u32; chars.len()];
    for i in 0..chars.len() {
        let t = types[i];
        if matches!(t, Joining::U | Joining::T) {
            continue;
        }
        let prev = (0..i).rev().find(|&j| types[j] != Joining::T).map(|j| types[j]);
        let next = (i + 1..chars.len()).find(|&j| types[j] != Joining::T).map(|j| types[j]);
        let joins_prev = matches!(t, Joining::R | Joining::D | Joining::C) && matches!(prev, Some(Joining::D | Joining::C));
        let joins_next = matches!(t, Joining::D | Joining::C) && matches!(next, Some(Joining::R | Joining::D | Joining::C));
        out[i] = match (joins_prev, joins_next) {
            (true, true) => MASK_MEDI,
            (true, false) => MASK_FINA,
            (false, true) => MASK_INIT,
            (false, false) => MASK_ISOL,
        };
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn latin_is_all_left_to_right() {
        let s: Vec<char> = "Hello (world) 42".chars().collect();
        assert!(bidi_levels(&s).iter().all(|&l| l == 0));
    }

    #[test]
    fn hebrew_in_latin_reverses_only_the_hebrew() {
        let s: Vec<char> = "ab שלום cd".chars().collect();
        let levels = bidi_levels(&s);
        let order = visual_order(&levels);
        let visual: String = order.iter().map(|&i| s[i]).collect();
        assert_eq!(visual, "ab םולש cd");
    }

    #[test]
    fn digits_stay_left_to_right_in_arabic() {
        let s: Vec<char> = "عام 2024".chars().collect();
        let levels = bidi_levels(&s);
        let visual: String = visual_order(&levels).iter().map(|&i| s[i]).collect();
        assert_eq!(visual, "2024 ماع");
    }

    #[test]
    fn arabic_forms() {
        use crate::layout::{MASK_FINA, MASK_INIT, MASK_ISOL, MASK_MEDI};
        // beh beh beh: init medi fina; alef alone: isol; beh alef: init fina.
        let s: Vec<char> = "ببب ا با".chars().collect();
        let f = joining_forms(&s);
        assert_eq!(&f[..3], &[MASK_INIT, MASK_MEDI, MASK_FINA]);
        assert_eq!(f[4], MASK_ISOL);
        assert_eq!(&f[6..8], &[MASK_INIT, MASK_FINA]);
    }
}
