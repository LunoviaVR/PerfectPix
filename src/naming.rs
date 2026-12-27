//! File names from patterns. The tokens are the ones ShareX uses, so existing patterns
//! carry over.

use std::path::{Path, PathBuf};

use crate::capture::Source;
use crate::settings::Settings;
use crate::sys::Time;

pub struct Context<'a> {
    pub time: Time,
    pub size: (i32, i32),
    pub source: &'a Source,
    pub counter: u32,
}

/// Token, meaning. Longer tokens come before their own prefixes.
pub const TOKENS: [(&str, &str); 17] = [
    ("%height", "image height"),
    ("%width", "image width"),
    ("%mon", "month name"),
    ("%yy", "year, 2 digits"),
    ("%mo", "month"),
    ("%mi", "minute"),
    ("%ms", "millisecond"),
    ("%pm", "AM or PM"),
    ("%pn", "program"),
    ("%wd", "weekday"),
    ("%y", "year"),
    ("%d", "day"),
    ("%h", "hour"),
    ("%s", "second"),
    ("%i", "counter"),
    ("%t", "window title"),
    ("%%", "a % sign"),
];

const MONTHS: [&str; 12] = [
    "January", "February", "March", "April", "May", "June", "July", "August", "September",
    "October", "November", "December",
];
const DAYS: [&str; 7] =
    ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];

pub fn expand(pattern: &str, c: &Context) -> String {
    let t = &c.time;
    let mut out = String::new();
    let mut rest = pattern;
    while let Some(ch) = rest.chars().next() {
        let Some((token, _)) = TOKENS.iter().find(|(k, _)| rest.starts_with(k)) else {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
            continue;
        };
        rest = &rest[token.len()..];
        let twelve = pattern.contains("%pm");
        out += &match *token {
            "%height" => c.size.1.to_string(),
            "%width" => c.size.0.to_string(),
            "%mon" => MONTHS[(t.month as usize).clamp(1, 12) - 1].into(),
            "%yy" => format!("{:02}", t.year % 100),
            "%mo" => format!("{:02}", t.month),
            "%mi" => format!("{:02}", t.minute),
            "%ms" => format!("{:03}", t.ms),
            "%pm" => if t.hour < 12 { "AM" } else { "PM" }.into(),
            "%pn" => c.source.process.clone(),
            "%wd" => DAYS[t.weekday as usize % 7].into(),
            "%y" => t.year.to_string(),
            "%d" => format!("{:02}", t.day),
            "%h" if twelve => format!("{:02}", (t.hour + 11) % 12 + 1),
            "%h" => format!("{:02}", t.hour),
            "%s" => format!("{:02}", t.second),
            "%i" => c.counter.to_string(),
            "%t" => c.source.title.chars().take(80).collect(),
            _ => "%".into(),
        };
    }
    out
}

/// Characters that show nothing, some of which turn the letters around them the other way,
/// so that a name seems to end in something else.
fn is_hidden(c: char) -> bool {
    matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}' | '\u{FFF0}'..='\u{FFFF}')
}

/// Makes one path component that Windows accepts.
fn sanitize(s: &str) -> String {
    // Windows allows 255 units, and other programs often less for the whole path.
    let mut room = 150;
    let clean: String = s
        .chars()
        .filter(|c| !is_hidden(*c))
        .map(|c| if c.is_control() || r#"<>:"/\|?*"#.contains(c) { '_' } else { c })
        .take_while(|c| {
            room -= c.len_utf16() as i32;
            room >= 0
        })
        .collect();
    let clean = clean.trim().trim_end_matches(['.', ' ']);
    let stem = clean.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let numbered = |s: &str| ["COM", "LPT"].iter().any(|p| s.strip_prefix(p).is_some_and(|n| {
        let mut n = n.chars();
        n.next().is_some_and(|c| c.is_ascii_digit() || "¹²³".contains(c)) && n.next().is_none()
    }));
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$") || numbered(&stem);
    match clean {
        "" => "capture".into(),
        _ if device => format!("_{clean}"),
        _ => clean.into(),
    }
}

/// Folder and file name for a capture, without checking what already exists.
pub fn target(s: &Settings, c: &Context) -> PathBuf {
    let mut dir = s.folder.clone();
    for part in s.subfolder.split(['/', '\\']).filter(|p| !p.trim().is_empty()) {
        dir.push(sanitize(&expand(part, c)));
    }
    let name = sanitize(&expand(&s.file_name, c));
    dir.join(format!("{name}.{}", s.format.extension()))
}

/// Writes to `path`, or to `name (2).ext` and so on when that is taken. Creating the file
/// is what claims the name, so two captures in the same second cannot overwrite each other.
pub fn write_new(path: &Path, data: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().unwrap_or_default().to_string_lossy().into_owned();
    let numbered = |n: u32| path.with_file_name(format!("{stem} ({n}).{ext}"));
    let mut candidate = path.to_owned();
    let mut n = 0;
    let mut tries = 0;
    loop {
        match std::fs::File::create_new(&candidate) {
            Ok(mut f) => {
                return match f.write_all(data) {
                    Ok(()) => Ok(candidate),
                    Err(e) => {
                        drop(f);
                        let _ = std::fs::remove_file(&candidate); // our own partial file
                        Err(e)
                    }
                };
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && tries < 100 => {
                tries += 1; // more than once only when others are taking names too
                n = if n == 0 { free_number(|n| numbered(n).exists()) } else { n + 1 };
                candidate = numbered(n);
            }
            Err(e) => return Err(e),
        }
    }
}

/// The first number from 2 on that is not taken. It doubles until it finds a free one and
/// then narrows that down, so thousands of files with one name take a few looks.
fn free_number(taken: impl Fn(u32) -> bool) -> u32 {
    let (mut low, mut high) = (1, 2);
    while high < 1 << 30 && taken(high) {
        (low, high) = (high, high * 2);
    }
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if taken(middle) { low = middle } else { high = middle }
    }
    high
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIME: Time =
        Time { year: 2026, month: 3, day: 9, weekday: 1, hour: 14, minute: 5, second: 7, ms: 42 };

    fn context(source: &Source) -> Context<'_> {
        Context { time: TIME, size: (640, 480), source, counter: 12 }
    }

    #[test]
    fn expands_every_token() {
        let src = Source { title: "Inbox".into(), process: "mail".into() };
        let c = context(&src);
        assert_eq!(expand("%y-%mo-%d_%h-%mi-%s.%ms", &c), "2026-03-09_14-05-07.042");
        assert_eq!(expand("%yy %mon %wd %h%pm", &c), "26 March Monday 02PM");
        assert_eq!(expand("%pn %t %widthx%height #%i 100%% %q", &c), "mail Inbox 640x480 #12 100% %q");
    }

    #[test]
    fn names_are_safe_for_windows() {
        assert_eq!(sanitize("a/b:c*?.png "), "a_b_c__.png");
        assert_eq!(sanitize("nul"), "_nul");
        assert_eq!(sanitize("com1.txt"), "_com1.txt");
        assert_eq!(sanitize(" .. "), "capture");
        assert_eq!(sanitize("nul .txt"), "_nul .txt");
        assert_eq!(sanitize("COM²"), "_COM²");
        assert_eq!(sanitize("comet"), "comet");
        assert_eq!(sanitize("invoice\u{202E}gnp.exe"), "invoicegnp.exe");
        assert_eq!(sanitize(&"😀".repeat(200)).encode_utf16().count(), 150);
    }

    #[test]
    fn a_free_number_is_found_quickly() {
        for full in [1, 2, 3, 9, 1000, 54_321] {
            let looks = std::cell::Cell::new(0);
            let found = free_number(|n| {
                looks.set(looks.get() + 1);
                n <= full
            });
            assert_eq!(found, full + 1);
            assert!(looks.get() < 40);
        }
    }

    #[test]
    fn titles_cannot_escape_the_folder() {
        let src = Source { title: r"..\..\evil".into(), process: String::new() };
        let s = Settings {
            folder: r"D:\shots".into(),
            subfolder: r"%y\..\%t".into(),
            file_name: "%t".into(),
            ..Default::default()
        };
        let p = target(&s, &context(&src));
        assert_eq!(p, PathBuf::from(r"D:\shots\2026\capture\.._.._evil\.._.._evil.png"));
    }

    #[test]
    fn existing_files_are_never_overwritten() {
        let dir = std::env::temp_dir().join(format!("perfectpix-naming-{}", std::process::id()));
        let want = dir.join("deep").join("a.b.png");
        assert_eq!(write_new(&want, b"1").unwrap(), want);
        assert_eq!(write_new(&want, b"2").unwrap(), want.with_file_name("a.b (2).png"));
        assert_eq!(std::fs::read(&want).unwrap(), b"1");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
