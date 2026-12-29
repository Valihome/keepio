use std::time::Duration;

use tokio::task::JoinHandle;
use tokio::time::{interval, MissedTickBehavior};

use crate::db::jobs::Job;
use crate::db::Database;
use crate::error::AppError;
use crate::AppState;

/// Interval between scheduler checks (1 minute).
pub const SCHEDULER_TICK_SECS: u64 = 60;

/// Local wall-clock date/time with UTC offset, formatted and parsed as ISO 8601.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalDateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub utc_offset_secs: i32,
}

impl LocalDateTime {
    pub const fn new(
        year: i32,
        month: u32,
        day: u32,
        hour: u32,
        minute: u32,
        second: u32,
        utc_offset_secs: i32,
    ) -> Self {
        Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            utc_offset_secs,
        }
    }

    /// Reads the current local wall-clock date/time from SQLite's `'localtime'` modifier
    /// (respecting OS local timezone and Docker `TZ` without extra dependencies).
    pub fn now_from_db(db: &Database) -> Result<Self, rusqlite::Error> {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT
                     CAST(strftime('%Y', 'now', 'localtime') AS INTEGER),
                     CAST(strftime('%m', 'now', 'localtime') AS INTEGER),
                     CAST(strftime('%d', 'now', 'localtime') AS INTEGER),
                     CAST(strftime('%H', 'now', 'localtime') AS INTEGER),
                     CAST(strftime('%M', 'now', 'localtime') AS INTEGER),
                     CAST(strftime('%S', 'now', 'localtime') AS INTEGER),
                     CAST(strftime('%s', datetime('now', 'localtime')) AS INTEGER)
                       - CAST(strftime('%s', 'now') AS INTEGER)",
                [],
                |row| {
                    Ok(Self {
                        year: row.get(0)?,
                        month: row.get::<_, i64>(1)? as u32,
                        day: row.get::<_, i64>(2)? as u32,
                        hour: row.get::<_, i64>(3)? as u32,
                        minute: row.get::<_, i64>(4)? as u32,
                        second: row.get::<_, i64>(5)? as u32,
                        utc_offset_secs: row.get::<_, i64>(6)? as i32,
                    })
                },
            )
        })
    }

    /// Formats as an ISO 8601 / RFC 3339 timestamp string (e.g. `2026-12-29T03:00:05+02:00` or `...Z`).
    pub fn to_iso8601(self) -> String {
        if self.utc_offset_secs == 0 {
            return format!(
                "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
                self.year, self.month, self.day, self.hour, self.minute, self.second
            );
        }

        let sign = if self.utc_offset_secs >= 0 { '+' } else { '-' };
        let total_mins = self.utc_offset_secs.unsigned_abs() / 60;
        let off_h = total_mins / 60;
        let off_m = total_mins % 60;
        format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, sign, off_h, off_m
        )
    }

    /// Parses an ISO 8601 timestamp (`YYYY-MM-DDTHH:MM:SS[(.frac)][Z|±HH:MM|±HHMM]`).
    pub fn parse_iso8601(raw: &str) -> Option<Self> {
        let s = raw.trim();
        if s.len() < 19 {
            return None;
        }
        let bytes = s.as_bytes();
        if bytes[4] != b'-'
            || bytes[7] != b'-'
            || (bytes[10] != b'T' && bytes[10] != b't' && bytes[10] != b' ')
            || bytes[13] != b':'
            || bytes[16] != b':'
        {
            return None;
        }

        let year: i32 = s[0..4].parse().ok()?;
        let month: u32 = s[5..7].parse().ok()?;
        let day: u32 = s[8..10].parse().ok()?;
        let hour: u32 = s[11..13].parse().ok()?;
        let minute: u32 = s[14..16].parse().ok()?;
        let second: u32 = s[17..19].parse().ok()?;

        if !(1..=12).contains(&month)
            || day == 0
            || day > days_in_month(year, month)
            || hour > 23
            || minute > 59
            || second > 59
        {
            return None;
        }

        let mut rest = &s[19..];
        if let Some(after_dot) = rest.strip_prefix('.') {
            let digits = after_dot
                .bytes()
                .take_while(|b| b.is_ascii_digit())
                .count();
            rest = &after_dot[digits..];
        }

        let utc_offset_secs = if rest.is_empty() || rest == "Z" || rest == "z" {
            0
        } else {
            let (sign, tz) = if let Some(r) = rest.strip_prefix('+') {
                (1i32, r)
            } else {
                let r = rest.strip_prefix('-')?;
                (-1i32, r)
            };

            let (oh, om): (u32, u32) = if tz.len() == 5 && tz.as_bytes()[2] == b':' {
                (tz[0..2].parse().ok()?, tz[3..5].parse().ok()?)
            } else if tz.len() == 4 {
                (tz[0..2].parse().ok()?, tz[2..4].parse().ok()?)
            } else {
                return None;
            };
            if oh > 23 || om > 59 {
                return None;
            }
            sign * ((oh as i32) * 3600 + (om as i32) * 60)
        };

        Some(Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
            utc_offset_secs,
        })
    }

    pub fn civil_days(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }
}

/// Returns whether a scheduled job should trigger at `now`.
///
/// Rules:
/// - `schedule_cron` must be one of `daily`, `weekly`, or `monthly` (`None` = manual).
/// - `is_active` must be `false` (no running/paused scan for this job).
/// - `now.hour` must equal `schedule_hour` (`0..=23`).
/// - Must not have already run in the current schedule window:
///   - `daily`: at least 1 local calendar day since `last_scheduled_run_at`.
///   - `weekly`: at least 7 local calendar days since `last_scheduled_run_at`.
///   - `monthly`: a later calendar month AND (`now.day >= last.day`, or `now.day` is the
///     last day of `now.month`, or at least 2 calendar months have elapsed).
pub fn should_run_scheduled_job(
    schedule_cron: Option<&str>,
    schedule_hour: u8,
    last_scheduled_run_at: Option<&str>,
    is_active: bool,
    now: LocalDateTime,
) -> bool {
    if is_active {
        return false;
    }

    let Some(freq) = schedule_cron.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };

    if now.hour != u32::from(schedule_hour) {
        return false;
    }

    let last = match last_scheduled_run_at.map(str::trim).filter(|s| !s.is_empty()) {
        None => return matches!(freq, "daily" | "weekly" | "monthly"),
        Some(raw) => match LocalDateTime::parse_iso8601(raw) {
            Some(dt) => dt,
            None => {
                tracing::warn!(
                    raw_timestamp = raw,
                    "Unparseable last_scheduled_run_at timestamp; treating job as due"
                );
                return matches!(freq, "daily" | "weekly" | "monthly");
            }
        },
    };

    let day_diff = now.civil_days() - last.civil_days();
    if day_diff < 0 {
        // Clock moved backwards relative to last recorded run; do not double-trigger.
        return false;
    }

    match freq {
        "daily" => day_diff >= 1,
        "weekly" => day_diff >= 7,
        "monthly" => {
            let month_diff =
                (now.year * 12 + now.month as i32) - (last.year * 12 + last.month as i32);
            month_diff >= 2
                || (month_diff == 1
                    && (now.day >= last.day || now.day == days_in_month(now.year, now.month)))
        }
        _ => false,
    }
}

/// Evaluates all persisted jobs against `now` and starts any due scheduled scans.
/// Returns the IDs of jobs started during this tick.
pub async fn run_scheduler_tick(state: &AppState, now: LocalDateTime) -> Result<Vec<String>, AppError> {
    let db = state.db.clone();
    let jobs: Vec<Job> = tokio::task::spawn_blocking(move || db.list_jobs())
        .await
        .map_err(|e| AppError::Internal(e.to_string()))??;

    let now_iso = now.to_iso8601();
    let mut started_ids = Vec::new();

    for job in jobs {
        if job.folders.is_empty() {
            continue;
        }

        let is_active = state.scan_manager.is_job_active(&job.id)
            || matches!(job.status.as_str(), "running" | "paused");

        if !should_run_scheduled_job(
            job.schedule_cron.as_deref(),
            job.schedule_hour,
            job.last_scheduled_run_at.as_deref(),
            is_active,
            now,
        ) {
            continue;
        }

        let job_id = job.id.clone();
        let job_name = job.name.clone();
        match state
            .scan_manager
            .start_scheduled_job(state.db.clone(), job, state.cpu_cores, now_iso.clone())
            .await
        {
            Ok(()) => {
                tracing::info!(
                    job_id = %job_id,
                    job_name = %job_name,
                    scheduled_at = %now_iso,
                    "Started scheduled scan job"
                );
                started_ids.push(job_id);
            }
            Err(AppError::Conflict(_)) => {
                // Job became active concurrently; skip quietly.
            }
            Err(err) => {
                tracing::warn!(
                    job_id = %job_id,
                    error = %err,
                    "Failed to start scheduled scan job"
                );
            }
        }
    }

    Ok(started_ids)
}

/// Spawns the lightweight background scheduler task that wakes once every 60 seconds.
pub fn spawn_scheduler(state: AppState) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut ticker = interval(Duration::from_secs(SCHEDULER_TICK_SECS));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            ticker.tick().await;

            let db_for_now = state.db.clone();
            let now_res = tokio::task::spawn_blocking(move || LocalDateTime::now_from_db(&db_for_now))
                .await;

            let now = match now_res {
                Ok(Ok(dt)) => dt,
                Ok(Err(err)) => {
                    tracing::warn!(error = %err, "Scheduler failed to read local time from SQLite");
                    continue;
                }
                Err(err) => {
                    tracing::warn!(error = %err, "Scheduler time task panicked");
                    continue;
                }
            };

            if let Err(err) = run_scheduler_tick(&state, now).await {
                tracing::warn!(error = %err, "Scheduler tick failed");
            }
        }
    })
}

/// Howard Hinnant's civil-to-days algorithm: days since 1970-01-01 (Gregorian calendar).
fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::{should_run_scheduled_job, LocalDateTime};
    use crate::db::Database;

    #[test]
    fn iso8601_roundtrip_and_parsing() {
        let dt_pos = LocalDateTime::new(2026, 12, 29, 3, 5, 9, 2 * 3600);
        let iso = dt_pos.to_iso8601();
        assert_eq!(iso, "2026-12-29T03:05:09+02:00");
        assert_eq!(LocalDateTime::parse_iso8601(&iso), Some(dt_pos));

        let dt_utc = LocalDateTime::new(2026, 6, 1, 0, 0, 0, 0);
        let iso_utc = dt_utc.to_iso8601();
        assert_eq!(iso_utc, "2026-06-01T00:00:00Z");
        assert_eq!(LocalDateTime::parse_iso8601(&iso_utc), Some(dt_utc));

        let dt_neg = LocalDateTime::new(2026, 1, 15, 22, 30, 0, -5 * 3600 - 30 * 60);
        let iso_neg = dt_neg.to_iso8601();
        assert_eq!(iso_neg, "2026-01-15T22:30:00-05:30");
        assert_eq!(LocalDateTime::parse_iso8601(&iso_neg), Some(dt_neg));

        // Fractional seconds are accepted cleanly.
        assert_eq!(
            LocalDateTime::parse_iso8601("2026-12-29T03:05:09.123456+02:00"),
            Some(dt_pos)
        );
    }

    #[test]
    fn sqlite_local_datetime_query_succeeds() {
        let db = Database::open_in_memory().expect("open in-memory db");
        let now = LocalDateTime::now_from_db(&db).expect("read local datetime from SQLite");
        assert!(now.year >= 2020);
        assert!((1..=12).contains(&now.month));
        assert!((1..=31).contains(&now.day));
        assert!(now.hour <= 23);
        let iso = now.to_iso8601();
        assert_eq!(LocalDateTime::parse_iso8601(&iso), Some(now));
    }

    #[test]
    fn manual_or_active_or_wrong_hour_never_runs() {
        let now = LocalDateTime::new(2026, 12, 29, 3, 10, 0, 7200);

        assert!(!should_run_scheduled_job(None, 3, None, false, now));
        assert!(!should_run_scheduled_job(Some("daily"), 3, None, true, now));
        assert!(!should_run_scheduled_job(Some("daily"), 4, None, false, now));
        assert!(should_run_scheduled_job(Some("daily"), 3, None, false, now));
    }

    #[test]
    fn daily_schedule_prevents_double_run_same_day_and_runs_next_day() {
        let day1_early = LocalDateTime::new(2026, 12, 29, 3, 0, 12, 7200);
        let day1_later_same_hour = LocalDateTime::new(2026, 12, 29, 3, 45, 0, 7200);
        let day2_wrong_hour = LocalDateTime::new(2026, 12, 30, 2, 59, 0, 7200);
        let day2_target_hour = LocalDateTime::new(2026, 12, 30, 3, 0, 5, 7200);

        assert!(should_run_scheduled_job(Some("daily"), 3, None, false, day1_early));

        let last_iso = day1_early.to_iso8601();
        assert!(
            !should_run_scheduled_job(
                Some("daily"),
                3,
                Some(&last_iso),
                false,
                day1_later_same_hour
            ),
            "Must NOT run twice during the same hour/day"
        );
        assert!(!should_run_scheduled_job(
            Some("daily"),
            3,
            Some(&last_iso),
            false,
            day2_wrong_hour
        ));
        assert!(should_run_scheduled_job(
            Some("daily"),
            3,
            Some(&last_iso),
            false,
            day2_target_hour
        ));
    }

    #[test]
    fn weekly_schedule_waits_full_seven_days() {
        let run1 = LocalDateTime::new(2026, 12, 1, 3, 0, 0, 7200);
        let last_iso = run1.to_iso8601();

        for offset in 0..7 {
            let candidate = LocalDateTime::new(2026, 12, 1 + offset, 3, 15, 0, 7200);
            assert!(
                !should_run_scheduled_job(Some("weekly"), 3, Some(&last_iso), false, candidate),
                "Day offset {offset} should still be inside the 7-day window"
            );
        }

        let day7 = LocalDateTime::new(2026, 12, 8, 3, 0, 0, 7200);
        assert!(should_run_scheduled_job(
            Some("weekly"),
            3,
            Some(&last_iso),
            false,
            day7
        ));
    }

    #[test]
    fn monthly_schedule_handles_month_boundaries_and_short_february() {
        let jan31 = LocalDateTime::new(2026, 1, 31, 3, 0, 0, 7200);
        let last_iso = jan31.to_iso8601();

        // Same day / next day Feb 1 must NOT trigger back-to-back.
        assert!(!should_run_scheduled_job(
            Some("monthly"),
            3,
            Some(&last_iso),
            false,
            LocalDateTime::new(2026, 1, 31, 3, 30, 0, 7200)
        ));
        assert!(!should_run_scheduled_job(
            Some("monthly"),
            3,
            Some(&last_iso),
            false,
            LocalDateTime::new(2026, 2, 1, 3, 0, 0, 7200)
        ));
        assert!(!should_run_scheduled_job(
            Some("monthly"),
            3,
            Some(&last_iso),
            false,
            LocalDateTime::new(2026, 2, 27, 3, 0, 0, 7200)
        ));
        // Feb 28 (end of non-leap Feb) triggers cleanly.
        assert!(should_run_scheduled_job(
            Some("monthly"),
            3,
            Some(&last_iso),
            false,
            LocalDateTime::new(2026, 2, 28, 3, 0, 0, 7200)
        ));
        // Year boundary: Dec 15 -> Jan 14 (no), Jan 15 (yes).
        let dec15 = LocalDateTime::new(2026, 12, 15, 3, 0, 0, 7200).to_iso8601();
        assert!(!should_run_scheduled_job(
            Some("monthly"),
            3,
            Some(&dec15),
            false,
            LocalDateTime::new(2027, 1, 14, 3, 0, 0, 7200)
        ));
        assert!(should_run_scheduled_job(
            Some("monthly"),
            3,
            Some(&dec15),
            false,
            LocalDateTime::new(2027, 1, 15, 3, 0, 0, 7200)
        ));
    }
}
