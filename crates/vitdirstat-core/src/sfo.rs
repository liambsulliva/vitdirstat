//! A `param.sfo` reader. The layout is a 20-byte header, 16-byte index
//! entries, a key table and a data table (psdevwiki, PARAM.SFO).

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Str(String),
    U32(u32),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sfo {
    entries: Vec<(String, Value)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SfoError {
    BadMagic,
    Truncated,
}

const MAGIC: &[u8; 4] = b"\0PSF";
const FMT_UTF8_RAW: u16 = 0x0004;
const FMT_UTF8: u16 = 0x0204;
const FMT_U32: u16 = 0x0404;

impl Sfo {
    pub fn parse(bytes: &[u8]) -> Result<Sfo, SfoError> {
        if bytes.len() < 20 {
            return Err(SfoError::Truncated);
        }
        if &bytes[..4] != MAGIC {
            return Err(SfoError::BadMagic);
        }
        let key_table = u32_at(bytes, 8)? as usize;
        let data_table = u32_at(bytes, 12)? as usize;
        let count = u32_at(bytes, 16)? as usize;
        let mut entries = Vec::with_capacity(count.min(64));
        for i in 0..count {
            let at = 20 + i * 16;
            let key_off = u16_at(bytes, at)? as usize;
            let fmt = u16_at(bytes, at + 2)?;
            let len = u32_at(bytes, at + 4)? as usize;
            let data_off = u32_at(bytes, at + 12)? as usize;
            let key_start = key_table.checked_add(key_off).ok_or(SfoError::Truncated)?;
            let key_bytes = bytes.get(key_start..).ok_or(SfoError::Truncated)?;
            let key_end = key_bytes.iter().position(|&b| b == 0).ok_or(SfoError::Truncated)?;
            let key = String::from_utf8_lossy(&key_bytes[..key_end]).into_owned();
            let start = data_table.checked_add(data_off).ok_or(SfoError::Truncated)?;
            let data = bytes.get(start..start.checked_add(len).ok_or(SfoError::Truncated)?).ok_or(SfoError::Truncated)?;
            let value = match fmt {
                FMT_U32 if len >= 4 => Value::U32(u32::from_le_bytes([data[0], data[1], data[2], data[3]])),
                FMT_UTF8 | FMT_UTF8_RAW => {
                    let end = data.iter().position(|&b| b == 0).unwrap_or(data.len());
                    Value::Str(String::from_utf8_lossy(&data[..end]).into_owned())
                }
                _ => continue,
            };
            entries.push((key, value));
        }
        Ok(Sfo { entries })
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn str(&self, key: &str) -> Option<&str> {
        match self.get(key)? {
            Value::Str(s) => Some(s),
            Value::U32(_) => None,
        }
    }

    pub fn u32(&self, key: &str) -> Option<u32> {
        match self.get(key)? {
            Value::U32(n) => Some(*n),
            Value::Str(_) => None,
        }
    }

    pub fn title_id(&self) -> Option<&str> {
        self.str("TITLE_ID")
    }

    pub fn title(&self) -> Option<&str> {
        self.str("STITLE").or_else(|| self.str("TITLE"))
    }

    pub fn category(&self) -> Option<&str> {
        self.str("CATEGORY")
    }

    pub fn content_id(&self) -> Option<&str> {
        self.str("CONTENT_ID")
    }

    /// The save folder name, which can differ from the title ID.
    pub fn save_dir(&self) -> Option<&str> {
        self.str("INSTALL_DIR_SAVEDATA").filter(|s| !s.is_empty())
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.entries.iter().map(|(k, v)| (k.as_str(), v))
    }
}

fn u16_at(b: &[u8], at: usize) -> Result<u16, SfoError> {
    b.get(at..at + 2).map(|s| u16::from_le_bytes([s[0], s[1]])).ok_or(SfoError::Truncated)
}

fn u32_at(b: &[u8], at: usize) -> Result<u32, SfoError> {
    b.get(at..at + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]])).ok_or(SfoError::Truncated)
}

/// Builds a `param.sfo`, for tests here and in other modules.
#[cfg(test)]
pub(crate) fn build(entries: &[(&str, Value)]) -> Vec<u8> {
    let mut keys = Vec::new();
    let mut data = Vec::new();
    let mut index = Vec::new();
    for (key, value) in entries {
        let key_off = keys.len() as u16;
        keys.extend_from_slice(key.as_bytes());
        keys.push(0);
        let data_off = data.len() as u32;
        let (fmt, bytes) = match value {
            Value::Str(s) => {
                let mut b = s.as_bytes().to_vec();
                b.push(0);
                (FMT_UTF8, b)
            }
            Value::U32(n) => (FMT_U32, n.to_le_bytes().to_vec()),
        };
        let max = bytes.len().next_multiple_of(4) as u32;
        index.extend_from_slice(&key_off.to_le_bytes());
        index.extend_from_slice(&fmt.to_le_bytes());
        index.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
        index.extend_from_slice(&max.to_le_bytes());
        index.extend_from_slice(&data_off.to_le_bytes());
        data.extend_from_slice(&bytes);
        data.resize(data_off as usize + max as usize, 0);
    }
    while keys.len() % 4 != 0 {
        keys.push(0);
    }
    let key_table = 20 + index.len();
    let data_table = key_table + keys.len();
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&0x0101u32.to_le_bytes());
    out.extend_from_slice(&(key_table as u32).to_le_bytes());
    out.extend_from_slice(&(data_table as u32).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&index);
    out.extend_from_slice(&keys);
    out.extend_from_slice(&data);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        build(&[
            ("APP_VER", Value::Str("01.00".into())),
            ("ATTRIBUTE", Value::U32(0x8000)),
            ("CATEGORY", Value::Str("gd".into())),
            ("CONTENT_ID", Value::Str("HB0001-VDST00001_00-0000000000000000".into())),
            ("INSTALL_DIR_SAVEDATA", Value::Str("PCSE00001".into())),
            ("STITLE", Value::Str("VitDirStat".into())),
            ("TITLE", Value::Str("VitDirStat ストレージ".into())),
            ("TITLE_ID", Value::Str("VDST00001".into())),
        ])
    }

    #[test]
    fn reads_strings_and_numbers() {
        let sfo = Sfo::parse(&sample()).unwrap();
        assert_eq!(sfo.title_id(), Some("VDST00001"));
        assert_eq!(sfo.category(), Some("gd"));
        assert_eq!(sfo.title(), Some("VitDirStat"));
        assert_eq!(sfo.str("TITLE"), Some("VitDirStat ストレージ"));
        assert_eq!(sfo.u32("ATTRIBUTE"), Some(0x8000));
        assert_eq!(sfo.save_dir(), Some("PCSE00001"));
        assert_eq!(sfo.content_id().map(|c| c.starts_with("HB0001-")), Some(true));
        assert_eq!(sfo.entries().count(), 8);
    }

    #[test]
    fn rejects_bad_input() {
        assert_eq!(Sfo::parse(b"nope"), Err(SfoError::Truncated));
        assert_eq!(Sfo::parse(&[0u8; 20]), Err(SfoError::BadMagic));
        let mut b = sample();
        b.truncate(b.len() - 30);
        assert_eq!(Sfo::parse(&b), Err(SfoError::Truncated));
        let mut b = sample();
        b[16] = 0xff;
        assert_eq!(Sfo::parse(&b), Err(SfoError::Truncated));
    }
}
