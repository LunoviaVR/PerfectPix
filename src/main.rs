//! PerfectPix: a screenshot tool for Windows with no dependencies.
#![windows_subsystem = "windows"]

mod app;
#[cfg(test)]
mod attack;
mod capture;
mod codec;
mod com;
mod gfx;
mod hdr;
mod history;
mod hotkey;
mod mp4;
mod naming;
mod ocr;
mod qr;
mod settings;
mod stitch;
mod sys;
mod text;
mod ui;
mod update;
mod win32;
mod window;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::{Builder, JoinHandle};

use app::controller;
#[cfg(test)]
#[global_allocator]
static MEMORY: attack::Counting = attack::Counting;
use win32::*;

const USAGE: &str = "PerfectPix understands these options:\n\n\
    --capture region | window | monitor | all | last | color |\n\
    \x20         record | scroll | text | code | ruler\n\
    --background\n\
    --quit\n\
    --data <folder>";

struct Args {
    dir: PathBuf,
    /// What to do, in the words `controller::request` knows.
    message: String,
}

fn parse(args: impl Iterator<Item = String>, default_dir: PathBuf) -> Option<Args> {
    let mut out = Args { dir: default_dir, message: "show".into() };
    let mut args = args;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--background" => out.message = "background".into(),
            "--quit" => out.message = "quit".into(),
            // From the version before: up to 0.4.0 it ends first, later ones hand over.
            "--updated" => out.message = "updated".into(),
            "--take-over" => out.message = "take-over".into(),
            "--capture" => out.message = args.next().filter(|m| hotkey::Action::from_key(m).is_some())?,
            "--data" => out.dir = std::path::absolute(args.next()?).ok()?,
            _ => return None,
        }
    }
    Some(out)
}

/// The message about a crash, while it is open.
static REPORT: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);

/// The app has no console, so a crash is written down and shown. Only the first one is shown,
/// since the app carries on if it can.
fn report_crashes(dir: &Path) {
    const MOST_BYTES: u64 = 1 << 20;
    let file = dir.join("crash.txt");
    std::panic::set_hook(Box::new(move |info| {
        if std::fs::metadata(&file).is_ok_and(|m| m.len() > MOST_BYTES) {
            let _ = std::fs::rename(&file, file.with_extension("old.txt"));
        }
        let t = sys::now();
        let line = format!(
            "{:04}-{:02}-{:02} {:02}:{:02}  {info}\n{}\n",
            t.year, t.month, t.day, t.hour, t.minute,
            std::backtrace::Backtrace::force_capture(),
        );
        let written = std::fs::OpenOptions::new().create(true).append(true).open(&file);
        let kept = written.and_then(|mut f| f.write_all(line.as_bytes())).is_ok();
        let place = if kept { format!("\n\nDetails were written to {}", file.display()) } else { String::new() };
        let text = format!("PerfectPix ran into a problem.\n\n{info}{place}");
        // On a thread of its own: here it would let other messages in, halfway through something.
        let Ok(mut report) = REPORT.try_lock() else { return };
        if report.is_none() {
            *report = Builder::new().spawn(move || sys::alert(0, &text)).ok();
        }
    }));
}

/// Before anything else is loaded: libraries come from Windows itself, never from the folder
/// the app is started in, and a missing drive is an error and not a question.
fn harden() {
    const SEARCH_SYSTEM32: u32 = 0x800;
    const FAIL_CRITICAL_ERRORS: u32 = 1;
    unsafe {
        SetDefaultDllDirectories(SEARCH_SYSTEM32);
        SetDllDirectoryW([0].as_ptr());
        SetErrorMode(FAIL_CRITICAL_ERRORS);
    }
}

fn main() {
    harden();
    let mut args = std::env::args().skip(1);
    if let (Some("--verify"), Some(version)) = (args.next().as_deref(), args.next()) {
        std::process::exit(update::answer(&version)); // an older version tries this one out
    }
    unsafe {
        // Per monitor, version 2: real pixels everywhere. Must come before any window.
        SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2);
        CoInitializeEx(std::ptr::null(), 2); // single-threaded apartment, for the file dialogs
    }
    let Some(args) = parse(std::env::args().skip(1), sys::app_data().join("PerfectPix")) else {
        return sys::alert(0, USAGE);
    };
    if args.message == "take-over" {
        report_crashes(&args.dir);
        return app::handover::take_over(&args.dir);
    }
    if !controller::claim(&args.dir, &args.message) || args.message == "quit" {
        return;
    }
    if let Err(e) = std::fs::create_dir_all(&args.dir) {
        return sys::alert(0, &format!("PerfectPix cannot use the folder {}.\n\n{e}", args.dir.display()));
    }
    report_crashes(&args.dir);
    let ended = sys::guarded(|| {
        app::init(args.dir.clone());
        controller::request(&args.message);
        app::post(app::Command::ReportRefused);
        controller::run(&args.dir);
    });
    if ended.is_none() {
        let report = REPORT.lock().ok().and_then(|mut r| r.take());
        let _ = report.map(JoinHandle::join);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(args: &[&str]) -> Option<(String, String)> {
        parse(args.iter().map(|s| s.to_string()), "C:\\default".into())
            .map(|a| (a.message, a.dir.to_string_lossy().into_owned()))
    }

    #[test]
    fn options() {
        let default = "C:\\default".to_string();
        assert_eq!(run(&[]), Some(("show".into(), default.clone())));
        assert_eq!(run(&["--background"]), Some(("background".into(), default.clone())));
        assert_eq!(run(&["--capture", "region"]), Some(("region".into(), default)));
        assert_eq!(run(&["--data", "C:\\x", "--quit"]), Some(("quit".into(), "C:\\x".into())));
        assert_eq!(run(&["--data", "C:\\x", "--updated"]), Some(("updated".into(), "C:\\x".into())));
        assert_eq!(run(&["--data", "C:\\x", "--take-over"]), Some(("take-over".into(), "C:\\x".into())));
        assert_eq!(run(&["--capture", "nonsense"]), None);
        assert_eq!(run(&["--capture"]), None);
        assert_eq!(run(&["whatever.png"]), None);
    }
}
