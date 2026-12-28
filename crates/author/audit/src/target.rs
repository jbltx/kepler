//! What an audit starts from: a value, an edit, or a moment.

use kepler_protocol::{Path, Revision, Sequence};

const DAY: u64 = 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// A value, as it was at a revision. The newest one if `None`.
    Value { path: Path, at: Option<Revision> },
    /// The edit that made this revision.
    Revision(Revision),
    /// The edit with this entry in the log.
    Entry(Sequence),
    /// The edit that was the newest at this time, in milliseconds since 1970.
    Time(u64),
}

/// Asks for this exact path, with no revision: `path:a.json#/damage@12` is the key `damage@12`.
/// A path can't hold a `:`, so this can't be one.
pub const LITERAL_PATH: &str = "path:";

impl Target {
    /// Reads `effects/burn.json#/damage`, the same with `@12` for revision 12, `r12`, `#40` for
    /// an entry of the log, or a time in UTC such as `2026-12-27T14:17Z`. Text that starts like a
    /// date but is no time is a path if it can be one, such as `2026-level.json#/damage`.
    /// [`LITERAL_PATH`] before a path reads all of it as the path, `@` included.
    ///
    /// # Errors
    /// If it is none of these. The message says how to write them.
    pub fn parse(text: &str) -> Result<Self, String> {
        let digits = |text: &str| {
            let all = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
            all.then(|| text.parse::<u64>().ok()).flatten()
        };
        if let Some(literal) = text.strip_prefix(LITERAL_PATH) {
            return Path::parse(literal)
                .map(|path| Self::Value { path, at: None })
                .map_err(|bad| format!("`{literal}` is no path ({})", bad.reason));
        }
        if let Some(sequence) = text.strip_prefix('#').and_then(digits) {
            return Ok(Self::Entry(Sequence(sequence)));
        }
        if let Some(revision) = text.strip_prefix('r').and_then(digits) {
            return Ok(Self::Revision(Revision(revision)));
        }
        let (path, at) = match text.rsplit_once('@') {
            Some((path, at)) if digits(at).is_some() => (path, digits(at).map(Revision)),
            _ => (text, None),
        };
        let path = Path::parse(path);
        let is_date = text.len() > 4 && text.as_bytes()[4] == b'-' && digits(&text[..4]).is_some();
        if is_date {
            return match (parse_time(text), path) {
                (Some(time), _) => Ok(Self::Time(time)),
                (None, Ok(path)) => Ok(Self::Value { path, at }),
                (None, Err(_)) => Err(format!(
                    "`{text}` is no time. Write one in UTC, such as `2026-12-27T14:17:05Z`"
                )),
            };
        }
        match path {
            Ok(path) => Ok(Self::Value { path, at }),
            Err(bad) => Err(format!(
                "`{text}` is no path ({}), revision such as `r12`, entry such as `#40` or time \
                 such as `2026-12-27T14:17Z`. Write `{LITERAL_PATH}` before a path to read all of it \
                 as the path",
                bad.reason
            )),
        }
    }
}

/// `YYYY-MM-DDTHH:MM`, then `:SS` and `.mmm` if you like, then `Z` if you like. Always UTC.
fn parse_time(text: &str) -> Option<u64> {
    let number = |text: &str, length: usize| {
        let fits = text.len() == length && text.bytes().all(|b| b.is_ascii_digit());
        fits.then(|| text.parse::<u64>().ok()).flatten()
    };
    let text = text.strip_suffix('Z').unwrap_or(text);
    let (date, time) = text.split_once(['T', ' '])?;
    let date: Vec<&str> = date.split('-').collect();
    let [year, month, day] = date[..] else {
        return None;
    };
    let (year, month, day) = (number(year, 4)?, number(month, 2)?, number(day, 2)?);
    let (time, millis) = match time.split_once('.') {
        Some((time, millis)) if (1..=3).contains(&millis.len()) => {
            let padded = format!("{millis:0<3}");
            (time, number(&padded, 3)?)
        }
        Some(_) => return None,
        None => (time, 0),
    };
    let time: Vec<&str> = time.split(':').collect();
    let (hour, minute, second) = match time[..] {
        [hour, minute] => (number(hour, 2)?, number(minute, 2)?, 0),
        [hour, minute, second] => (number(hour, 2)?, number(minute, 2)?, number(second, 2)?),
        _ => return None,
    };
    let fits = year >= 1970
        && (1..=12).contains(&month)
        && (1..=days_in(year, month)).contains(&day)
        && hour < 24
        && minute < 60
        && second < 60;
    fits.then(|| {
        let seconds = ((days_from_civil(year, month, day) * 24 + hour) * 60 + minute) * 60 + second;
        seconds * 1000 + millis
    })
}

fn is_leap(year: u64) -> bool {
    year.is_multiple_of(4) && !year.is_multiple_of(100) || year.is_multiple_of(400)
}

fn days_in(year: u64, month: u64) -> u64 {
    match month {
        2 if is_leap(year) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01, for a date from then on.
fn days_from_civil(year: u64, month: u64, day: u64) -> u64 {
    let year = if month <= 2 { year - 1 } else { year };
    let (era, of_era) = (year / 400, year % 400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = of_era * 365 + of_era / 4 - of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// A time of the log for people, in UTC, such as `2026-12-27 14:17:05`.
#[must_use]
pub fn format_time(millis: u64) -> String {
    let (days, rest) = (millis / DAY, millis % DAY / 1000);
    // The other way round from `days_from_civil`.
    let shifted = days + 719_468;
    let (era, day_of_era) = (shifted / 146_097, shifted % 146_097);
    let of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * of_era + of_era / 4 - of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = era * 400 + of_era + u64::from(month <= 2);
    let (hour, minute, second) = (rest / 3600, rest / 60 % 60, rest % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(text: &str) -> Path {
        Path::parse(text).unwrap()
    }

    #[test]
    fn each_kind_of_target_is_read() {
        let parse = |text| Target::parse(text).unwrap();
        let damage = "effects/burn.json#/damage";
        assert_eq!(
            parse(damage),
            Target::Value {
                path: path(damage),
                at: None
            }
        );
        assert_eq!(
            parse("effects/burn.json#/damage@12"),
            Target::Value {
                path: path(damage),
                at: Some(Revision(12))
            }
        );
        // A key may hold an `@`.
        assert_eq!(
            parse("a.json#/x@y"),
            Target::Value {
                path: path("a.json#/x@y"),
                at: None
            }
        );
        assert_eq!(parse("r12"), Target::Revision(Revision(12)));
        assert_eq!(parse("#40"), Target::Entry(Sequence(40)));
        assert_eq!(parse("1970-01-01T00:00"), Target::Time(0));
        assert_eq!(parse("1970-01-02 00:00:01.5Z"), Target::Time(DAY + 1500));
        assert_eq!(
            parse("2026-12-27T14:17:05.123Z"),
            Target::Time(1_798_381_025_123)
        );
    }

    #[test]
    fn what_is_none_of_them_says_how_to_write_them() {
        let wrong = |text| Target::parse(text).unwrap_err();
        for time in [
            "2026-13-01T00:00",
            "2026-02-29T00:00",
            "2026-01-01T24:00",
            "2026-01-01T00:60",
            "2026-01-01T00:00:60",
            "2026-01-01T00:00:00:00",
            "2026-01-01T00:00.1234",
            "2026-1-01T00:00",
            "1969-12-31T23:59",
            "2026-01-01-01T00:00",
        ] {
            assert!(wrong(time).contains("no time"), "{time}");
        }
        assert!(wrong("../x.json").contains("no path"));
        assert!(wrong("a.json#x").contains("no path"));
        assert!(wrong("#x").contains("no path"));
    }

    #[test]
    fn what_starts_like_a_date_but_is_a_path_is_a_path() {
        let parse = |text| Target::parse(text).unwrap();
        for (text, at) in [
            ("2026-level.json#/damage", None),
            ("2026-level.json#/damage@3", Some(Revision(3))),
            ("2026-01-01", None),
            ("2026-01-01T00", None),
        ] {
            let path = path(text.split('@').next().unwrap());
            assert_eq!(parse(text), Target::Value { path, at }, "{text}");
        }
    }

    #[test]
    fn a_literal_path_keeps_its_at() {
        let parse = |text| Target::parse(text).unwrap();
        let value = |text| Target::Value {
            path: path(text),
            at: None,
        };
        let key = "effects/burn.json#/damage@12";
        let literal = format!("{LITERAL_PATH}{key}");
        assert_eq!(parse(&literal), value(key));
        // Also what would read as a revision, an entry or a time.
        assert_eq!(parse("path:r12"), value("r12"));
        assert_eq!(parse("path:2026-01-01"), value("2026-01-01"));
        assert!(
            Target::parse("path:2026-01-01T00:00")
                .unwrap_err()
                .contains("no path")
        );
        assert!(
            Target::parse("path:a.json#x")
                .unwrap_err()
                .contains("no path")
        );
        assert!(
            Target::parse("a.json#x")
                .unwrap_err()
                .contains(LITERAL_PATH)
        );
    }

    #[test]
    fn leap_years() {
        assert!(Target::parse("2024-02-29T00:00").is_ok());
        assert!(Target::parse("2000-02-29T00:00").is_ok());
        assert!(Target::parse("2100-02-29T00:00").is_err());
        assert!(Target::parse("2026-04-31T00:00").is_err());
        assert!(Target::parse("2026-12-31T00:00").is_ok());
    }

    #[test]
    fn a_time_reads_back() {
        for text in [
            "1970-01-01 00:00:00",
            "2000-02-29 23:59:59",
            "2026-12-27 14:17:05",
            "2100-03-01 12:00:00",
        ] {
            let Ok(Target::Time(millis)) = Target::parse(text) else {
                panic!("{text}")
            };
            assert_eq!(format_time(millis), text);
            assert_eq!(format_time(millis + 999), text);
        }
    }
}
