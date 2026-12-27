//! Text editing state shared by input fields and text annotations.

use crate::sys;
use crate::win32::*;
use crate::window::Mods;

/// The most bytes a text can have. What does not fit is left out.
const MOST: usize = 4000;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextEdit {
    pub text: String,
    /// Byte offsets on character boundaries. They differ when text is selected.
    pub caret: usize,
    pub anchor: usize,
    pub multiline: bool,
}

impl TextEdit {
    pub fn new(text: &str, multiline: bool) -> TextEdit {
        TextEdit { text: text.into(), caret: text.len(), anchor: text.len(), multiline }
    }

    pub fn selection(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.caret) = (0, self.text.len());
    }

    pub fn insert(&mut self, s: &str) {
        let r = self.selection();
        let mut room = MOST.saturating_sub(self.text.len() - r.len());
        let clean: String = s
            .chars()
            .filter(|c| !c.is_control() || (self.multiline && *c == '\n'))
            .take_while(|c| {
                let fits = c.len_utf8() <= room;
                room = room.saturating_sub(c.len_utf8());
                fits
            })
            .collect();
        self.text.replace_range(r.clone(), &clean);
        self.caret = r.start + clean.len();
        self.anchor = self.caret;
    }

    fn before(&self, i: usize) -> usize {
        self.text[..i].chars().next_back().map_or(0, |c| i - c.len_utf8())
    }

    fn after(&self, i: usize) -> usize {
        self.text[i..].chars().next().map_or(i, |c| i + c.len_utf8())
    }

    fn word_before(&self, i: usize) -> usize {
        let t = self.text[..i].trim_end();
        t.rfind(|c: char| !c.is_alphanumeric()).map_or(0, |p| {
            let past = p + t[p..].chars().next().map_or(0, char::len_utf8);
            if past == t.len() { p } else { past }
        })
    }

    fn word_after(&self, i: usize) -> usize {
        let t = &self.text[i..];
        let word = t.find(|c: char| !c.is_alphanumeric()).unwrap_or(t.len());
        let rest = &t[word..];
        i + word + (rest.len() - rest.trim_start().len()).max(if word == 0 && !rest.is_empty() { 1 } else { 0 })
    }

    fn line_start(&self, i: usize) -> usize {
        self.text[..i].rfind('\n').map_or(0, |p| p + 1)
    }

    fn line_end(&self, i: usize) -> usize {
        self.text[i..].find('\n').map_or(self.text.len(), |p| i + p)
    }

    fn go(&mut self, to: usize, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
    }

    /// Moves one line up or down, keeping the character column.
    fn vertical(&self, up: bool) -> usize {
        let start = self.line_start(self.caret);
        let column = self.text[start..self.caret].chars().count();
        let line = if up {
            if start == 0 {
                return 0;
            }
            self.line_start(start - 1)
        } else {
            let end = self.line_end(self.caret);
            if end == self.text.len() {
                return end;
            }
            end + 1
        };
        let content = &self.text[line..self.line_end(line)];
        line + content.char_indices().nth(column).map_or(content.len(), |(i, _)| i)
    }

    /// Handles an editing key. Returns whether it was one.
    pub fn key(&mut self, vk: i32, m: Mods, hwnd: HWND) -> bool {
        let sel = self.selection();
        let some = !sel.is_empty();
        match vk {
            VK_LEFT if some && !m.shift => self.go(sel.start, false),
            VK_RIGHT if some && !m.shift => self.go(sel.end, false),
            VK_LEFT => {
                let to = if m.ctrl { self.word_before(self.caret) } else { self.before(self.caret) };
                self.go(to, m.shift);
            }
            VK_RIGHT => {
                let to = if m.ctrl { self.word_after(self.caret) } else { self.after(self.caret) };
                self.go(to, m.shift);
            }
            VK_UP | VK_DOWN if self.multiline => self.go(self.vertical(vk == VK_UP), m.shift),
            VK_HOME => self.go(if m.ctrl { 0 } else { self.line_start(self.caret) }, m.shift),
            VK_END => self.go(if m.ctrl { self.text.len() } else { self.line_end(self.caret) }, m.shift),
            VK_BACK | VK_DELETE => {
                if !some {
                    self.anchor = match (vk == VK_BACK, m.ctrl) {
                        (true, true) => self.word_before(self.caret),
                        (true, false) => self.before(self.caret),
                        (false, true) => self.word_after(self.caret),
                        (false, false) => self.after(self.caret),
                    };
                }
                self.insert("");
            }
            VK_RETURN if self.multiline => self.insert("\n"),
            0x41 if m.ctrl => self.select_all(),
            0x43 | 0x58 if m.ctrl => {
                if some && sys::copy_text(hwnd, &self.text[sel]) && vk == 0x58 {
                    self.insert("");
                }
            }
            0x56 if m.ctrl => {
                if let Some(t) = sys::clipboard_text(hwnd) {
                    self.insert(&t.replace("\r\n", "\n"));
                }
            }
            _ => return false,
        }
        true
    }

    pub fn char(&mut self, c: char) {
        if !c.is_control() {
            self.insert(c.encode_utf8(&mut [0; 4]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NONE: Mods = Mods { ctrl: false, shift: false, alt: false, win: false };
    const CTRL: Mods = Mods { ctrl: true, ..NONE };
    const SHIFT: Mods = Mods { shift: true, ..NONE };

    #[test]
    fn edits_across_multibyte_characters() {
        let mut e = TextEdit::new("aé😀", false);
        e.key(VK_LEFT, NONE, 0);
        e.char('ß');
        assert_eq!(e.text, "aéß😀");
        e.key(VK_BACK, NONE, 0);
        e.key(VK_BACK, NONE, 0);
        e.key(VK_DELETE, NONE, 0);
        assert_eq!((e.text.as_str(), e.caret), ("a", 1));
    }

    #[test]
    fn selection_is_replaced_by_typing() {
        let mut e = TextEdit::new("hello world", false);
        e.key(VK_LEFT, Mods { ctrl: true, ..SHIFT }, 0);
        assert_eq!(&e.text[e.selection()], "world");
        e.insert("there");
        assert_eq!(e.text, "hello there");
        e.key(VK_BACK, CTRL, 0);
        assert_eq!(e.text, "hello ");
        e.key(VK_HOME, NONE, 0);
        e.key(VK_DELETE, CTRL, 0);
        assert_eq!(e.text, "");
        assert!(e.key(VK_DELETE, CTRL, 0) && e.key(VK_BACK, CTRL, 0));
    }

    #[test]
    fn a_whole_book_does_not_fit() {
        let mut e = TextEdit::new("ab", true);
        e.caret = 1;
        e.anchor = 1;
        e.insert(&"é😀".repeat(100_000));
        assert!(e.text.len() <= MOST && e.text.len() > MOST - 4);
        assert!(e.text.starts_with("aé😀") && e.text.ends_with('b'));
        e.select_all();
        e.insert("new");
        assert_eq!(e.text, "new");
    }

    #[test]
    fn new_lines_only_where_allowed() {
        let mut one = TextEdit::new("", false);
        one.insert("a\nb");
        assert_eq!(one.text, "ab");
        assert!(!one.key(VK_RETURN, NONE, 0));

        let mut many = TextEdit::new("abcd\nx", true);
        many.key(VK_UP, NONE, 0);
        assert_eq!(many.caret, 1);
        many.key(VK_END, NONE, 0);
        many.key(VK_DOWN, NONE, 0);
        assert_eq!(many.caret, 6);
        many.key(VK_RETURN, NONE, 0);
        assert_eq!(many.text, "abcd\nx\n");
    }
}
