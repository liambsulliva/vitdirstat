//! Human-readable sizes. Units are powers of 1024 with the short labels
//! the Vita's own settings screens use, so "2.41 GB" here matches what the
//! system reports for the same file.

const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];

/// Three significant figures: `512 B`, `9.80 KB`, `18.3 GB`, `412 MB`.
pub fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    // Promote before rounding, so 1023.9 KB prints as 1.00 MB, not 1024 KB.
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = if value < 9.995 {
        2
    } else if value < 99.95 {
        1
    } else {
        0
    };
    format!("{value:.digits$} {}", UNITS[unit])
}

/// A share of a total with one decimal, such as `9.8%`.
pub fn percent(part: u64, total: u64) -> String {
    if total == 0 {
        return "0%".into();
    }
    let p = part as f64 * 100.0 / total as f64;
    if p > 0.0 && p < 0.1 {
        return "<0.1%".into();
    }
    format!("{p:.1}%")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_like_the_spec() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(1024), "1.00 KB");
        assert_eq!(size(2_587_717_222), "2.41 GB");
        assert_eq!(size(19_649_727_693), "18.3 GB");
        assert_eq!(size(412 * 1024 * 1024), "412 MB");
    }

    #[test]
    fn sizes_promote_instead_of_printing_four_digits() {
        assert_eq!(size(1023 * 1024 + 1000), "1.00 MB");
        assert_eq!(size(999 * 1024), "999 KB");
    }

    #[test]
    fn sizes_past_4_gib() {
        assert_eq!(size(5 << 30), "5.00 GB");
        assert_eq!(size(u64::MAX), "16384 PB");
    }

    #[test]
    fn percents() {
        assert_eq!(percent(98, 1000), "9.8%");
        assert_eq!(percent(0, 0), "0%");
        assert_eq!(percent(1, 100_000), "<0.1%");
        assert_eq!(percent(1, 1), "100.0%");
    }
}
