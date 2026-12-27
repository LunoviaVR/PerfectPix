//! Small wrappers over Windows services: clipboard, dialogs, shell, registry and clock.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::codec::bmp;
use crate::com::Com;
use crate::gfx::{Bitmap, Color};
use crate::win32::*;

/// Runs `f`, and returns `None` if it panicked. The panic is written down by then.
pub fn guarded<R>(f: impl FnOnce() -> R) -> Option<R> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).ok()
}

pub fn wide_path(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain([0]).collect()
}

// ---- Clipboard ----

/// Replaces the clipboard with one or more representations of the same thing.
fn set_clipboard(owner: HWND, items: &[(u32, &[u8])]) -> bool {
    unsafe {
        // Another program may be holding it for a moment, so try for up to 200 ms.
        let mut tries = 0;
        while OpenClipboard(owner) == 0 {
            tries += 1;
            if tries > 20 {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        EmptyClipboard();
        let mut ok = true;
        for (format, data) in items {
            let h = GlobalAlloc(2, data.len()); // GMEM_MOVEABLE
            let p = if h != 0 { GlobalLock(h) } else { std::ptr::null_mut() };
            if p.is_null() {
                if h != 0 {
                    GlobalFree(h);
                }
                ok = false;
                continue;
            }
            std::ptr::copy_nonoverlapping(data.as_ptr(), p.cast(), data.len());
            GlobalUnlock(h);
            if SetClipboardData(*format, h) == 0 {
                GlobalFree(h);
                ok = false;
            }
        }
        CloseClipboard();
        ok
    }
}

/// Puts an image on the clipboard as a plain bitmap, and as PNG for programs that ask.
pub fn copy_image(owner: HWND, b: &Bitmap, png: &[u8]) -> bool {
    let png_format = unsafe { RegisterClipboardFormatW(wide("PNG").as_ptr()) };
    set_clipboard(owner, &[(CF_DIB, &bmp::encode_dib(b)), (png_format, png)])
}

thread_local! {
    /// What tests copy goes here, and never to the clipboard of whoever runs them.
    static COPIED: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn copy_text(owner: HWND, s: &str) -> bool {
    if cfg!(test) {
        COPIED.set(s.into());
        return true;
    }
    let bytes: Vec<u8> = wide(s).iter().flat_map(|u| u.to_le_bytes()).collect();
    set_clipboard(owner, &[(CF_UNICODETEXT, &bytes)])
}

/// Copies the file itself, ready to paste into Explorer or a chat.
pub fn copy_file(owner: HWND, p: &Path) -> bool {
    // DROPFILES: offset of the list, an unused point, two flags (the last means UTF-16).
    let mut data: Vec<u8> = [20u32, 0, 0, 0, 1].iter().flat_map(|v| v.to_le_bytes()).collect();
    data.extend(wide_path(p).iter().chain([&0]).flat_map(|u| u.to_le_bytes()));
    set_clipboard(owner, &[(CF_HDROP, &data)])
}

/// Text in one of the encodings from before Unicode.
pub fn from_code_page(bytes: &[u8], page: u32) -> String {
    let n = bytes.len() as i32;
    let mut out = vec![0u16; bytes.len()];
    let made = unsafe { MultiByteToWideChar(page, 0, bytes.as_ptr(), n, out.as_mut_ptr(), n) };
    String::from_utf16_lossy(&out[..made.max(0) as usize])
}

/// The text on the clipboard, or as much of it as anyone would type into a field.
pub fn clipboard_text(owner: HWND) -> Option<String> {
    const MOST: usize = 1 << 16;
    if cfg!(test) {
        return Some(COPIED.with_borrow(Clone::clone));
    }
    unsafe {
        if OpenClipboard(owner) == 0 {
            return None;
        }
        let h = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if h != 0 {
            let p = GlobalLock(h);
            if !p.is_null() {
                out = Some(from_wide(std::slice::from_raw_parts(p.cast(), (GlobalSize(h) / 2).min(MOST))));
                GlobalUnlock(h);
            }
        }
        CloseClipboard();
        out
    }
}

// ---- Folders and files ----

/// Reads a file, unless it is larger than anything it could be.
pub fn read_file(p: &Path, most: u64) -> io::Result<Vec<u8>> {
    use io::Read;
    let f = std::fs::File::open(p)?;
    let about = f.metadata()?;
    if !about.is_file() || about.len() > most {
        return Err(io::Error::other("The file is too large."));
    }
    let mut out = Vec::new();
    f.take(most).read_to_end(&mut out)?;
    Ok(out)
}

/// Reads one of the app's own text files. Damaged letters do not cost the rest of the file.
/// One that cannot be read at all is set aside, so that saving does not wipe it out.
pub fn read_text(p: &Path) -> String {
    const MOST: u64 = 16 << 20;
    for wait in [0, 30, 100] {
        std::thread::sleep(Duration::from_millis(wait));
        match read_file(p, MOST) {
            Ok(d) => return String::from_utf8_lossy(&d).trim_start_matches('\u{FEFF}').into(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return String::new(),
            Err(_) => {} // a virus scanner or a backup may be holding it
        }
    }
    let _ = std::fs::rename(p, p.with_extension("unreadable"));
    String::new()
}

/// Replaces a file in one step, so a full disk, a crash or a power cut leaves the old one.
pub fn replace_file(p: &Path, data: &[u8]) -> io::Result<()> {
    use io::Write;
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let dir = p.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(dir)?;
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("~perfectpix-{}-{n}.tmp", std::process::id()));
    // A new file, and never a file or a link that someone else put there.
    let mut f = std::fs::File::create_new(&tmp)?;
    let written = f.write_all(data).and_then(|()| f.sync_all());
    drop(f);
    let done = written.and_then(|()| std::fs::rename(&tmp, p));
    if done.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    done
}

const ROAMING_APP_DATA: GUID = GUID(0x3EB685DB, 0x65F9, 0x4CF6, [0xA0, 0x3A, 0xE3, 0xEF, 0x65, 0x72, 0x9F, 0x3D]);
const PICTURES: GUID = GUID(0x33E28130, 0x4E1E, 0x4676, [0x83, 0x5A, 0x98, 0x39, 0x5C, 0x3B, 0xC3, 0xBB]);

fn known_folder(id: &GUID) -> Option<PathBuf> {
    let mut p = std::ptr::null_mut();
    unsafe {
        let ok = SHGetKnownFolderPath(id, 0, 0, &mut p) == 0;
        let out = ok.then(|| PathBuf::from(take_wide(p)));
        CoTaskMemFree(p.cast());
        out
    }
}

pub fn app_data() -> PathBuf {
    known_folder(&ROAMING_APP_DATA).unwrap_or_else(std::env::temp_dir)
}

pub fn pictures() -> PathBuf {
    known_folder(&PICTURES).unwrap_or_else(std::env::temp_dir)
}

unsafe fn take_wide(p: *const u16) -> String {
    let mut n = 0;
    unsafe {
        while *p.add(n) != 0 {
            n += 1;
        }
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

/// Opens a folder, or a file in its default program.
pub fn open_path(p: &Path) {
    unsafe { ShellExecuteW(0, wide("open").as_ptr(), wide_path(p).as_ptr(), null(), null(), SW_SHOW) };
}

/// Opens the containing folder with the file selected.
pub fn reveal(p: &Path) {
    unsafe {
        let id = ILCreateFromPathW(wide_path(p).as_ptr());
        if id.is_null() {
            if let Some(dir) = p.parent() {
                open_path(dir);
            }
            return;
        }
        SHOpenFolderAndSelectItems(id, 0, null(), 0);
        ILFree(id);
    }
}

/// Moves a file to the Recycle Bin. Windows asks first if it cannot be recycled.
pub fn recycle(p: &Path) -> bool {
    // Windows takes `*` for every file there is, so only what exists by this exact name.
    if !p.is_absolute() || !p.is_file() {
        return false;
    }
    let mut from = wide_path(p);
    from.push(0); // the list ends with an empty string
    let mut op = SHFILEOPSTRUCTW {
        hwnd: 0,
        wFunc: 3, // FO_DELETE
        pFrom: from.as_ptr(),
        pTo: null(),
        fFlags: 0x40 | 0x10 | 0x4 | 0x4000, // undoable, no prompt, silent, warn if permanent
        fAnyOperationsAborted: 0,
        hNameMappings: std::ptr::null_mut(),
        lpszProgressTitle: null(),
    };
    unsafe { SHFileOperationW(&mut op) == 0 && op.fAnyOperationsAborted == 0 }
}

// ---- File dialogs (COM, called through the raw method table) ----

const CLSID_OPEN: GUID = GUID(0xDC1C5A9C, 0xE88A, 0x4DDE, [0xA5, 0xA1, 0x60, 0xF8, 0x2A, 0x20, 0xAE, 0xF7]);
const CLSID_SAVE: GUID = GUID(0xC0B4E2F3, 0xBA21, 0x4773, [0x8D, 0xBA, 0x33, 0x5E, 0xC9, 0x46, 0xEB, 0x8B]);
const IID_FILE_DIALOG: GUID = GUID(0x42F85136, 0xDB7E, 0x439C, [0x85, 0xF1, 0xE4, 0x07, 0x5D, 0x13, 0x5F, 0xC8]);
const IID_SHELL_ITEM: GUID = GUID(0x43826D1E, 0xE718, 0x42EE, [0xBC, 0x55, 0xA1, 0xE2, 0x61, 0xC3, 0x7B, 0xFE]);

// Method numbers in IFileDialog and IShellItem.
const SHOW: usize = 3;
const SET_FILE_TYPES: usize = 4;
const SET_FILE_TYPE_INDEX: usize = 5;
const SET_OPTIONS: usize = 9;
const GET_OPTIONS: usize = 10;
const SET_FOLDER: usize = 12;
const SET_FILE_NAME: usize = 15;
const SET_TITLE: usize = 17;
const GET_RESULT: usize = 20;
const SET_DEFAULT_EXTENSION: usize = 22;
const GET_DISPLAY_NAME: usize = 5;

struct Dialog<'a> {
    clsid: &'a GUID,
    options: u32,
    title: &'a str,
    folder: Option<&'a Path>,
    name: &'a str,
    types: &'a [(&'a str, &'a str)],
    type_index: usize,
}

fn run_dialog(owner: HWND, d: Dialog) -> Option<PathBuf> {
    unsafe {
        let dlg = Com::made(|p| CoCreateInstance(d.clsid, null(), 1, &IID_FILE_DIALOG, p)).ok()?;
        let mut options = 0u32;
        dlg.call(GET_OPTIONS, (&mut options,));
        dlg.call(SET_OPTIONS, (options | d.options | FOS_FORCEFILESYSTEM,));
        dlg.call(SET_TITLE, (wide(d.title).as_ptr(),));
        let names: Vec<_> = d.types.iter().map(|t| (wide(t.0), wide(t.1))).collect();
        let specs: Vec<_> = names
            .iter()
            .map(|t| COMDLG_FILTERSPEC { pszName: t.0.as_ptr(), pszSpec: t.1.as_ptr() })
            .collect();
        if !specs.is_empty() {
            dlg.call(SET_FILE_TYPES, (specs.len() as u32, specs.as_ptr()));
            dlg.call(SET_FILE_TYPE_INDEX, (d.type_index as u32 + 1,));
            dlg.call(SET_DEFAULT_EXTENSION, (wide("png").as_ptr(),));
        }
        if !d.name.is_empty() {
            dlg.call(SET_FILE_NAME, (wide(d.name).as_ptr(),));
        }
        if let Some(dir) = d.folder {
            let dir = wide_path(dir);
            if let Ok(item) = Com::made(|p| SHCreateItemFromParsingName(dir.as_ptr(), null(), &IID_SHELL_ITEM, p)) {
                dlg.call(SET_FOLDER, (item.raw(),));
            }
        }
        if dlg.call(SHOW, (owner,)) != 0 {
            return None; // cancelled
        }
        let item = Com::made(|p| dlg.call(GET_RESULT, (p,))).ok()?;
        let mut name: *mut u16 = std::ptr::null_mut();
        const SIGDN_FILESYSPATH: u32 = 0x8005_8000;
        if item.call(GET_DISPLAY_NAME, (SIGDN_FILESYSPATH, &mut name)) != 0 {
            return None;
        }
        let out = PathBuf::from(take_wide(name));
        CoTaskMemFree(name.cast());
        Some(out)
    }
}

pub fn pick_folder(owner: HWND, start: &Path) -> Option<PathBuf> {
    run_dialog(owner, Dialog {
        clsid: &CLSID_OPEN,
        options: FOS_PICKFOLDERS,
        title: "Choose where screenshots are saved",
        folder: Some(start),
        name: "",
        types: &[],
        type_index: 0,
    })
}

pub fn pick_image(owner: HWND, start: &Path) -> Option<PathBuf> {
    run_dialog(owner, Dialog {
        clsid: &CLSID_OPEN,
        options: 0,
        title: "Open an image",
        folder: Some(start),
        name: "",
        types: &[("Images", "*.png;*.jpg;*.jpeg;*.bmp")],
        type_index: 0,
    })
}

pub fn pick_save(owner: HWND, suggested: &Path) -> Option<PathBuf> {
    let ext = suggested.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let name = suggested.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    run_dialog(owner, Dialog {
        clsid: &CLSID_SAVE,
        options: FOS_OVERWRITEPROMPT,
        title: "Save image as",
        folder: suggested.parent(),
        name: &name,
        types: &[("PNG image", "*.png"), ("JPEG image", "*.jpg;*.jpeg"), ("BMP image", "*.bmp")],
        type_index: match ext.as_str() {
            "jpg" | "jpeg" => 1,
            "bmp" => 2,
            _ => 0,
        },
    })
}

pub fn alert(owner: HWND, text: &str) {
    unsafe { MessageBoxW(owner, wide(text).as_ptr(), wide("PerfectPix").as_ptr(), 0x30) };
}

// ---- Registry ----

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_NAME: &str = "PerfectPix";

fn read_dword(key: &str, name: &str) -> Option<u32> {
    let (mut v, mut n) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_DWORD,
            std::ptr::null_mut(), (&raw mut v).cast(), &mut n,
        )
    };
    (r == 0).then_some(v)
}

pub fn system_prefers_light() -> bool {
    read_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "AppsUseLightTheme") == Some(1)
}

/// Whether Windows itself is set to open the Snipping Tool on Print Screen.
pub fn snipping_tool_owns_print_screen() -> bool {
    read_dword(r"Control Panel\Keyboard", "PrintScreenKeyForSnippingEnabled") != Some(0)
}

pub fn starts_with_windows() -> bool {
    let mut n = 0u32;
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER, wide(RUN_KEY).as_ptr(), wide(RUN_NAME).as_ptr(), RRF_RT_REG_SZ,
            std::ptr::null_mut(), std::ptr::null_mut(), &mut n,
        ) == 0
    }
}

pub fn set_starts_with_windows(on: bool) -> bool {
    let (key, name) = (wide(RUN_KEY), wide(RUN_NAME));
    unsafe {
        if !on {
            return RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) == 0;
        }
        let Ok(exe) = std::env::current_exe() else { return false };
        let cmd = wide(&format!("\"{}\" --background", exe.display()));
        RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), HKEY_SZ, cmd.as_ptr().cast(), 2 * cmd.len() as u32) == 0
    }
}

// ---- Clock ----

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Time {
    pub year: u16,
    pub month: u16,
    pub day: u16,
    /// 0 is Sunday.
    pub weekday: u16,
    pub hour: u16,
    pub minute: u16,
    pub second: u16,
    pub ms: u16,
}

pub fn now() -> Time {
    unsafe {
        let mut t: SYSTEMTIME = std::mem::zeroed();
        GetLocalTime(&mut t);
        Time {
            year: t.wYear,
            month: t.wMonth,
            day: t.wDay,
            weekday: t.wDayOfWeek,
            hour: t.wHour,
            minute: t.wMinute,
            second: t.wSecond,
            ms: t.wMilliseconds,
        }
    }
}

// ---- Window dressing ----

/// The app's icon. Each size is made once and kept, since windows go on using it.
pub fn app_icon(size: i32) -> HANDLE {
    thread_local! {
        static MADE: RefCell<HashMap<i32, HANDLE>> = RefCell::default();
    }
    let size = size.clamp(16, 256);
    MADE.with_borrow_mut(|m| *m.entry(size).or_insert_with(|| icon_from(&crate::gfx::icons::app_icon(size))))
}

fn icon_from(b: &Bitmap) -> HANDLE {
    unsafe {
        // The mask is ignored for 32-bit icons but must be there.
        let mask_bits = vec![0u8; (b.w as usize).div_ceil(16) * 2 * b.h as usize];
        let mask = CreateBitmap(b.w, b.h, 1, 1, mask_bits.as_ptr().cast());
        let color = CreateBitmap(b.w, b.h, 1, 32, b.px.as_ptr().cast());
        let i = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
        let icon = CreateIconIndirect(&i);
        DeleteObject(mask);
        DeleteObject(color);
        icon
    }
}

pub fn set_window_icon(h: HWND) {
    for (which, metric) in [(0, SM_CXSMICON), (1, SM_CXICON)] {
        let icon = app_icon(unsafe { GetSystemMetrics(metric) });
        unsafe { SendMessageW(h, WM_SETICON, which, icon) };
    }
}

fn set_dwm(h: HWND, what: u32, v: u32) -> bool {
    unsafe { DwmSetWindowAttribute(h, what, (&raw const v).cast(), 4) == 0 }
}

/// Puts the blurred desktop behind a framed window, for its see-through pixels to show.
/// Returns whether this version of Windows can.
pub fn glass_frame(h: HWND, dark: bool, clear: bool) -> bool {
    const NONE: u32 = 1;
    const ACRYLIC: u32 = 3;
    const NO_COLOR: u32 = 0xFFFF_FFFE;
    set_dwm(h, DWMWA_USE_IMMERSIVE_DARK_MODE, dark as u32);
    set_dwm(h, DWMWA_CAPTION_COLOR, NO_COLOR);
    let extended = unsafe { DwmExtendFrameIntoClientArea(h, &[-1; 4]) } == 0;
    set_dwm(h, DWMWA_SYSTEMBACKDROP_TYPE, if clear { ACRYLIC } else { NONE }) && extended
}

/// Makes a window disappear from the screen at once, or appear, while it stays what it is.
pub fn cloak(h: HWND, on: bool) {
    set_dwm(h, DWMWA_CLOAK, on as u32);
}

/// Whether a window may fade and grow when it appears.
pub fn may_animate(h: HWND, may: bool) {
    set_dwm(h, DWMWA_TRANSITIONS_FORCEDISABLED, !may as u32);
}

/// Whether the person lets windows be see-through, in the Windows settings.
pub fn transparency_on() -> bool {
    read_dword(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize", "EnableTransparency") != Some(0)
}

/// Whether the person wants things to move, in the Windows settings.
pub fn animations_on() -> bool {
    let mut on: BOOL = 1;
    unsafe { SystemParametersInfoW(0x1042, 0, (&raw mut on).cast(), 0) }; // SPI_GETCLIENTAREAANIMATION
    on != 0
}

/// Rounded corners and a thin border for the app's own popups.
pub fn style_popup(h: HWND, border: Color) {
    let (r, g, b) = border.channels();
    set_dwm(h, DWMWA_WINDOW_CORNER_PREFERENCE, 2);
    set_dwm(h, DWMWA_BORDER_COLOR, (b as u32) << 16 | (g as u32) << 8 | r as u32);
}

/// Keeps one of our windows out of screenshots, ours and everyone else's.
pub fn hide_from_capture(h: HWND) -> bool {
    unsafe { SetWindowDisplayAffinity(h, WDA_EXCLUDEFROMCAPTURE) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replacing_keeps_the_old_file_when_writing_fails() {
        let dir = std::env::temp_dir().join(format!("perfectpix-replace-{}", std::process::id()));
        let file = dir.join("a.png");
        replace_file(&file, b"one").unwrap();
        replace_file(&file, b"two").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        // A folder in the way makes the final rename fail.
        let blocked = dir.join("folder.png");
        std::fs::create_dir(&blocked).unwrap();
        assert!(replace_file(&blocked, b"x").is_err());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_text_file_that_cannot_be_read_is_set_aside() {
        let dir = std::env::temp_dir().join(format!("perfectpix-text-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("settings.txt")).unwrap(); // a folder: never readable
        assert_eq!(read_text(&dir.join("settings.txt")), "");
        assert!(dir.join("settings.unreadable").exists() && !dir.join("settings.txt").exists());
        assert_eq!(read_text(&dir.join("none.txt")), "");
        std::fs::write(dir.join("b.txt"), b"\xEF\xBB\xBFa = \xFF\nb = 1").unwrap();
        assert_eq!(read_text(&dir.join("b.txt")), "a = \u{FFFD}\nb = 1");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_a_file_by_that_very_name_is_deleted() {
        let dir = std::env::temp_dir().join(format!("perfectpix-stars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), b"x").unwrap();
        for name in ["*.png", "?.png", "*", ""] {
            assert!(!recycle(&dir.join(name)), "{name}");
        }
        assert!(!recycle(Path::new("a.png")));
        assert!(dir.join("a.png").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
