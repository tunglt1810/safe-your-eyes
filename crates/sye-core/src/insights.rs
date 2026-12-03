use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::BreakType;

/// Current schema version for `insights.toml`.
pub const INSIGHTS_SCHEMA_VERSION: u32 = 1;

/// Local Gregorian calendar date (`YYYY-MM-DD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LocalDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl LocalDate {
    /// Parses a strict 10-byte `YYYY-MM-DD` string, validating Gregorian calendar bounds and leap years.
    #[must_use]
    pub fn parse_ymd(input: &str) -> Option<Self> {
        let bytes = input.as_bytes();
        if bytes.len() != 10 || bytes[4] != b'-' || bytes[7] != b'-' {
            return None;
        }
        let year = parse_ascii_i32(&bytes[0..4])?;
        let month = parse_ascii_u8(&bytes[5..7])?;
        let day = parse_ascii_u8(&bytes[8..10])?;
        let max_day = days_in_month(year, month)?;
        if !(1..=max_day).contains(&day) {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Formats this date as a zero-padded `YYYY-MM-DD` string.
    #[must_use]
    pub fn format_ymd(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }

    /// Converts this date to days since `1970-01-01` using Howard Hinnant's civil algorithm.
    #[must_use]
    pub const fn to_days_since_epoch(&self) -> i64 {
        let y = (self.year as i64) - if self.month <= 2 { 1 } else { 0 };
        let era = y.div_euclid(400);
        let yoe = y.rem_euclid(400);
        let m = self.month as i64;
        let d = self.day as i64;
        let doy = (153 * if m > 2 { m - 3 } else { m + 9 } + 2) / 5 + d - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// Converts days since `1970-01-01` to a Gregorian date using Howard Hinnant's civil algorithm.
    #[must_use]
    pub const fn from_days_since_epoch(days: i64) -> Self {
        let z = days.saturating_add(719_468);
        let era = z.div_euclid(146_097);
        let doe = z.rem_euclid(146_097);
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let raw_year = y + if m <= 2 { 1 } else { 0 };
        let year = if raw_year > i32::MAX as i64 {
            i32::MAX
        } else if raw_year < i32::MIN as i64 {
            i32::MIN
        } else {
            raw_year as i32
        };
        Self {
            year,
            month: m as u8,
            day: d as u8,
        }
    }

    /// Converts signed Unix epoch seconds to a UTC `LocalDate`.
    #[must_use]
    pub const fn from_unix_secs(secs: i64) -> Self {
        Self::from_days_since_epoch(secs.div_euclid(86_400))
    }

    /// Returns the date offset by `delta` days using saturating arithmetic.
    #[must_use]
    pub const fn add_days(&self, delta: i64) -> Self {
        Self::from_days_since_epoch(self.to_days_since_epoch().saturating_add(delta))
    }

    /// Returns the weekday index (`0` = Monday through `6` = Sunday).
    #[must_use]
    pub const fn weekday(&self) -> u8 {
        // 1970-01-01 (day 0) was Thursday (index 3 in 0=Mon..=6=Sun).
        ((self.to_days_since_epoch().rem_euclid(7) + 3).rem_euclid(7)) as u8
    }

    /// Returns `count` consecutive dates ending at `today` in ascending order.
    #[must_use]
    pub fn last_n_days(today: Self, count: usize) -> Vec<Self> {
        let mut days = Vec::with_capacity(count);
        for offset in (0..count).rev() {
            let delta = i64::try_from(offset).map_or(i64::MIN, |n| -n);
            days.push(today.add_days(delta));
        }
        days
    }
}

fn parse_ascii_i32(bytes: &[u8]) -> Option<i32> {
    let mut value: i32 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value * 10 + i32::from(b - b'0');
    }
    Some(value)
}

fn parse_ascii_u8(bytes: &[u8]) -> Option<u8> {
    let mut value: u8 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value.checked_mul(10)?.checked_add(b - b'0')?;
    }
    Some(value)
}

const fn is_leap_year(year: i32) -> bool {
    (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
}

const fn days_in_month(year: i32, month: u8) -> Option<u8> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

/// Aggregated break statistics for a single local calendar day.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DayInsights {
    pub short_completed: u64,
    pub long_completed: u64,
    pub skipped: u64,
    pub postponed: u64,
    pub rest_secs: u64,
}

/// Terminal outcome of a break recorded for insights.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsightOutcome {
    Completed,
    Skipped,
    Postponed,
}

/// Event emitted when a break concludes with a trackable outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreakInsightEvent {
    pub break_type: BreakType,
    pub outcome: InsightOutcome,
    pub rest_secs: u64,
}

/// Snapshot of today's and all-time break statistics.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InsightsSummary {
    pub today_completed: u64,
    pub today_short_completed: u64,
    pub today_long_completed: u64,
    pub today_skipped: u64,
    pub today_postponed: u64,
    pub today_rest_secs: u64,
    pub total_rest_secs: u64,
    pub total_completed: u64,
}

/// Single day bar data point for the 7-day insights chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DailyBarPoint {
    pub date: LocalDate,
    pub completed: u64,
    pub rest_secs: u64,
}

/// Errors produced when loading, parsing, validating, or saving `insights.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InsightsError {
    Io { message: String },
    Parse { message: String },
    Serialize { message: String },
    UnsupportedSchemaVersion { found: u32, supported: u32 },
}

impl fmt::Display for InsightsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { message } => write!(f, "insights I/O error: {message}"),
            Self::Parse { message } => write!(f, "insights parse error: {message}"),
            Self::Serialize { message } => write!(f, "insights serialize error: {message}"),
            Self::UnsupportedSchemaVersion { found, supported } => write!(
                f,
                "unsupported insights schema_version {found}; expected {supported}"
            ),
        }
    }
}

impl std::error::Error for InsightsError {}

/// Persistent store of per-day break statistics backed by `insights.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InsightsStore {
    pub schema_version: u32,
    pub days: BTreeMap<String, DayInsights>,
}

impl Default for InsightsStore {
    fn default() -> Self {
        Self {
            schema_version: INSIGHTS_SCHEMA_VERSION,
            days: BTreeMap::new(),
        }
    }
}

impl InsightsStore {
    /// Records one break outcome into the bucket for `date` using saturating counters.
    pub fn record(&mut self, date: LocalDate, event: BreakInsightEvent) {
        let entry = self.days.entry(date.format_ymd()).or_default();
        match event.outcome {
            InsightOutcome::Completed => {
                match event.break_type {
                    BreakType::Short => {
                        entry.short_completed = entry.short_completed.saturating_add(1);
                    }
                    BreakType::Long => {
                        entry.long_completed = entry.long_completed.saturating_add(1);
                    }
                }
                entry.rest_secs = entry.rest_secs.saturating_add(event.rest_secs);
            }
            InsightOutcome::Skipped => {
                entry.skipped = entry.skipped.saturating_add(1);
            }
            InsightOutcome::Postponed => {
                entry.postponed = entry.postponed.saturating_add(1);
            }
        }
    }

    /// Removes all recorded daily entries while preserving `schema_version`.
    pub fn clear(&mut self) {
        self.days.clear();
    }

    /// Computes today's metrics and all-time totals from `self.days`.
    #[must_use]
    pub fn summary(&self, today: LocalDate) -> InsightsSummary {
        let today_entry = self
            .days
            .get(&today.format_ymd())
            .copied()
            .unwrap_or_default();
        let mut total_rest_secs: u64 = 0;
        let mut total_completed: u64 = 0;
        for day in self.days.values() {
            total_rest_secs = total_rest_secs.saturating_add(day.rest_secs);
            let day_completed = day.short_completed.saturating_add(day.long_completed);
            total_completed = total_completed.saturating_add(day_completed);
        }
        InsightsSummary {
            today_completed: today_entry
                .short_completed
                .saturating_add(today_entry.long_completed),
            today_short_completed: today_entry.short_completed,
            today_long_completed: today_entry.long_completed,
            today_skipped: today_entry.skipped,
            today_postponed: today_entry.postponed,
            today_rest_secs: today_entry.rest_secs,
            total_rest_secs,
            total_completed,
        }
    }

    /// Returns 7 consecutive daily points ending at `today` in ascending chronological order.
    #[must_use]
    pub fn last_7_days(&self, today: LocalDate) -> Vec<DailyBarPoint> {
        LocalDate::last_n_days(today, 7)
            .into_iter()
            .map(|date| {
                let entry = self
                    .days
                    .get(&date.format_ymd())
                    .copied()
                    .unwrap_or_default();
                DailyBarPoint {
                    date,
                    completed: entry.short_completed.saturating_add(entry.long_completed),
                    rest_secs: entry.rest_secs,
                }
            })
            .collect()
    }

    /// Parses and schema-validates an `InsightsStore` from TOML text.
    pub fn from_toml_str(input: &str) -> Result<Self, InsightsError> {
        let store: Self = toml::from_str(input).map_err(|err| InsightsError::Parse {
            message: err.to_string(),
        })?;
        if store.schema_version != INSIGHTS_SCHEMA_VERSION {
            return Err(InsightsError::UnsupportedSchemaVersion {
                found: store.schema_version,
                supported: INSIGHTS_SCHEMA_VERSION,
            });
        }
        Ok(store)
    }

    /// Serializes this store to pretty-printed TOML.
    pub fn to_toml_string(&self) -> Result<String, InsightsError> {
        toml::to_string_pretty(self).map_err(|err| InsightsError::Serialize {
            message: err.to_string(),
        })
    }

    /// Loads `insights.toml` from `path`, falling back to `Self::default()` on missing or invalid files.
    #[must_use]
    pub fn load_or_default(path: &Path) -> (Self, Option<InsightsError>) {
        match fs::read_to_string(path) {
            Ok(content) => match Self::from_toml_str(&content) {
                Ok(store) => (store, None),
                Err(err) => (Self::default(), Some(err)),
            },
            Err(err) if err.kind() == io::ErrorKind::NotFound => (Self::default(), None),
            Err(err) => (
                Self::default(),
                Some(InsightsError::Io {
                    message: err.to_string(),
                }),
            ),
        }
    }

    /// Atomically writes this store to `path`.
    pub fn save_to_path(&self, path: &Path) -> Result<(), InsightsError> {
        let encoded = self.to_toml_string()?;
        crate::write_string_atomic(path, &encoded).map_err(|err| InsightsError::Io {
            message: err.to_string(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use super::*;

    fn repo_tmp_dir(name: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join(".tmp")
            .join(name)
    }

    #[test]
    fn local_date_parse_and_format_validates_calendar_and_leap_years() {
        let leap = LocalDate::parse_ymd("2024-02-29");
        assert_eq!(
            leap,
            Some(LocalDate {
                year: 2024,
                month: 2,
                day: 29,
            })
        );
        assert_eq!(leap.map(|d| d.format_ymd()).as_deref(), Some("2024-02-29"));

        assert_eq!(
            LocalDate::parse_ymd("2000-02-29"),
            Some(LocalDate {
                year: 2000,
                month: 2,
                day: 29,
            })
        );
        assert_eq!(LocalDate::parse_ymd("2023-02-29"), None);
        assert_eq!(LocalDate::parse_ymd("2100-02-29"), None);
        assert_eq!(LocalDate::parse_ymd("2026-13-01"), None);
        assert_eq!(LocalDate::parse_ymd("2026-00-10"), None);
        assert_eq!(LocalDate::parse_ymd("2026-04-31"), None);
        assert_eq!(LocalDate::parse_ymd("2026-01-00"), None);
        assert_eq!(LocalDate::parse_ymd("2026-1-01"), None);
        assert_eq!(LocalDate::parse_ymd("2026/01/01"), None);
        assert_eq!(LocalDate::parse_ymd("+202-01-01"), None);
        assert_eq!(LocalDate::parse_ymd("2026-01-010"), None);
    }

    #[test]
    fn local_date_epoch_rollover_weekday_and_last_n_days() {
        let epoch = LocalDate {
            year: 1970,
            month: 1,
            day: 1,
        };
        assert_eq!(epoch.to_days_since_epoch(), 0);
        assert_eq!(LocalDate::from_days_since_epoch(0), epoch);
        assert_eq!(
            LocalDate::from_unix_secs(-1),
            LocalDate {
                year: 1969,
                month: 12,
                day: 31
            }
        );
        assert_eq!(LocalDate::from_unix_secs(0), epoch);
        assert_eq!(LocalDate::from_unix_secs(86_399), epoch);
        assert_eq!(
            LocalDate::from_unix_secs(86_400),
            LocalDate {
                year: 1970,
                month: 1,
                day: 2,
            }
        );
        assert_eq!(epoch.weekday(), 3); // Thursday

        let pre_epoch = LocalDate {
            year: 1969,
            month: 12,
            day: 31,
        };
        assert_eq!(pre_epoch.to_days_since_epoch(), -1);
        assert_eq!(LocalDate::from_days_since_epoch(-1), pre_epoch);
        assert_eq!(pre_epoch.weekday(), 2); // Wednesday

        let nye = LocalDate {
            year: 2025,
            month: 12,
            day: 31,
        };
        let new_year = LocalDate {
            year: 2026,
            month: 1,
            day: 1,
        };
        assert_eq!(nye.add_days(1), new_year);
        assert_eq!(new_year.add_days(-1), nye);

        let leap_eve = LocalDate {
            year: 2024,
            month: 2,
            day: 28,
        };
        assert_eq!(
            leap_eve.add_days(1),
            LocalDate {
                year: 2024,
                month: 2,
                day: 29,
            }
        );
        assert_eq!(
            leap_eve.add_days(2),
            LocalDate {
                year: 2024,
                month: 3,
                day: 1,
            }
        );

        let mon = LocalDate {
            year: 2024,
            month: 1,
            day: 1,
        };
        let sun = LocalDate {
            year: 2024,
            month: 1,
            day: 7,
        };
        assert_eq!(mon.weekday(), 0);
        assert_eq!(sun.weekday(), 6);

        assert!(LocalDate::last_n_days(new_year, 0).is_empty());
        let today = LocalDate {
            year: 2026,
            month: 1,
            day: 3,
        };
        let seven = LocalDate::last_n_days(today, 7);
        assert_eq!(seven.len(), 7);
        assert_eq!(
            seven.first().copied(),
            Some(LocalDate {
                year: 2025,
                month: 12,
                day: 28,
            })
        );
        assert_eq!(seven.last().copied(), Some(today));
        for pair in seven.windows(2) {
            assert_eq!(pair[0].add_days(1), pair[1]);
        }
    }

    #[test]
    fn insights_store_record_summary_last_7_days_and_clear() {
        let mut store = InsightsStore::default();
        assert_eq!(store.schema_version, INSIGHTS_SCHEMA_VERSION);
        assert!(store.days.is_empty());

        let old_day = LocalDate {
            year: 2025,
            month: 1,
            day: 15,
        };
        let three_days_ago = LocalDate {
            year: 2026,
            month: 12,
            day: 1,
        };
        let today = LocalDate {
            year: 2026,
            month: 12,
            day: 3,
        };

        // Older than 90 days must still count toward all-time totals.
        store.record(
            old_day,
            BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Completed,
                rest_secs: 300,
            },
        );
        store.record(
            three_days_ago,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Completed,
                rest_secs: 180,
            },
        );
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Skipped,
                rest_secs: 99,
            },
        );
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Postponed,
                rest_secs: 99,
            },
        );

        let summary = store.summary(today);
        assert_eq!(
            summary,
            InsightsSummary {
                today_completed: 2,
                today_short_completed: 1,
                today_long_completed: 1,
                today_skipped: 1,
                today_postponed: 1,
                today_rest_secs: 200,
                total_rest_secs: 520,
                total_completed: 4,
            }
        );

        let bars = store.last_7_days(today);
        assert_eq!(bars.len(), 7);
        assert_eq!(
            bars[0],
            DailyBarPoint {
                date: today.add_days(-6),
                completed: 0,
                rest_secs: 0,
            }
        );
        assert_eq!(
            bars[4],
            DailyBarPoint {
                date: three_days_ago,
                completed: 1,
                rest_secs: 20,
            }
        );
        assert_eq!(
            bars[5],
            DailyBarPoint {
                date: today.add_days(-1),
                completed: 0,
                rest_secs: 0,
            }
        );
        assert_eq!(
            bars[6],
            DailyBarPoint {
                date: today,
                completed: 2,
                rest_secs: 200,
            }
        );

        store.clear();
        assert!(store.days.is_empty());
        assert_eq!(store.summary(today), InsightsSummary::default());
        assert_eq!(store.schema_version, INSIGHTS_SCHEMA_VERSION);
    }

    #[test]
    fn insights_store_saturating_addition() {
        let mut store = InsightsStore::default();
        let today = LocalDate {
            year: 2026,
            month: 5,
            day: 1,
        };
        store.days.insert(
            today.format_ymd(),
            DayInsights {
                short_completed: u64::MAX,
                long_completed: 1,
                skipped: u64::MAX,
                postponed: u64::MAX,
                rest_secs: u64::MAX - 10,
            },
        );

        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 50,
            },
        );
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Skipped,
                rest_secs: 0,
            },
        );
        store.record(
            today,
            BreakInsightEvent {
                break_type: BreakType::Long,
                outcome: InsightOutcome::Postponed,
                rest_secs: 0,
            },
        );

        let summary = store.summary(today);
        assert_eq!(summary.today_short_completed, u64::MAX);
        assert_eq!(summary.today_completed, u64::MAX);
        assert_eq!(summary.total_completed, u64::MAX);
        assert_eq!(summary.today_skipped, u64::MAX);
        assert_eq!(summary.today_postponed, u64::MAX);
        assert_eq!(summary.today_rest_secs, u64::MAX);
        assert_eq!(summary.total_rest_secs, u64::MAX);
    }

    #[test]
    fn insights_store_toml_round_trip_and_persistence() -> Result<(), Box<dyn std::error::Error>> {
        let mut store = InsightsStore::default();
        let day = LocalDate {
            year: 2026,
            month: 12,
            day: 3,
        };
        store.record(
            day,
            BreakInsightEvent {
                break_type: BreakType::Short,
                outcome: InsightOutcome::Completed,
                rest_secs: 20,
            },
        );
        assert!(!store.days.is_empty());

        let encoded = store.to_toml_string()?;
        assert!(!encoded.is_empty());
        let decoded = InsightsStore::from_toml_str(&encoded)?;
        assert_eq!(decoded, store);

        let test_dir = repo_tmp_dir("sye-core-insights-test");
        let _ = fs::remove_dir_all(&test_dir);
        fs::create_dir_all(&test_dir)?;

        let saved_path = test_dir.join("insights.toml");
        store.save_to_path(&saved_path)?;
        let (loaded, load_err) = InsightsStore::load_or_default(&saved_path);
        assert!(load_err.is_none());
        assert_eq!(loaded, store);

        let _ = fs::remove_dir_all(&test_dir);
        Ok(())
    }

    #[test]
    fn insights_store_load_or_default_fallbacks() -> Result<(), Box<dyn std::error::Error>> {
        let wrong_version = InsightsStore::from_toml_str("schema_version = 99\n");
        assert_eq!(
            wrong_version,
            Err(InsightsError::UnsupportedSchemaVersion {
                found: 99,
                supported: INSIGHTS_SCHEMA_VERSION,
            })
        );

        let fallback_dir = repo_tmp_dir("sye-core-insights-fallback");
        let _ = fs::remove_dir_all(&fallback_dir);
        fs::create_dir_all(&fallback_dir)?;

        let missing = fallback_dir.join("missing.toml");
        let (store, err) = InsightsStore::load_or_default(&missing);
        assert_eq!(store, InsightsStore::default());
        assert!(err.is_none());

        let corrupt = fallback_dir.join("corrupt.toml");
        fs::write(&corrupt, "schema_version = \"not_a_number\"")?;
        let (store, err) = InsightsStore::load_or_default(&corrupt);
        assert_eq!(store, InsightsStore::default());
        assert!(matches!(err, Some(InsightsError::Parse { .. })));

        let bad_schema = fallback_dir.join("bad_schema.toml");
        fs::write(&bad_schema, "schema_version = 42\n")?;
        let (store, err) = InsightsStore::load_or_default(&bad_schema);
        assert_eq!(store, InsightsStore::default());
        assert_eq!(
            err,
            Some(InsightsError::UnsupportedSchemaVersion {
                found: 42,
                supported: INSIGHTS_SCHEMA_VERSION,
            })
        );

        let _ = fs::remove_dir_all(&fallback_dir);
        Ok(())
    }
}
