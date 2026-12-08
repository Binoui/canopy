use glib::DateTime;

pub(super) use crate::days::Civil;

pub(super) trait Calendar {
    fn now(&self) -> Civil;
    fn civil(&self, ms: i64) -> Civil;
}

struct GlibZone;

impl crate::days::Zone for GlibZone {
    fn offset_seconds(&self, utc_ms: i64) -> i32 {
        DateTime::from_unix_local(utc_ms.div_euclid(1000))
            .map(|t| t.utc_offset().as_seconds() as i32)
            .unwrap_or(0)
    }
}

pub(super) struct LocalCalendar;

impl Calendar for LocalCalendar {
    fn now(&self) -> Civil {
        Civil::at(crate::days::now_ms(), &GlibZone)
    }
    fn civil(&self, ms: i64) -> Civil {
        Civil::at(ms, &GlibZone)
    }
}

#[cfg(test)]
fn civil(t: DateTime) -> Civil {
    Civil::from_parts(
        t.year(),
        t.month() as u8,
        t.day_of_month() as u8,
        t.hour() as u8,
        t.minute() as u8,
    )
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_day_labels_cross_year_and_dst_without_duration_arithmetic() {
        let at = |s| civil(DateTime::from_iso8601(s, None).unwrap());
        let today = at("2026-01-01T01:00:00+01:00");
        assert_eq!(at("2025-12-31T23:30:00+01:00").label(&today), "Yesterday");
        assert_eq!(
            at("2025-12-30T23:30:00+01:00").label(&today),
            "Tue 30 Dec 2025"
        );
        assert_eq!(
            at("2026-03-29T00:30:00+01:00").label(&at("2026-03-30T00:15:00+02:00")),
            "Yesterday"
        );
        assert_eq!(today.label(&today), "Today");
        assert_eq!(
            at("2026-11-16T08:05:00Z").when(&at("2026-11-18T10:00:00Z")),
            "Mon 16 Nov at 08:05"
        );
    }
}

#[cfg(test)]
mod bucket_tests {
    use super::*;
    fn at(s: &str) -> Civil {
        civil(DateTime::from_iso8601(s, None).unwrap())
    }
    #[test]
    fn monday_month_end_and_clock_changes_partition_days() {
        let monday = at("2026-11-02T00:05:00+01:00");
        assert_eq!(
            at("2026-11-01T23:55:00+01:00").bucket(&monday).1,
            "Yesterday"
        );
        assert_eq!(
            at("2026-10-31T12:00:00+01:00").bucket(&monday).1,
            "Last week"
        );
        assert_eq!(at("2026-10-25T02:30:00+02:00").bucket(&monday).1, "October");
        let wed = at("2026-11-04T08:00:00+01:00");
        assert_eq!(monday.bucket(&wed).1, "Earlier this week");
        assert_eq!(at("2026-11-03T08:00:00+01:00").bucket(&wed).1, "Yesterday");
        let spring = at("2026-03-30T00:05:00+02:00");
        assert_eq!(
            at("2026-03-29T00:10:00+01:00").bucket(&spring).1,
            "Yesterday"
        );
        assert_eq!(at("2025-11-18T08:05:00Z").bucket(&wed).1, "November 2025");
    }
}
