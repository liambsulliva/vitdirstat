//! The `param.sfo` viewer's rows: every key and its value, in file order,
//! with numbers in hex the way psdevwiki lists them.

use crate::sfo::{Sfo, SfoError, Value};

pub fn rows(bytes: &[u8]) -> Result<Vec<(String, String)>, SfoError> {
    let sfo = Sfo::parse(bytes)?;
    Ok(sfo
        .entries()
        .map(|(key, value)| {
            let shown = match value {
                Value::Str(s) => s.replace('\n', " "),
                Value::U32(n) => format!("0x{n:08X} ({n})"),
            };
            (key.to_string(), shown)
        })
        .collect())
}
