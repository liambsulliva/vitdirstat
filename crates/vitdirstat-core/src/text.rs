//! Text layout without a font library: widths, ellipsis truncation and
//! word wrap over a [`Measure`] the frontend supplies. The Vita measures
//! with the system font; tests use a fixed-width stand-in.

/// One of the type scale's sizes, regular or bold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Style {
    /// Pixel size, the CSS `font-size` of the mockup.
    pub size: u8,
    pub bold: bool,
}

impl Style {
    pub const fn new(size: u8) -> Style {
        Style { size, bold: false }
    }

    pub const fn bold(self) -> Style {
        Style { bold: true, ..self }
    }
}

/// The type scale at 960×544 (spec, "Visual design").
pub const HEADING: Style = Style::new(22);
pub const BODY: Style = Style::new(18);
pub const META: Style = Style::new(15);
pub const SMALL: Style = Style::new(13);

/// The smallest size `fit` shrinks text to.
pub const FIT_MIN: u8 = 11;

const ELLIPSIS: char = '…';

pub trait Measure {
    /// How far the pen moves after `c`, in 1/64 px.
    fn advance(&mut self, c: char, style: Style) -> i32;
    /// Height above and depth below the baseline, in whole pixels.
    fn ascent(&mut self, style: Style) -> i32;
    fn descent(&mut self, style: Style) -> i32;
}

/// Width in whole pixels, rounded up.
pub fn width(m: &mut dyn Measure, s: &str, style: Style) -> i32 {
    let w: i32 = s.chars().map(|c| m.advance(c, style)).sum();
    (w + 63) >> 6
}

/// The baseline for one line of `style` in a line box `line_height` tall
/// whose top is `top`, centred the way CSS centres it.
pub fn baseline(m: &mut dyn Measure, top: i32, line_height: f32, style: Style) -> i32 {
    let (a, d) = (m.ascent(style), m.descent(style));
    top + ((line_height - (a + d) as f32) / 2.0).round() as i32 + a
}

/// `s` cut to fit `max` px with an ellipsis, as CSS `truncate` does.
pub fn truncate(m: &mut dyn Measure, s: &str, style: Style, max: i32) -> String {
    if width(m, s, style) <= max {
        return s.to_string();
    }
    let budget = (max << 6) - m.advance(ELLIPSIS, style);
    let mut used = 0;
    let mut out = String::new();
    for c in s.chars() {
        used += m.advance(c, style);
        if used > budget {
            break;
        }
        out.push(c);
    }
    out.truncate(out.trim_end().len());
    out.push(ELLIPSIS);
    out
}

/// `s` and the style to draw it in: `style` when it fits `max` px, else the
/// largest size down to `FIT_MIN` that does, else cut there with an ellipsis,
/// which goes in the middle of a path so the device and the name both show.
pub fn fit(m: &mut dyn Measure, s: &str, style: Style, max: i32) -> (String, Style) {
    let mut at = style;
    loop {
        let w = width(m, s, at);
        if w <= max {
            return (s.to_string(), at);
        }
        if at.size <= FIT_MIN {
            let is_path = s.contains(':') && s.contains('/') && !s.contains(". ");
            return (if is_path { truncate_middle(m, s, at, max) } else { truncate(m, s, at, max) }, at);
        }
        // Width follows size closely, so this skips sizes that can't fit.
        let guess = (at.size as i32 * max.max(0) / w + 1).min(at.size as i32 - 1);
        at.size = guess.max(FIT_MIN as i32) as u8;
    }
}

/// `s` cut to fit `max` px with an ellipsis halfway along it.
fn truncate_middle(m: &mut dyn Measure, s: &str, style: Style, max: i32) -> String {
    let half = ((max << 6) - m.advance(ELLIPSIS, style)) / 2;
    let mut take = |chars: &mut dyn Iterator<Item = char>| {
        let mut used = 0;
        chars
            .take_while(|&c| {
                used += m.advance(c, style);
                used <= half
            })
            .collect::<Vec<char>>()
    };
    let head: String = take(&mut s.chars()).into_iter().collect();
    let tail: String = take(&mut s.chars().rev()).into_iter().rev().collect();
    format!("{}{ELLIPSIS}{}", head.trim_end(), tail.trim_start())
}

/// A run of text in one style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}

/// Greedy word wrap of `spans` into lines at most `max` px wide. Spaces
/// separate words; a word wider than a line is broken between characters.
pub fn wrap(m: &mut dyn Measure, spans: &[Span], max: i32) -> Vec<Vec<Span>> {
    let max64 = max << 6;
    let mut lines: Vec<Vec<Span>> = vec![Vec::new()];
    let mut used = 0;
    for span in spans {
        let space = m.advance(' ', span.style);
        for word in span.text.split(' ').filter(|w| !w.is_empty()) {
            let w: i32 = word.chars().map(|c| m.advance(c, span.style)).sum();
            let line = lines.last_mut().unwrap();
            let gap = if line.is_empty() { 0 } else { space };
            if used + gap + w <= max64 {
                push(line, if gap > 0 { " " } else { "" }, word, span.style);
                used += gap + w;
                continue;
            }
            if !line.is_empty() {
                lines.push(Vec::new());
                used = 0;
            }
            // Break a word too long for a whole line.
            let mut part = String::new();
            for c in word.chars() {
                let a = m.advance(c, span.style);
                if used + a > max64 && !part.is_empty() {
                    push(lines.last_mut().unwrap(), "", &part, span.style);
                    lines.push(Vec::new());
                    part.clear();
                    used = 0;
                }
                part.push(c);
                used += a;
            }
            push(lines.last_mut().unwrap(), "", &part, span.style);
        }
    }
    lines.retain(|l| !l.is_empty());
    lines
}

fn push(line: &mut Vec<Span>, gap: &str, word: &str, style: Style) {
    match line.last_mut() {
        Some(last) if last.style == style => {
            last.text.push_str(gap);
            last.text.push_str(word);
        }
        _ => {
            // A space between styles belongs to the earlier span, so the
            // later one starts on a word.
            if let Some(last) = line.last_mut() {
                last.text.push_str(gap);
            }
            line.push(Span { text: word.to_string(), style });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Every character is half the size wide, bold a pixel wider.
    pub struct Fixed;

    impl Measure for Fixed {
        fn advance(&mut self, _: char, style: Style) -> i32 {
            ((style.size as i32) / 2 + style.bold as i32) << 6
        }
        fn ascent(&mut self, style: Style) -> i32 {
            style.size as i32 * 3 / 4
        }
        fn descent(&mut self, style: Style) -> i32 {
            style.size as i32 / 4
        }
    }

    fn text(lines: &[Vec<Span>]) -> Vec<String> {
        lines.iter().map(|l| l.iter().map(|s| s.text.as_str()).collect()).collect()
    }

    #[test]
    fn widths_and_truncation() {
        let m = &mut Fixed;
        // META is 7 px a character.
        assert_eq!(width(m, "abc", META), 21);
        assert_eq!(width(m, "abc", META.bold()), 24);
        assert_eq!(truncate(m, "short", META, 100), "short");
        let t = truncate(m, "a long folder name", META, 70);
        assert!(width(m, &t, META) <= 70, "{t}");
        assert!(t.ends_with('…'));
        assert_eq!(t, "a long fo…");
        // No space before the ellipsis.
        assert_eq!(truncate(m, "ab cdef", META, 28), "ab…");
    }

    #[test]
    fn wrap_breaks_between_words_and_keeps_styles() {
        let m = &mut Fixed;
        let spans = [
            Span { text: "Locked".into(), style: SMALL.bold() },
            Span { text: "because plugins load here.".into(), style: SMALL },
        ];
        // SMALL is 6 px a character, bold 7: 13 characters of regular text.
        let lines = wrap(m, &spans, 80);
        assert_eq!(text(&lines), ["Locked", "because", "plugins load", "here."]);
        assert_eq!(lines[0][0].style, SMALL.bold());
        for l in &lines {
            let w: i32 = l.iter().map(|s| width(m, &s.text, s.style)).sum();
            assert!(w <= 80 + 7, "{l:?}");
        }
        let one = wrap(m, &spans, 1000);
        assert_eq!(text(&one), ["Locked because plugins load here."]);
        assert_eq!(one[0].len(), 2);
    }

    #[test]
    fn wrap_splits_a_word_wider_than_the_line() {
        let m = &mut Fixed;
        let spans = [Span { text: "ab ux0:data/abcdefghijkl".into(), style: META }];
        let lines = text(&wrap(m, &spans, 49));
        assert_eq!(lines, ["ab", "ux0:dat", "a/abcde", "fghijkl"]);
        assert!(wrap(m, &[], 50).is_empty());
    }

    #[test]
    fn baseline_centres_the_glyph_box() {
        // A 15 px style: ascent 11, descent 3, in a 22.5 px line box.
        assert_eq!(baseline(&mut Fixed, 60, 22.5, META), 60 + 4 + 11);
    }
}
