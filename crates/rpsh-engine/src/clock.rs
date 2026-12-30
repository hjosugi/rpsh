//! The clock in the local time zone, read from the TZif database as .NET
//! reads it: the file `TZ` names, or `/etc/localtime`, or else UTC.

use std::sync::OnceLock;

const DAY: i64 = 86_400;

/// A rule of a POSIX `TZ` string for one end of daylight saving time.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Day {
    /// `Mm.w.d`: weekday `d` of week `w` of month `m`; week 5 is the last.
    Month(i64, i64, i64),
    /// `Jn`: day 1 to 365, never counting 29 February.
    Julian(i64),
    /// `n`: day 0 to 365.
    Ordinal(i64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Daylight {
    offset: i64,
    start: (Day, i64),
    end: (Day, i64),
}

/// The footer that gives the offsets after the last listed transition.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rule {
    offset: i64,
    daylight: Option<Daylight>,
}

#[derive(Debug, Default)]
struct Zone {
    transitions: Vec<(i64, i64)>,
    first: i64,
    rule: Option<Rule>,
}

fn is_leap(year: i64) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

/// Days from 1970-01-01 to the given date.
pub(super) fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_prime = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month_prime + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The year, month and day `days` after 1970-01-01.
pub(super) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = if month_prime < 10 {
        month_prime + 3
    } else {
        month_prime - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

impl Day {
    /// Days from 1970-01-01 to this day of `year`.
    fn in_year(self, year: i64) -> i64 {
        match self {
            Self::Julian(day) => {
                days_from_civil(year, 1, 1) + day - 1 + i64::from(is_leap(year) && day > 59)
            }
            Self::Ordinal(day) => days_from_civil(year, 1, 1) + day,
            Self::Month(month, week, weekday) => {
                let first = days_from_civil(year, month, 1);
                let next = if month == 12 {
                    days_from_civil(year + 1, 1, 1)
                } else {
                    days_from_civil(year, month + 1, 1)
                };
                // 1970-01-01 was a Thursday.
                let offset = (weekday - (first + 4)).rem_euclid(7);
                let mut day = first + offset + (week - 1) * 7;
                while day >= next {
                    day -= 7;
                }
                day
            }
        }
    }
}

impl Rule {
    fn offset_at(&self, utc: i64) -> i64 {
        let Some(daylight) = self.daylight else {
            return self.offset;
        };
        let (year, ..) = civil_from_days((utc + self.offset).div_euclid(DAY));
        let start = daylight.start.0.in_year(year) * DAY + daylight.start.1 - self.offset;
        let end = daylight.end.0.in_year(year) * DAY + daylight.end.1 - daylight.offset;
        let inside = if start <= end {
            (start..end).contains(&utc)
        } else {
            utc >= start || utc < end
        };
        if inside { daylight.offset } else { self.offset }
    }
}

/// Reads a `TZ` string such as `EST5EDT,M3.2.0,M11.1.0`.
fn parse_rule(text: &str) -> Option<Rule> {
    fn name(text: &str) -> Option<&str> {
        if let Some(rest) = text.strip_prefix('<') {
            return rest.split_once('>').map(|(_, rest)| rest);
        }
        let end = text
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(text.len());
        (end >= 3).then(|| &text[end..])
    }
    // `[+-]hh[:mm[:ss]]`, in seconds.
    fn clock(text: &str) -> Option<(i64, &str)> {
        let (sign, mut text) = match text.as_bytes().first()? {
            b'-' => (-1, &text[1..]),
            b'+' => (1, &text[1..]),
            _ => (1, text),
        };
        let mut total = 0;
        for (index, scale) in [3600, 60, 1].into_iter().enumerate() {
            if index > 0 {
                let Some(rest) = text.strip_prefix(':') else {
                    break;
                };
                text = rest;
            }
            let end = text
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(text.len());
            total += text[..end].parse::<i64>().ok()? * scale;
            text = &text[end..];
        }
        Some((sign * total, text))
    }
    fn number(text: &str) -> Option<(i64, &str)> {
        let end = text
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(text.len());
        Some((text[..end].parse().ok()?, &text[end..]))
    }
    fn change(text: &str) -> Option<((Day, i64), &str)> {
        let (day, mut text) = if let Some(rest) = text.strip_prefix('M') {
            let (month, rest) = number(rest)?;
            let (week, rest) = number(rest.strip_prefix('.')?)?;
            let (weekday, rest) = number(rest.strip_prefix('.')?)?;
            if !(1..=12).contains(&month) || !(1..=5).contains(&week) || weekday > 6 {
                return None;
            }
            (Day::Month(month, week, weekday), rest)
        } else if let Some(rest) = text.strip_prefix('J') {
            let (day, rest) = number(rest)?;
            (Day::Julian(day), rest)
        } else {
            let (day, rest) = number(text)?;
            (Day::Ordinal(day), rest)
        };
        let mut time = 2 * 3600;
        if let Some(rest) = text.strip_prefix('/') {
            (time, text) = clock(rest)?;
        }
        Some(((day, time), text))
    }

    // POSIX offsets are positive west of Greenwich.
    let (west, rest) = clock(name(text)?)?;
    let offset = -west;
    if rest.is_empty() {
        return Some(Rule {
            offset,
            daylight: None,
        });
    }
    let mut rest = name(rest)?;
    let mut daylight_offset = offset + 3600;
    if !rest.starts_with(',') {
        let (west, after) = clock(rest)?;
        daylight_offset = -west;
        rest = after;
    }
    let (start, rest) = change(rest.strip_prefix(',')?)?;
    let (end, rest) = change(rest.strip_prefix(',')?)?;
    rest.is_empty().then_some(Rule {
        offset,
        daylight: Some(Daylight {
            offset: daylight_offset,
            start,
            end,
        }),
    })
}

fn big_endian(bytes: &[u8]) -> i64 {
    let mut value = if bytes.first().is_some_and(|byte| byte & 0x80 != 0) {
        -1
    } else {
        0
    };
    for byte in bytes {
        value = (value << 8) | i64::from(*byte);
    }
    value
}

/// Reads a TZif file (RFC 8536).
fn parse_zone(data: &[u8]) -> Option<Zone> {
    // The six counts of a header.
    fn counts(data: &[u8]) -> Option<[usize; 6]> {
        if data.get(..4)? != b"TZif" {
            return None;
        }
        let mut counts = [0; 6];
        for (index, count) in counts.iter_mut().enumerate() {
            let at = 20 + index * 4;
            *count = usize::try_from(big_endian(data.get(at..at + 4)?)).ok()?;
        }
        Some(counts)
    }
    let size = |[utc, standard, leap, times, types, names]: [usize; 6], width: usize| {
        times * (width + 1) + types * 6 + names + leap * (width + 4) + standard + utc
    };
    let mut body = data;
    let mut width = 4;
    if *data.get(4)? >= b'2' {
        body = data.get(44 + size(counts(data)?, 4)..)?;
        width = 8;
    }
    let header = counts(body)?;
    let [_, _, _, times, types, _] = header;
    let times_at = body.get(44..44 + times * width)?;
    let indexes = body.get(44 + times * width..44 + times * (width + 1))?;
    let records = body.get(44 + times * (width + 1)..44 + times * (width + 1) + types * 6)?;
    let offset = |index: usize| records.get(index * 6..index * 6 + 4).map(big_endian);
    let transitions = times_at
        .chunks_exact(width)
        .zip(indexes)
        .map(|(time, index)| Some((big_endian(time), offset(usize::from(*index))?)))
        .collect::<Option<Vec<_>>>()?;
    let rule = (width == 8)
        .then(|| body.get(44 + size(header, 8)..))
        .flatten()
        .and_then(|footer| std::str::from_utf8(footer).ok())
        .and_then(|footer| parse_rule(footer.trim_matches('\n')));
    Some(Zone {
        transitions,
        first: offset(0)?,
        rule,
    })
}

impl Zone {
    fn offset_at(&self, utc: i64) -> i64 {
        let after = self.transitions.partition_point(|(at, _)| *at <= utc);
        match (after, self.rule) {
            (0, Some(rule)) if self.transitions.is_empty() => rule.offset_at(utc),
            (0, _) => self.first,
            (after, Some(rule)) if after == self.transitions.len() => rule.offset_at(utc),
            (after, _) => self.transitions[after - 1].1,
        }
    }
}

fn load() -> Zone {
    let path = match std::env::var("TZ") {
        Ok(name) => {
            let name = name.strip_prefix(':').unwrap_or(&name);
            if name.starts_with('/') {
                name.to_owned()
            } else {
                let base =
                    std::env::var("TZDIR").unwrap_or_else(|_| "/usr/share/zoneinfo".to_owned());
                format!("{base}/{name}")
            }
        }
        Err(_) => "/etc/localtime".to_owned(),
    };
    std::fs::read(path)
        .ok()
        .and_then(|data| parse_zone(&data))
        .unwrap_or_default()
}

/// Seconds to add to UTC at the instant `utc` seconds after 1970.
pub(super) fn offset_at(utc: i64) -> i64 {
    static ZONE: OnceLock<Zone> = OnceLock::new();
    ZONE.get_or_init(load).offset_at(utc)
}

/// Whole seconds and nanoseconds from 1970 to `time`.
pub(super) fn since_epoch(time: std::time::SystemTime) -> (i64, u32) {
    match time.duration_since(std::time::UNIX_EPOCH) {
        Ok(after) => (after.as_secs() as i64, after.subsec_nanos()),
        Err(before) => {
            let before = before.duration();
            let nanos = before.subsec_nanos();
            let seconds = -(before.as_secs() as i64) - i64::from(nanos > 0);
            (seconds, (1_000_000_000 - nanos) % 1_000_000_000)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_follow_daylight_saving_time() {
        let eastern = parse_rule("EST5EDT,M3.2.0,M11.1.0").unwrap();
        // 2024-03-10 06:59:59 and 07:00:00 UTC.
        assert_eq!(eastern.offset_at(1_710_053_999), -18_000);
        assert_eq!(eastern.offset_at(1_710_054_000), -14_400);
        // 2024-11-03 05:59:59 and 06:00:00 UTC.
        assert_eq!(eastern.offset_at(1_730_613_599), -14_400);
        assert_eq!(eastern.offset_at(1_730_613_600), -18_000);
        assert_eq!(parse_rule("JST-9").unwrap().offset_at(0), 32_400);
        assert_eq!(parse_rule("<+0330>-3:30").unwrap().offset_at(0), 12_600);
        // Southern hemisphere: summer spans the new year.
        let sydney = parse_rule("AEST-10AEDT,M10.1.0,M4.1.0/3").unwrap();
        assert_eq!(sydney.offset_at(1_704_067_200), 39_600);
        assert_eq!(sydney.offset_at(1_719_792_000), 36_000);
    }
}
