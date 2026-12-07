//! Minimal file logger: `%APPDATA%\trcc-rs\trcc.log`, truncated at each start. The app runs
//! elevated without a console, so this is where device and sensor errors end up.
//! `TRCC_LOG=debug|info|warn` sets the level (default info).

use std::fs::File;
use std::io::Write;
use std::sync::Mutex;

use log::{LevelFilter, Log, Metadata, Record};

struct FileLog(Mutex<File>);

impl Log for FileLog {
    fn enabled(&self, m: &Metadata) -> bool {
        m.level() <= log::max_level() && m.target().starts_with("trcc")
    }

    fn log(&self, r: &Record) {
        if self.enabled(r.metadata()) {
            let now = chrono::Local::now().format("%H:%M:%S%.3f");
            if let Ok(mut f) = self.0.lock() {
                let _ = writeln!(f, "{now} {:<5} {}: {}", r.level(), r.target(), r.args());
            }
        }
    }

    fn flush(&self) {
        if let Ok(mut f) = self.0.lock() {
            let _ = f.flush();
        }
    }
}

pub fn init() {
    let Some(dir) = std::env::var_os("APPDATA").map(|d| std::path::PathBuf::from(d).join("trcc-rs")) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(file) = File::create(dir.join("trcc.log")) else { return };
    let level = match std::env::var("TRCC_LOG").as_deref() {
        Ok("debug") => LevelFilter::Debug,
        Ok("warn") => LevelFilter::Warn,
        _ => LevelFilter::Info,
    };
    if log::set_boxed_logger(Box::new(FileLog(Mutex::new(file)))).is_ok() {
        log::set_max_level(level);
    }
}
