//! The 256-entry palette behind the P8 treemap buffer. Greying out other
//! types rewrites palette entries only, so the buffer itself never changes.
//!
//! Index layout: 0 to 15 are interface colours. From 16, every colour step
//! gets [`LEVELS`] consecutive shades of GrandPerspective's ramp, darkest
//! first, with the step colour itself at [`MID_LEVEL`]. A category has one
//! step for its plain colour and one per subtype, so Games takes 8 steps and
//! Other 1: 35 steps and 210 entries in all. From 226, [`TEXT_LEVELS`]
//! - 1 partial shades each of the foreground and the muted text colour,
//! over the background and then over [`HOVER`], for antialiased text.

use crate::rules::{Category, Classification};

pub const BG: u8 = 0;
pub const FG: u8 = 1;
pub const FG_MUTED: u8 = 2;
pub const BORDER: u8 = 3;
pub const CARD: u8 = 4;
pub const GREYED: u8 = 5;
/// The selected row in a list.
pub const HOVER: u8 = 6;
/// The "not scanned yet" block.
pub const UNSCANNED: u8 = 7;
/// A focused hold bar, the mockup's `bg-hover/40`: 40% of the way from
/// [`BG`] to [`HOVER`]. Text over it takes the short ramps after it.
pub const TINT: u8 = 8;
/// [`TINT_LEVELS`] - 1 shades of the foreground, then of the muted text
/// colour, over [`TINT`].
const TINT_TEXT: u8 = 9;
const TINT_LEVELS: u8 = 4;

/// Shades per colour step.
pub const LEVELS: u8 = 6;
/// The level that holds the step colour unshaded.
pub const MID_LEVEL: u8 = 3;
/// Where each level samples the 256-shade ramp. The middle sample is 128,
/// the base colour; the dark half gets more levels because most of a tile's
/// area sits there.
const LEVEL_AT: [u8; LEVELS as usize] = [0, 43, 85, 128, 192, 255];

/// Steps per category: the plain colour plus one per subtype.
const STEPS: [u8; 7] = [8, 7, 4, 4, 5, 6, 1];
const FIRST: u8 = 16;

/// How far the ramp moves from the base colour at its ends.
/// GrandPerspective defaults to 0.5.
const INTENSITY: f64 = 0.4;

/// The first step of each category.
const fn step_start(category: usize) -> u8 {
    let mut sum = 0;
    let mut c = 0;
    while c < category {
        sum += STEPS[c];
        c += 1;
    }
    sum
}

const TOTAL_STEPS: u8 = step_start(7);
/// One past the last tile colour.
const END: usize = FIRST as usize + TOTAL_STEPS as usize * LEVELS as usize;

/// The palette index for a node's packed class, at the middle level.
pub fn index_for(class: u8) -> u8 {
    let (category, subtype) = Classification::unpack(class);
    let c = category as usize;
    let step = subtype.map_or(0, |s| (s + 1).min(STEPS[c] - 1));
    FIRST + (step_start(c) + step) * LEVELS + MID_LEVEL
}

/// Decodes a tile colour into its category, step and level.
fn decode(index: u8) -> Option<(Category, u8, u8)> {
    let i = index as usize;
    if !(FIRST as usize..END).contains(&i) {
        return None;
    }
    let step = ((i - FIRST as usize) / LEVELS as usize) as u8;
    let level = ((i - FIRST as usize) % LEVELS as usize) as u8;
    let c = (0..7).rev().find(|&c| step_start(c) <= step)?;
    Some((Category::ALL[c], step - step_start(c), level))
}

/// The category an index belongs to, if it's a tile colour.
pub fn category_of(index: u8) -> Option<Category> {
    decode(index).map(|(c, _, _)| c)
}

/// The same colour step at `level`, for a tile colour; other colours come
/// back unchanged, so they fill flat.
pub fn shaded(index: u8, level: u8) -> u8 {
    match decode(index) {
        Some((_, _, l)) => index - l + level.min(LEVELS - 1),
        None => index,
    }
}

/// Where a point `g` along the shading, from 0 (darkest) to 1, falls on
/// the ramp: 0.0 to 255.0, the same scale as the 256 shades.
pub fn ramp_position(g: f64) -> f32 {
    (g * 256.0 - 0.5).clamp(0.0, 255.0) as f32
}

/// The level for ramp position `j`. Between two levels it picks the upper
/// one when `j`'s share of the gap is above `threshold`, so a dither matrix
/// spreads the in-between shades over neighbouring pixels.
pub fn level(j: f32, threshold: f32) -> u8 {
    let upper = LEVEL_AT[1..].iter().position(|&at| j <= at as f32).map_or(LEVELS - 1, |k| k as u8 + 1);
    let (a, b) = (LEVEL_AT[upper as usize - 1] as f32, LEVEL_AT[upper as usize] as f32);
    if (j - a) / (b - a) > threshold { upper } else { upper - 1 }
}

/// Quantizes ramp position `g` (0 darkest to 1 lightest) into `level * 16 + frac`
/// (0..=80) for a 4x4 Bayer matrix with entries 0..16, so each pixel needs only
/// integer math: `(v >> 4) + u8::from((v & 15) > m)`.
pub fn quantized_shade(g: f64) -> u8 {
    let j = ramp_position(g);
    let upper = LEVEL_AT[1..].iter().position(|&at| j <= at as f32).map_or(LEVELS - 1, |k| k as u8 + 1);
    let (a, b) = (LEVEL_AT[upper as usize - 1] as f32, LEVEL_AT[upper as usize] as f32);
    let frac = (((j - a) / (b - a)) * 16.0 - 0.5).ceil().max(0.0) as u8;
    (upper - 1) * 16 + frac.min(16)
}

/// Antialiasing levels for text, counting fully covered.
pub const TEXT_LEVELS: u8 = 8;
const TEXT_FIRST: u8 = END as u8;

/// The palette index for text in `colour` ([`FG`] or [`FG_MUTED`]) at
/// glyph coverage `alpha`, over `ground` ([`BG`], [`HOVER`] or, with
/// fewer shades, [`TINT`]). Other colours draw solid wherever coverage is
/// over half.
pub fn text(colour: u8, alpha: u8, ground: u8) -> u8 {
    if ground == TINT && matches!(colour, FG | FG_MUTED) {
        let level = ((alpha as u32 * TINT_LEVELS as u32 + 127) / 255) as u8;
        return match level {
            0 => ground,
            l if l >= TINT_LEVELS => colour,
            l => TINT_TEXT + u8::from(colour == FG_MUTED) * (TINT_LEVELS - 1) + l - 1,
        };
    }
    let level = ((alpha as u32 * TEXT_LEVELS as u32 + 127) / 255) as u8;
    if level == 0 {
        return ground;
    }
    let ramp = match (colour, ground) {
        (FG, HOVER) => 2,
        (FG_MUTED, HOVER) => 3,
        (FG, _) => 0,
        (FG_MUTED, _) => 1,
        _ => return if alpha >= 128 { colour } else { ground },
    };
    if level >= TEXT_LEVELS { colour } else { TEXT_FIRST + ramp * (TEXT_LEVELS - 1) + level - 1 }
}

/// `a` moved toward `b` by `t`, from 0 (all `a`) to 1 (all `b`).
pub fn blend(a: u32, b: u32, t: f32) -> u32 {
    mix(a, b, t)
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let ch = |shift: u32| {
        let (x, y) = (((a >> shift) & 0xff) as f32, ((b >> shift) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << shift
    };
    ch(16) | ch(8) | ch(0)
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
    p[HOVER as usize] = 0x2a2a2a;
    p[UNSCANNED as usize] = 0x2a2a2a;
    p[TINT as usize] = mix(p[BG as usize], p[HOVER as usize], 0.4);
    for (ramp, colour) in [FG, FG_MUTED].into_iter().enumerate() {
        for level in 1..TINT_LEVELS {
            let t = level as f32 / TINT_LEVELS as f32;
            p[(TINT_TEXT + ramp as u8 * (TINT_LEVELS - 1) + level - 1) as usize] = mix(p[TINT as usize], p[colour as usize], t);
        }
    }
    for (ramp, (colour, ground)) in [(FG, BG), (FG_MUTED, BG), (FG, HOVER), (FG_MUTED, HOVER)].into_iter().enumerate() {
        for level in 1..TEXT_LEVELS {
            let t = level as f32 / TEXT_LEVELS as f32;
            p[(TEXT_FIRST + ramp as u8 * (TEXT_LEVELS - 1) + level - 1) as usize] = mix(p[ground as usize], p[colour as usize], t);
        }
    }
    for (c, &base) in DARK_CATEGORY.iter().enumerate() {
        for step in 0..STEPS[c] {
            let colour = subtype_step(base, step as u32);
            let first = FIRST as usize + (step_start(c) + step) as usize * LEVELS as usize;
            for (l, &at) in LEVEL_AT.iter().enumerate() {
                p[first + l] = ramp(colour, at);
            }
        }
    }
    p
}

/// Rewrites every tile colour outside `keep` to the greyed colour.
pub fn grey_out(palette: &mut [u32; 256], keep: impl Fn(Category, Option<u8>) -> bool) {
    let grey = palette[GREYED as usize];
    for (i, colour) in palette.iter_mut().enumerate() {
        let Some((cat, step, _)) = decode(i as u8) else { continue };
        if !keep(cat, step.checked_sub(1)) {
            *colour = grey;
        }
    }
}

/// Subtype steps alternate lighter and darker around the base, so
/// neighbouring subtypes stay apart.
fn subtype_step(base: u32, step: u32) -> u32 {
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

/// Shade `j` of GrandPerspective's 256-shade ramp for `base`, with the base
/// at 128. Darker shades lower the brightness; lighter ones raise it and,
/// once it reaches full, wash out the saturation instead. Ported from the
/// mockup's `shade.ts`.
fn ramp(base: u32, j: u8) -> u32 {
    let (h, s, b) = to_hsb(base);
    let j = j as f64;
    let (sat, bright) = if j < 128.0 {
        (s, b * (1.0 - INTENSITY * (128.0 - j) / 128.0))
    } else {
        let lift = (1.0 - b + s) * (INTENSITY * (j - 128.0) / 128.0);
        if lift < 1.0 - b { (s, b + lift) } else { (s + (1.0 - b) - lift, 1.0) }
    };
    from_hsb(h, sat.max(0.0), bright)
}

fn to_hsb(rgb: u32) -> (f64, f64, f64) {
    let r = ((rgb >> 16) & 255) as f64 / 255.0;
    let g = ((rgb >> 8) & 255) as f64 / 255.0;
    let b = (rgb & 255) as f64 / 255.0;
    let max = r.max(g).max(b);
    let d = max - r.min(g).min(b);
    let mut h = 0.0;
    if d > 0.0 {
        h = if max == r {
            ((g - b) / d + 6.0) % 6.0
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
    }
    (h / 6.0, if max == 0.0 { 0.0 } else { d / max }, max)
}

fn from_hsb(h: f64, s: f64, v: f64) -> u32 {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match i as i64 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    // Uint8ClampedArray rounds half to even, so the same here.
    let ch = |x: f64| (x * 255.0).round_ties_even().clamp(0.0, 255.0) as u32;
    ch(r) << 16 | ch(g) << 8 | ch(b)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rules::Protection;

    fn class(category: Category, subtype: Option<u8>) -> u8 {
        Classification { category, subtype, protection: Protection::Caution, category_rule: None, protection_rule: None }
            .pack()
    }

    #[test]
    fn indices_follow_the_layout() {
        // Saves starts after Games (8 steps), Apps (7) and Media (4).
        assert_eq!(index_for(class(Category::Saves, Some(2))), 16 + (19 + 3) * 6 + 3);
        assert_eq!(category_of(index_for(class(Category::Saves, Some(2)))), Some(Category::Saves));
        assert_eq!(category_of(BG), None);
        assert_eq!(category_of(UNSCANNED), None);
        assert_eq!(index_for(class(Category::Other, None)), 16 + 34 * 6 + 3);
        assert_eq!(END, 226);
        assert_eq!(category_of(END as u8), None);
    }

    #[test]
    fn steps_cover_every_subtype() {
        for c in Category::ALL {
            assert_eq!(STEPS[c as usize] as usize, c.subtypes().len() + 1, "{c:?}");
        }
        let mut seen = std::collections::HashSet::new();
        for c in Category::ALL {
            for s in std::iter::once(None).chain((0..c.subtypes().len() as u8).map(Some)) {
                for l in 0..LEVELS {
                    let i = shaded(index_for(class(c, s)), l);
                    assert_eq!(category_of(i), Some(c));
                    assert!(seen.insert(i), "{c:?} {s:?} reuses {i}");
                }
            }
        }
        assert_eq!(seen.len(), 210);
    }

    #[test]
    fn dark_palette_uses_the_spec_colours() {
        let p = dark();
        assert_eq!(p[BG as usize], 0x0f0f0f);
        for (c, &base) in DARK_CATEGORY.iter().enumerate() {
            assert_eq!(p[index_for(class(Category::ALL[c], None)) as usize], base);
        }
        let games = index_for(class(Category::Games, None));
        let psp = index_for(class(Category::Games, Some(2)));
        assert_ne!(p[games as usize], p[psp as usize]);
    }

    #[test]
    fn ramp_middle_is_the_base_colour() {
        for &base in &DARK_CATEGORY {
            assert_eq!(ramp(base, 128), base, "{base:06x}");
            for step in 1..8 {
                let colour = subtype_step(base, step);
                assert_eq!(ramp(colour, LEVEL_AT[MID_LEVEL as usize]), colour);
            }
        }
        assert_eq!(level(ramp_position(0.5), 0.5), MID_LEVEL);
    }

    #[test]
    fn ramp_runs_dark_to_light() {
        let p = dark();
        let luma = |c: u32| ((c >> 16) & 255) * 3 + ((c >> 8) & 255) * 6 + (c & 255);
        for c in Category::ALL {
            let mid = index_for(class(c, None));
            for l in 1..LEVELS {
                assert!(luma(p[shaded(mid, l) as usize]) > luma(p[shaded(mid, l - 1) as usize]), "{c:?} level {l}");
            }
        }
        // The darkest shade keeps the hue at 60% brightness.
        let red = (ramp(0x81d7a5, 0) >> 16) as f64;
        assert!((red - 0x81 as f64 * 0.6).abs() <= 1.0, "{red}");
        // A colour already at full brightness gets lighter by losing saturation.
        assert_eq!(ramp(0xffa581, 255) >> 16, 0xff);
        assert!(ramp(0xffa581, 255) & 0xff > 0x81);
    }

    #[test]
    fn levels_dither_between_neighbours() {
        assert_eq!(level(ramp_position(0.0), 0.5), 0);
        assert_eq!(level(ramp_position(1.0), 0.5), LEVELS - 1);
        assert_eq!(level(ramp_position(-1.0), 0.0), 0);
        assert_eq!(level(ramp_position(2.0), 0.99), LEVELS - 1);
        for (l, &at) in LEVEL_AT.iter().enumerate() {
            for t in [0.0, 0.5, 0.99] {
                assert_eq!(level(at as f32, t), l as u8, "level {l} threshold {t}");
            }
        }
        // A quarter of the way from 85 to 128 takes the upper level only
        // under thresholds below a quarter.
        assert_eq!(level(95.75, 0.2), 3);
        assert_eq!(level(95.75, 0.3), 2);
        for t in [0.1, 0.5, 0.9] {
            let mut last = 0;
            for k in 0..=100 {
                let l = level(ramp_position(k as f64 / 100.0), t);
                assert!(l >= last);
                last = l;
            }
        }
    }

    #[test]
    fn shaded_leaves_interface_colours_alone() {
        assert_eq!(shaded(UNSCANNED, 0), UNSCANNED);
        assert_eq!(shaded(BG, 5), BG);
        let mid = index_for(class(Category::Media, Some(1)));
        assert_eq!(shaded(mid, MID_LEVEL), mid);
        assert_eq!(shaded(shaded(mid, 0), 4), mid + 1);
    }

    #[test]
    fn a_focused_hold_bar_has_its_own_tint_and_text_shades() {
        let p = dark();
        assert!(p[BG as usize] < p[TINT as usize] && p[TINT as usize] < p[HOVER as usize], "{:06x}", p[TINT as usize]);
        assert_eq!(text(FG, 0, TINT), TINT);
        assert_eq!(text(FG, 255, TINT), FG);
        assert!((9..=11).contains(&text(FG, 128, TINT)));
        assert!((12..=14).contains(&text(FG_MUTED, 128, TINT)));
        // The interface slots stay below the first tile colour.
        assert!(text(FG_MUTED, 200, TINT) < FIRST);
    }

    #[test]
    fn text_ramps_blend_over_the_background() {
        let p = dark();
        assert_eq!(text(FG, 0, BG), BG);
        assert_eq!(text(FG, 255, BG), FG);
        assert_eq!(text(FG_MUTED, 255, BG), FG_MUTED);
        assert_eq!(text(BORDER, 200, BG), BORDER);
        assert_eq!(text(BORDER, 20, BG), BG);
        let half = text(FG, 128, BG);
        assert!(category_of(half).is_none() && half as usize >= END);
        assert_eq!(p[half as usize], 0x878787);
        let muted = text(FG_MUTED, 128, BG);
        assert_ne!(muted, half);
        assert!((text(FG_MUTED, 250, BG) as usize) < 256 && text(FG_MUTED, 254, BG) == FG_MUTED);
        let over = text(FG, 128, HOVER);
        assert_eq!(p[over as usize], 0x959595);
        assert_eq!(text(FG_MUTED, 0, HOVER), HOVER);
        assert!(over as usize + 7 < 256 && text(FG_MUTED, 128, HOVER) as usize >= END + 21);
        let mut last = 0;
        for a in 0..=255u8 {
            let i = text(FG, a, BG);
            let luma = p[i as usize] & 0xff;
            assert!(luma >= last);
            last = luma;
        }
    }

    #[test]
    fn grey_out_keeps_one_category() {
        let mut p = dark();
        grey_out(&mut p, |c, _| c == Category::Games);
        assert_eq!(p[index_for(class(Category::Games, None)) as usize], 0x81d7a5);
        assert_eq!(p[16], ramp(0x81d7a5, 0));
        assert_eq!(p[index_for(class(Category::Apps, None)) as usize], 0x262626);
        assert_eq!(p[BG as usize], 0x0f0f0f);
        assert_eq!(p[UNSCANNED as usize], 0x2a2a2a);
    }

    #[test]
    fn grey_out_keeps_one_subtype_at_every_level() {
        let mut p = dark();
        grey_out(&mut p, |c, s| c == Category::Games && s == Some(2));
        let psp = index_for(class(Category::Games, Some(2)));
        for l in 0..LEVELS {
            assert_ne!(p[shaded(psp, l) as usize], 0x262626);
            assert_eq!(p[shaded(psp + LEVELS, l) as usize], 0x262626);
        }
        assert_eq!(p[index_for(class(Category::Games, None)) as usize], 0x262626);
    }

    #[test]
    fn quantized_shade_matches_level() {
        for step in 0..=1000 {
            let g = step as f64 / 1000.0;
            let j = ramp_position(g);
            let q = quantized_shade(g);
            for m in 0..16u8 {
                let want = level(j, (m as f32 + 0.5) / 16.0);
                let got = (q >> 4) + u8::from((q & 15) > m);
                assert_eq!(got, want, "g={g} m={m} q={q}");
            }
        }
    }
}
