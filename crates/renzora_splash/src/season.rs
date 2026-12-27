//! Which seasonal look the backdrop wears today.
//!
//! A season is only a number to `waves.wesl`, which recolours the sky and the
//! ribbons for it and draws its decoration (snow, lanterns, fireworks). It is
//! picked once, when a backdrop is built, so the look never changes under
//! someone who has the launcher open at midnight.

use renzora_project_api::SplashSeason;

/// A calendar date: year, month (1 to 12), day (1 to 31).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Date(i32, u32, u32);

/// The number `waves.wesl` knows the season by (its `SEASON_*` constants), 0
/// for the everyday look.
pub(crate) fn shader_index(choice: SplashSeason) -> f32 {
    let season = match choice {
        SplashSeason::Auto => on(today()),
        chosen => chosen,
    };
    match season {
        SplashSeason::Auto | SplashSeason::Off => 0.0,
        SplashSeason::NewYear => 1.0,
        SplashSeason::Valentines => 2.0,
        SplashSeason::Easter => 3.0,
        SplashSeason::Halloween => 4.0,
        SplashSeason::Christmas => 5.0,
    }
}

/// The season `date` falls in, `Off` for the rest of the year.
fn on(date: Date) -> SplashSeason {
    let Date(year, month, day) = date;
    match (month, day) {
        (12, 31) | (1, 1..=2) => return SplashSeason::NewYear,
        (2, 8..=14) => return SplashSeason::Valentines,
        (10, 15..=31) => return SplashSeason::Halloween,
        (12, _) => return SplashSeason::Christmas,
        _ => {}
    }
    // Palm Sunday to Easter Monday.
    let Date(_, em, ed) = easter(year);
    let from_easter = days_from_epoch(date) - days_from_epoch(Date(year, em, ed));
    if (-7..=1).contains(&from_easter) {
        SplashSeason::Easter
    } else {
        SplashSeason::Off
    }
}

/// Easter Sunday, by the anonymous Gregorian algorithm.
fn easter(year: i32) -> Date {
    let a = year % 19;
    let (b, c) = (year / 100, year % 100);
    let (d, e) = (b / 4, b % 4);
    let g = (b - (b + 8) / 25 + 1) / 3;
    let h = (19 * a + b - d - g + 15) % 30;
    let (i, k) = (c / 4, c % 4);
    let l = (32 + 2 * e + 2 * i - h - k) % 7;
    let m = (a + 11 * h + 22 * l) / 451;
    let n = h + l - 7 * m + 114;
    Date(year, (n / 31) as u32, (n % 31 + 1) as u32)
}

/// Days since 1970-01-01. The year is counted from March so the leap day is
/// its last and needs no special case.
fn days_from_epoch(Date(year, month, day): Date) -> i64 {
    let y = i64::from(if month <= 2 { year - 1 } else { year });
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * ((i64::from(month) + 9) % 12) + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The inverse of [`days_from_epoch`].
#[cfg(any(test, not(target_arch = "wasm32")))]
fn date_from_days(days: i64) -> Date {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    Date(year as i32, month as u32, day as u32)
}

/// Today in UTC. The standard library has no local time, and a season that
/// starts a few hours early or late is not worth a date crate.
#[cfg(not(target_arch = "wasm32"))]
fn today() -> Date {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    date_from_days((secs / 86_400) as i64)
}

/// Today where the user is. `SystemTime::now` panics in the browser, so this
/// asks the browser, which does know the local date.
#[cfg(target_arch = "wasm32")]
fn today() -> Date {
    let now = js_sys::Date::new_0();
    Date(now.get_full_year() as i32, now.get_month() + 1, now.get_date())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easter_is_on_the_right_sunday() {
        for date in [Date(2000, 4, 23), Date(2008, 3, 23), Date(2024, 3, 31), Date(2027, 3, 28), Date(2038, 4, 25)] {
            assert_eq!(easter(date.0), date);
        }
    }

    #[test]
    fn days_and_dates_convert_both_ways() {
        assert_eq!(date_from_days(0), Date(1970, 1, 1));
        assert_eq!(days_from_epoch(Date(2024, 2, 29)), 19_782);
        let mut last = date_from_days(-1);
        for days in 0..60_000 {
            let date = date_from_days(days);
            assert!(date > last);
            assert_eq!(days_from_epoch(date), days);
            last = date;
        }
    }

    #[test]
    fn each_season_starts_and_ends_on_its_days() {
        use SplashSeason::*;
        for (date, want) in [
            (Date(2026, 12, 30), Christmas),
            (Date(2026, 12, 1), Christmas),
            (Date(2026, 11, 30), Off),
            (Date(2026, 12, 31), NewYear),
            (Date(2027, 1, 2), NewYear),
            (Date(2027, 1, 3), Off),
            (Date(2027, 2, 14), Valentines),
            (Date(2027, 2, 15), Off),
            (Date(2027, 3, 20), Off),
            (Date(2027, 3, 21), Easter),
            (Date(2027, 3, 29), Easter),
            (Date(2027, 3, 30), Off),
            (Date(2027, 10, 14), Off),
            (Date(2027, 10, 31), Halloween),
            (Date(2027, 11, 1), Off),
        ] {
            assert_eq!(on(date), want, "{date:?}");
        }
    }
}
