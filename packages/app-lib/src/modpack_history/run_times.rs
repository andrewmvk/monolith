//! When a server ran, read from the logs it left. Every start opens a new
//! `logs/latest.log` and moves the one before it to an archive, so the logs
//! together cover every run, whoever started it.
use chrono::{Datelike, NaiveDate};
use std::io::BufRead;

const DAY: i64 = 86_400;
const HALF_DAY: i64 = DAY / 2;
/// Time zones differ from UTC by a multiple of this.
const ZONE_STEP: i64 = 15 * 60;
/// How long before the first line of its log a start may already write files.
const START_SLACK: i64 = 30;
/// How long a server may still write files after the last line of its log.
const STOP_SLACK: i64 = 60;

const LAST_WORDS: [&str; 2] = [
    "]: Stopping server",
    "]: Failed to start the minecraft server",
];
const EULA_REFUSED: &str = "You need to agree to the EULA in order to run";

/// What the lines of one log tell. The times are seconds of the day on the
/// clock of the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogScan {
    first: i64,
    last: i64,
    day_of_month: Option<u32>,
    stopped: bool,
}

/// The time in the first bracket of a log line, and the day of the month when
/// the line has a date: `[12:34:56]` or `[20Dec2026 12:34:56.789]`.
fn line_time(line: &str) -> Option<(i64, Option<u32>)> {
    let stamp = line.strip_prefix('[')?.split(']').next()?;
    let (date, clock) = match stamp.rsplit_once(' ') {
        Some((date, clock)) => (Some(date), clock),
        None => (None, stamp),
    };
    let mut parts = clock.split(['.', ',']).next()?.split(':');
    let mut part = |limit: i64| {
        let part = parts.next().filter(|part| part.len() == 2)?;
        part.parse::<i64>()
            .ok()
            .filter(|value| (0..limit).contains(value))
    };
    let (hours, minutes, seconds) = (part(24)?, part(60)?, part(60)?);
    let day = date.and_then(|date| {
        let digits: String =
            date.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok().filter(|day| (1..=31).contains(day))
    });
    Some((hours * 3600 + minutes * 60 + seconds, day))
}

/// Reads the lines of a log, or `None` when none of them has a time.
pub fn scan_log(mut log: impl BufRead) -> std::io::Result<Option<LogScan>> {
    let mut scan: Option<LogScan> = None;
    let mut stopped = false;
    let mut bytes = Vec::new();
    while log.read_until(b'\n', &mut bytes)? > 0 {
        let line = String::from_utf8_lossy(&bytes);
        let line = line.trim_end();
        stopped |= LAST_WORDS.iter().any(|words| line.ends_with(words))
            || line.contains(EULA_REFUSED);
        if let Some((time, day)) = line_time(line) {
            let known = scan.get_or_insert(LogScan {
                first: time,
                last: time,
                day_of_month: None,
                stopped: false,
            });
            known.last = time;
            known.day_of_month = day.or(known.day_of_month);
        }
        bytes.clear();
    }
    Ok(scan.map(|scan| LogScan { stopped, ..scan }))
}

impl LogScan {
    fn seconds(self) -> i64 {
        (self.last - self.first).rem_euclid(DAY)
    }

    /// How far the clock of the host is ahead of UTC, for a log that was last
    /// written at `modified`.
    pub fn zone(self, modified: i64) -> i64 {
        let ahead = (self.last - modified).rem_euclid(DAY);
        let ahead = (ahead + ZONE_STEP / 2).div_euclid(ZONE_STEP) * ZONE_STEP;
        if ahead > HALF_DAY { ahead - DAY } else { ahead }
    }
}

/// The part of a run that one log covers. A log ends when the server stops,
/// and also at midnight while it goes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunLog {
    start: i64,
    end: i64,
    day: i64,
    stopped: bool,
}

impl RunLog {
    /// The log the server writes now or wrote last.
    pub fn latest(scan: LogScan, modified: i64) -> Self {
        Self {
            start: modified - scan.seconds(),
            end: modified,
            day: (modified + scan.zone(modified)).div_euclid(DAY),
            stopped: scan.stopped,
        }
    }

    /// A log named after `date` that was archived at `archived`, on a host
    /// whose clock is `zone` seconds ahead of UTC.
    pub fn archived(
        scan: LogScan,
        date: NaiveDate,
        zone: i64,
        archived: i64,
    ) -> Self {
        let date = scan
            .day_of_month
            .and_then(|day| {
                date.iter_days()
                    .rev()
                    .take(31)
                    .find(|date| date.day() == day)
            })
            .unwrap_or(date);
        let midnight =
            date.and_time(chrono::NaiveTime::MIN).and_utc().timestamp();
        let mut end = midnight + scan.last - zone;
        if end > archived + STOP_SLACK {
            end -= DAY;
        }
        Self {
            start: end - scan.seconds(),
            end,
            day: (end + zone).div_euclid(DAY),
            stopped: scan.stopped,
        }
    }

    /// A log that could not be read: the server may have run at any time
    /// between `after` and `archived`.
    pub fn unreadable(after: i64, archived: i64) -> Self {
        Self {
            start: after,
            end: archived,
            day: archived.div_euclid(DAY),
            stopped: true,
        }
    }
}

/// The times at which a server ran or may have run.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunTimes {
    spans: Vec<(i64, i64)>,
}

impl RunTimes {
    /// A server that left no log has never run.
    pub fn never() -> Self {
        Self::default()
    }

    /// Nothing is known, so the server may have run at any time.
    pub fn unknown() -> Self {
        Self::between(i64::MIN, i64::MAX)
    }

    pub fn between(start: i64, end: i64) -> Self {
        Self {
            spans: vec![(start, end)],
        }
    }

    /// The runs that `logs` cover. After a log that does not show the server
    /// stopping, it counts as running until the next log starts. A second log
    /// on the same day is the exception: only a new start opens one, so the
    /// run before it ended with its log.
    pub fn from_logs(mut logs: Vec<RunLog>) -> Self {
        logs.sort_by_key(|log| (log.start, log.end));
        let spans = logs
            .iter()
            .enumerate()
            .map(|(position, log)| {
                let next = logs.get(position + 1);
                let ended =
                    log.stopped || next.is_some_and(|next| next.day == log.day);
                let end = match next {
                    _ if ended => log.end.saturating_add(STOP_SLACK),
                    Some(next) => next.start,
                    None => i64::MAX,
                };
                (log.start.saturating_sub(START_SLACK), end)
            })
            .collect();
        Self { spans }
    }

    /// Whether the server may have been running at `time`. A time that is not
    /// known may fall in any run.
    pub fn may_include(&self, time: Option<i64>) -> bool {
        match time {
            Some(time) => self
                .spans
                .iter()
                .any(|(start, end)| (*start..=*end).contains(&time)),
            None => !self.spans.is_empty(),
        }
    }

    pub fn any_after(&self, time: i64) -> bool {
        self.spans.iter().any(|(_, end)| *end >= time)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(log: &str) -> LogScan {
        scan_log(log.as_bytes()).unwrap().unwrap()
    }

    fn at(text: &str) -> i64 {
        chrono::DateTime::parse_from_rfc3339(text)
            .unwrap()
            .timestamp()
    }

    const DATED: &str = "[02:32:28] [main/INFO]: ModLauncher running
[21dez.2026 03:38:36.565] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: Stopping server
java.lang.IllegalStateException: a trace has no time
[21dez.2026 03:38:36.746] [Server thread/INFO] [x/]: bye
";
    const PLAIN: &str = "[15:08:29] [main/INFO]: Loading
[15:59:38] [Server thread/INFO]: <Someone> Stopping server?
";

    #[test]
    fn runs_are_placed_in_time_from_the_clock_of_the_host() {
        let latest_end = at("2026-12-21T15:59:38-03:00");
        let latest = scan(PLAIN);
        let zone = latest.zone(latest_end);
        assert_eq!(zone, -3 * 3600);
        assert_eq!(
            scan("[05:00:00] a").zone(at("2026-12-20T23:30:00Z")),
            19_800
        );

        let date = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
        let archived = at("2026-12-21T15:08:29-03:00");
        let first = RunLog::archived(scan(DATED), date, zone, archived);
        assert_eq!(first.start, at("2026-12-21T02:32:28-03:00"));
        assert_eq!(first.end, at("2026-12-21T03:38:36-03:00"));
        assert!(first.stopped);

        let times = RunTimes::from_logs(vec![
            RunLog::latest(latest, latest_end),
            first,
        ]);
        for (time, running) in [
            ("2026-12-21T02:00:00-03:00", false),
            ("2026-12-21T03:00:00-03:00", true),
            ("2026-12-21T12:00:00-03:00", false),
            ("2026-12-21T15:30:00-03:00", true),
            ("2026-12-21T20:00:00-03:00", true),
        ] {
            assert_eq!(times.may_include(Some(at(time))), running, "{time}");
        }
    }

    #[test]
    fn a_run_goes_on_past_midnight_and_a_killed_one_ends_at_the_next_start() {
        let log = |start: i64, end: i64, stopped: bool| RunLog {
            start,
            end,
            day: end.div_euclid(DAY),
            stopped,
        };
        let past_midnight = RunTimes::from_logs(vec![
            log(DAY - 9_000, DAY - 8_000, false),
            log(DAY + 9_000, DAY + 9_500, true),
        ]);
        assert!(past_midnight.may_include(Some(DAY)));
        assert!(!past_midnight.may_include(Some(DAY + 20_000)));

        let killed = RunTimes::from_logs(vec![
            log(1_000, 2_000, false),
            log(9_000, 9_500, true),
        ]);
        assert!(killed.may_include(Some(1_500)));
        assert!(!killed.may_include(Some(5_000)));
    }

    #[test]
    fn a_log_without_times_tells_nothing() {
        assert_eq!(scan_log(&b"no time\n[Server] 12:00\n"[..]).unwrap(), None);
    }
}
