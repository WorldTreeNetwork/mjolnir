//! Rolling validity for the disposable harness relay certificate (C2 normal-trust browser runs).
//!
//! WebTransport `serverCertificateHashes` accepts a self-signed certificate only if its validity
//! period is at most 14 days and it is currently valid. The window is computed from the run's
//! clock in whole UTC days: from yesterday to `VALID_DAYS - 1` days ahead, so the span is
//! `VALID_DAYS` days (< 14) and the certificate is valid at any time on the run date.
//! Pure std (no new dependency); `rustc --test` runs the unit tests standalone.
use std::time::{SystemTime, UNIX_EPOCH};

/// Total validity span in days. Must stay below 14.
pub const VALID_DAYS: i64 = 13;

/// (year, month 1..=12, day 1..=31) for `days` since 1970-01-01 (H. Hinnant's civil_from_days).
pub fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    ((if m <= 2 { y + 1 } else { y }) as i32, m as u8, d as u8)
}

/// The (not_before, not_after) civil dates for a run at `now`.
pub fn window(now: SystemTime) -> ((i32, u8, u8), (i32, u8, u8)) {
    let today = (now.duration_since(UNIX_EPOCH).expect("clock before 1970").as_secs() / 86_400) as i64;
    (civil_from_days(today - 1), civil_from_days(today - 1 + VALID_DAYS))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29)); // leap day
        assert_eq!(civil_from_days(20_789), (2026, 12, 2));
        assert_eq!(civil_from_days(20_819), (2027, 1, 1));
    }

    #[test]
    fn window_is_under_14_days_and_covers_the_run_date() {
        let run = UNIX_EPOCH + Duration::from_secs(20_789 * 86_400 + 10 * 3600); // 2026-12-02T10:00Z
        let (nb, na) = window(run);
        assert_eq!(nb, (2026, 12, 1));
        assert_eq!(na, (2026, 12, 14));
        assert!(VALID_DAYS < 14);
    }

    #[test]
    fn rolls_across_month_and_year_ends() {
        let run = UNIX_EPOCH + Duration::from_secs(20_818 * 86_400); // 2026-12-31
        assert_eq!(window(run), ((2026, 12, 30), (2027, 1, 12)));
    }
}
