//! Read-only viewers: text with search, hex, images, audio and
//! `param.sfo`. The frontend reads the file and draws; this module decides
//! which viewer fits, decodes, lays out and searches, without touching the
//! file system.

pub mod audio;
pub mod hex;
pub mod image;
pub mod sfo;
pub mod text;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Text,
    Hex,
    Image,
    Audio,
    Sfo,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Text => "Text",
            Kind::Hex => "Hex",
            Kind::Image => "Image",
            Kind::Audio => "Audio",
            Kind::Sfo => "param.sfo",
        }
    }
}

const TEXT_EXT: &[&str] = &[
    "txt", "md", "ini", "cfg", "conf", "toml", "json", "xml", "log", "csv", "yml", "yaml", "lua", "py", "c", "h",
    "rs", "js", "sh", "bat", "nfo", "sfx", "srt", "html", "htm", "css",
];
const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "bmp"];
const AUDIO_EXT: &[&str] = &["mp3", "ogg", "oga", "flac", "wav", "m4a", "aac", "mp4"];

fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// The viewer "Open" picks for a file, from its name and first bytes.
/// Anything else opens in hex, which shows every file.
pub fn kind_for(name: &str, head: &[u8]) -> Kind {
    if name.eq_ignore_ascii_case("param.sfo") || head.starts_with(b"\0PSF") {
        return Kind::Sfo;
    }
    if image::format(head).is_some() {
        return Kind::Image;
    }
    let e = ext(name);
    if AUDIO_EXT.contains(&e.as_str()) || audio::looks_like_audio(head) {
        return Kind::Audio;
    }
    if TEXT_EXT.contains(&e.as_str()) || (!IMAGE_EXT.contains(&e.as_str()) && text::looks_like_text(head)) {
        return Kind::Text;
    }
    Kind::Hex
}

/// The viewer the name alone suggests, before any bytes are read; hex
/// when the name says nothing.
pub fn kind_for_name(name: &str) -> Kind {
    let e = ext(name);
    if name.eq_ignore_ascii_case("param.sfo") {
        Kind::Sfo
    } else if IMAGE_EXT.contains(&e.as_str()) {
        Kind::Image
    } else if AUDIO_EXT.contains(&e.as_str()) {
        Kind::Audio
    } else if TEXT_EXT.contains(&e.as_str()) {
        Kind::Text
    } else {
        Kind::Hex
    }
}

/// The viewers a file can open in, the best first, for "Open with".
pub fn kinds_for(name: &str, head: &[u8]) -> Vec<Kind> {
    let first = kind_for(name, head);
    let mut out = vec![first];
    if first != Kind::Text && text::looks_like_text(head) {
        out.push(Kind::Text);
    }
    if first != Kind::Hex {
        out.push(Kind::Hex);
    }
    out
}
