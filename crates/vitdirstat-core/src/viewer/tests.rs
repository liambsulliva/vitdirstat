use std::io::Cursor;

use super::*;
use crate::text::{Measure, Style};

/// Every character is 10 px wide.
struct Mono;

impl Measure for Mono {
    fn advance(&mut self, _c: char, _style: Style) -> i32 {
        10 << 6
    }
    fn ascent(&mut self, _style: Style) -> i32 {
        12
    }
    fn descent(&mut self, _style: Style) -> i32 {
        3
    }
}

const S: Style = Style::new(15);

#[test]
fn kind_for_picks_by_content_then_name() {
    assert_eq!(kind_for("PARAM.SFO", b"\0PSF\x01\x01"), Kind::Sfo);
    assert_eq!(kind_for("shot", b"\x89PNG\r\n\x1a\nrest"), Kind::Image);
    assert_eq!(kind_for("photo.jpg", &[0xFF, 0xD8, 0xFF, 0xE0]), Kind::Image);
    assert_eq!(kind_for("song.mp3", b"\xFF\xFB\x90"), Kind::Audio);
    assert_eq!(kind_for("track", b"ID3\x04"), Kind::Audio);
    assert_eq!(kind_for("readme", b"plain words\n"), Kind::Text);
    assert_eq!(kind_for("config.ini", b"\0\0"), Kind::Text);
    assert_eq!(kind_for("eboot.bin", b"SCE\0\x03\0\0\0"), Kind::Hex);
    assert_eq!(kinds_for("notes.txt", b"hi"), vec![Kind::Text, Kind::Hex]);
    assert_eq!(kinds_for("eboot.bin", b"SCE\0"), vec![Kind::Hex]);
    assert_eq!(kind_for_name("data.cpk"), Kind::Hex);
    assert_eq!(kind_for_name("notes.TXT"), Kind::Text);
    assert_eq!(kind_for_name("shot.png"), Kind::Image);
    assert_eq!(kind_for_name("param.sfo"), Kind::Sfo);
}

// Text.

#[test]
fn decode_handles_boms_line_ends_and_latin1() {
    assert_eq!(text::decode(b"\xEF\xBB\xBFa\r\nb\rc\td"), "a\nb\nc    d");
    assert_eq!(text::decode(&[0xFF, 0xFE, b'h', 0, b'i', 0]), "hi");
    assert_eq!(text::decode(&[0xFE, 0xFF, 0, b'h', 0, b'i']), "hi");
    assert_eq!(text::decode(b"caf\xE9 au lait"), "café au lait");
    // A cut through the last character drops it rather than switching to Latin-1.
    assert_eq!(text::decode("ab€".as_bytes().split_at(4).0), "ab");
    assert!(text::looks_like_text(b"line one\nline two\n"));
    assert!(!text::looks_like_text(b"ELF\0\x01\x02"));
}

#[test]
fn wrap_breaks_after_spaces_and_numbers_file_lines() {
    let t = "one two three four\n\nabcdefghijklmnop";
    let rows = text::wrap(t, &mut Mono, S, 100);
    let shown: Vec<(&str, u32, bool)> = rows.iter().map(|r| (&t[r.start..r.end], r.line, r.first)).collect();
    assert_eq!(
        shown,
        vec![
            ("one two ", 1, true),
            ("three four", 1, false),
            ("", 2, true),
            ("abcdefghij", 3, true),
            ("klmnop", 3, false),
        ]
    );
    assert_eq!(text::row_of(&rows, t.find("four").unwrap()), 1);
    assert_eq!(text::row_of(&rows, t.find("klm").unwrap()), 4);
    assert_eq!(text::row_of(&rows, 0), 0);
}

#[test]
fn search_ignores_case_and_cycles() {
    let t = "Save data. SAVE again. unsaved.";
    assert_eq!(text::find_all(t, "save"), vec![0, 11, 25]);
    let mut s = text::Search::new(t, "save", 5);
    assert_eq!(s.at(), Some(11));
    assert_eq!(s.status(), "2 of 3");
    assert_eq!(s.next(), Some(25));
    assert_eq!(s.next(), Some(0));
    assert_eq!(s.prev(), Some(25));
    let none = text::Search::new(t, "zzz", 0);
    assert_eq!(none.status(), "No matches");
    assert!(text::find_all(t, "").is_empty());
    assert_eq!(text::find_all("ÉCOLE école", "école"), vec![0, 7]);
}

// Hex.

#[test]
fn hex_rows_labels_and_scrolling() {
    assert_eq!(hex::rows(0), 1);
    assert_eq!(hex::rows(16), 1);
    assert_eq!(hex::rows(17), 2);
    assert_eq!(hex::offset_label(0x1F0, 1000), "000001F0");
    assert_eq!(hex::offset_label(0x1_0000_0000, 5 << 30), "0100000000");
    assert_eq!(hex::hex_cells(&[0, 0xAB]), vec!["00", "AB"]);
    assert_eq!(hex::ascii(b"Hi\x00\x7F~"), "Hi..~");
    assert_eq!(hex::scroll_to(3, 10, 20), 3);
    assert_eq!(hex::scroll_to(35, 10, 20), 16);
    assert_eq!(hex::scroll_to(15, 10, 20), 10);
    assert_eq!(hex::step(5, -10, 1000), 0);
    assert_eq!(hex::step(60, 10, 1000), 62);
}

// Images.

fn png_bytes(w: u32, h: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
    out
}

fn bmp_bytes(w: u32, h: u32, bgr_rows_bottom_up: &[u8]) -> Vec<u8> {
    let stride = (w as usize * 3).div_ceil(4) * 4;
    let data = 54;
    let mut b = vec![0u8; data];
    b[0..2].copy_from_slice(b"BM");
    b[2..6].copy_from_slice(&((data + stride * h as usize) as u32).to_le_bytes());
    b[10..14].copy_from_slice(&(data as u32).to_le_bytes());
    b[14..18].copy_from_slice(&40u32.to_le_bytes());
    b[18..22].copy_from_slice(&w.to_le_bytes());
    b[22..26].copy_from_slice(&h.to_le_bytes());
    b[26..28].copy_from_slice(&1u16.to_le_bytes());
    b[28..30].copy_from_slice(&24u16.to_le_bytes());
    b.extend_from_slice(bgr_rows_bottom_up);
    b
}

#[test]
fn png_and_bmp_decode_to_rgba() {
    let px = [255, 0, 0, 255, 0, 255, 0, 128];
    let png = png_bytes(2, 1, &px);
    assert_eq!(image::dimensions(&png), Some((2, 1)));
    let img = image::decode(&png).unwrap();
    assert_eq!((img.width, img.height), (2, 1));
    assert_eq!(img.rgba, px);
    // Bottom-up rows: the file's first row is the picture's last.
    let bmp = bmp_bytes(1, 2, &[255, 0, 0, 0, 0, 0, 255, 0]);
    let img = image::decode(&bmp).unwrap();
    assert_eq!(img.rgba, vec![255, 0, 0, 255, 0, 0, 255, 255]);
}

#[test]
fn bad_images_are_errors() {
    assert_eq!(image::decode(b"not an image"), Err(image::Error::Unsupported));
    let mut png = png_bytes(2, 2, &[7; 16]);
    png.truncate(png.len() - 20);
    assert!(image::decode(&png).is_err());
    let bmp = bmp_bytes(4, 4, &[0; 8]);
    assert!(matches!(image::decode(&bmp), Err(image::Error::Corrupt(_))));
}

#[test]
fn a_bmp_pixel_offset_near_4_gib_is_corrupt_not_a_crash() {
    // On the Vita's 32-bit usize, 0xFFFF_FFFC + 4 wrapped to 0 and passed
    // the length check, then the row slice panicked (review finding).
    let mut bmp = bmp_bytes(1, 1, &[1, 2, 3, 0]);
    bmp[10..14].copy_from_slice(&0xFFFF_FFFCu32.to_le_bytes());
    assert!(matches!(image::decode(&bmp), Err(image::Error::Corrupt(_))));
    assert!(!image::bmp_fits_for_test(bmp.len() as u64, 0xFFFF_FFFC, 4, 1));
    assert!(image::bmp_fits_for_test(58, 54, 4, 1));
    assert!(!image::bmp_fits_for_test(u64::MAX, 1, u64::MAX, 2));
}

#[test]
fn fit_downscale_and_render() {
    assert_eq!(image::fit(4000, 3000, 960, 544), (725, 544));
    assert_eq!(image::fit(100, 50, 960, 544), (100, 50));
    let img = image::Image { width: 2, height: 2, rgba: vec![0, 0, 0, 255, 200, 200, 200, 255, 100, 100, 100, 255, 100, 100, 100, 255] };
    let small = image::downscale(&img, 1, 1);
    assert_eq!(small.rgba, vec![100, 100, 100, 255]);
    let view = image::View::fitted(2, 2, 4, 4);
    let mut out = vec![0u8; 4 * 4 * 4];
    image::render(&img, view, &mut out, 16, 4, 4, 0xFF0F0F0F);
    // Fitting never enlarges, so a 2×2 image sits centred with background around it.
    assert_eq!(u32::from_le_bytes(out[0..4].try_into().unwrap()), 0xFF0F0F0F);
    let at = |x: usize, y: usize| u32::from_le_bytes(out[(y * 16 + x * 4)..][..4].try_into().unwrap());
    assert_eq!(at(1, 1), 0xFF000000);
    assert_eq!(at(2, 1), 0xFFC8C8C8);
    let mut v = image::View { zoom: 4.0, cx: 0.0, cy: 0.0 };
    v.clamp(100, 100, 40, 40);
    assert_eq!((v.cx, v.cy), (5.0, 5.0));
}

// Audio.

fn wav(rate: u32, channels: u16, frames: &[i16]) -> Vec<u8> {
    let data = frames.len() as u32 * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * channels as u32 * 2).to_le_bytes());
    b.extend_from_slice(&(channels * 2).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data.to_le_bytes());
    for s in frames {
        b.extend_from_slice(&s.to_le_bytes());
    }
    b
}

#[test]
fn wav_plays_as_stereo_blocks_and_seeks() {
    let samples: Vec<i16> = (0..44100).map(|i| (i % 1000) as i16).collect();
    let bytes = wav(44100, 1, &samples);
    assert!(audio::looks_like_audio(&bytes));
    assert_eq!(kind_for("x.wav", &bytes), Kind::Audio);
    let mut p = audio::Player::open(Box::new(Cursor::new(bytes)), "wav").unwrap();
    assert_eq!((p.rate, p.channels), (44100, 1));
    assert!((p.duration.unwrap() - 1.0).abs() < 0.01, "{:?}", p.duration);
    let mut out = Vec::new();
    let mut got = Vec::new();
    while p.next_block(&mut out).unwrap() {
        got.extend(out.iter().step_by(2).copied());
        assert!(out.chunks(2).all(|lr| lr[0] == lr[1]), "mono doubled");
    }
    assert_eq!(got, samples);
    assert!((p.position() - 1.0).abs() < 0.01);
    p.seek(0.5).unwrap();
    assert!(p.next_block(&mut out).unwrap());
    assert!((p.position() - 0.5).abs() < 0.05);
}

#[test]
fn odd_rates_and_garbage_are_refused() {
    let bytes = wav(37000, 2, &[0; 100]);
    let err = audio::Player::open(Box::new(Cursor::new(bytes)), "wav").err().unwrap();
    assert_eq!(err, "37000 Hz isn't supported.");
    assert!(audio::Player::open(Box::new(Cursor::new(vec![1u8; 500])), "mp3").is_err());
    assert_eq!(audio::clock(65.4), "1:05");
    assert_eq!(audio::clock(3725.0), "1:02:05");
}

// param.sfo.

#[test]
fn sfo_rows_list_every_key() {
    let mut keys = Vec::new();
    let mut data = Vec::new();
    let mut index = Vec::new();
    for (k, v) in [("TITLE", Some("Made Up")), ("ATTRIBUTE", None)] {
        let key_off = keys.len() as u16;
        keys.extend_from_slice(k.as_bytes());
        keys.push(0);
        let data_off = data.len() as u32;
        let (fmt, bytes): (u16, Vec<u8>) = match v {
            Some(s) => (0x0204, [s.as_bytes(), b"\0"].concat()),
            None => (0x0404, 0x8000u32.to_le_bytes().to_vec()),
        };
        data.extend_from_slice(&bytes);
        index.extend_from_slice(&key_off.to_le_bytes());
        index.extend_from_slice(&fmt.to_le_bytes());
        index.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        index.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        index.extend_from_slice(&data_off.to_le_bytes());
    }
    let key_table = 20 + index.len() as u32;
    let data_table = key_table + keys.len() as u32;
    let mut b = b"\0PSF\x01\x01\0\0".to_vec();
    b.extend_from_slice(&key_table.to_le_bytes());
    b.extend_from_slice(&data_table.to_le_bytes());
    b.extend_from_slice(&2u32.to_le_bytes());
    b.extend(index);
    b.extend(keys);
    b.extend(data);
    let rows = sfo::rows(&b).unwrap();
    assert_eq!(
        rows,
        vec![("TITLE".to_string(), "Made Up".to_string()), ("ATTRIBUTE".to_string(), "0x00008000 (32768)".to_string())]
    );
    assert!(sfo::rows(b"junk").is_err());
}
