//! Calendar conversions between GPUI Kit's `jiff` pickers and the `chrono` mail model.

use chrono::{Datelike as _, NaiveDate, NaiveDateTime, NaiveTime, Timelike as _};
use jiff::civil::{Date, DateTime, Time};

pub fn date(date: NaiveDate) -> Option<Date> {
    Date::new(
        i16::try_from(date.year()).ok()?,
        i8::try_from(date.month()).ok()?,
        i8::try_from(date.day()).ok()?,
    )
    .ok()
}

/// Minutes are the finest precision any of the pickers offer.
pub fn time(time: NaiveTime) -> Option<Time> {
    Time::new(
        i8::try_from(time.hour()).ok()?,
        i8::try_from(time.minute()).ok()?,
        0,
        0,
    )
    .ok()
}

pub fn date_time(local: NaiveDateTime) -> Option<DateTime> {
    Some(date(local.date())?.to_datetime(time(local.time())?))
}

pub fn naive_date(date: Date) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(
        date.year().into(),
        u32::try_from(date.month()).ok()?,
        u32::try_from(date.day()).ok()?,
    )
}

pub fn naive(local: DateTime) -> Option<NaiveDateTime> {
    naive_date(local.date())?.and_hms_opt(
        u32::try_from(local.hour()).ok()?,
        u32::try_from(local.minute()).ok()?,
        0,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_values_round_trip_at_minute_precision() {
        let local = NaiveDate::from_ymd_opt(2028, 2, 29)
            .and_then(|date| date.and_hms_opt(23, 59, 0))
            .expect("leap day");
        let picked = date_time(local).expect("representable");
        assert_eq!(picked.to_string(), "2028-02-29T23:59:00");
        assert_eq!(naive(picked), Some(local));
        assert_eq!(date(NaiveDate::MAX), None);
    }
}
