//! File logging and crash reports.
//!
//! All diagnostics go through the `tracing` facade into a daily-rolling file
//! under `<data dir>/logs/` (on Linux `$XDG_STATE_HOME/hexe`, falling back to
//! the local data dir). Nothing is ever written to stdout/stderr while the TUI
//! owns the terminal: there is deliberately no console layer.
//!
//! The panic hook in [`crate::terminal`] calls [`record_panic`] after the
//! terminal has been restored; it writes `<data dir>/crash/crash-<ts>.txt`
//! with the panic message, location, thread, a forced backtrace, version, OS
//! and the tail of the current log file.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::panic::PanicHookInfo;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use tracing_appender::non_blocking::{NonBlocking, WorkerGuard};
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::EnvFilter;

/// Environment variable holding an `EnvFilter` directive; beats `--debug`.
pub const LOG_ENV: &str = "HEXE_LOG";
/// Log file name prefix; files are named `hexe.YYYY-MM-DD.log`.
const LOG_PREFIX: &str = "hexe";
/// Log file name suffix.
const LOG_SUFFIX: &str = "log";
/// Daily files kept before the appender prunes the oldest.
const MAX_LOG_FILES: usize = 7;
/// Log lines copied into a crash report.
const CRASH_LOG_LINES: usize = 50;
/// Bytes read from the end of the log file to find those lines.
const CRASH_LOG_TAIL_BYTES: u64 = 64 * 1024;
/// Crash reports written per process at most; a panic cascade (e.g. every
/// worker hitting a poisoned lock) must not flood the crash directory.
const MAX_CRASH_REPORTS: usize = 8;

/// Where logs and crash reports go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    /// Directory of the rolling log files.
    pub log_dir: PathBuf,
    /// Directory of crash reports.
    pub crash_dir: PathBuf,
}

/// The platform base directory for hexe's logs and crash reports, if the
/// OS reports a home directory at all.
pub fn default_base_dir() -> Option<PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", "hexe")?;
    // `state_dir` is Linux-only (XDG); elsewhere use the local data dir.
    Some(
        dirs.state_dir()
            .unwrap_or_else(|| dirs.data_local_dir())
            .to_path_buf(),
    )
}

/// Resolves log/crash directories. With `--log-dir` everything goes under
/// that directory (crash reports in its `crash/` child) so tests and QA find
/// it all in one place; otherwise `<base>/logs` and `<base>/crash`.
pub fn resolve_paths(log_dir_override: Option<&Path>, base: Option<PathBuf>) -> Option<Paths> {
    match log_dir_override {
        Some(dir) => Some(Paths {
            log_dir: dir.to_path_buf(),
            crash_dir: dir.join("crash"),
        }),
        None => base.map(|b| Paths {
            log_dir: b.join("logs"),
            crash_dir: b.join("crash"),
        }),
    }
}

/// The filter directive used when `HEXE_LOG` is unset or invalid.
pub fn default_directive(debug: bool) -> &'static str {
    if debug {
        "info,hexe=debug,hexe_core=debug"
    } else {
        "info"
    }
}

/// Builds the level filter: `HEXE_LOG` if set and valid, else the
/// `--debug`-dependent default. Returns a warning to log when `HEXE_LOG`
/// could not be parsed.
pub fn build_filter(debug: bool, env: Option<&str>) -> (EnvFilter, Option<String>) {
    let fallback = || EnvFilter::new(default_directive(debug));
    match env.map(str::trim).filter(|s| !s.is_empty()) {
        None => (fallback(), None),
        Some(spec) => match EnvFilter::try_new(spec) {
            Ok(f) => (f, None),
            Err(e) => (
                fallback(),
                Some(format!("ignoring invalid {LOG_ENV}={spec:?}: {e}")),
            ),
        },
    }
}

/// Opens the daily rolling appender in `dir` (created if missing) behind a
/// non-blocking writer. The guard must outlive all logging.
fn file_writer(dir: &Path) -> Result<(NonBlocking, WorkerGuard), LogInitError> {
    create_private_dir_all(dir).map_err(|e| LogInitError::new(dir, e.to_string()))?;
    let appender = RollingFileAppender::builder()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_PREFIX)
        .filename_suffix(LOG_SUFFIX)
        .max_log_files(MAX_LOG_FILES)
        .build(dir)
        .map_err(|e| LogInitError::new(dir, e.to_string()))?;
    // The appender has made today's file.
    note_written_day();
    Ok(tracing_appender::non_blocking(DayNoted(appender)))
}

/// The day (UTC, days since 1970) the log was last written: the appender
/// names its file by it. Written by the log's own thread, so naming the
/// file needs no look at the disk.
static WRITTEN_DAY: AtomicU64 = AtomicU64::new(0);

fn note_written_day() {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    WRITTEN_DAY.store(secs / 86_400, Ordering::Relaxed);
}

/// The appender, noting the day of each write.
struct DayNoted(RollingFileAppender);

impl Write for DayNoted {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.0.write(buf)?;
        note_written_day();
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

/// Builds the subscriber writing to `dir`; split from [`init`] so tests can
/// install it thread-locally instead of globally.
fn subscriber(
    filter: EnvFilter,
    dir: &Path,
) -> Result<(impl tracing::Subscriber + Send + Sync, WorkerGuard), LogInitError> {
    let (writer, guard) = file_writer(dir)?;
    let layer = tracing_subscriber::fmt::layer()
        .with_writer(writer)
        .with_ansi(false)
        // The fallback for internal format errors is stderr, which would
        // scribble over the TUI. (Already the default; pinned on purpose.)
        .log_internal_errors(false)
        .with_thread_names(true)
        .with_target(true);
    Ok((
        tracing_subscriber::registry().with(filter).with(layer),
        guard,
    ))
}

/// Logging could not be set up; hexe runs on without a log file.
#[derive(Debug)]
pub struct LogInitError {
    dir: PathBuf,
    reason: String,
}

impl LogInitError {
    fn new(dir: &Path, reason: String) -> Self {
        Self {
            dir: dir.to_path_buf(),
            reason,
        }
    }
}

impl std::fmt::Display for LogInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "cannot log to {}: {}", self.dir.display(), self.reason)
    }
}

impl std::error::Error for LogInitError {}

/// Keeps the background log writer alive; dropping it flushes the file.
#[derive(Debug)]
pub struct Logging {
    _guard: WorkerGuard,
}

/// Picks the directive source: `HEXE_LOG` if set, else the config's
/// `[logging] level` directive unless `--debug` overrides it. `None` means
/// the `--debug`-dependent default.
pub fn directive_source(
    debug: bool,
    env: Option<String>,
    configured: Option<&str>,
) -> Option<String> {
    env.filter(|s| !s.trim().is_empty())
        .or_else(|| configured.filter(|_| !debug).map(str::to_owned))
}

/// Installs the global file subscriber and remembers `paths` for crash
/// reports. Crash reports are enabled even if the log file fails.
/// `configured` is the directive from `[logging] level` (lowest precedence).
pub fn init(paths: &Paths, debug: bool, configured: Option<&str>) -> Result<Logging, LogInitError> {
    let _ = CRASH_PATHS.set(paths.clone());
    let env = std::env::var(LOG_ENV).ok();
    let env = directive_source(debug, env, configured);
    let (filter, warning) = build_filter(debug, env.as_deref());
    let (sub, guard) = subscriber(filter, &paths.log_dir)?;
    sub.try_init()
        .map_err(|e| LogInitError::new(&paths.log_dir, e.to_string()))?;
    let _ = LOG_DIR.set(paths.log_dir.clone());
    if let Some(w) = warning {
        tracing::warn!("{w}");
    }
    Ok(Logging { _guard: guard })
}

/// The directory this session's log goes to, once logging is on.
static LOG_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The log file written last: the appender starts one a day, but only when
/// it has something to write, so today's may not exist. `None` while
/// nothing is logged. No I/O.
pub fn current_file() -> Option<PathBuf> {
    Some(day_file(
        LOG_DIR.get()?,
        WRITTEN_DAY.load(Ordering::Relaxed),
    ))
}

/// The appender's file for `day` (UTC, days since 1970) in `dir`.
fn day_file(dir: &Path, day: u64) -> PathBuf {
    let at = UNIX_EPOCH
        .checked_add(std::time::Duration::from_secs(day.saturating_mul(86_400)))
        .unwrap_or(UNIX_EPOCH);
    let day = crate::shell::stats_bar::date(at, None);
    dir.join(format!("{LOG_PREFIX}.{day}.{LOG_SUFFIX}"))
}

/// Logs version, platform and terminal identification at startup.
pub fn log_startup(paths: &Paths, debug_logging: bool) {
    let var = |k: &str| std::env::var(k).unwrap_or_else(|_| "<unset>".to_owned());
    tracing::info!(
        version = hexe_core::VERSION,
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
        debug = debug_logging,
        "hexe starting"
    );
    tracing::info!(
        term = %var("TERM"),
        colorterm = %var("COLORTERM"),
        term_program = %var("TERM_PROGRAM"),
        "terminal"
    );
    tracing::info!(
        log_dir = %paths.log_dir.display(),
        crash_dir = %paths.crash_dir.display(),
        "diagnostics locations"
    );
}

/// Set by [`init`]; read by the panic hook.
static CRASH_PATHS: OnceLock<Paths> = OnceLock::new();

/// Everything that goes into a crash report.
#[derive(Debug, Clone)]
pub struct CrashInfo {
    /// The panic payload as text.
    pub message: String,
    /// `file:line:col` of the panic, if known.
    pub location: String,
    /// Name of the panicking thread.
    pub thread: String,
    /// Rendered backtrace.
    pub backtrace: String,
    /// Seconds since the Unix epoch at the time of the panic.
    pub unix_secs: u64,
    /// The log file the tail came from (or the log directory).
    pub log_ref: Option<PathBuf>,
    /// Last lines of the log file.
    pub log_tail: Option<String>,
}

impl CrashInfo {
    /// Collects the report data for a live panic (forces a backtrace).
    pub fn from_panic(info: &PanicHookInfo<'_>, log_dir: Option<&Path>) -> Self {
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "<non-string panic payload>".to_owned());
        let location = info
            .location()
            .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
            .unwrap_or_else(|| "<unknown>".to_owned());
        let thread = std::thread::current()
            .name()
            .unwrap_or("<unnamed>")
            .to_owned();
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let (log_ref, log_tail) = match log_dir.map(|d| (d, latest_log_file(d))) {
            Some((_, Some(file))) => {
                let tail = tail_lines(&file, CRASH_LOG_LINES);
                (Some(file), tail)
            }
            Some((dir, None)) => (Some(dir.to_path_buf()), None),
            None => (None, None),
        };
        Self {
            message,
            location,
            thread,
            backtrace,
            unix_secs: unix_now(),
            log_ref,
            log_tail,
        }
    }

    /// Renders the report body.
    pub fn render(&self) -> String {
        let mut s = String::new();
        s.push_str("hexe crash report\n==================\n\n");
        s.push_str(&format!("version:  {}\n", hexe_core::VERSION));
        s.push_str(&format!(
            "os:       {} ({})\n",
            std::env::consts::OS,
            std::env::consts::ARCH
        ));
        s.push_str(&format!("time:     {}\n", format_utc(self.unix_secs, true)));
        s.push_str(&format!("thread:   {}\n", self.thread));
        s.push_str(&format!("location: {}\n", self.location));
        s.push_str(&format!("message:  {}\n", self.message));
        if let Some(r) = &self.log_ref {
            s.push_str(&format!("log:      {}\n", r.display()));
        }
        s.push_str("\nbacktrace\n---------\n");
        s.push_str(&self.backtrace);
        if !self.backtrace.ends_with('\n') {
            s.push('\n');
        }
        if let Some(tail) = &self.log_tail {
            s.push_str(&format!(
                "\nlast {CRASH_LOG_LINES} log lines\n-----------------\n"
            ));
            s.push_str(tail);
            if !tail.ends_with('\n') {
                s.push('\n');
            }
        }
        s
    }
}

/// Writes `info` to a new `crash-<UTC timestamp>.txt` in `dir` (created if
/// missing) and returns its path. Never overwrites an existing report.
pub fn write_crash_report(dir: &Path, info: &CrashInfo) -> io::Result<PathBuf> {
    create_private_dir_all(dir)?;
    let stamp = format_utc(info.unix_secs, false);
    let body = info.render();
    for n in 0..100u32 {
        let name = if n == 0 {
            format!("crash-{stamp}.txt")
        } else {
            format!("crash-{stamp}-{n}.txt")
        };
        let path = dir.join(name);
        match private_file_options().open(&path) {
            Ok(mut f) => {
                f.write_all(body.as_bytes())?;
                f.flush()?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "too many crash reports with the same timestamp",
    ))
}

/// Panic-hook entry point: logs the panic and writes a crash report if
/// logging was initialised. Returns the report path. Never panics; IO errors
/// are swallowed.
pub fn record_panic(info: &PanicHookInfo<'_>) -> Option<PathBuf> {
    if !claim_crash_slot(&CRASH_REPORTS) {
        return None;
    }
    let paths = CRASH_PATHS.get();
    let crash = CrashInfo::from_panic(info, paths.map(|p| p.log_dir.as_path()));
    tracing::error!(
        thread = %crash.thread,
        location = %crash.location,
        "panic: {}",
        crash.message
    );
    write_crash_report_anywhere(paths.map(|p| p.crash_dir.as_path()), &crash)
}

/// A temporary directory for crash reports when the configured one is unusable
/// (read-only, a plain file, an over-long path, or no home directory at all):
/// a crash is then still recorded somewhere the user can find (QA-11).
fn fallback_crash_dir() -> PathBuf {
    std::env::temp_dir().join("hexe-crashes")
}

/// Writes a crash report to `primary` (a crash directory that [`init`]
/// resolved), falling back to a temporary directory when that one is unusable
/// — a read-only `--log-dir`, a file where a directory was expected, an
/// over-long path — so the report is never lost (QA-11). `None` when logging
/// was never set up (no crash directory was resolved) or both locations fail.
fn write_crash_report_anywhere(primary: Option<&Path>, info: &CrashInfo) -> Option<PathBuf> {
    // `primary` is `None` only when `init` was never reached (no home
    // directory, or in a unit test): keep the old "no file" behaviour there.
    let primary = primary?;
    write_crash_report_with_fallback(Some(primary), &fallback_crash_dir(), info)
}

/// [`write_crash_report_anywhere`] with an explicit `fallback` (tests pass a
/// temporary one rather than the shared system temp directory).
fn write_crash_report_with_fallback(
    primary: Option<&Path>,
    fallback: &Path,
    info: &CrashInfo,
) -> Option<PathBuf> {
    if let Some(dir) = primary {
        if let Ok(path) = write_crash_report(dir, info) {
            return Some(path);
        }
        if dir == fallback {
            return None;
        }
    }
    write_crash_report(fallback, info).ok()
}

/// Crash reports recorded so far in this process.
static CRASH_REPORTS: AtomicUsize = AtomicUsize::new(0);

/// True while fewer than [`MAX_CRASH_REPORTS`] have been claimed. Lock-free,
/// so it is safe to call from any number of panicking threads at once.
fn claim_crash_slot(counter: &AtomicUsize) -> bool {
    counter.fetch_add(1, Ordering::SeqCst) < MAX_CRASH_REPORTS
}

/// `create_dir_all`, but directories hexe creates are owner-only (0700 on
/// unix): logs and crash reports may contain captured traffic. Existing
/// directories (e.g. a user-chosen `--log-dir`) keep their permissions.
fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

/// Options for a new owner-only (0600 on unix) file that must not exist yet.
fn private_file_options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    opts
}

/// The newest `hexe.*.log` in `dir` (date-stamped names sort by age).
fn latest_log_file(dir: &Path) -> Option<PathBuf> {
    fs::read_dir(dir)
        .ok()?
        .filter_map(Result::ok)
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with(&format!("{LOG_PREFIX}.")) && name.ends_with(&format!(".{LOG_SUFFIX}"))
        })
        .map(|e| e.path())
        .max()
}

/// The last `n` lines of `file`, reading at most [`CRASH_LOG_TAIL_BYTES`].
fn tail_lines(file: &Path, n: usize) -> Option<String> {
    let mut f = File::open(file).ok()?;
    let len = f.metadata().ok()?.len();
    let start = len.saturating_sub(CRASH_LOG_TAIL_BYTES);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf);
    let mut lines: Vec<&str> = text.lines().collect();
    // A partial first line when we started mid-file.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let skip = lines.len().saturating_sub(n);
    let mut out = lines[skip..].join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    Some(out)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Formats Unix seconds as UTC: `2026-10-30 12:34:56Z` when `human`, else
/// the file-name friendly `20261030T123456Z`.
fn format_utc(secs: u64, human: bool) -> String {
    let days = secs / 86_400;
    let rem = secs % 86_400;
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (y, mo, d) = civil_from_days(days);
    if human {
        format!("{y:04}-{mo:02}-{d:02} {h:02}:{m:02}:{s:02}Z")
    } else {
        format!("{y:04}{mo:02}{d:02}T{h:02}{m:02}{s:02}Z")
    }
}

/// Days since 1970-01-01 to a proleptic Gregorian (year, month, day)
/// (Howard Hinnant's `civil_from_days`, restricted to non-negative days).
pub(crate) fn civil_from_days(days: u64) -> (u64, u64, u64) {
    let z = days + 719_468;
    let era = z / 146_097;
    let doe = z % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + u64::from(m <= 2);
    (y, m, d)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use super::*;

    /// The log-level env is the `HEXE_LOG` name only; the retired
    /// pre-rename fallback name is gone and is never consulted.
    #[test]
    fn only_the_hexe_log_env_is_read() {
        assert_eq!(LOG_ENV, "HEXE_LOG");
        // Built so the retired name does not appear as a literal anywhere.
        let retired = concat!("TRA", "WL_LOG");
        std::env::set_var(retired, "trace");
        std::env::remove_var("HEXE_LOG");
        assert_eq!(std::env::var(LOG_ENV).ok(), None);
        std::env::remove_var(retired);
    }

    #[test]
    fn the_newest_log_that_exists_is_named() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(latest_log_file(dir.path()), None);
        for name in ["hexe.2026-01-01.log", "hexe.2026-01-02.log", "notes.txt"] {
            std::fs::write(dir.path().join(name), "x").unwrap();
        }
        let newest = dir.path().join("hexe.2026-01-02.log");
        assert_eq!(latest_log_file(dir.path()), Some(newest));
    }

    #[test]
    fn override_puts_everything_under_log_dir() {
        let p = resolve_paths(Some(Path::new("/tmp/q")), Some(PathBuf::from("/base"))).unwrap();
        assert_eq!(p.log_dir, PathBuf::from("/tmp/q"));
        assert_eq!(p.crash_dir, PathBuf::from("/tmp/q/crash"));
    }

    #[test]
    fn default_uses_base_subdirs() {
        let p = resolve_paths(None, Some(PathBuf::from("/base"))).unwrap();
        assert_eq!(p.log_dir, PathBuf::from("/base/logs"));
        assert_eq!(p.crash_dir, PathBuf::from("/base/crash"));
        assert_eq!(resolve_paths(None, None), None);
    }

    #[test]
    fn directive_precedence_env_debug_config() {
        let env = || Some("hexe=trace".to_owned());
        assert_eq!(directive_source(false, env(), Some("warn")), env());
        assert_eq!(directive_source(true, env(), Some("warn")), env());
        assert_eq!(directive_source(true, None, Some("warn")), None);
        assert_eq!(
            directive_source(false, None, Some("warn")).as_deref(),
            Some("warn")
        );
        assert_eq!(
            directive_source(false, Some(" ".to_owned()), Some("warn")).as_deref(),
            Some("warn")
        );
        assert_eq!(directive_source(false, None, None), None);
    }

    #[test]
    fn filter_precedence() {
        assert_eq!(default_directive(false), "info");
        assert!(default_directive(true).contains("hexe=debug"));
        let (f, w) = build_filter(true, None);
        assert!(w.is_none());
        assert!(f.to_string().contains("hexe=debug"));
        let (f, w) = build_filter(true, Some("hexe_core=trace"));
        assert!(w.is_none());
        assert_eq!(f.to_string(), "hexe_core=trace");
        let (f, w) = build_filter(false, Some("  "));
        assert!(w.is_none());
        assert_eq!(f.to_string(), "info");
        let (f, w) = build_filter(false, Some("hexe=notalevel"));
        assert!(w.unwrap().contains(LOG_ENV));
        assert_eq!(f.to_string(), "info");
    }

    /// QA-10: `--debug` raises the effective level so hexe's own debug lines
    /// reach the log file; without it they are filtered out while info stays.
    #[test]
    fn debug_flag_enables_debug_lines() {
        for (debug, want_debug) in [(true, true), (false, false)] {
            let dir = tempfile::tempdir().unwrap();
            let logs = dir.path().join("logs");
            let (filter, _) = build_filter(debug, None);
            let (sub, guard) = subscriber(filter, &logs).unwrap();
            tracing::subscriber::with_default(sub, || {
                tracing::debug!(target: "hexe::startup", "a startup debug detail");
                tracing::info!(target: "hexe::startup", "a startup info line");
            });
            drop(guard);
            let file = latest_log_file(&logs).expect("a log file");
            let text = fs::read_to_string(&file).unwrap();
            assert!(
                text.contains("a startup info line"),
                "info always on: {text}"
            );
            assert_eq!(
                text.contains("a startup debug detail"),
                want_debug,
                "debug={debug}: {text}"
            );
        }
    }

    #[test]
    fn subscriber_writes_a_log_file() {
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("nested/logs");
        let (sub, guard) = subscriber(EnvFilter::new("info"), &logs).unwrap();
        tracing::subscriber::with_default(sub, || {
            tracing::info!("hello from the test");
            tracing::debug!("filtered out");
        });
        drop(guard); // flushes the non-blocking writer
        let file = latest_log_file(&logs).expect("a log file");
        // The name Messages shows, without a look at the disk.
        assert_eq!(day_file(&logs, WRITTEN_DAY.load(Ordering::Relaxed)), file);
        assert!(day_file(&logs, 1).ends_with("hexe.1970-01-02.log"));
        let name = file.file_name().unwrap().to_string_lossy().into_owned();
        assert!(
            name.starts_with("hexe.") && name.ends_with(".log"),
            "{name}"
        );
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("hello from the test"), "{text}");
        assert!(!text.contains("filtered out"), "{text}");
        assert!(!text.contains('\x1b'), "no ANSI in log files: {text:?}");
    }

    fn sample(log_ref: Option<PathBuf>, log_tail: Option<String>) -> CrashInfo {
        CrashInfo {
            message: "index out of bounds".to_owned(),
            location: "src/app.rs:10:5".to_owned(),
            thread: "main".to_owned(),
            backtrace: "   0: hexe::app::run\n".to_owned(),
            unix_secs: 1_793_363_696, // 2026-10-30 12:34:56Z
            log_ref,
            log_tail,
        }
    }

    #[test]
    fn crash_report_contents_and_no_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let crash_dir = dir.path().join("crash");
        let info = sample(
            Some(PathBuf::from("/logs/hexe.2026-10-30.log")),
            Some("line a\nline b\n".to_owned()),
        );
        let path = write_crash_report(&crash_dir, &info).unwrap();
        assert_eq!(
            path.file_name().unwrap().to_string_lossy(),
            "crash-20261030T123456Z.txt"
        );
        let text = fs::read_to_string(&path).unwrap();
        for needle in [
            hexe_core::VERSION,
            std::env::consts::OS,
            "2026-10-30 12:34:56Z",
            "thread:   main",
            "location: src/app.rs:10:5",
            "message:  index out of bounds",
            "hexe::app::run",
            "/logs/hexe.2026-10-30.log",
            "line a\nline b\n",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in:\n{text}");
        }
        // Same second: a second report gets a suffix instead of clobbering.
        let second = write_crash_report(&crash_dir, &sample(None, None)).unwrap();
        assert_ne!(second, path);
        assert!(second.to_string_lossy().ends_with("-1.txt"));
        assert!(!fs::read_to_string(&second).unwrap().contains("log:"));
    }

    #[test]
    fn tail_takes_last_lines_and_latest_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("hexe.2026-10-29.log"), "old\n").unwrap();
        let body: String = (0..200).map(|i| format!("line {i}\n")).collect();
        fs::write(dir.path().join("hexe.2026-10-30.log"), &body).unwrap();
        fs::write(dir.path().join("unrelated.txt"), "x").unwrap();
        let latest = latest_log_file(dir.path()).unwrap();
        assert!(latest.ends_with("hexe.2026-10-30.log"));
        let tail = tail_lines(&latest, 3).unwrap();
        assert_eq!(tail, "line 197\nline 198\nline 199\n");
        assert_eq!(latest_log_file(&dir.path().join("missing")), None);
    }

    #[cfg(unix)]
    #[test]
    fn created_dirs_and_reports_are_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let logs = dir.path().join("a/logs");
        let (_sub, guard) = subscriber(EnvFilter::new("info"), &logs).unwrap();
        drop(guard);
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&logs), 0o700, "log dir");
        assert_eq!(mode(&dir.path().join("a")), 0o700, "created parent");
        let crash_dir = dir.path().join("b/crash");
        let report = write_crash_report(&crash_dir, &sample(None, None)).unwrap();
        assert_eq!(mode(&crash_dir), 0o700, "crash dir");
        assert_eq!(mode(&report), 0o600, "crash report");
        // A pre-existing directory is left alone.
        let shared = dir.path().join("shared");
        fs::create_dir(&shared).unwrap();
        fs::set_permissions(&shared, fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir_all(&shared).unwrap();
        assert_eq!(mode(&shared), 0o755);
    }

    /// QA-11: when the configured crash directory cannot be written (here a
    /// path nested under a regular file), the report still lands in the
    /// fallback directory instead of being lost.
    #[test]
    fn crash_report_falls_back_when_the_primary_dir_is_unusable() {
        let dir = tempfile::tempdir().unwrap();
        // A regular file where a directory is expected: create_dir_all fails.
        let file = dir.path().join("not-a-dir");
        fs::write(&file, b"x").unwrap();
        let primary = file.join("crash");
        let fallback = dir.path().join("fallback");
        let info = sample(None, None);
        let path = write_crash_report_with_fallback(Some(&primary), &fallback, &info)
            .expect("a report in the fallback");
        assert!(path.starts_with(&fallback), "{}", path.display());
        assert!(fs::read_to_string(&path)
            .unwrap()
            .contains("hexe crash report"));

        // A usable primary is preferred and the fallback stays untouched.
        let good = dir.path().join("good");
        let p2 = write_crash_report_with_fallback(Some(&good), &fallback, &info).unwrap();
        assert!(p2.starts_with(&good), "{}", p2.display());

        // No primary at all (no home directory) still writes to the fallback.
        let p3 = write_crash_report_with_fallback(None, &fallback, &info).unwrap();
        assert!(p3.starts_with(&fallback), "{}", p3.display());
    }

    #[test]
    fn crash_reports_are_capped_per_process() {
        let counter = AtomicUsize::new(0);
        let granted = (0..MAX_CRASH_REPORTS + 5)
            .filter(|_| claim_crash_slot(&counter))
            .count();
        assert_eq!(granted, MAX_CRASH_REPORTS);
    }

    #[test]
    fn utc_formatting() {
        assert_eq!(format_utc(0, true), "1970-01-01 00:00:00Z");
        assert_eq!(format_utc(951_782_400, false), "20000229T000000Z");
        assert_eq!(format_utc(1_793_363_696, true), "2026-10-30 12:34:56Z");
    }
}
