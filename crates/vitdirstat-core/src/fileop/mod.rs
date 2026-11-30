//! File operations: copy, move, delete, rename and new folder, plus the
//! staging that extract and install build on. Everything here is pure: the
//! frontend hands in a [`Fs`] that does the real reads and writes, and a
//! [`Hooks`] that saves the journal through the crash-safe store and
//! reports progress.
//!
//! A [`Job`] works through its items one at a time. Each item moves through
//! a few phases (see [`Phase`]), and the job writes its journal before every
//! phase change, so a journal found at launch says how far each item got.
//! The work inside a phase is idempotent: a copy that starts again skips
//! files already complete at the destination, and a removal that starts
//! again treats anything already gone as removed. That keeps the journal
//! small and written a few times per item, not once per file.

mod access;
mod fs;
mod job;
mod names;
mod paths;
mod summary;

#[cfg(test)]
mod memfs;
#[cfg(test)]
mod tests;

pub use access::{Access, Denied, OWN_DATA, READ_ONLY_DEVICE, Warning, first_sentence};
pub use fs::{DirEntry, Fs, FsError, Meta, TEMP_SUFFIX};
pub use job::{Choice, Failure, Hooks, Item, Job, Op, Phase, Producer, Progress, Run, STAGING, Quick, blocked_within, blocked_within_quick, measure, names_in, remove_all};
pub use names::{keep_both_name, name_error, same_name, stem};
pub use paths::{device, file_name, is_inside, join, parent};
pub use summary::{Recovery, Row, Section, Summary};
