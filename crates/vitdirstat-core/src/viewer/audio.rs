//! The audio player's decoder: MP3, AAC (M4A), FLAC, Ogg Vorbis and WAV
//! through Symphonia, as interleaved 16-bit stereo blocks. The frontend
//! owns the audio port and the thread that feeds it.

use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
pub use symphonia::core::io::MediaSource;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

/// Rates the Vita's BGM audio port plays without resampling.
pub const PORT_RATES: [u32; 9] = [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000];

/// Whether the first bytes look like a file the player reads.
pub fn looks_like_audio(head: &[u8]) -> bool {
    head.starts_with(b"ID3")
        || head.starts_with(b"fLaC")
        || head.starts_with(b"OggS")
        || (head.starts_with(b"RIFF") && head.get(8..12) == Some(b"WAVE"))
        || (head.get(4..8) == Some(b"ftyp") && head.get(8..11) == Some(b"M4A"))
}

pub struct Player {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track: u32,
    pub rate: u32,
    pub channels: usize,
    /// Length in seconds, when the container says.
    pub duration: Option<f64>,
    /// Frames handed out since the start or the last seek.
    frames: u64,
    /// Where the last seek landed, in seconds.
    base: f64,
    scratch: Vec<i16>,
}

fn message(e: SymError) -> String {
    match e {
        SymError::Unsupported(what) => format!("{what} isn't supported."),
        SymError::IoError(e) => e.to_string(),
        other => format!("The file is damaged ({other})."),
    }
}

impl Player {
    /// `ext` is the file's extension, a hint for the probe.
    pub fn open(source: Box<dyn MediaSource>, ext: &str) -> Result<Player, String> {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        hint.with_extension(ext);
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(message)?;
        let track = format.default_track(TrackType::Audio).ok_or("No audio in this file.")?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or("No audio in this file.")?
            .clone();
        let rate = params.sample_rate.ok_or("The file doesn't say its sample rate.")?;
        if !PORT_RATES.contains(&rate) {
            return Err(format!("{rate} Hz isn't supported."));
        }
        let channels = params.channels.as_ref().map(|c| c.count()).unwrap_or(2);
        let duration = match (track.num_frames, track.time_base) {
            (Some(n), Some(tb)) => tb.calc_time(symphonia::core::units::Timestamp::from(n as i64)).map(|t| t.as_secs_f64()),
            (Some(n), None) => Some(n as f64 / rate as f64),
            _ => None,
        };
        let id = track.id;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(message)?;
        Ok(Player { format, decoder, track: id, rate, channels, duration, frames: 0, base: 0.0, scratch: Vec::new() })
    }

    /// Seconds played so far, from the frames handed out.
    pub fn position(&self) -> f64 {
        self.base + self.frames as f64 / self.rate as f64
    }

    /// Decodes the next packet into `out` as stereo i16, replacing what it
    /// held. `Ok(false)` at the end of the file.
    pub fn next_block(&mut self, out: &mut Vec<i16>) -> Result<bool, String> {
        out.clear();
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(false),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(e) => return Err(message(e)),
            };
            if packet.track_id != self.track {
                continue;
            }
            let buf = match self.decoder.decode(&packet) {
                Ok(b) => b,
                // A bad frame is skipped, as players do.
                Err(SymError::DecodeError(_)) => continue,
                Err(e) => return Err(message(e)),
            };
            let n = buf.samples_interleaved();
            if n == 0 {
                continue;
            }
            self.scratch.resize(n, i16::MID);
            buf.copy_to_slice_interleaved(&mut self.scratch[..]);
            let ch = self.channels.max(1);
            let frames = n / ch;
            out.reserve(frames * 2);
            for f in 0..frames {
                let l = self.scratch[f * ch];
                let r = if ch > 1 { self.scratch[f * ch + 1] } else { l };
                out.push(l);
                out.push(r);
            }
            self.frames += frames as u64;
            return Ok(true);
        }
    }

    /// Jumps to `secs`, clamped to the file.
    pub fn seek(&mut self, secs: f64) -> Result<(), String> {
        let secs = secs.max(0.0).min(self.duration.unwrap_or(f64::MAX));
        let time = Time::try_from_secs_f64(secs).unwrap_or_default();
        self.format
            .seek(SeekMode::Coarse, SeekTo::Time { time, track_id: Some(self.track) })
            .map_err(message)?;
        self.decoder.reset();
        self.base = secs;
        self.frames = 0;
        Ok(())
    }
}

/// `m:ss`, or `h:mm:ss` from an hour up.
pub fn clock(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
