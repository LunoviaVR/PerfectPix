//! User settings, kept in a plain `name = value` text file.

use std::path::{Path, PathBuf};

use crate::codec::Format;
use crate::gfx::Rect;
use crate::hotkey::{Action, Hotkey};
use crate::sys;
use crate::win32::VK_SNAPSHOT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeChoice {
    System,
    Dark,
    Light,
}

/// What a screen recording is stored as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Video {
    Mp4,
    Gif,
}

impl Video {
    pub const ALL: [Video; 2] = [Video::Mp4, Video::Gif];

    pub fn extension(self) -> &'static str {
        match self {
            Video::Mp4 => "mp4",
            Video::Gif => "gif",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Video> {
        Video::ALL.into_iter().find(|v| v.extension().eq_ignore_ascii_case(ext))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub folder: PathBuf,
    pub subfolder: String,
    pub file_name: String,
    pub format: Format,
    pub jpeg_quality: u8,
    pub include_cursor: bool,
    pub magnifier: bool,
    pub delay_seconds: u32,
    pub after_copy: bool,
    pub after_save: bool,
    pub after_edit: bool,
    pub after_pin: bool,
    pub notify: bool,
    pub record_format: Video,
    pub record_fps: u32,
    pub record_cursor: bool,
    pub theme: ThemeChoice,
    pub auto_update: bool,
    pub hotkeys: [Option<Hotkey>; Action::ALL.len()],
    pub last_region: Option<Rect>,
    /// How many captures have been named so far, for the `%i` token.
    pub counter: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            folder: PathBuf::new(),
            subfolder: "%y-%mo".into(),
            file_name: "%y-%mo-%d_%h-%mi-%s".into(),
            format: Format::Png,
            jpeg_quality: 90,
            include_cursor: false,
            magnifier: true,
            delay_seconds: 0,
            after_copy: true,
            after_save: true,
            after_edit: false,
            after_pin: false,
            notify: true,
            record_format: Video::Mp4,
            record_fps: 30,
            record_cursor: true,
            theme: ThemeChoice::System,
            auto_update: true,
            // The shortcuts ShareX ships with, where the same action exists.
            hotkeys: [
                Some(Hotkey::new(true, false, false, VK_SNAPSHOT)),
                Some(Hotkey::new(false, false, true, VK_SNAPSHOT)),
                None,
                Some(Hotkey::new(false, false, false, VK_SNAPSHOT)),
                None,
                None,
                Some(Hotkey::new(false, true, false, VK_SNAPSHOT)),
                None,
                None,
                None,
                None,
            ],
            last_region: None,
            counter: 0,
        }
    }
}

impl Settings {
    pub fn hotkey(&self, a: Action) -> Option<Hotkey> {
        self.hotkeys[a as usize]
    }

    pub fn load(file: &Path) -> Settings {
        let mut s = Settings::parse(&sys::read_text(file));
        if !s.folder.is_absolute() {
            s.folder = sys::pictures().join("PerfectPix");
        }
        s
    }

    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        sys::replace_file(file, self.to_text().as_bytes())
    }

    /// Moves the counter on, and starts over rather than run out of numbers.
    pub fn count(&mut self) -> u32 {
        self.counter = self.counter.wrapping_add(1);
        self.counter
    }

    fn to_text(&self) -> String {
        let mut out = String::new();
        let mut put = |k: &str, v: String| {
            // One line for each, whatever was pasted into a field.
            let v = v.replace(|c: char| c.is_control(), " ");
            out.push_str(&format!("{k} = {v}\n"));
        };
        put("folder", self.folder.display().to_string());
        put("subfolder", self.subfolder.clone());
        put("file_name", self.file_name.clone());
        put("format", self.format.extension().into());
        put("jpeg_quality", self.jpeg_quality.to_string());
        put("include_cursor", self.include_cursor.to_string());
        put("magnifier", self.magnifier.to_string());
        put("delay_seconds", self.delay_seconds.to_string());
        put("after_copy", self.after_copy.to_string());
        put("after_save", self.after_save.to_string());
        put("after_edit", self.after_edit.to_string());
        put("after_pin", self.after_pin.to_string());
        put("notify", self.notify.to_string());
        put("record_format", self.record_format.extension().into());
        put("record_fps", self.record_fps.to_string());
        put("record_cursor", self.record_cursor.to_string());
        let theme = match self.theme {
            ThemeChoice::System => "system",
            ThemeChoice::Dark => "dark",
            ThemeChoice::Light => "light",
        };
        put("theme", theme.into());
        put("auto_update", self.auto_update.to_string());
        for a in Action::ALL {
            let v = self.hotkey(a).map_or("none".into(), Hotkey::to_config);
            put(&format!("hotkey_{}", a.key()), v);
        }
        if let Some(r) = self.last_region {
            put("last_region", format!("{} {} {} {}", r.x, r.y, r.w, r.h));
        }
        put("counter", self.counter.to_string());
        out
    }

    /// Unknown names and unreadable values keep their defaults, so files from older or
    /// newer versions still load.
    fn parse(text: &str) -> Settings {
        fn set<T: std::str::FromStr>(slot: &mut T, v: &str) {
            if let Ok(v) = v.parse() {
                *slot = v;
            }
        }
        let mut s = Settings::default();
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            let v = v.replace(|c: char| c.is_control(), " ");
            let (k, v) = (k.trim(), v.trim());
            if v.len() > 4096 {
                continue; // nobody typed that
            }
            match k {
                "folder" => s.folder = v.into(),
                "subfolder" => s.subfolder = v.into(),
                "file_name" if !v.is_empty() => s.file_name = v.into(),
                "format" => s.format = Format::from_extension(v).unwrap_or_default(),
                "jpeg_quality" => {
                    set(&mut s.jpeg_quality, v);
                    s.jpeg_quality = s.jpeg_quality.clamp(10, 100);
                }
                "include_cursor" => set(&mut s.include_cursor, v),
                "magnifier" => set(&mut s.magnifier, v),
                "delay_seconds" => {
                    set(&mut s.delay_seconds, v);
                    s.delay_seconds = s.delay_seconds.min(60);
                }
                "after_copy" => set(&mut s.after_copy, v),
                "after_save" => set(&mut s.after_save, v),
                "after_edit" => set(&mut s.after_edit, v),
                "after_pin" => set(&mut s.after_pin, v),
                "notify" => set(&mut s.notify, v),
                "record_format" => s.record_format = Video::from_extension(v).unwrap_or(Video::Mp4),
                "record_fps" => {
                    set(&mut s.record_fps, v);
                    s.record_fps = s.record_fps.clamp(5, 60);
                }
                "record_cursor" => set(&mut s.record_cursor, v),
                "theme" => {
                    s.theme = match v {
                        "dark" => ThemeChoice::Dark,
                        "light" => ThemeChoice::Light,
                        _ => ThemeChoice::System,
                    }
                }
                "auto_update" => set(&mut s.auto_update, v),
                "last_region" => {
                    let n: Vec<i32> = v.split(' ').filter_map(|p| p.parse().ok()).collect();
                    if let [x, y, w, h] = n[..] {
                        // No desktop reaches further than this.
                        let (place, size) = (-100_000..100_000, 1..100_000);
                        let real = place.contains(&x) && place.contains(&y) && size.contains(&w) && size.contains(&h);
                        s.last_region = real.then(|| Rect::new(x, y, w, h));
                    }
                }
                "counter" => set(&mut s.counter, v),
                _ => {
                    if let Some(a) = k.strip_prefix("hotkey_").and_then(Action::from_key) {
                        s.hotkeys[a as usize] = Hotkey::from_config(v);
                    }
                }
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_form_round_trips() {
        let mut s = Settings {
            folder: r"D:\Shots = mine\ünï".into(),
            format: Format::Jpeg,
            jpeg_quality: 77,
            theme: ThemeChoice::Light,
            last_region: Some(Rect::new(-1920, 5, 300, 200)),
            after_edit: true,
            auto_update: false,
            record_format: Video::Gif,
            record_fps: 15,
            counter: 41,
            ..Default::default()
        };
        s.hotkeys[0] = None;
        s.hotkeys[5] = Some(Hotkey::new(true, true, false, 0x43));
        assert_eq!(Settings::parse(&s.to_text()), s);
    }

    #[test]
    fn bad_values_fall_back() {
        let s = Settings::parse("jpeg_quality = 900\nformat = webp\nfile_name =\nlast_region = 1 2 0 4\nwhat = 1\ngarbage");
        assert_eq!(s, Settings::default());
        assert_eq!(Settings::parse("jpeg_quality = 3").jpeg_quality, 10);
    }
}
