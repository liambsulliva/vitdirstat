//! What an install job does with an item whose staging it finds. The
//! promoter moves the staged folder into ux0:app, so after a cut in the
//! middle of it, staging may already be gone and the app in place.

use crate::fileop::{Fs, join};
use crate::sfo::Sfo;

const SFO: &str = "sce_sys/param.sfo";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Resume {
    /// Staging holds the package: promote it.
    Promote,
    /// Staging is gone and the title is in ux0:app: the promoter finished
    /// before the cut. The item is done.
    AlreadyInstalled(String),
    /// Staging is gone and the title isn't installed.
    Lost,
}

/// `source_sfo` is the package's own param.sfo, read from the VPK or the
/// app folder, which names the title when staging is gone.
pub fn resume(fs: &mut dyn Fs, staged: &str, source_sfo: Option<&[u8]>) -> Resume {
    if fs.stat(&join(staged, SFO)).is_ok() {
        return Resume::Promote;
    }
    let title = source_sfo.and_then(|b| Sfo::parse(b).ok()).and_then(|s| s.title_id().map(str::to_string));
    match title {
        Some(tid) if fs.stat(&format!("ux0:app/{tid}/{SFO}")).is_ok() => Resume::AlreadyInstalled(tid),
        _ => Resume::Lost,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::fileop::{DirEntry, FsError, Meta};

    /// Files that exist, by path; nothing else is needed here.
    struct Paths(BTreeSet<String>);

    impl Fs for Paths {
        fn stat(&mut self, path: &str) -> Result<Meta, FsError> {
            if self.0.contains(path) { Ok(Meta { is_dir: false, size: 1 }) } else { Err(FsError::NOT_FOUND) }
        }
        fn list(&mut self, _: &str, _: &mut Vec<DirEntry>) -> Result<(), FsError> {
            Ok(())
        }
        fn make_dir(&mut self, _: &str) -> Result<(), FsError> {
            Ok(())
        }
        fn remove_file(&mut self, _: &str) -> Result<(), FsError> {
            Ok(())
        }
        fn remove_dir(&mut self, _: &str) -> Result<(), FsError> {
            Ok(())
        }
        fn rename(&mut self, _: &str, _: &str) -> Result<(), FsError> {
            Ok(())
        }
        fn copy_file(&mut self, _: &str, _: &str, _: &mut dyn FnMut(u64)) -> Result<u64, FsError> {
            Ok(0)
        }
    }

    fn sfo(tid: &str) -> Vec<u8> {
        // A one-key param.sfo: TITLE_ID as UTF-8.
        let key = b"TITLE_ID\0";
        let value = [tid.as_bytes(), b"\0", &[0u8; 2]].concat();
        let key_table = 20 + 16;
        let data_table = key_table + 12;
        let mut b = b"\0PSF\x01\x01\0\0".to_vec();
        b.extend_from_slice(&(key_table as u32).to_le_bytes());
        b.extend_from_slice(&(data_table as u32).to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        b.extend_from_slice(&0x0204u16.to_le_bytes());
        b.extend_from_slice(&10u32.to_le_bytes());
        b.extend_from_slice(&(value.len() as u32).to_le_bytes());
        b.extend_from_slice(&0u32.to_le_bytes());
        b.extend_from_slice(key);
        b.extend_from_slice(&[0u8; 3]);
        b.extend_from_slice(&value);
        b
    }

    const STAGED: &str = "ux0:data/VitDirStat/staging/7/0";

    #[test]
    fn staging_with_the_package_is_promoted() {
        let mut fs = Paths([format!("{STAGED}/{SFO}")].into());
        assert_eq!(resume(&mut fs, STAGED, Some(&sfo("ABCD00001"))), Resume::Promote);
    }

    #[test]
    fn staging_gone_and_the_app_in_place_is_done() {
        // Review finding: a resumed job re-ran the promoter on a staging
        // folder it had already moved, and reported Failed for an app that
        // was installed.
        let mut fs = Paths([format!("ux0:app/ABCD00001/{SFO}")].into());
        assert_eq!(resume(&mut fs, STAGED, Some(&sfo("ABCD00001"))), Resume::AlreadyInstalled("ABCD00001".into()));
    }

    #[test]
    fn staging_gone_and_no_app_is_lost() {
        let mut fs = Paths(BTreeSet::new());
        assert_eq!(resume(&mut fs, STAGED, Some(&sfo("ABCD00001"))), Resume::Lost);
        let mut fs = Paths([format!("ux0:app/WXYZ00002/{SFO}")].into());
        assert_eq!(resume(&mut fs, STAGED, Some(&sfo("ABCD00001"))), Resume::Lost, "another title doesn't count");
        assert_eq!(resume(&mut fs, STAGED, None), Resume::Lost);
        assert_eq!(resume(&mut fs, STAGED, Some(b"junk")), Resume::Lost);
    }
}
