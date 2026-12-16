/// Formats a distance in km into human-readable `km`, `Mm`, or `AU`.
pub fn format_distance_km(dist_km: f64) -> String {
    const AU_KM: f64 = 149_597_870.7;
    if dist_km >= 1.0e7 {
        format!("{:.3} AU", dist_km / AU_KM)
    } else if dist_km >= 1.0e5 {
        format!("{:.1} Mm", dist_km * 1.0e-3)
    } else {
        format!("{dist_km:.0} km")
    }
}

/// Formats elapsed simulation seconds since `2030-01-01T00:00:00Z` as `YYYY-MM-DD HH:MM:SS UTC`.
pub fn format_sim_utc(sim_time_sec: f64) -> String {
    const EPOCH_2030_DAYS_FROM_1970: i64 = 21_915;

    let total_sec = sim_time_sec.floor() as i64;
    let days_offset = total_sec.div_euclid(86_400);
    let sec_of_day = total_sec.rem_euclid(86_400);

    let (year, month, day) = civil_from_days(EPOCH_2030_DAYS_FROM_1970 + days_offset);
    let hour = sec_of_day / 3_600;
    let minute = (sec_of_day % 3_600) / 60;
    let second = sec_of_day % 60;

    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// Howard Hinnant's pure civil-from-days conversion (days since `1970-01-01`).
fn civil_from_days(days_since_unix_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_unix_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe.cast_signed() + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utc_formatter_handles_epoch_and_leap_day() {
        assert_eq!(format_sim_utc(0.0), "2030-01-01 00:00:00 UTC");
        assert_eq!(
            format_sim_utc(86_400.0 + 3_661.0),
            "2030-01-02 01:01:01 UTC"
        );
        // 2030 (365) + 2031 (365) + Jan 2032 (31) + 28 days = 789 days -> 2032-02-29.
        assert_eq!(format_sim_utc(789.0 * 86_400.0), "2032-02-29 00:00:00 UTC");
    }
}
