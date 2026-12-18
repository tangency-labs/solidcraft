//! The local time zone's offset from UTC on Windows, for the date a new drawing revision gets
//! (crates/ui-egui/src/revision_dialog.rs). Windows has no zone file to read, so the offset comes
//! from the system's own call. The call has no safe API, hence the `unsafe_code` allowance on this
//! module (the app crate denies it; see Cargo.toml).
#![allow(unsafe_code)]

use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_ID_INVALID, TIME_ZONE_INFORMATION};

/// `GetTimeZoneInformation`'s answer when daylight saving is in force now (winnt.h
/// `TIME_ZONE_ID_DAYLIGHT`; standard time is 1, a zone without daylight saving 0).
const DAYLIGHT: u32 = 2;

/// Seconds east of UTC now, as the system's time zone setting gives it. The offset is the one in
/// force now, which is what today's date needs. `None` when the system can't say.
pub fn offset_seconds(_now: i64) -> Option<i64> {
    let mut info = TIME_ZONE_INFORMATION::default();
    // SAFETY: one Win32 call that fills the structure it is given, which lives for the call.
    let kind = unsafe { GetTimeZoneInformation(&mut info) };
    offset_from(kind, info.Bias, info.StandardBias, info.DaylightBias)
}

/// The offset from `GetTimeZoneInformation`'s parts: UTC = local + bias, in minutes, with the
/// standard or daylight bias added for the part of the year in force.
fn offset_from(kind: u32, bias: i32, standard: i32, daylight: i32) -> Option<i64> {
    let extra = match kind {
        TIME_ZONE_ID_INVALID => return None,
        DAYLIGHT => daylight,
        1 => standard,
        _ => 0,
    };
    Some(-(i64::from(bias) + i64::from(extra)) * 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Perth (bias -480, no daylight saving) is 8 hours east; Sydney in summer (bias -600, daylight
    /// -60) 11; New York in winter (bias 300, standard 0) 5 hours west.
    #[test]
    fn the_bias_gives_the_offset() {
        assert_eq!(offset_from(0, -480, 0, 0), Some(8 * 3600));
        assert_eq!(offset_from(DAYLIGHT, -600, 0, -60), Some(11 * 3600));
        assert_eq!(offset_from(1, 300, 0, -60), Some(-5 * 3600));
        assert_eq!(offset_from(TIME_ZONE_ID_INVALID, 0, 0, 0), None);
    }

    /// The offset matches the one Windows itself reports for the local zone now (.NET's
    /// `TimeZoneInfo.Local`, through PowerShell), so a revision's date is the computer's own date.
    #[test]
    fn the_offset_matches_what_windows_reports() {
        let reported = std::process::Command::new("powershell")
            .args(["-NoProfile", "-Command", "[int][System.TimeZoneInfo]::Local.GetUtcOffset([DateTime]::UtcNow).TotalSeconds"])
            .output()
            .unwrap();
        let reported: i64 = String::from_utf8_lossy(&reported.stdout).trim().parse().unwrap();
        assert_eq!(offset_seconds(0), Some(reported));
    }
}
