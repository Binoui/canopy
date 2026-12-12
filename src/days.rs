use std::time::{SystemTime, UNIX_EPOCH};

const MAX_OFFSET_SECONDS: i32 = 64_800;

const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const FULL_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub trait Zone {
    fn offset_seconds(&self, utc_ms: i64) -> i32;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Transitions {
    before: i32,
    changes: Vec<(i64, i32)>,
}

impl Transitions {
    pub const UTC: Self = Self {
        before: 0,
        changes: Vec::new(),
    };

    pub const fn fixed(offset_seconds: i32) -> Self {
        Self {
            before: offset_seconds,
            changes: Vec::new(),
        }
    }

    pub fn new(before: i32, changes: Vec<(i64, i32)>) -> Option<Self> {
        if !valid_offset(before) {
            return None;
        }
        let mut prev: Option<i64> = None;
        for &(at_ms, offset) in &changes {
            if !valid_offset(offset) {
                return None;
            }
            if prev.is_some_and(|p| at_ms <= p) {
                return None;
            }
            prev = Some(at_ms);
        }
        Some(Self { before, changes })
    }
}

fn valid_offset(offset_seconds: i32) -> bool {
    (-MAX_OFFSET_SECONDS..=MAX_OFFSET_SECONDS).contains(&offset_seconds)
}

impl Zone for Transitions {
    fn offset_seconds(&self, utc_ms: i64) -> i32 {
        let idx = self.changes.partition_point(|&(at, _)| at <= utc_ms);
        if idx == 0 {
            self.before
        } else {
            self.changes[idx - 1].1
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Civil {
    ordinal: i64,
    year: i32,
    month: u8,
    day: u8,
    weekday: u8,
    hour: u8,
    minute: u8,
}

impl Civil {
    pub fn at(utc_ms: i64, zone: &dyn Zone) -> Self {
        let local_s = utc_ms
            .div_euclid(1000)
            .saturating_add(i64::from(zone.offset_seconds(utc_ms)));
        let ordinal = local_s.div_euclid(86_400);
        let secs_in_day = local_s.rem_euclid(86_400);
        let hour = (secs_in_day / 3600) as u8;
        let minute = ((secs_in_day % 3600) / 60) as u8;
        let (year, month, day) = civil_from_days(ordinal);
        Self {
            ordinal,
            year,
            month,
            day,
            weekday: weekday_from_ordinal(ordinal),
            hour,
            minute,
        }
    }

    pub fn from_parts(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> Option<Self> {
        if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour >= 24 || minute >= 60 {
            return None;
        }
        let ordinal = days_from_civil(year, month, day);
        if civil_from_days(ordinal) != (year, month, day) {
            return None;
        }
        Some(Self {
            ordinal,
            year,
            month,
            day,
            weekday: weekday_from_ordinal(ordinal),
            hour,
            minute,
        })
    }

    pub fn date(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    pub fn clock(&self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    pub fn label(&self, today: &Self) -> String {
        if self.ordinal >= today.ordinal {
            return "Today".into();
        }
        if self.ordinal == today.ordinal - 1 {
            return "Yesterday".into();
        }
        format!(
            "{} {}",
            WEEKDAYS[(self.weekday - 1) as usize],
            self.short_date(today)
        )
    }

    pub fn short_date(&self, today: &Self) -> String {
        let month = MONTHS[(self.month - 1) as usize];
        if self.year == today.year {
            format!("{} {month}", self.day)
        } else {
            format!("{} {month} {}", self.day, self.year)
        }
    }

    pub fn bucket(&self, today: &Self) -> (String, String) {
        let monday = today.ordinal - i64::from(today.weekday - 1);
        let (key, label) = if self.ordinal >= today.ordinal {
            ("today", "Today")
        } else if self.ordinal == today.ordinal - 1 {
            ("yesterday", "Yesterday")
        } else if self.ordinal >= monday {
            ("week", "Earlier this week")
        } else if self.ordinal >= monday - 7 {
            ("last-week", "Last week")
        } else {
            return (
                format!("month-{:04}-{:02}", self.year, self.month),
                format!(
                    "{}{}",
                    FULL_MONTHS[(self.month - 1) as usize],
                    if self.year == today.year {
                        String::new()
                    } else {
                        format!(" {}", self.year)
                    }
                ),
            );
        };
        (key.into(), label.into())
    }

    pub fn timeline(&self, today: &Self) -> (String, String) {
        let (bucket, heading) = self.bucket(today);
        let when = match bucket.as_str() {
            "today" | "yesterday" => self.clock(),
            _ => self.short_date(today),
        };
        (heading, when)
    }

    pub fn when(&self, today: &Self) -> String {
        let label = self.label(today);
        format!(
            "{} at {}",
            if matches!(label.as_str(), "Today" | "Yesterday") {
                label.to_lowercase()
            } else {
                label
            },
            self.clock()
        )
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

const DAYS_0000_03_01_TO_1970_01_01: i64 = 719_468;
const DAYS_PER_400_YEARS: i64 = 146_097;
const DAYS_PER_100_YEARS: i64 = 36_524;
const DAYS_PER_4_YEARS: i64 = 1_460;
const DAYS_PER_5_MONTHS: i64 = 153;
const UNIX_EPOCH_THURSDAY_OFFSET: i64 = 3;

fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (DAYS_PER_5_MONTHS * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * DAYS_PER_400_YEARS + doe - DAYS_0000_03_01_TO_1970_01_01
}

fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + DAYS_0000_03_01_TO_1970_01_01;
    let era = z.div_euclid(DAYS_PER_400_YEARS);
    let doe = z.rem_euclid(DAYS_PER_400_YEARS);
    let yoe = (doe - doe / DAYS_PER_4_YEARS + doe / DAYS_PER_100_YEARS
        - doe / (DAYS_PER_400_YEARS - 1))
        / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / DAYS_PER_5_MONTHS;
    let d = doy - (DAYS_PER_5_MONTHS * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + i64::from(m <= 2);
    (year as i32, m as u8, d as u8)
}

fn weekday_from_ordinal(ordinal: i64) -> u8 {
    ((ordinal + UNIX_EPOCH_THURSDAY_OFFSET).rem_euclid(7) + 1) as u8
}

pub(crate) fn ago(timestamp_ms: i64, now: i64) -> String {
    let minutes = now.saturating_sub(timestamp_ms).max(0) / 60_000;
    match minutes {
        0 => "just now".into(),
        1..=59 => format!("{minutes} min ago"),
        60..=1439 => format!("{} h ago", (minutes + 30) / 60),
        _ => match (minutes + 720) / 1440 {
            1 => "yesterday".into(),
            days => format!("{days} days ago"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utc_ms(year: i32, month: u8, day: u8, hour: u8, minute: u8) -> i64 {
        let days = days_from_civil(year, month, day);
        (days * 86_400 + i64::from(hour) * 3600 + i64::from(minute) * 60) * 1000
    }

    fn europe_paris_2026() -> Transitions {
        Transitions::new(
            3600,
            vec![
                (utc_ms(2026, 3, 29, 1, 0), 7200),
                (utc_ms(2026, 10, 25, 1, 0), 3600),
            ],
        )
        .unwrap()
    }

    #[test]
    fn civil_round_trips_epoch_and_leap_days() {
        for (y, m, d, expected_wd) in [
            (1969, 12, 31, 3),
            (1970, 1, 1, 4),
            (2000, 2, 29, 2),
            (2000, 3, 1, 3),
            (2024, 2, 29, 4),
            (2026, 11, 2, 1),
        ] {
            let ordinal = days_from_civil(y, m, d);
            assert_eq!(civil_from_days(ordinal), (y, m, d));
            assert_eq!(weekday_from_ordinal(ordinal), expected_wd);
            let c = Civil::from_parts(y, m, d, 0, 0).unwrap();
            assert_eq!(c.date(), format!("{y:04}-{m:02}-{d:02}"));
        }
        assert!(Civil::from_parts(2026, 2, 29, 12, 0).is_none());
        assert!(Civil::from_parts(2026, 4, 31, 12, 0).is_none());
        assert!(Civil::from_parts(2026, 13, 1, 12, 0).is_none());
        assert!(Civil::from_parts(2026, 1, 1, 24, 0).is_none());
        assert!(Civil::from_parts(2026, 1, 1, 0, 60).is_none());
    }

    #[test]
    fn local_day_labels_cross_year_and_dst_without_duration_arithmetic() {
        let paris = europe_paris_2026();
        let today = Civil::at(utc_ms(2026, 1, 1, 0, 0), &paris);
        assert_eq!(today.date(), "2026-01-01");
        assert_eq!(today.clock(), "01:00");
        assert_eq!(
            Civil::at(utc_ms(2025, 12, 31, 22, 30), &paris).label(&today),
            "Yesterday"
        );
        assert_eq!(
            Civil::at(utc_ms(2025, 12, 30, 22, 30), &paris).label(&today),
            "Tue 30 Dec 2025"
        );
        let spring_before = Civil::at(utc_ms(2026, 3, 28, 23, 30), &paris);
        let spring_after = Civil::at(utc_ms(2026, 3, 29, 22, 15), &paris);
        assert_eq!(spring_before.date(), "2026-03-29");
        assert_eq!(spring_after.date(), "2026-03-30");
        assert_eq!(spring_before.label(&spring_after), "Yesterday");
        assert_eq!(today.label(&today), "Today");
        assert_eq!(
            Civil::at(utc_ms(2026, 11, 16, 8, 5), &Transitions::UTC)
                .when(&Civil::at(utc_ms(2026, 11, 18, 10, 0), &Transitions::UTC)),
            "Mon 16 Nov at 08:05"
        );
        assert_eq!(today.when(&today), "today at 01:00");
        assert_eq!(
            Civil::at(utc_ms(2025, 12, 31, 22, 30), &paris).when(&today),
            "yesterday at 23:30"
        );
    }

    #[test]
    fn june_timestamp_read_in_december_keeps_summer_offset() {
        let paris = europe_paris_2026();
        let june = Civil::at(utc_ms(2026, 6, 15, 22, 30), &paris);
        let december = Civil::at(utc_ms(2026, 12, 1, 12, 0), &paris);
        assert_eq!(june.date(), "2026-06-16");
        assert_eq!(june.clock(), "00:30");
        assert_eq!(june.when(&december), "Tue 16 Jun at 00:30");
        assert_eq!(june.timeline(&december), ("June".into(), "16 Jun".into()));
    }

    #[test]
    fn monday_month_end_and_clock_changes_partition_days() {
        let paris = europe_paris_2026();
        let monday = Civil::at(utc_ms(2026, 11, 1, 23, 5), &paris);
        assert_eq!(monday.date(), "2026-11-02");
        assert_eq!(
            Civil::at(utc_ms(2026, 11, 1, 22, 55), &paris)
                .bucket(&monday)
                .1,
            "Yesterday"
        );
        assert_eq!(
            Civil::at(utc_ms(2026, 10, 31, 11, 0), &paris)
                .bucket(&monday)
                .1,
            "Last week"
        );
        assert_eq!(
            Civil::at(utc_ms(2026, 10, 25, 0, 30), &paris)
                .bucket(&monday)
                .1,
            "October"
        );
        let wed = Civil::at(utc_ms(2026, 11, 4, 7, 0), &paris);
        assert_eq!(monday.bucket(&wed).1, "Earlier this week");
        assert_eq!(
            Civil::at(utc_ms(2026, 11, 3, 7, 0), &paris).bucket(&wed).1,
            "Yesterday"
        );
        let spring = Civil::at(utc_ms(2026, 3, 29, 22, 5), &paris);
        assert_eq!(
            Civil::at(utc_ms(2026, 3, 28, 23, 10), &paris)
                .bucket(&spring)
                .1,
            "Yesterday"
        );
        assert_eq!(
            Civil::at(utc_ms(2025, 11, 18, 8, 5), &Transitions::UTC)
                .bucket(&wed)
                .1,
            "November 2025"
        );
        assert_eq!(
            Civil::at(utc_ms(2026, 11, 4, 6, 30), &paris).timeline(&wed),
            ("Today".into(), "07:30".into())
        );
        assert_eq!(
            Civil::at(utc_ms(2026, 11, 3, 7, 0), &paris).timeline(&wed),
            ("Yesterday".into(), "08:00".into())
        );
        assert_eq!(
            monday.timeline(&wed),
            ("Earlier this week".into(), "2 Nov".into())
        );
    }

    #[test]
    fn transitions_rejects_unsorted_duplicate_or_out_of_range_inputs() {
        assert!(Transitions::new(MAX_OFFSET_SECONDS + 1, vec![]).is_none());
        assert!(Transitions::new(-MAX_OFFSET_SECONDS - 1, vec![]).is_none());
        assert!(Transitions::new(0, vec![(1000, MAX_OFFSET_SECONDS + 1)]).is_none());
        assert!(Transitions::new(0, vec![(1000, -MAX_OFFSET_SECONDS - 1)]).is_none());
        assert!(Transitions::new(0, vec![(2000, 3600), (1000, 7200)]).is_none());
        assert!(Transitions::new(0, vec![(1000, 3600), (1000, 7200)]).is_none());

        let valid =
            Transitions::new(-MAX_OFFSET_SECONDS, vec![(1000, MAX_OFFSET_SECONDS)]).unwrap();
        assert_eq!(valid.offset_seconds(999), -MAX_OFFSET_SECONDS);
        assert_eq!(valid.offset_seconds(1000), MAX_OFFSET_SECONDS);
        assert_eq!(Transitions::fixed(-18_000).offset_seconds(0), -18_000);
    }
}
