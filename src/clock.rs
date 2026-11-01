use crate::config::TimeFormat;
use crate::AppResult;
use std::mem::MaybeUninit;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LocalClock {
    pub hour: i32,
    pub minute: i32,
    // libc uses Sunday = 0, matching the Conky `%w` weekday value.
    pub weekday: usize,
}

pub fn local_clock() -> AppResult<LocalClock> {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let timestamp: libc::time_t = seconds.try_into()?;
    let mut local = MaybeUninit::<libc::tm>::uninit();
    // localtime_r writes the whole tm structure and is thread safe.
    let result = unsafe { libc::localtime_r(&timestamp, local.as_mut_ptr()) };
    if result.is_null() {
        return Err(std::io::Error::last_os_error().into());
    }
    let local = unsafe { local.assume_init() };
    Ok(LocalClock {
        hour: local.tm_hour,
        minute: local.tm_min,
        weekday: usize::try_from(local.tm_wday)?,
    })
}

/// Pure formatter; local time is already supplied by libc in 24-hour form.
pub fn format_time(hour: i32, minute: i32, format: TimeFormat) -> String {
    if format == TimeFormat::H12 {
        let hour12 = match hour % 12 {
            0 => 12,
            value => value,
        };
        let meridiem = if hour < 12 { "AM" } else { "PM" };
        format!("{hour12:02}:{minute:02} {meridiem}")
    } else {
        format!("{hour:02}:{minute:02}")
    }
}

pub fn milliseconds_to_next_minute() -> AppResult<i32> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
    Ok((60_000 - now % 60_000) as i32)
}

#[cfg(test)]
mod tests {
    use super::format_time;
    use crate::config::TimeFormat::{H12, H24};
    #[test]
    fn twelve_hour_clock_handles_midnight_and_noon() {
        assert_eq!(format_time(0, 5, H12), "12:05 AM");
        assert_eq!(format_time(12, 30, H12), "12:30 PM");
        assert_eq!(format_time(23, 59, H12), "11:59 PM");
    }
    #[test]
    fn twenty_four_hour_clock_keeps_original_output() {
        assert_eq!(format_time(0, 5, H24), "00:05");
        assert_eq!(format_time(23, 59, H24), "23:59");
    }
}
