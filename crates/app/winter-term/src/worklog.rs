//! Where the window's thread spends its time, always recorded: each turn of
//! the event loop is split into stages, and each period's stages are added
//! up, so a window that grew slow says what it was doing. A busy period ends
//! as an entry in `time.log`, which outlives a reload.
//!
//! Recording costs a clock read and a map lookup a stage, and nothing while
//! the window waits.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use winter_date::DateTime;

// ========================================================================
// Constants
// ========================================================================

/// The log's name in the state directory, and the one before it.
const FILE_NAME: &str = "time.log";
const OLD_FILE_NAME: &str = "time.log.old";

/// How large the log grows before it is set aside for a new one.
const MAX_BYTES: u64 = 512 * 1024;

/// How long a period runs: long enough that a day is a short read, short
/// enough to show when a slowdown began.
const PERIOD: Duration = Duration::from_secs(10 * 60);

/// How long the thread works in a period for it to be worth an entry: a
/// hundredth of [`PERIOD`].
const WORTH_LOGGING: Duration = Duration::from_secs(6);

/// How many stages an entry lists, the longest first.
const STAGES_LISTED: usize = 10;

/// How long a turn runs before it is counted as late: a frame at 60 Hz.
const LATE_TURN: Duration = Duration::from_millis(16);

// ========================================================================
// Data Structures
// ========================================================================

/// The time spent since the period under way began.
pub(crate) struct Worklog {
    /// When the period began, by the wall clock.
    at: DateTime,
    /// When the period began.
    began: Instant,
    /// The thread's processor time as the period began, where it is known.
    cpu: Option<Duration>,
    /// How many turns ran past [`LATE_TURN`].
    late: u64,
    /// The longest turn.
    longest: Duration,
    /// The stage under way and when it began, `None` while the window waits.
    running: Option<(Stage, Instant)>,
    /// The time each stage took.
    stages: BTreeMap<Stage, Spent>,
    /// How many turns there were.
    turns: u64,
}

/// One kind of work: a step of the loop, and the page it was done for where
/// that says more.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Stage {
    /// What is done, in a few words.
    name: &'static str,
    /// The page or editor it is done for, by its type's name.
    page: Option<&'static str>,
}

/// What a stage took over a period.
#[derive(Clone, Copy, Debug, Default)]
struct Spent {
    /// The longest it ran at once.
    longest: Duration,
    /// How many times it ran.
    times: u64,
    /// All of it.
    total: Duration,
}

// ========================================================================
// Spent Implementations
// ========================================================================

impl Spent {
    /// Add one run that took `took`.
    fn add(&mut self, took: Duration) {
        self.longest = self.longest.max(took);
        self.times += 1;
        self.total += took;
    }
}

// ========================================================================
// Stage Implementations
// ========================================================================

impl Stage {
    /// The stage `name`, done for no page in particular.
    pub(crate) fn new(name: &'static str) -> Self {
        Self { name, page: None }
    }

    /// The stage `name`, done for the page whose type is `page`.
    pub(crate) fn for_page(name: &'static str, page: &'static str) -> Self {
        Self {
            name,
            page: Some(page),
        }
    }

    /// The stage in words: `job reply (GitEditor)`.
    pub(crate) fn describe(&self) -> String {
        match self.page {
            Some(page) => {
                let short = page.rsplit("::").next().unwrap_or(page);
                format!("{} ({})", self.name, short.trim_end_matches('>'))
            }
            None => self.name.to_string(),
        }
    }
}

// ========================================================================
// Worklog Implementations
// ========================================================================

impl Worklog {
    /// An empty period beginning at `now`, the thread having used `cpu`.
    pub(crate) fn new(now: Instant, cpu: Option<Duration>) -> Self {
        Self {
            at: DateTime::now_local(),
            began: now,
            cpu,
            late: 0,
            longest: Duration::ZERO,
            running: None,
            stages: BTreeMap::new(),
            turns: 0,
        }
    }

    /// End the stage under way at `now` and begin `stage`, or none as the
    /// window waits. Hands back the stage ended and how long it ran.
    pub(crate) fn enter(
        &mut self,
        stage: Option<Stage>,
        now: Instant,
    ) -> Option<(Stage, Duration)> {
        let ended = self
            .running
            .take()
            .map(|(ended, began)| (ended, now.saturating_duration_since(began)));
        if let Some((ended, took)) = ended {
            self.stages.entry(ended).or_default().add(took);
        }
        self.running = stage.map(|stage| (stage, now));
        ended
    }

    /// The stage under way.
    pub(crate) fn running(&self) -> Option<Stage> {
        self.running.map(|(stage, _)| stage)
    }

    /// Count a turn that ran for `took`.
    pub(crate) fn count_turn(&mut self, took: Duration) {
        self.turns += 1;
        self.late += u64::from(took >= LATE_TURN);
        self.longest = self.longest.max(took);
    }

    /// Whether the period has run its time by `now`.
    pub(crate) fn is_over(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.began) >= PERIOD
    }

    /// Whether the thread worked enough for the period to be logged.
    pub(crate) fn is_worth_logging(&self) -> bool {
        self.busy() >= WORTH_LOGGING
    }

    /// How long the thread worked, whether it ran or waited for a processor.
    fn busy(&self) -> Duration {
        self.stages.values().map(|spent| spent.total).sum()
    }

    /// The period until `now` as an entry: one line for the whole, `held`
    /// (what the window had open) at its end, then the stages that took
    /// longest. `cpu` is the thread's processor time by then, if it is known.
    pub(crate) fn describe(&self, now: Instant, cpu: Option<Duration>, held: &str) -> String {
        let length = now.saturating_duration_since(self.began);
        let share = |part: Duration| 100.0 * part.as_secs_f64() / length.as_secs_f64().max(1e-9);
        let ms = |took: Duration| took.as_secs_f64() * 1000.0;
        let ran = match (self.cpu, cpu) {
            (Some(before), Some(after)) => {
                let ran = share(after.saturating_sub(before));
                format!(" ({ran:.1}% on a processor)")
            }
            (None, _) | (_, None) => String::new(),
        };
        let mut out = format!(
            "{}, {:.1} min: {:.1}% busy{ran}, {} turns, {} over {} ms, longest {:.0} ms",
            self.at.format("%Y-%m-%d %H:%M"),
            length.as_secs_f64() / 60.0,
            share(self.busy()),
            self.turns,
            self.late,
            LATE_TURN.as_millis(),
            ms(self.longest),
        );
        if !held.is_empty() {
            let _ = write!(out, "; {held}");
        }
        out.push('\n');
        let mut ranked: Vec<(&Stage, &Spent)> = self.stages.iter().collect();
        ranked.sort_by_key(|(_, spent)| std::cmp::Reverse(spent.total));
        for (stage, spent) in ranked.into_iter().take(STAGES_LISTED) {
            let _ = writeln!(
                out,
                "  {:>5.1}% {:>8.2} s {:>8} times, {:>7.1} ms at most  {}",
                share(spent.total),
                spent.total.as_secs_f64(),
                spent.times,
                ms(spent.longest),
                stage.describe(),
            );
        }
        out
    }
}

// ========================================================================
// Functions
// ========================================================================

/// Where the log is, when there is a state directory to put it in.
pub fn path() -> Option<PathBuf> {
    crate::paths::state_file(FILE_NAME)
}

/// Append `entry` to the log, setting a full one aside first. Whatever goes
/// wrong is let go: a log is never worth a notice.
pub(crate) fn append(entry: &str) {
    let (Some(path), Some(old)) = (path(), crate::paths::state_file(OLD_FILE_NAME)) else {
        return;
    };
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() > MAX_BYTES) {
        let _ = std::fs::rename(&path, old);
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = file.write_all(entry.as_bytes());
    }
}

/// The memory this process holds, in MB, where the system says.
pub(crate) fn memory_mb() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?;
    let kilobytes: u64 = line.trim().strip_suffix(" kB")?.parse().ok()?;
    Some(kilobytes / 1024)
}

/// The processor time the calling thread has used, where the system says.
#[cfg(unix)]
#[allow(unsafe_code)]
pub(crate) fn thread_cpu() -> Option<Duration> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` writes one `timespec` through the pointer,
    // which is to a live, exclusively borrowed one.
    let answer = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut time) };
    let (seconds, nanos) = (time.tv_sec.try_into().ok()?, time.tv_nsec.try_into().ok()?);
    (answer == 0).then(|| Duration::new(seconds, nanos))
}

/// The processor time the calling thread has used, where the system says.
#[cfg(not(unix))]
pub(crate) fn thread_cpu() -> Option<Duration> {
    None
}

// ========================================================================
// Tests
// ========================================================================

#[cfg(test)]
mod tests {
    use super::*;

    const READ: Stage = Stage {
        name: "read",
        page: None,
    };

    #[test]
    fn test_each_stage_is_charged_its_own_time_and_waiting_is_charged_to_none() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let draw = Stage::for_page("draw page", "winter_git::GitEditor");
        let mut log = Worklog::new(start, Some(Duration::ZERO));
        log.enter(Some(READ), at(0));
        assert_eq!(
            log.enter(Some(draw), at(100)),
            Some((READ, Duration::from_millis(100)))
        );
        log.enter(None, at(400));
        // Six hundred milliseconds of waiting, then more reading.
        assert_eq!(log.enter(Some(READ), at(1000)), None);
        log.enter(None, at(1050));
        log.count_turn(Duration::from_millis(400));
        log.count_turn(Duration::from_millis(5));

        let text = log.describe(at(2000), Some(Duration::from_millis(200)), "3 terminals");
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines[0].contains("22.5% busy (10.0% on a processor), 2 turns, 1 over 16 ms"),
            "{text}"
        );
        assert!(lines[0].ends_with("longest 400 ms; 3 terminals"), "{text}");
        assert!(
            lines[1].contains("15.0%") && lines[1].ends_with("draw page (GitEditor)"),
            "the longest first: {text}"
        );
        assert!(
            lines[2].contains("2 times") && lines[2].contains("100.0 ms at most  read"),
            "{text}"
        );
    }

    #[test]
    fn test_a_quiet_period_is_not_worth_an_entry() {
        let start = Instant::now();
        let mut log = Worklog::new(start, None);
        log.enter(Some(READ), start);
        log.enter(None, start + WORTH_LOGGING / 2);
        assert!(log.is_over(start + PERIOD) && !log.is_worth_logging());
        log.enter(Some(READ), start);
        log.enter(None, start + WORTH_LOGGING / 2);
        assert!(log.is_worth_logging());
    }
}
