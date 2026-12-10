//! The Unicode properties choosing faces and ordering runs needs: ignorable, emoji and combining
//! characters, and bidirectional levels. (HarfRust does scripts, mirroring and joining within a run.)

use unicode_bidi::{bidi_class, BidiClass, BidiInfo};
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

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

/// Combining marks (general category M), which attach to the character before them.
pub fn is_combining(c: char) -> bool {
    c.general_category_group() == GeneralCategoryGroup::Mark
}

/// Embedding levels per character for one line (even: left to right, odd: right to left), by
/// UAX #9 with the paragraph direction taken from the first strong character. Text with nothing
/// right to left skips the algorithm.
pub fn bidi_levels(text: &str) -> Vec<u8> {
    let needs_bidi = |c: char| matches!(bidi_class(c), BidiClass::R | BidiClass::AL | BidiClass::RLE | BidiClass::RLO | BidiClass::RLI);
    if !text.chars().any(needs_bidi) {
        return vec![0; text.chars().count()];
    }
    let info = BidiInfo::new(text, None);
    text.char_indices().map(|(i, _)| info.levels[i].number()).collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Characters of `text` in visual order.
    fn visual(text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        visual_order(&bidi_levels(text)).iter().map(|&i| chars[i]).collect()
    }

    #[test]
    fn latin_is_all_left_to_right() {
        assert!(bidi_levels("Hello (world) 42").iter().all(|&l| l == 0));
    }

    #[test]
    fn hebrew_in_latin_reverses_only_the_hebrew() {
        assert_eq!(visual("ab שלום cd"), "ab םולש cd");
    }

    #[test]
    fn digits_stay_left_to_right_in_arabic() {
        assert_eq!(visual("عام 2024"), "2024 ماع");
    }
}
