//! stderr logger which doesn't tear an active progress bar.

use std::sync::Mutex;

use indicatif::ProgressBar;
use log::{Level, LevelFilter, Log, Metadata, Record};

static PROGRESS: Mutex<Option<ProgressBar>> = Mutex::new(None);

struct Logger;

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let level = match record.level() {
            Level::Error => "ERROR",
            Level::Warn => "WARNING",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
            Level::Trace => "NOTSET",
        };
        let line = format!("{level}:gitfame:{}", record.args());
        match PROGRESS.lock().ok().as_deref().and_then(Option::as_ref) {
            Some(bar) => bar.suspend(|| eprintln!("{line}")),
            None => eprintln!("{line}"),
        }
    }

    fn flush(&self) {}
}

/// Python logging level name to filter
pub fn level(name: &str) -> LevelFilter {
    match name.to_uppercase().as_str() {
        "FATAL" | "CRITICAL" | "ERROR" => LevelFilter::Error,
        "WARN" | "WARNING" => LevelFilter::Warn,
        "DEBUG" => LevelFilter::Debug,
        "NOTSET" => LevelFilter::Trace,
        _ => LevelFilter::Info,
    }
}

pub fn init(level: LevelFilter) {
    if log::set_logger(&Logger).is_ok() {
        log::set_max_level(level);
    }
}

/// Route log lines around `bar` while it is shown
pub fn set_progress(bar: Option<ProgressBar>) {
    if let Ok(mut p) = PROGRESS.lock() {
        *p = bar;
    }
}
