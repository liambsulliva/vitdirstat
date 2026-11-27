//! The 256-entry palette behind the P8 treemap buffer. Greying out other
//! types rewrites palette entries only, so the buffer itself never changes.
//!
//! Index layout: 0 to 15 are interface colours; from 16, each category gets
//! 16 entries, one per subtype step, at `16 + category * 16 + step`. Step 0
//! is the plain category colour.

use crate::rules::{Category, Classification};

pub const BG: u8 = 0;
pub const FG: u8 = 1;
pub const FG_MUTED: u8 = 2;
pub const BORDER: u8 = 3;
pub const CARD: u8 = 4;
pub const GREYED: u8 = 5;
pub const BRAND: u8 = 6;
/// The "not scanned yet" block.
pub const UNSCANNED: u8 = 7;

/// The palette index for a node's packed class.
pub fn index_for(class: u8) -> u8 {
    let (category, subtype) = Classification::unpack(class);
    16 + category as u8 * 16 + subtype.map_or(0, |s| s + 1)
}

/// The category an index belongs to, if it's a tile colour.
pub fn category_of(index: u8) -> Option<Category> {
    if index < 16 {
        return None;
    }
    Category::ALL.get(((index - 16) / 16) as usize).copied()
}

/// Category colours in dark mode (spec, "Categories and colours").
pub const DARK_CATEGORY: [u32; 7] = [0x81d7a5, 0x7baeff, 0xe99af7, 0xf5cf77, 0xcea580, 0xffa581, 0x8a8a8a];

/// The dark theme as 0xRRGGBB.
pub fn dark() -> [u32; 256] {
    let mut p = [0u32; 256];
    p[BG as usize] = 0x0f0f0f;
    p[FG as usize] = 0xffffff;
    p[FG_MUTED as usize] = 0xb5b5b5;
    p[BORDER as usize] = 0x333333;
    p[CARD as usize] = 0x151515;
    p[GREYED as usize] = 0x262626;
    p[BRAND as usize] = 0xff8400;
    p[UNSCANNED as usize] = 0x2a2a2a;
    for (c, &base) in DARK_CATEGORY.iter().enumerate() {
        for step in 0..16u32 {
            p[16 + c * 16 + step as usize] = shade(base, step);
        }
    }
    p
}

/// Rewrites every tile colour outside `keep` to the greyed colour.
pub fn grey_out(palette: &mut [u32; 256], keep: impl Fn(Category, Option<u8>) -> bool) {
    let grey = palette[GREYED as usize];
    for (i, colour) in palette.iter_mut().enumerate().skip(16) {
        let c = (i - 16) / 16;
        let Some(&cat) = Category::ALL.get(c) else { continue };
        let step = ((i - 16) % 16) as u8;
        if !keep(cat, step.checked_sub(1)) {
            *colour = grey;
        }
    }
}

/// Subtype steps alternate lighter and darker around the base, so
/// neighbouring subtypes stay apart.
fn shade(base: u32, step: u32) -> u32 {
    if step == 0 {
        return base;
    }
    let amount = 0.12 * step.div_ceil(2) as f32;
    let lighten = step % 2 == 1;
    let ch = |shift: u32| {
        let v = ((base >> shift) & 0xff) as f32;
        let out = if lighten { v + (255.0 - v) * amount.min(0.6) } else { v * (1.0 - amount.min(0.6)) };
        (out.round() as u32).min(255) << shift
    };
    ch(16) | ch(8) | ch(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indices_follow_the_layout() {
        let c = Classification {
            category: Category::Saves,
            subtype: Some(2),
            protection: crate::rules::Protection::Caution,
            category_rule: None,
            protection_rule: None,
        };
        assert_eq!(index_for(c.pack()), 16 + 3 * 16 + 3);
        assert_eq!(category_of(index_for(c.pack())), Some(Category::Saves));
        assert_eq!(category_of(BG), None);
    }

    #[test]
    fn dark_palette_uses_the_spec_colours() {
        let p = dark();
        assert_eq!(p[BG as usize], 0x0f0f0f);
        assert_eq!(p[16], 0x81d7a5);
        assert_eq!(p[16 + 5 * 16], 0xffa581);
        assert_ne!(p[17], p[16]);
        assert_ne!(p[17], p[18]);
    }

    #[test]
    fn grey_out_keeps_one_category() {
        let mut p = dark();
        grey_out(&mut p, |c, _| c == Category::Games);
        assert_eq!(p[16], 0x81d7a5);
        assert_eq!(p[32], 0x262626);
        assert_eq!(p[BG as usize], 0x0f0f0f);
    }
}
