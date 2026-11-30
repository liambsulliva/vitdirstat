//! What the engine needs from a file system. The Vita implements it with
//! `sceIo*`, host tests with an in-memory card or `std::fs`.

/// A file system error as the platform reports it: an Sce error code such
/// as `0x80010002` on the Vita, or an errno such as 2 on the host. Both
/// spell the errno in the low byte for the cases the engine tells apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FsError(pub u32);

const SCE_ERRNO: u32 = 0x8001_0000;

impl FsError {
    pub const NOT_FOUND: FsError = FsError(2);
    pub const IO: FsError = FsError(5);
    pub const EXISTS: FsError = FsError(17);
    pub const NOT_EMPTY: FsError = FsError(39);
    pub const NO_SPACE: FsError = FsError(28);
    pub const READ_ONLY: FsError = FsError(30);
    pub const CANCELLED: FsError = FsError(125);

    /// The plain errno, from either spelling.
    pub fn errno(self) -> u32 {
        if self.0 & 0xffff_0000 == SCE_ERRNO { self.0 & 0xffff } else { self.0 }
    }

    pub fn is_not_found(self) -> bool {
        self.errno() == 2
    }

    pub fn is_exists(self) -> bool {
        self.errno() == 17
    }

    pub fn is_no_space(self) -> bool {
        self.errno() == 28
    }

    /// A short reason for the finish summary.
    pub fn describe(self) -> String {
        let text = match self.errno() {
            2 => "It isn't there any more.",
            5 => "The card couldn't read or write it, so it may be damaged.",
            13 | 1 => "The system refused access.",
            16 => "Close the app that has it open, then try again.",
            17 => "Something with that name is already there.",
            28 => "The memory card is full.",
            30 => "The card is read-only.",
            36 | 91 => "The name or path is too long.",
            39 => "The folder isn't empty.",
            125 => "Stopped.",
            _ => "It couldn't be changed.",
        };
        if self.0 >= SCE_ERRNO { format!("{text} (error {:#010x})", self.0) } else { text.to_string() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Meta {
    pub is_dir: bool,
    /// Logical bytes of a file; 0 for a folder.
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
}

/// A copy writes to `<name>` plus this suffix, then renames it into place,
/// so a file under its real name is always complete.
pub const TEMP_SUFFIX: &str = ".vdstmp";

/// The calls the engine makes. Paths are Vita paths such as `ux0:data/x`.
/// None of them may replace an existing file: the engine checks first and
/// never renames or copies onto something that exists.
pub trait Fs {
    /// `Err(FsError::NOT_FOUND)` when nothing is at `path`.
    fn stat(&mut self, path: &str) -> Result<Meta, FsError>;
    /// Every entry in the folder, in any order, without `.` and `..`.
    fn list(&mut self, path: &str, out: &mut Vec<DirEntry>) -> Result<(), FsError>;
    fn make_dir(&mut self, path: &str) -> Result<(), FsError>;
    fn remove_file(&mut self, path: &str) -> Result<(), FsError>;
    /// Removes an empty folder.
    fn remove_dir(&mut self, path: &str) -> Result<(), FsError>;
    fn rename(&mut self, from: &str, to: &str) -> Result<(), FsError>;
    /// Creates `to` and copies the bytes of the file `from` into it,
    /// flushed to the card before it returns. `progress` hears the bytes
    /// written so far. On an error, `to` may be left partial; the engine
    /// removes it.
    fn copy_file(&mut self, from: &str, to: &str, progress: &mut dyn FnMut(u64)) -> Result<u64, FsError>;
}
