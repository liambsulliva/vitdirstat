//! The words the progress, finish and launch screens show for a job, as
//! the mockup's `finishJob` and `openRecovery` write them.

use crate::format;

use super::job::{Job, Op, Phase};
use super::paths::{device, parent};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub detail: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub heading: String,
    pub rows: Vec<Row>,
}

/// The finish screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Summary {
    pub title: String,
    /// One line under the title, such as where the items went.
    pub lead: String,
    /// "2 done, 1 failed", for the top right.
    pub counts: String,
    pub sections: Vec<Section>,
    /// Something failed, the job halted, or a stopped delete left a folder
    /// partly gone: the modal stays open on this summary. Otherwise it
    /// closes and [`Summary::toast`] says how it went.
    pub keeps_open: bool,
    /// The person stopped it, or it halted.
    pub stopped: bool,
    /// The one line a job that ended without a failure leaves, such as
    /// "Copied gamex to uma0:".
    pub toast: String,
}

/// The screen for a job found unfinished at launch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recovery {
    pub title: String,
    pub lead: String,
    pub sections: Vec<Section>,
    /// What Finish and Stop do, one sentence each.
    pub finish: String,
    pub stop: String,
}

struct Verb {
    doing: &'static str,
    done: &'static str,
    noun: &'static str,
}

fn verb(op: Op) -> Verb {
    match op {
        Op::Copy => Verb { doing: "Copying", done: "Copied", noun: "copy" },
        Op::Move => Verb { doing: "Moving", done: "Moved", noun: "move" },
        Op::Rename => Verb { doing: "Renaming", done: "Renamed", noun: "rename" },
        Op::Delete => Verb { doing: "Deleting", done: "Deleted", noun: "delete" },
        Op::Extract => Verb { doing: "Extracting", done: "Extracted", noun: "extract" },
        Op::Install => Verb { doing: "Installing", done: "Installed", noun: "install" },
    }
}

fn items(n: usize) -> String {
    format!("{n} {}", if n == 1 { "item" } else { "items" })
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

impl Job {
    /// The progress screen's heading.
    pub fn title(&self) -> String {
        let v = verb(self.op);
        if self.recovered {
            return format!("Finishing the {}", v.noun);
        }
        match self.items.as_slice() {
            [one] => format!("{} {}", v.doing, one.name),
            many => format!("{} {}", v.doing, items(many.len())),
        }
    }

    fn dest_text(&self) -> String {
        self.dest.clone().unwrap_or_default()
    }

    /// The finish screen, once [`Job::run`] returned `Finished` or
    /// `Halted`.
    pub fn summary(&self) -> Summary {
        let v = verb(self.op);
        let dest = self.dest_text();
        let mut done = Vec::new();
        let mut failed = Vec::new();
        let mut skipped = Vec::new();
        for it in &self.items {
            let row = |detail: String| Row { name: it.name.clone(), detail, bytes: it.bytes };
            match it.phase {
                Phase::Done => done.push(row(match self.op {
                    Op::Delete => it.src.clone(),
                    Op::Rename => format!("Was {}", it.src),
                    Op::Install => "Installed.".into(),
                    _ if it.replaced => format!("{} to {dest}, over the old one", v.done),
                    _ => format!("{} to {dest}", v.done),
                })),
                Phase::Failed => {
                    let f = it.failure.clone().unwrap_or_else(|| super::job::Failure::new(&it.src, "It couldn't be changed."));
                    // The row names the file that failed, inside a folder too.
                    failed.push(Row { name: self.failed_name(it, &f.path), detail: f.reason, bytes: it.bytes });
                }
                Phase::Skipped => skipped.push(row("The one already there stays.".into())),
                _ if it.partial => skipped.push(row(match self.op {
                    Op::Delete => "Some files inside it are already gone.".into(),
                    _ => "The part already written was removed.".into(),
                })),
                _ => skipped.push(row("Not started.".into())),
            }
        }
        let total = self.items.len();
        let stopped = self.stopped || self.halted.is_some();
        let title = if stopped {
            format!("{} stopped", capital(v.noun))
        } else if self.recovered && failed.is_empty() {
            format!("Finished the {}", v.noun)
        } else if !failed.is_empty() || !skipped.is_empty() {
            format!("{} {} of {}", v.done, done.len(), items(total))
        } else if total == 1 {
            format!("{} {}", v.done, self.items[0].name)
        } else {
            format!("{} {}", v.done, items(total))
        };
        let mut lead = match self.op {
            Op::Delete if !done.is_empty() => format!("Freed {}.", format::size(self.freed())),
            Op::Install if done.is_empty() => "Nothing was installed.".into(),
            Op::Copy | Op::Move | Op::Extract if !done.is_empty() => {
                format!("In {dest}{}", if dest.ends_with(':') { "" } else { "." })
            }
            _ => String::new(),
        };
        if stopped {
            lead = format!("Stopped after {} of {}.", done.len(), items(total));
        }
        if let Some(why) = &self.halted {
            lead = why.clone();
        }
        let toast = self.toast(&v, done.len(), skipped.len(), stopped);
        let half_deleted = self.op == Op::Delete && self.items.iter().any(|it| it.partial);
        let keeps_open = !failed.is_empty() || self.halted.is_some() || half_deleted;
        let mut sections = vec![
            Section { heading: "Done".into(), rows: done },
            Section { heading: "Failed".into(), rows: failed },
            Section { heading: if stopped { "Not done" } else { "Skipped" }.into(), rows: skipped },
        ];
        sections.retain(|s| !s.rows.is_empty());
        let counts = sections.iter().map(|s| format!("{} {}", s.rows.len(), s.heading.to_lowercase())).collect::<Vec<_>>().join(", ");
        Summary { title, lead, counts, sections, keeps_open, stopped, toast }
    }

    /// The failed file as the row names it: the item's name, then the path
    /// inside it when the failure was deeper, such as "gamex/eboot.bin".
    fn failed_name(&self, it: &super::job::Item, path: &str) -> String {
        let at_dest = self.dest.as_deref().map(|d| super::paths::join(d, &it.name));
        for base in [Some(it.src.clone()), at_dest].into_iter().flatten() {
            if path.eq_ignore_ascii_case(&base) {
                return it.name.clone();
            }
            let prefix = format!("{base}/");
            if path.len() > prefix.len() && path[..prefix.len()].eq_ignore_ascii_case(&prefix) {
                return format!("{}/{}", it.name, &path[prefix.len()..]);
            }
        }
        it.name.clone()
    }

    /// The mockup's `jobToast`: one line for a job that ended without a
    /// failure, stopped ones included.
    fn toast(&self, v: &Verb, done: usize, skipped: usize, stopped: bool) -> String {
        let total = self.items.len();
        if stopped {
            return format!("{} stopped after {done} of {}.", capital(v.noun), items(total));
        }
        let some = if skipped > 0 {
            format!("{done} of {}", items(total))
        } else {
            match self.items.as_slice() {
                [one] => one.name.clone(),
                many => items(many.len()),
            }
        };
        let skipped = if skipped > 0 { format!(", with {skipped} skipped") } else { String::new() };
        let dest = self.dest_text();
        match self.op {
            Op::Delete => format!("Deleted {some} and freed {}{skipped}.", format::size(self.freed())),
            Op::Rename => {
                let it = &self.items[0];
                format!("Renamed {} to {}.", super::paths::file_name(&it.src), it.name)
            }
            Op::Install => format!("Installed {some}."),
            _ => {
                let stop = if !skipped.is_empty() || !dest.ends_with(':') { "." } else { "" };
                format!("{} {some} to {dest}{skipped}{stop}", v.done)
            }
        }
    }

    /// The launch screen for this job, after [`Job::settle`]. `when` is
    /// the local date and time it started, such as "28 Nov, 14:05".
    pub fn recovery(&self, when: &str) -> Recovery {
        let v = verb(self.op);
        let dest = self.dest_text();
        let mut sections: Vec<Section> = Vec::new();
        let mut add = |heading: String, row: Row| match sections.iter_mut().find(|s| s.heading == heading) {
            Some(s) => s.rows.push(row),
            None => sections.push(Section { heading, rows: vec![row] }),
        };
        let mut copied = Vec::new();
        let mut partway = Vec::new();
        let mut not_started = 0;
        for it in &self.items {
            let row = |detail: String| Row { name: it.name.clone(), detail, bytes: it.bytes };
            let from = device(&it.src);
            match (self.op, it.phase) {
                (_, Phase::Done) => add(capital(v.done), row(match self.op {
                    Op::Delete => it.src.clone(),
                    Op::Install => "Installed.".into(),
                    _ => format!("Now in {dest}"),
                })),
                (_, Phase::Failed) => {
                    let (name, reason) = it.failure.as_ref().map_or((it.name.clone(), String::new()), |f| (self.failed_name(it, &f.path), f.reason.clone()));
                    add("Failed".into(), Row { name, detail: reason, bytes: it.bytes });
                }
                (_, Phase::Skipped) => add("Skipped".into(), row("The one already there stays.".into())),
                (Op::Move, Phase::Copied) => {
                    copied.push(it.name.clone());
                    add(
                        format!("Copied, but still on {from} too"),
                        row(format!("The copy in {dest} is complete.")),
                    );
                }
                (Op::Move, Phase::Removing) => {
                    copied.push(it.name.clone());
                    add(
                        format!("Copied, and partly removed from {from}"),
                        row(format!("The copy in {dest} is complete, and part of the original is still there.")),
                    );
                }
                (Op::Delete, Phase::Removing) => {
                    partway.push(it.name.clone());
                    add("Partly deleted".into(), row("Some files inside it are gone.".into()));
                }
                (_, Phase::Pending) => {
                    not_started += 1;
                    let still = match self.op {
                        Op::Extract | Op::Install => "Nothing unpacked yet.".into(),
                        _ => format!("Still in {}", parent(&it.src).unwrap_or("")),
                    };
                    add("Not started".into(), row(still));
                }
                _ => {
                    partway.push(it.name.clone());
                    let detail = match self.op {
                        Op::Extract | Op::Install => "Part of it is unpacked in staging.".into(),
                        _ => format!("Part of it is in {dest}, and the original is complete."),
                    };
                    add(format!("{} partway", capital(v.done)), row(detail));
                }
            }
        }
        let name_or_count = |names: &[String]| match names {
            [one] => one.clone(),
            many => items(many.len()),
        };
        let rest = if not_started > 0 { format!("the {not_started} not started") } else { String::new() };
        let (finish, stop) = match self.op {
            Op::Move => {
                let mut steps = Vec::new();
                if !copied.is_empty() {
                    steps.push(format!("removes the original of {}", name_or_count(&copied)));
                }
                if !partway.is_empty() {
                    steps.push(format!("finishes copying {}", name_or_count(&partway)));
                }
                if !rest.is_empty() {
                    steps.push(format!("moves {rest}"));
                }
                let stop = if copied.iter().any(|n| self.items.iter().any(|it| &it.name == n && it.phase == Phase::Removing)) {
                    format!("Removes the extra copy in {dest} and finishes moving a half-removed original.")
                } else {
                    format!("Removes the extra copy in {dest} and keeps what already moved.")
                };
                (format!("{}.", capital(&steps.join(", then "))), stop)
            }
            Op::Copy => ("Copies the rest.".into(), "Removes the partial copy and keeps what already copied.".into()),
            Op::Delete => ("Deletes the rest.".into(), "Leaves the rest as it is.".into()),
            Op::Rename => ("Renames it.".into(), "Keeps the old name.".into()),
            Op::Extract => ("Unpacks the rest.".into(), "Removes the partly unpacked files.".into()),
            Op::Install => ("Installs the rest.".into(), "Removes the partly unpacked files.".into()),
        };
        Recovery {
            title: format!("A {} didn't finish", v.noun),
            lead: format!("VitDirStat closed during a {} on {when}.", v.noun),
            sections,
            finish,
            stop,
        }
    }
}
