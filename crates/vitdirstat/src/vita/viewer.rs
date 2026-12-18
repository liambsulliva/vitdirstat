//! The viewers' file work: reading through SceIofilemgr with 64-bit
//! seeks, drawing pictures straight into the frame, and an audio thread
//! that feeds a BGM port. The app asks with [`Request`]; this answers.

use std::ffi::CString;
use std::io::{self, Read, Seek, SeekFrom};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use vitasdk_sys::{
    SCE_AUDIO_OUT_MODE_STEREO, SCE_AUDIO_OUT_PORT_TYPE_BGM, SCE_AUDIO_VOLUME_0DB, SCE_AUDIO_VOLUME_FLAG_L_CH,
    SCE_AUDIO_VOLUME_FLAG_R_CH, SCE_O_RDONLY, SCE_SEEK_CUR, SCE_SEEK_END, SCE_SEEK_SET, SceUID, sceAudioOutOpenPort,
    sceAudioOutOutput, sceAudioOutReleasePort, sceAudioOutSetVolume, sceIoClose, sceIoLseek, sceIoOpen, sceIoRead,
};
use vitdirstat_core::viewer::{self, Kind, audio, hex, image, sfo, text};

use super::memory;
use crate::app::viewer::{self as ui, AudioShown, Content, ImageShown, Request};
use crate::app::App;
use crate::log::log;

/// A read-only file through `sceIo*`, whose offsets are 64-bit, unlike
/// std's on this target.
pub struct VitaFile {
    fd: SceUID,
    len: u64,
}

impl VitaFile {
    pub fn open(path: &str) -> io::Result<VitaFile> {
        let c = CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: a NUL-terminated path and plain flags.
        let fd = unsafe { sceIoOpen(c.as_ptr(), SCE_O_RDONLY as i32, 0) };
        if fd < 0 {
            return Err(io::Error::other(format!("can't open ({:#010x})", fd as u32)));
        }
        // SAFETY: fd is open; seeking to the end reports the length.
        let len = unsafe { sceIoLseek(fd, 0, SCE_SEEK_END as i32) };
        // SAFETY: as above, back to the start.
        unsafe { sceIoLseek(fd, 0, SCE_SEEK_SET as i32) };
        Ok(VitaFile { fd, len: len.max(0) as u64 })
    }

    pub fn len(&self) -> u64 {
        self.len
    }

    /// Up to `n` bytes from `offset`.
    pub fn read_at(&mut self, offset: u64, n: usize) -> io::Result<Vec<u8>> {
        self.seek(SeekFrom::Start(offset))?;
        let mut buf = Vec::new();
        self.take(n as u64).read_to_end(&mut buf)?;
        Ok(buf)
    }
}

impl Read for VitaFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = buf.len().min(1 << 20);
        // SAFETY: buf has room for n bytes.
        let r = unsafe { sceIoRead(self.fd, buf.as_mut_ptr().cast(), n as u32) };
        if r < 0 { Err(io::Error::other(format!("read failed ({:#010x})", r as u32))) } else { Ok(r as usize) }
    }
}

impl Seek for VitaFile {
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        let (off, whence) = match pos {
            SeekFrom::Start(o) => (o as i64, SCE_SEEK_SET),
            SeekFrom::End(o) => (o, SCE_SEEK_END),
            SeekFrom::Current(o) => (o, SCE_SEEK_CUR),
        };
        // SAFETY: fd is open.
        let r = unsafe { sceIoLseek(self.fd, off, whence as i32) };
        if r < 0 { Err(io::Error::other(format!("seek failed ({:#010x})", r as u32))) } else { Ok(r as u64) }
    }
}

impl Drop for VitaFile {
    fn drop(&mut self) {
        // SAFETY: closes the handle this owns.
        unsafe { sceIoClose(self.fd) };
    }
}

// SAFETY: the handle is a plain integer the kernel checks on each call.
unsafe impl Send for VitaFile {}
unsafe impl Sync for VitaFile {}

impl audio::MediaSource for VitaFile {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// What the audio thread and the UI share.
struct AudioState {
    playing: AtomicBool,
    stop: AtomicBool,
    /// Seconds to jump by, applied by the thread.
    seek: AtomicI32,
    position_ms: AtomicI32,
    finished: AtomicBool,
    problem: Mutex<Option<String>>,
}

struct AudioRun {
    state: Arc<AudioState>,
    thread: Option<thread::JoinHandle<()>>,
    duration: Option<f64>,
    rate: u32,
}

impl Drop for AudioRun {
    fn drop(&mut self) {
        self.state.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Frames the port takes per output call.
const GRAIN: usize = 1024;

fn audio_thread(mut player: audio::Player, state: Arc<AudioState>) {
    // SAFETY: plain values; the port belongs to this thread until released.
    let port = unsafe {
        sceAudioOutOpenPort(SCE_AUDIO_OUT_PORT_TYPE_BGM, GRAIN as i32, player.rate as i32, SCE_AUDIO_OUT_MODE_STEREO)
    };
    if port < 0 {
        *state.problem.lock().unwrap_or_else(|e| e.into_inner()) = Some(format!("No audio port ({:#010x}).", port as u32));
        state.finished.store(true, Ordering::Release);
        return;
    }
    let mut volume = [SCE_AUDIO_VOLUME_0DB as i32; 2];
    // SAFETY: the port is open and volume holds two channels.
    unsafe { sceAudioOutSetVolume(port, SCE_AUDIO_VOLUME_FLAG_L_CH | SCE_AUDIO_VOLUME_FLAG_R_CH, volume.as_mut_ptr()) };
    let mut queue: Vec<i16> = Vec::with_capacity(GRAIN * 8);
    let mut block = Vec::new();
    let mut ended = false;
    while !state.stop.load(Ordering::Acquire) {
        let jump = state.seek.swap(0, Ordering::AcqRel);
        if jump != 0 {
            let to = player.position() + jump as f64;
            if let Err(e) = player.seek(to) {
                log!("audio seek failed: {e}");
            }
            queue.clear();
            ended = false;
        }
        if !state.playing.load(Ordering::Acquire) || (ended && queue.is_empty()) {
            if ended && queue.is_empty() {
                state.playing.store(false, Ordering::Release);
                state.finished.store(true, Ordering::Release);
            }
            thread::sleep(Duration::from_millis(20));
            continue;
        }
        while queue.len() < GRAIN * 2 && !ended {
            match player.next_block(&mut block) {
                Ok(true) => queue.extend_from_slice(&block),
                Ok(false) => ended = true,
                Err(e) => {
                    *state.problem.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                    ended = true;
                }
            }
        }
        if queue.len() < GRAIN * 2 {
            queue.resize(GRAIN * 2, 0);
        }
        // SAFETY: the port is open and the queue holds a whole grain.
        unsafe { sceAudioOutOutput(port, queue.as_ptr().cast()) };
        queue.drain(..GRAIN * 2);
        let ahead = queue.len() / 2;
        let at = player.position() - ahead as f64 / player.rate as f64;
        state.position_ms.store((at.max(0.0) * 1000.0) as i32, Ordering::Release);
    }
    // SAFETY: waits for the last grain, then closes the port.
    unsafe {
        sceAudioOutOutput(port, std::ptr::null());
        sceAudioOutReleasePort(port);
    }
}

/// What a confirm's background reading found.
enum Answer {
    Unpacked(Result<u64, String>),
    Install(Result<ui::InstallInfo, String>),
    Title(Option<vitdirstat_core::owner::Title>),
}

/// An uninstall running off the frame loop, and its step for the modal.
struct Uninstalling {
    work: crate::background::Background<Result<(), String>>,
    step: Arc<std::sync::atomic::AtomicU8>,
    shown: u8,
}

/// Unpacked bytes of an archive, from its index. Runs off the frame loop;
/// `progress`'s Stop ends it.
fn measure(path: &str, progress: &vitdirstat_core::archive::Progress) -> Result<u64, String> {
    use vitdirstat_core::archive;
    // USB mode waits for the read, and a device it already has stops it.
    let _hold = crate::usb::lock::hold(path).map_err(|b| b.to_string())?;
    let mut f = VitaFile::open(path).map_err(|e| e.to_string())?;
    let head = f.read_at(0, HEAD).map_err(|e| e.to_string())?;
    let name = path.rsplit(['/', ':']).next().unwrap_or(path);
    let format = archive::detect(name, &head).ok_or("This isn't an archive VitDirStat can open.")?;
    let listing =
        archive::list_with(format, VitaFile::open(path).map_err(|e| e.to_string())?, progress).map_err(|e| e.to_string())?;
    if listing.encrypted {
        return Err(archive::Error::Encrypted.to_string());
    }
    archive::fits(&listing.memory, memory::heap_free())?;
    Ok(listing.total_size())
}

/// The open viewer's file, picture or player.
#[derive(Default)]
pub struct Io {
    file: Option<VitaFile>,
    /// The picture at full size, and fitted to the screen with a box
    /// filter for the Fit zoom.
    image: Option<(image::Image, image::Image)>,
    audio: Option<AudioRun>,
    /// Keeps USB mode off the file's device while the viewer has it open.
    hold: Option<crate::usb::lock::Hold>,
    last_tick: Option<Instant>,
    /// The on-screen keyboard is up for a search.
    pub typing: bool,
    /// A confirm's reading, running off the frame loop.
    measuring: Option<crate::background::Background<Answer>>,
    uninstalling: Option<Uninstalling>,
    /// Requests from this frame's input, run at the start of the next one,
    /// so the press itself only draws "Opening…" and stays quick.
    pending: Vec<Request>,
}

const HEAD: usize = 512;
const MAX_SFO: u64 = 64 << 10;
/// Bytes of picture file the viewer reads into memory.
const MAX_IMAGE_FILE: u64 = 48 << 20;

impl Io {
    pub fn defer(&mut self, request: Request) {
        // Play and pause only set a flag, so they apply in the frame of the
        // press: a frame's tick would otherwise put back the old state the
        // app already drew over.
        if let Request::AudioPlay(play) = request {
            self.play(play);
            return;
        }
        self.pending.push(request);
    }

    fn play(&mut self, play: bool) {
        let Some(a) = &self.audio else { return };
        // A sound that ended starts again from the top.
        if play && a.state.finished.swap(false, Ordering::AcqRel) {
            a.state.seek.store(-(i32::MAX / 2), Ordering::Release);
        }
        a.state.playing.store(play, Ordering::Release);
        self.last_tick = None;
    }

    /// Runs the requests the last frame's input made.
    pub fn run_pending(&mut self, app: &mut App, video: &sdl2::VideoSubsystem) {
        for request in std::mem::take(&mut self.pending) {
            self.handle(request, app, video);
        }
    }

    pub fn handle(&mut self, request: Request, app: &mut App, video: &sdl2::VideoSubsystem) {
        match request {
            Request::Open { path, size, kind } => {
                let started = Instant::now();
                let result = self.open(&path, size, kind, app);
                if let Err(why) = result {
                    log!("viewer: {path} failed: {why}");
                    ui::set_content(app, Content::Failed(why));
                } else {
                    log!("viewer: opened {path} in {} ms", started.elapsed().as_millis());
                }
            }
            Request::HexPage { offset } => {
                let Some(f) = self.file.as_mut() else { return };
                // A page each side, so short moves need no read.
                let at = offset.saturating_sub(ui::HEX_ROWS * hex::PER_ROW);
                let n = (ui::HEX_ROWS * hex::PER_ROW * 3) as usize;
                match f.read_at(at, n) {
                    Ok(bytes) => {
                        if let Some(ui::Viewer { content: Content::Hex { page_at, page, .. }, .. }) = app.viewers.open.as_mut() {
                            *page_at = at;
                            *page = bytes;
                        }
                        ui::draw(app);
                    }
                    Err(e) => ui::set_content(app, Content::Failed(e.to_string())),
                }
            }
            Request::Measure { path } => {
                self.measuring = crate::background::Background::start("measure", move |p| {
                    let started = Instant::now();
                    let result = measure(&path, p);
                    log!("archive: read the index of {path} in {} ms", started.elapsed().as_millis());
                    Answer::Unpacked(result)
                })
                .map_err(|e| log!("can't start reading the archive: {e}"))
                .ok();
            }
            Request::InstallInfo { path, size } => {
                self.measuring = crate::background::Background::start("measure", move |p| {
                    Answer::Install(super::install::info(&path, size, p))
                })
                .map_err(|e| log!("can't start reading the package: {e}"))
                .ok();
            }
            Request::UninstallInfo { title_id } => {
                self.measuring = crate::background::Background::start("measure", move |_| {
                    Answer::Title(super::install::title(&title_id))
                })
                .map_err(|e| log!("can't start reading the title: {e}"))
                .ok();
            }
            Request::Uninstall { title_id, paths, keep, expert } => {
                let step = Arc::new(std::sync::atomic::AtomicU8::new(0));
                let s = Arc::clone(&step);
                let dry = std::fs::read_to_string(super::TRACE_FLAG).is_ok_and(|t| t.contains("dry"));
                match crate::background::Background::start("uninstall", move |_| {
                    super::install::uninstall(&title_id, &paths, &keep, expert, &s, dry)
                }) {
                    Ok(work) => self.uninstalling = Some(Uninstalling { work, step, shown: 0 }),
                    Err(e) => ui::uninstall_ended(app, Err(format!("The uninstall couldn't start: {e}."))),
                }
            }
            Request::StopMeasure => {
                if let Some(m) = self.measuring.take() {
                    m.cancel();
                }
            }
            Request::Search => {
                self.typing = true;
                video.text_input().start();
            }
            Request::AudioPlay(play) => {
                self.play(play);
                self.tick(app, true);
            }
            Request::AudioSeek(by) => {
                if let Some(a) = &self.audio {
                    a.state.seek.fetch_add(by, Ordering::AcqRel);
                }
            }
            Request::Close => {
                self.handle_close();
                if self.typing {
                    video.text_input().stop();
                    self.typing = false;
                }
            }
        }
    }

    /// A search term from the keyboard.
    pub fn text(&mut self, text: &str, app: &mut App, video: &sdl2::VideoSubsystem) {
        if !self.typing {
            return;
        }
        self.typing = false;
        video.text_input().stop();
        let needle = text.trim();
        if !needle.is_empty() {
            ui::search(app, needle);
        }
    }

    fn open(&mut self, path: &str, size: u64, kind: Kind, app: &mut App) -> Result<(), String> {
        self.handle_close();
        self.hold = Some(crate::usb::lock::hold(path).map_err(|e| e.to_string())?);
        let mut f = VitaFile::open(path).map_err(|e| e.to_string())?;
        let size = if f.len() > 0 { f.len() } else { size };
        let head = f.read_at(0, HEAD).map_err(|e| e.to_string())?;
        let name = path.rsplit(['/', ':']).next().unwrap_or(path);
        // The menu guessed from the name; the bytes decide, except that
        // Show param.sfo stands.
        let kind = match kind {
            Kind::Sfo => kind,
            _ => viewer::kind_for(name, &head),
        };
        if let Some(v) = app.viewers.open.as_mut() {
            v.kind = kind;
            v.size = size;
        }
        match kind {
            Kind::Text => {
                let n = size.min(text::MAX_BYTES as u64) as usize;
                let bytes = f.read_at(0, n).map_err(|e| e.to_string())?;
                ui::set_text(app, &bytes, size > text::MAX_BYTES as u64);
            }
            Kind::Hex => {
                let page = f.read_at(0, (ui::HEX_ROWS * hex::PER_ROW * 3) as usize).map_err(|e| e.to_string())?;
                self.file = Some(f);
                ui::set_content(app, Content::Hex { size, top: 0, cursor: 0, page_at: 0, page });
            }
            Kind::Sfo => {
                if size > MAX_SFO {
                    return Err("Too big for a param.sfo.".into());
                }
                let bytes = f.read_at(0, size as usize).map_err(|e| e.to_string())?;
                let rows = sfo::rows(&bytes).map_err(|_| "This isn't a readable param.sfo.".to_string())?;
                ui::set_content(app, Content::Sfo { rows, index: 0, top: 0 });
            }
            Kind::Image => {
                if size > MAX_IMAGE_FILE {
                    return Err(format!("{} is too big to open.", vitdirstat_core::format::size(size)));
                }
                let bytes = f.read_at(0, size as usize).map_err(|e| e.to_string())?;
                let (w, h) = image::dimensions(&bytes).ok_or("This image type isn't supported.")?;
                let need = image::memory_need(w, h) + size;
                let free = memory::heap_free();
                if need + vitdirstat_core::archive::RESERVE > free {
                    return Err(format!(
                        "Needs {} of memory, {} free.",
                        vitdirstat_core::format::size(need + vitdirstat_core::archive::RESERVE),
                        vitdirstat_core::format::size(free)
                    ));
                }
                let full = image::decode(&bytes).map_err(|e| e.to_string())?;
                drop(bytes);
                let (fw, fh) = image::fit(full.width, full.height, ui::BODY.w as u32, ui::BODY.h as u32);
                let fitted = if (fw, fh) == (full.width, full.height) { full.clone() } else { image::downscale(&full, fw, fh) };
                let view = image::View::fitted(full.width, full.height, ui::BODY.w as u32, ui::BODY.h as u32);
                ui::set_content(app, Content::Image(ImageShown { width: full.width, height: full.height, zoom: 0, view }));
                self.image = Some((full, fitted));
            }
            Kind::Audio => {
                let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
                let player = audio::Player::open(Box::new(f), &ext)?;
                let state = Arc::new(AudioState {
                    playing: AtomicBool::new(true),
                    stop: AtomicBool::new(false),
                    seek: AtomicI32::new(0),
                    position_ms: AtomicI32::new(0),
                    finished: AtomicBool::new(false),
                    problem: Mutex::new(None),
                });
                let (duration, rate) = (player.duration, player.rate);
                let thread_state = Arc::clone(&state);
                let thread = thread::Builder::new()
                    .name("audio".into())
                    .stack_size(256 * 1024)
                    .spawn(move || audio_thread(player, thread_state))
                    .map_err(|e| e.to_string())?;
                self.audio = Some(AudioRun { state, thread: Some(thread), duration, rate });
                ui::set_content(
                    app,
                    Content::Audio(AudioShown { position: 0.0, duration, playing: true, rate, problem: None }),
                );
            }
        }
        Ok(())
    }

    fn handle_close(&mut self) {
        self.file = None;
        self.image = None;
        // The audio thread holds the file, so it stops before the hold drops.
        self.audio = None;
        self.hold = None;
    }

    /// Brings the player's position up to date a few times a second, and
    /// hands a confirm its reading once it's done.
    pub fn tick(&mut self, app: &mut App, now: bool) {
        if let Some(answer) = self.measuring.as_ref().and_then(|m| m.take()) {
            self.measuring = None;
            match answer {
                Answer::Unpacked(r) => ui::set_unpacked(app, r),
                Answer::Install(r) => ui::set_install_info(app, r),
                Answer::Title(t) => ui::set_uninstall_title(app, t),
            }
        }
        if let Some(u) = self.uninstalling.as_mut() {
            let step = u.step.load(Ordering::Acquire);
            if step != u.shown {
                u.shown = step;
                ui::set_uninstall_step(app, step);
            }
            if let Some(result) = u.work.take() {
                self.uninstalling = None;
                ui::uninstall_ended(app, result);
            }
        }
        let Some(a) = &self.audio else { return };
        if !now && self.last_tick.is_some_and(|t| t.elapsed() < Duration::from_millis(250)) {
            return;
        }
        self.last_tick = Some(Instant::now());
        let shown = AudioShown {
            position: a.state.position_ms.load(Ordering::Acquire) as f64 / 1000.0,
            duration: a.duration,
            playing: a.state.playing.load(Ordering::Acquire),
            rate: a.rate,
            problem: a.state.problem.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        };
        if let Some(ui::Viewer { content: Content::Audio(old), .. }) = app.viewers.open.as_mut() {
            let changed = (old.position - shown.position).abs() >= 0.5 || old.playing != shown.playing || old.problem != shown.problem;
            if changed || now {
                *old = shown;
                ui::draw(app);
            }
        }
    }

    /// Draws the open picture over the viewer's body, after the app's
    /// buffer is expanded into the frame.
    pub fn draw_image(&self, app: &App, out: &mut [u8], pitch: usize) {
        let Some((full, fitted)) = &self.image else { return };
        let Some(ui::Viewer { content: Content::Image(shown), .. }) = app.viewers.open.as_ref() else { return };
        let body = ui::BODY;
        let bg = 0xFF00_0000 | app.palette[vitdirstat_core::palette::BG as usize];
        let region = &mut out[body.y as usize * pitch..];
        if shown.zoom == 0 {
            let view = image::View::fitted(fitted.width, fitted.height, body.w as u32, body.h as u32);
            image::render(fitted, view, region, pitch, body.w as u32, body.h as u32, bg);
        } else {
            image::render(full, shown.view, region, pitch, body.w as u32, body.h as u32, bg);
        }
    }
}
