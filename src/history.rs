//! The list of saved captures, with small previews kept beside it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::codec::png;
use crate::gfx::Bitmap;
use crate::sys::{self, Time};

pub const THUMB_W: i32 = 400;
pub const THUMB_H: i32 = 260;
const LIMIT: usize = 2000;
/// Previews kept in memory: more than fit on a screen, at 400 KB each.
const THUMBS: usize = 250;

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Names the preview file; never reused.
    pub id: u64,
    pub time: Time,
    pub size: (i32, i32),
    pub path: PathBuf,
}

impl Entry {
    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    pub fn when(&self) -> String {
        let t = &self.time;
        format!("{}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute)
    }

    fn to_line(&self) -> String {
        let t = &self.time;
        format!(
            "{}\t{} {} {} {} {} {} {} {}\t{}x{}\t{}\n",
            self.id, t.year, t.month, t.day, t.weekday, t.hour, t.minute, t.second, t.ms,
            self.size.0, self.size.1, self.path.display()
        )
    }

    fn from_line(l: &str) -> Option<Entry> {
        let mut f = l.splitn(4, '\t');
        let id = f.next()?.parse().ok()?;
        let t: Vec<u16> = f.next()?.split(' ').filter_map(|v| v.parse().ok()).collect();
        let [year, month, day, weekday, hour, minute, second, ms] = t[..] else { return None };
        let (w, h) = f.next()?.split_once('x')?;
        Some(Entry {
            id,
            time: Time { year, month, day, weekday, hour, minute, second, ms },
            size: (w.parse::<i32>().ok()?.max(0), h.parse::<i32>().ok()?.max(0)),
            path: f.next()?.into(),
        })
    }
}

/// Newest first.
#[derive(Default)]
pub struct History {
    dir: PathBuf,
    pub entries: Vec<Entry>,
    /// With the number of the look that last wanted it.
    thumbs: HashMap<u64, (u64, Option<Rc<Bitmap>>)>,
    looks: u64,
}

impl History {
    pub fn load(dir: &Path) -> History {
        let text = sys::read_text(&dir.join("history.tsv"));
        let mut entries: Vec<Entry> = text.lines().rev().filter_map(Entry::from_line).take(LIMIT).collect();
        // Numbers have to be unique, whatever happened to the file.
        let mut used = HashSet::new();
        for e in &mut entries {
            if !used.insert(e.id) {
                e.id = free_id(&used);
                used.insert(e.id);
            }
        }
        History { dir: dir.to_owned(), entries, ..History::default() }
    }

    fn thumb_file(&self, id: u64) -> PathBuf {
        self.dir.join("previews").join(format!("{id}.png"))
    }

    pub fn add(&mut self, time: Time, size: (i32, i32), path: PathBuf, thumb: Bitmap) -> u64 {
        let id = free_id(&self.entries.iter().map(|e| e.id).collect());
        self.keep_thumb(id, thumb);
        self.entries.insert(0, Entry { id, time, size, path });
        while self.entries.len() > LIMIT {
            if let Some(e) = self.entries.pop() {
                self.forget(e.id);
            }
        }
        self.save();
        id
    }

    /// A preview that cannot be written is only missing after the next start.
    fn keep_thumb(&mut self, id: u64, thumb: Bitmap) {
        let _ = std::fs::create_dir_all(self.dir.join("previews"));
        let _ = std::fs::write(self.thumb_file(id), png::encode(&thumb));
        self.remember(id, Some(Rc::new(thumb)));
    }

    /// Keeps a preview at hand, and lets go of the ones nobody has looked at for longest.
    fn remember(&mut self, id: u64, thumb: Option<Rc<Bitmap>>) {
        if self.thumbs.len() >= THUMBS {
            let mut ages: Vec<u64> = self.thumbs.values().map(|t| t.0).collect();
            let (_, &mut middle, _) = ages.select_nth_unstable(THUMBS / 4);
            self.thumbs.retain(|_, t| t.0 > middle);
        }
        self.thumbs.insert(id, (self.looks, thumb));
    }

    /// Replaces the preview after a capture was edited in place.
    pub fn refresh(&mut self, path: &Path, size: (i32, i32), thumb: Bitmap) {
        if let Some(e) = self.entries.iter_mut().find(|e| e.path == path) {
            e.size = size;
            let id = e.id;
            self.keep_thumb(id, thumb);
            self.save();
        }
    }

    /// Drops the entry and its preview. The capture itself is not touched.
    pub fn remove(&mut self, id: u64) {
        self.entries.retain(|e| e.id != id);
        self.forget(id);
        self.save();
    }

    fn forget(&mut self, id: u64) {
        self.thumbs.remove(&id);
        let _ = std::fs::remove_file(self.thumb_file(id));
    }

    pub fn thumb(&mut self, id: u64) -> Option<Rc<Bitmap>> {
        self.looks += 1;
        if let Some((seen, thumb)) = self.thumbs.get_mut(&id) {
            *seen = self.looks;
            return thumb.clone();
        }
        let most = 4 * (THUMB_W * THUMB_H) as u64;
        let file = sys::read_file(&self.thumb_file(id), 4 * most).ok();
        let thumb = file.and_then(|d| png::decode_within(&d, most).ok()).map(Rc::new);
        self.remember(id, thumb.clone());
        thumb
    }

    /// Lets go of all previews. They are read again when somebody looks.
    pub fn rest(&mut self) {
        self.thumbs = HashMap::new();
    }

    /// Whether `thumb` can answer without reading a file.
    pub fn has_thumb(&self, id: u64) -> bool {
        self.thumbs.contains_key(&id)
    }

    fn save(&self) {
        let text: String = self.entries.iter().rev().map(Entry::to_line).collect();
        let _ = sys::replace_file(&self.dir.join("history.tsv"), text.as_bytes());
    }
}

/// The number after the highest one, or the next that is free.
fn free_id(used: &HashSet<u64>) -> u64 {
    let mut id = used.iter().max().map_or(1, |n| n.wrapping_add(1));
    while used.contains(&id) {
        id = id.wrapping_add(1);
    }
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scrolling_through_everything_does_not_keep_it_all() {
        let dir = std::env::temp_dir().join(format!("perfectpix-previews-{}", std::process::id()));
        let mut h = History { dir: dir.clone(), ..History::default() };
        for id in 0..3 * THUMBS as u64 {
            h.keep_thumb(id, Bitmap::new(2, 2, 0xFF00_0000 | id as u32));
            assert!(h.thumb(0).is_some(), "what is on screen stays");
            assert!(h.thumbs.len() <= THUMBS);
        }
        assert!(!h.has_thumb(1) && h.has_thumb(0));
        assert_eq!(h.thumb(1).unwrap().px[0], 0xFF00_0001, "the rest is read again");
        h.rest();
        assert!(!h.has_thumb(0) && h.thumb(0).is_some());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn survives_a_restart_newest_first() {
        let dir = std::env::temp_dir().join(format!("perfectpix-history-{}", std::process::id()));
        let time =
            Time { year: 2026, month: 12, day: 27, weekday: 0, hour: 9, minute: 8, second: 7, ms: 6 };
        let mut h = History::load(&dir);
        let a = h.add(time, (10, 20), r"D:\a b\ü.png".into(), Bitmap::new(4, 4, 0xFF11_2233));
        let b = h.add(time, (30, 40), r"D:\b.png".into(), Bitmap::new(5, 5, 0xFF44_5566));
        let mut again = History::load(&dir);
        assert_eq!(again.entries, h.entries);
        assert_eq!(again.entries[0].id, b);
        assert_eq!(again.thumb(a).unwrap().px[0], 0xFF11_2233);
        again.remove(a);
        assert!(again.thumb(a).is_none());
        assert_eq!(History::load(&dir).entries.len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
