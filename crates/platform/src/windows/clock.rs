//! Performance-counter timing, also as WinRT and Desktop Duplication stamp captured frames, the age
//! of a window message and the local time for file names.

use std::time::Duration;

use bediz_core::file_name::LocalTime;
use bediz_core::measurement::duration_from_ticks;
use windows::Win32::System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency};
use windows::Win32::System::SystemInformation::{GetLocalTime, GetTickCount};

#[derive(Clone, Copy, Debug)]
pub struct Tick(i64);

#[derive(Clone, Copy, Debug)]
pub struct Clock {
    frequency: i64,
}

impl Clock {
    pub fn new() -> Self {
        let mut frequency = 0;
        if unsafe { QueryPerformanceFrequency(&mut frequency) }.is_err() {
            frequency = 0;
        }
        Self { frequency }
    }

    pub fn now(&self) -> Tick {
        Tick(counter())
    }

    pub fn since(&self, start: Tick) -> Duration {
        duration_from_ticks(self.now().0.saturating_sub(start.0), self.frequency)
    }

    // WinRT gives this counter's time in a TimeSpan, which counts 100 ns units.
    pub fn span_since(&self, start: Tick, span: i64) -> Option<Duration> {
        let span = u64::try_from(span).ok().filter(|span| *span > 0)?;
        let start = duration_from_ticks(start.0, self.frequency);
        Duration::from_nanos(span.checked_mul(100)?).checked_sub(start)
    }
}

pub fn counter() -> i64 {
    let mut ticks = 0;
    if unsafe { QueryPerformanceCounter(&mut ticks) }.is_err() {
        ticks = 0;
    }
    ticks
}

pub fn message_age(message_time: u32) -> Duration {
    let now = unsafe { GetTickCount() };
    Duration::from_millis(u64::from(now.wrapping_sub(message_time)))
}

pub fn local_time() -> LocalTime {
    let time = unsafe { GetLocalTime() };
    let byte = |value: u16| u8::try_from(value).unwrap_or(u8::MAX);
    LocalTime {
        year: time.wYear,
        month: byte(time.wMonth),
        day: byte(time.wDay),
        hour: byte(time.wHour),
        minute: byte(time.wMinute),
        second: byte(time.wSecond),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_stamp_counts_from_the_start_and_none_comes_from_before_it() {
        let clock = Clock {
            frequency: 10_000_000,
        };
        let start = Tick(50_000_000);
        let since = |span| clock.span_since(start, span);
        assert_eq!(since(51_200_000), Some(Duration::from_millis(120)));
        assert_eq!(since(50_000_000), Some(Duration::ZERO));
        assert_eq!(since(49_999_999), None);
        assert_eq!(since(0), None);
        assert_eq!(since(-1), None);
        assert_eq!(since(i64::MAX), None);
    }
}
