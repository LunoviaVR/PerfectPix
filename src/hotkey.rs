//! Keyboard shortcuts: the actions they can trigger, and how they are written down.

use crate::win32::*;
use crate::window::Mods;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Region,
    ActiveWindow,
    ActiveMonitor,
    AllMonitors,
    LastRegion,
    PickColor,
    Record,
    Scroll,
    ReadText,
    ReadCode,
    Ruler,
}

impl Action {
    pub const ALL: [Action; 11] = [
        Action::Region,
        Action::ActiveWindow,
        Action::ActiveMonitor,
        Action::AllMonitors,
        Action::LastRegion,
        Action::PickColor,
        Action::Record,
        Action::Scroll,
        Action::ReadText,
        Action::ReadCode,
        Action::Ruler,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Action::Region => "Region or window",
            Action::ActiveWindow => "Active window",
            Action::ActiveMonitor => "Monitor under the pointer",
            Action::AllMonitors => "All monitors",
            Action::LastRegion => "Last region again",
            Action::PickColor => "Pick a color",
            Action::Record => "Record the screen, or stop recording",
            Action::Scroll => "Scrolling capture",
            Action::ReadText => "Copy text from the screen",
            Action::ReadCode => "Read a QR code from the screen",
            Action::Ruler => "Ruler",
        }
    }

    /// Stable name used in the settings file and on the command line.
    pub fn key(self) -> &'static str {
        match self {
            Action::Region => "region",
            Action::ActiveWindow => "window",
            Action::ActiveMonitor => "monitor",
            Action::AllMonitors => "all",
            Action::LastRegion => "last",
            Action::PickColor => "color",
            Action::Record => "record",
            Action::Scroll => "scroll",
            Action::ReadText => "text",
            Action::ReadCode => "code",
            Action::Ruler => "ruler",
        }
    }

    pub fn from_key(s: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.key() == s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub mods: Mods,
    pub vk: i32,
}

impl Hotkey {
    pub const fn new(ctrl: bool, shift: bool, alt: bool, vk: i32) -> Hotkey {
        Hotkey { mods: Mods { ctrl, shift, alt, win: false }, vk }
    }

    /// Modifiers alone are not a shortcut, and a bare letter would block typing. The keys that
    /// hardly anyone types with may stand alone.
    pub fn is_usable(&self) -> bool {
        let modifier = matches!(self.vk, VK_SHIFT | VK_CONTROL | VK_MENU | VK_LWIN | VK_RWIN);
        let m = self.mods;
        let stands_alone = matches!(self.vk, VK_SNAPSHOT | VK_INSERT | VK_PAUSE | VK_SCROLL | 0x70..=0x87);
        !modifier && self.vk > 0 && (stands_alone || m.ctrl || m.alt || m.win)
    }

    pub fn flags(&self) -> u32 {
        let m = self.mods;
        [(m.alt, MOD_ALT), (m.ctrl, MOD_CONTROL), (m.shift, MOD_SHIFT), (m.win, MOD_WIN)]
            .iter()
            .filter(|f| f.0)
            .fold(MOD_NOREPEAT, |a, f| a | f.1)
    }

    fn mod_names(&self) -> impl Iterator<Item = &'static str> {
        let m = self.mods;
        [(m.ctrl, "Ctrl"), (m.shift, "Shift"), (m.alt, "Alt"), (m.win, "Win")]
            .into_iter()
            .filter(|f| f.0)
            .map(|f| f.1)
    }

    /// The keys as printed on this keyboard, for display.
    pub fn parts(&self) -> Vec<String> {
        self.mod_names().map(str::to_owned).chain([key_name(self.vk)]).collect()
    }

    pub fn label(&self) -> String {
        self.parts().join(" + ")
    }

    /// Layout-independent form for the settings file, such as `Ctrl+Shift+0x2C`.
    pub fn to_config(self) -> String {
        let mods: String = self.mod_names().flat_map(|m| [m, "+"]).collect();
        format!("{mods}0x{:02X}", self.vk)
    }

    pub fn from_config(s: &str) -> Option<Hotkey> {
        let mut h = Hotkey { mods: Mods::default(), vk: 0 };
        for part in s.split('+').map(str::trim) {
            match part {
                "Ctrl" => h.mods.ctrl = true,
                "Shift" => h.mods.shift = true,
                "Alt" => h.mods.alt = true,
                "Win" => h.mods.win = true,
                _ => h.vk = i32::from_str_radix(part.strip_prefix("0x")?, 16).ok()?,
            }
        }
        h.is_usable().then_some(h)
    }
}

fn key_name(vk: i32) -> String {
    let fixed = match vk {
        VK_SNAPSHOT => "Print Screen",
        VK_SPACE => "Space",
        VK_LEFT => "Left",
        VK_RIGHT => "Right",
        VK_UP => "Up",
        VK_DOWN => "Down",
        VK_HOME => "Home",
        VK_END => "End",
        VK_DELETE => "Delete",
        VK_PAUSE => "Pause",
        VK_SCROLL => "Scroll Lock",
        0x21 => "Page Up",
        0x22 => "Page Down",
        VK_INSERT => "Insert",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_owned();
    }
    let mut buf = [0u16; 64];
    unsafe {
        let scan = MapVirtualKeyW(vk as u32, 0) as i32;
        GetKeyNameTextW(scan << 16, buf.as_mut_ptr(), buf.len() as i32);
    }
    let name = from_wide(&buf);
    if name.is_empty() { format!("Key {vk:#04X}") } else { name }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_form_round_trips() {
        for h in [
            Hotkey::new(true, false, false, VK_SNAPSHOT),
            Hotkey::new(true, true, true, 0x41),
            Hotkey::new(false, false, false, 0x7B),
            Hotkey::new(false, false, false, VK_INSERT),
            Hotkey::new(false, true, false, VK_PAUSE),
        ] {
            assert_eq!(Hotkey::from_config(&h.to_config()), Some(h));
        }
        assert_eq!(Hotkey::new(true, true, false, VK_SNAPSHOT).to_config(), "Ctrl+Shift+0x2C");
    }

    #[test]
    fn rejects_shortcuts_that_would_break_typing() {
        assert_eq!(Hotkey::from_config("0x41"), None);
        assert_eq!(Hotkey::from_config("Shift+0x41"), None);
        assert_eq!(Hotkey::from_config("0x2E"), None, "Delete");
        assert_eq!(Hotkey::from_config("Ctrl"), None);
        assert_eq!(Hotkey::from_config("Ctrl+0x11"), None);
        assert_eq!(Hotkey::from_config("nonsense"), None);
    }
}
