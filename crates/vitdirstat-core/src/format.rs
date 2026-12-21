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

/// A day and short month, such as `28 Nov`, for `secs` since the Unix
/// epoch in UTC. 0 means unknown and gives an empty string.
pub fn date(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (_, month, day) = civil(secs);
    format!("{day} {}", MONTHS[month as usize - 1])
}

/// A day, short month and year, such as `28 Nov 2026`. 0 means unknown
/// and gives an empty string.
pub fn full_date(secs: u64) -> String {
    if secs == 0 {
        return String::new();
    }
    let (year, _, _) = civil(secs);
    format!("{} {year}", date(secs))
}

/// Seconds since the Unix epoch for a UTC date and time, by Howard
/// Hinnant's days-from-civil algorithm. Dates before 1970 give 0.
pub fn from_civil(year: i64, month: i64, day: i64, hour: i64, minute: i64, second: i64) -> u64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    (days * 86_400 + hour * 3600 + minute * 60 + second).max(0) as u64
}

/// The date as `2026-11-28`, for file names.
pub fn iso_date(secs: u64) -> String {
    let (year, month, day) = civil(secs);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Year, month and day for `secs` since the Unix epoch, by Howard
/// Hinnant's days-to-civil algorithm.
fn civil(secs: u64) -> (i64, i64, i64) {
    let z = (secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + (month <= 2) as i64, month, day)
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

    #[test]
    fn full_dates_and_back() {
        assert_eq!(full_date(0), "");
        assert_eq!(full_date(1_795_919_393), "29 Nov 2026");
        assert_eq!(from_civil(1970, 1, 1, 0, 0, 0), 0);
        assert_eq!(from_civil(2026, 11, 29, 2, 29, 53), 1_795_919_393);
        assert_eq!(from_civil(2000, 2, 29, 0, 0, 0), 951_782_400);
        assert_eq!(from_civil(1969, 12, 31, 23, 59, 59), 0);
    }

    #[test]
    fn dates_in_utc() {
        assert_eq!(date(0), "");
        assert_eq!(date(1), "1 Jan");
        assert_eq!(date(1_795_919_393), "29 Nov");
        assert_eq!(date(951_782_400), "29 Feb");
        assert_eq!(date(1_767_225_599), "31 Dec");
        assert_eq!(iso_date(1_795_919_393), "2026-11-29");
        assert_eq!(iso_date(951_782_400), "2000-02-29");
        assert_eq!(iso_date(1_767_225_599), "2025-12-31");
    }
}
