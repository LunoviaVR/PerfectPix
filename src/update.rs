//! Finds newer versions among the releases on GitHub, and puts them in place of this one.
//!
//! `releases/latest` answers with a redirect to the newest release, whose address ends in the
//! version. Nothing else is needed, so there is no list of versions to keep up to date.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::win32::*;

const LATEST: &str = "https://github.com/LunoviaVR/PerfectPix/releases/latest";
/// The file of a release that is the program.
const ASSET: &str = "PerfectPix.exe";
const MOST_BYTES: usize = 64 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u32, u32, u32);

impl Version {
    /// `1.2.3`, with or without a `v` in front, and nothing more.
    pub fn parse(s: &str) -> Option<Version> {
        let mut parts = s.strip_prefix('v').unwrap_or(s).split('.').map(|p| {
            let digits = (1..=6).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| p.parse().ok()).flatten()
        });
        let v = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(v)
    }

    /// The one that is running.
    pub fn current() -> Version {
        Version::parse(env!("CARGO_PKG_VERSION")).unwrap_or(Version(0, 0, 0))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The page about a version, for people.
pub fn page(v: Version) -> String {
    LATEST.replace("latest", &format!("tag/v{v}"))
}

// ---- Asking GitHub ----

#[derive(Debug, PartialEq)]
struct Address<'a> {
    secure: bool,
    host: &'a str,
    port: u16,
    path: &'a str,
}

/// Takes an address apart, if it is one that updates may come from.
fn address(url: &str) -> Option<Address<'_>> {
    const MOST: usize = 8192;
    if url.len() > MOST || !url.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    #[cfg(test)]
    if let Some(rest) = url.strip_prefix("http://127.0.0.1:") {
        let (port, _) = rest.split_once('/')?;
        return Some(Address { secure: false, host: "127.0.0.1", port: port.parse().ok()?, path: &rest[port.len()..] });
    }
    let rest = url.strip_prefix("https://")?;
    let (host, path) = rest.split_at(rest.find('/')?);
    let known = host == "github.com" || host.strip_suffix(".githubusercontent.com").is_some_and(is_name);
    known.then_some(Address { secure: true, host, port: 443, path })
}

/// One part of a host name.
fn is_name(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The address a redirect leads to, which may be given without the host.
fn follow(from: &str, to: &str) -> Option<String> {
    if !to.starts_with('/') || to.starts_with("//") {
        return Some(to.into());
    }
    let path = address(from)?.path;
    Some(format!("{}{to}", from.strip_suffix(path)?))
}

struct Internet(isize);

impl Internet {
    fn new(h: isize) -> Result<Internet, String> {
        if h == 0 { Err(trouble()) } else { Ok(Internet(h)) }
    }

    fn set(&self, option: u32, value: u32) -> bool {
        unsafe { WinHttpSetOption(self.0, option, (&raw const value).cast(), 4) != 0 }
    }
}

impl Drop for Internet {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// What went wrong last, in words.
fn trouble() -> String {
    let code = unsafe { GetLastError() };
    match code {
        12002 => "GitHub took too long to answer.".into(),
        12007 | 12029 | 12030 => "GitHub cannot be reached.".into(),
        12175 => "The connection to GitHub is not secure.".into(),
        _ => format!("The connection to GitHub failed ({code})."),
    }
}

const TOO_LARGE: &str = "The download is too large.";
const NO_RELEASE: &str = "GitHub has no release yet.";

struct Answer {
    status: u32,
    location: Option<String>,
    length: Option<usize>,
    body: Vec<u8>,
}

/// Fetches one address, without following redirects. Tells how much of a hundred is there.
fn fetch(url: &str, most: usize, mut part_done: impl FnMut(u8)) -> Result<Answer, String> {
    const AUTOMATIC_PROXY: u32 = 4;
    const SECURE: u32 = 0x0080_0000;
    const SECURE_PROTOCOLS: u32 = 84;
    const DISABLE_FEATURE: u32 = 63;
    const COOKIES_AND_REDIRECTS: u32 = 3;
    const TLS12: u32 = 0x800;
    const TLS13: u32 = 0x2000;
    let to = address(url).ok_or("GitHub answered with an address that is not its own.")?;
    unsafe {
        let agent = wide(concat!("PerfectPix/", env!("CARGO_PKG_VERSION")));
        let session = Internet::new(WinHttpOpen(agent.as_ptr(), AUTOMATIC_PROXY, std::ptr::null(), std::ptr::null(), 0))?;
        WinHttpSetTimeouts(session.0, 15_000, 15_000, 15_000, 30_000);
        if !session.set(SECURE_PROTOCOLS, TLS12 | TLS13) {
            session.set(SECURE_PROTOCOLS, TLS12); // Windows 10 does not know the newer one
        }
        let server = Internet::new(WinHttpConnect(session.0, wide(to.host).as_ptr(), to.port, 0))?;
        let request = Internet::new(WinHttpOpenRequest(
            server.0, wide("GET").as_ptr(), wide(to.path).as_ptr(), std::ptr::null(), std::ptr::null(), std::ptr::null(),
            if to.secure { SECURE } else { 0 },
        ))?;
        if !request.set(DISABLE_FEATURE, COOKIES_AND_REDIRECTS) {
            return Err(trouble());
        }
        if WinHttpSendRequest(request.0, std::ptr::null(), 0, std::ptr::null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, std::ptr::null_mut()) == 0
        {
            return Err(trouble());
        }
        let mut out = Answer {
            status: header(&request, 19).and_then(|s| s.parse().ok()).unwrap_or(0),
            location: header(&request, 33),
            length: header(&request, 5).and_then(|s| s.parse().ok()),
            body: Vec::new(),
        };
        if out.status != 200 {
            return Ok(out);
        }
        if out.length.is_some_and(|n| n > most) {
            return Err(TOO_LARGE.into());
        }
        let mut part = vec![0u8; 64 << 10];
        let mut told = 0;
        loop {
            let mut n = 0;
            if WinHttpReadData(request.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n) == 0 {
                return Err(trouble());
            }
            if n == 0 {
                return Ok(out);
            }
            if out.body.len() + n as usize > most {
                return Err(TOO_LARGE.into());
            }
            out.body.extend_from_slice(&part[..n as usize]);
            let done = out.length.map_or(0, |all| (out.body.len() * 100 / all.max(1)).min(100) as u8);
            if done > told {
                told = done;
                part_done(done);
            }
        }
    }
}

fn header(request: &Internet, which: u32) -> Option<String> {
    let mut buf = vec![0u16; 8192];
    let mut bytes = 2 * buf.len() as u32;
    let name = std::ptr::null();
    let ok = unsafe {
        WinHttpQueryHeaders(request.0, which, name, buf.as_mut_ptr().cast(), &mut bytes, std::ptr::null_mut()) != 0
    };
    ok.then(|| from_wide(&buf))
}

/// The newest release: its version, and where its program is.
fn latest(start: &str) -> Result<(Version, String), String> {
    let mut url = start.to_owned();
    for _ in 0..5 {
        // A page instead of a redirect is what a repository without releases has here.
        let a = fetch(&url, 0, |_| ()).map_err(|e| if e == TOO_LARGE { NO_RELEASE.into() } else { e })?;
        let to = match (a.status, a.location) {
            (300..=399, Some(to)) => follow(&url, &to).ok_or("GitHub gave an unusable answer.")?,
            (404, _) => return Err(NO_RELEASE.into()),
            (code, _) => return Err(format!("GitHub answered with code {code}.")),
        };
        if let Some((release, tag)) = to.split_once("/releases/tag/") {
            let v = Version::parse(tag).ok_or("The newest release has no usable version number.")?;
            return Ok((v, format!("{release}/releases/download/{tag}/{ASSET}")));
        }
        url = to;
    }
    Err(NO_RELEASE.into())
}

fn download(start: &str, mut part_done: impl FnMut(u8)) -> Result<Vec<u8>, String> {
    let mut url = start.to_owned();
    for _ in 0..5 {
        let a = fetch(&url, MOST_BYTES, &mut part_done)?;
        match (a.status, a.location) {
            (200, _) if a.length != Some(a.body.len()) => return Err("The download was cut short.".into()),
            (200, _) if !is_program(&a.body) => return Err("The download is not a program.".into()),
            (200, _) => return Ok(a.body),
            (300..=399, Some(to)) => url = follow(&url, &to).ok_or("GitHub gave an unusable answer.")?,
            (404, _) => return Err("The newest release does not contain the program.".into()),
            (code, _) => return Err(format!("GitHub answered with code {code}.")),
        }
    }
    Err("GitHub gave an unusable answer.".into())
}

/// Whether this starts like a 64-bit Windows program.
fn is_program(b: &[u8]) -> bool {
    let Some(at) = b.get(0x3C..0x40).and_then(|p| p.try_into().ok()).map(u32::from_le_bytes) else { return false };
    b.starts_with(b"MZ") && b.get(at as usize..).is_some_and(|pe| pe.starts_with(b"PE\0\0\x64\x86"))
}

// ---- Taking its place ----

/// The files beside the program while it is replaced: the new one, and the one that was.
fn beside(exe: &Path) -> (PathBuf, PathBuf) {
    (exe.with_extension("update.exe"), exe.with_extension("replaced.exe"))
}

/// Removes what an earlier update left. The old program may still be on its way out.
pub fn clean_up(exe: &Path) {
    let (new, old) = beside(exe);
    let _ = std::fs::remove_file(new);
    for wait in [0, 500, 2000, 8000] {
        std::thread::sleep(Duration::from_millis(wait));
        if !old.exists() || std::fs::remove_file(&old).is_ok() {
            return;
        }
    }
}

/// Writes the new program next to this one and makes sure that it runs.
fn prepare(exe: &Path, data: &[u8], works: impl Fn(&Path) -> bool) -> Result<PathBuf, String> {
    let (new, _) = beside(exe);
    let _ = std::fs::remove_file(&new);
    // A new file, and never a link that someone else put there.
    let written = std::fs::File::create_new(&new).and_then(|mut f| f.write_all(data).and_then(|()| f.sync_all()));
    let ok = match written {
        Err(e) => Err(format!("The folder of PerfectPix cannot be written to. {e}")),
        Ok(()) if !works(&new) => Err("The new version does not run on this computer.".into()),
        Ok(()) => Ok(new.clone()),
    };
    if ok.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    ok
}

/// Puts `new` where the running program is. Windows lets a program be renamed while it runs,
/// but not deleted, so it stays beside it until the next start.
fn swap(exe: &Path, new: &Path) -> std::io::Result<()> {
    let (_, old) = beside(exe);
    let _ = std::fs::remove_file(&old);
    // With a second name for the old one, the new one takes its place in a single step.
    if std::fs::hard_link(exe, &old).is_ok() {
        if std::fs::rename(new, exe).is_ok() {
            return Ok(());
        }
        std::fs::remove_file(&old)?;
    }
    std::fs::rename(exe, &old)?;
    std::fs::rename(new, exe).inspect_err(|_| {
        let _ = std::fs::rename(&old, exe);
    })
}

/// Lets a downloaded program say which version it is. See `answer`.
fn runs(new: &Path, v: Version) -> bool {
    let quiet = |c: &mut Command| c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = quiet(Command::new(new).args(["--verify", &v.to_string()])) else { return false };
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(30) {
        match child.try_wait() {
            Ok(Some(status)) => return status.code() == Some(VERIFIED),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// Not zero, which any program might end with.
const VERIFIED: i32 = 77;

/// The exit code for `--verify <version>`.
pub fn answer(version: &str) -> i32 {
    if Version::parse(version) == Some(Version::current()) { VERIFIED } else { 1 }
}

// ---- All of it ----

#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// There is nothing newer.
    Current,
    /// A newer one is in place, and runs from the next start on.
    Installed(Version),
    /// There is a newer one, but it could not be put in place.
    Stuck(Version, String),
}

/// Looks for a newer version and installs it. `loading` hears about the version and how much of
/// a hundred is there, and `hold` gives something to keep while files change places.
pub fn run<H>(exe: &Path, loading: impl Fn(Version, u8), hold: impl Fn() -> H) -> Result<Found, String> {
    run_from(LATEST, Version::current(), exe, loading, hold)
}

fn run_from<H>(
    start: &str,
    current: Version,
    exe: &Path,
    loading: impl Fn(Version, u8),
    hold: impl Fn() -> H,
) -> Result<Found, String> {
    let (v, program) = latest(start)?;
    if v <= current {
        return Ok(Found::Current);
    }
    loading(v, 0);
    // It may be in place already, put there by a copy that uses other settings.
    if runs(exe, v) {
        return Ok(Found::Installed(v));
    }
    let data = download(&program, |part| loading(v, part))?;
    let done = prepare(exe, &data, |p| runs(p, v)).and_then(|new| {
        let _held = hold();
        swap(exe, &new).map_err(|e| {
            let _ = std::fs::remove_file(&new);
            format!("The program file could not be replaced. {e}")
        })
    });
    Ok(match done {
        Ok(()) => Found::Installed(v),
        Err(e) => Found::Stuck(v, e),
    })
}

/// What anyone can make of the addresses and versions that arrive.
#[cfg(test)]
pub fn digest(s: &str) {
    let _ = Version::parse(s).map(|v| assert_eq!(Version::parse(&v.to_string()), Some(v)));
    if let Some(a) = address(s) {
        assert!(a.path.starts_with('/'));
        assert!(!a.secure || a.host == "github.com" || a.host.ends_with(".githubusercontent.com"), "{s}");
    }
    let _ = follow("https://github.com/a/b", s).as_deref().map(address);
    let _ = is_program(s.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::net::TcpListener;

    #[test]
    fn versions() {
        let v = |s| Version::parse(s);
        assert_eq!(v("v1.2.3"), Some(Version(1, 2, 3)));
        assert_eq!(v("0.10.0"), Some(Version(0, 10, 0)));
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("0.99.99"));
        for bad in ["", "v", "1", "1.2", "1.2.3.4", "1.2.x", "1.2.-3", "1.2.+3", "1.2.3-beta", " 1.2.3", "vv1.2.3", "1..3", "1.2.9999999"] {
            assert_eq!(v(bad), None, "{bad}");
        }
        assert_ne!(Version::current(), Version(0, 0, 0));
        assert_eq!(answer(env!("CARGO_PKG_VERSION")), VERIFIED);
        assert_ne!(answer("0.0.1"), VERIFIED);
    }

    #[test]
    fn only_github_is_asked() {
        for good in [
            LATEST, "https://github.com/", "https://release-assets.githubusercontent.com/x?sig=a%2Fb",
            "https://objects.githubusercontent.com/github-production-release-asset/1",
        ] {
            assert!(address(good).is_some_and(|a| a.secure && a.port == 443), "{good}");
        }
        for bad in [
            "http://github.com/x", "https://github.com", "https://github.com.evil.com/x", "https://evilgithub.com/x",
            "https://github.com@evil.com/x", "https://evil.com/github.com/", "https://github.com:444/x", "//github.com/x",
            "https://evilgithubusercontent.com/x", "https://a.b.githubusercontent.com/x", "https://.githubusercontent.com/x",
            "https://github.com\\@evil.com/x", "https://GITHUB.com/x", "file:///c:/x", "https://github.com/a b", "", "https://github.com/\n",
            "https://evil.com#.githubusercontent.com/x", "https://evil.com?.githubusercontent.com/x",
        ] {
            assert_eq!(address(bad), None, "{bad}");
        }
        assert_eq!(follow("https://github.com/a/b", "/c/d").as_deref(), Some("https://github.com/c/d"));
        assert_eq!(follow("https://github.com/a/b", "//evil.com/d").as_deref(), Some("//evil.com/d"));
    }

    /// Answers one connection after the other with these, and returns its address.
    fn server(answers: Vec<Vec<u8>>) -> String {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for a in answers {
                let Ok((mut s, _)) = l.accept() else { return };
                let lines = BufReader::new(s.try_clone().unwrap()).lines();
                lines.map_while(Result::ok).take_while(|l| !l.is_empty()).for_each(drop);
                let _ = s.write_all(&a);
            }
        });
        at
    }

    fn redirect(to: &str) -> Vec<u8> {
        format!("HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").into()
    }

    fn file(body: &[u8], length: usize) -> Vec<u8> {
        let head = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\nConnection: close\r\n\r\n");
        [head.as_bytes(), body].concat()
    }

    fn program(n: usize) -> Vec<u8> {
        let mut b = vec![7u8; n.max(0x90)];
        b[..2].copy_from_slice(b"MZ");
        b[0x3C..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        b[0x80..0x86].copy_from_slice(b"PE\0\0\x64\x86");
        b
    }

    #[test]
    fn the_newest_release_is_found() {
        let at = server(vec![redirect("/new/name/releases/latest"), redirect("/new/name/releases/tag/v2.0.1")]);
        let (v, program) = latest(&format!("{at}/old/releases/latest")).unwrap();
        assert_eq!(v, Version(2, 0, 1));
        assert_eq!(program, format!("{at}/new/name/releases/download/v2.0.1/PerfectPix.exe"));

        let ask = |answers| latest(&format!("{}/x", server(answers))).unwrap_err();
        assert!(ask(vec![redirect("/x/releases/tag/nightly")]).contains("version number"));
        assert!(ask(vec![redirect("https://evil.com/x/releases/latest")]).contains("not its own"));
        assert!(ask(vec![redirect("/x"); 9]).contains("no release"));
        assert!(ask(vec![file(b"a page", 6)]).contains("no release"));
        assert!(ask(vec![b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()]).contains("no release"));
        assert!(ask(vec![b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n".to_vec()]).contains("503"));
        assert!(ask(vec![b"nonsense\r\n\r\n".to_vec()]).contains("GitHub"));
        assert!(ask(vec![vec![]]).contains("GitHub"));
        // The address of the program is checked when it is fetched.
        let (_, evil) = latest(&format!("{}/x", server(vec![redirect("https://evil.com/releases/tag/v9.9.9")]))).unwrap();
        assert!(download(&evil, |_| ()).unwrap_err().contains("not its own"));
    }

    #[test]
    fn only_a_whole_program_is_accepted() {
        let parts = std::cell::RefCell::new(Vec::new());
        let get = |answers| download(&format!("{}/x", server(answers)), |p| parts.borrow_mut().push(p));
        let good = program(300_000);
        assert!(get(vec![redirect("/elsewhere?a=b"), file(&good, good.len())]).unwrap() == good);
        assert_eq!(parts.borrow().last(), Some(&100));
        assert!(parts.borrow().is_sorted_by(|a, b| a < b), "it never goes back");
        assert!(get(vec![file(&good[..200_000], good.len())]).is_err());
        assert!(get(vec![file(&good, MOST_BYTES + 1)]).unwrap_err().contains("too large"));
        assert!(get(vec![file(b"<html>Sorry</html>", 18)]).unwrap_err().contains("not a program"));
        assert!(get(vec![file(b"MZ", 2)]).unwrap_err().contains("not a program"));
        let unknown = [b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n", &good[..]].concat();
        assert!(get(vec![unknown]).unwrap_err().contains("cut short"));
        assert!(get(vec![redirect("https://evil.com/PerfectPix.exe")]).unwrap_err().contains("not its own"));
        assert!(get(vec![redirect("/x"); 9]).unwrap_err().contains("unusable"));
        assert!(download("http://127.0.0.1:1/x", |_| ()).unwrap_err().contains("cannot be reached"));
    }

    /// The whole way, with the finished program that `PERFECTPIX_PROGRAM` names: found,
    /// downloaded, tried out and put in place, or refused with the old one untouched.
    #[test]
    #[ignore = "needs the finished program"]
    fn a_real_program_is_installed() {
        let new = std::fs::read(std::env::var("PERFECTPIX_PROGRAM").unwrap()).unwrap();
        let dir = std::env::temp_dir().join(format!("perfectpix-whole-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("PerfectPix.exe");
        let go = |tag: Version, body: &[u8]| {
            std::fs::write(&exe, b"the old one").unwrap();
            let at = server(vec![redirect(&format!("/me/it/releases/tag/v{tag}")), redirect("/files/1"), file(body, body.len())]);
            let loading = std::cell::Cell::new(None);
            let r = run_from(&format!("{at}/x"), Version(0, 0, 1), &exe, |v, _| loading.set(Some(v)), || ());
            assert_eq!(loading.get(), (tag > Version(0, 0, 1)).then_some(tag));
            (r, std::fs::read(&exe).unwrap())
        };
        let v = Version::current();
        let (r, now) = go(v, &new);
        assert_eq!(r, Ok(Found::Installed(v)));
        assert!(now == new);
        assert_eq!(go(Version(0, 0, 1), &new), (Ok(Found::Current), b"the old one".to_vec()));
        // Another version than the release says, a program that cannot run, and a damaged one.
        let mut damaged = new.clone();
        damaged[new.len() / 3..].fill(0xCC);
        for (tag, body) in [(Version(99, 0, 0), &new), (v, &program(5000)), (v, &damaged)] {
            let (r, now) = go(tag, body);
            assert!(matches!(&r, Ok(Found::Stuck(t, why)) if *t == tag && why.contains("does not run")), "{r:?}");
            assert_eq!(now, b"the old one");
            assert!(!exe.with_extension("update.exe").exists());
        }
        clean_up(&exe);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_program_changes_places_or_stays() {
        let dir = std::env::temp_dir().join(format!("perfectpix-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("Perfect Pix.exe");
        std::fs::write(&exe, b"old").unwrap();
        let names = || {
            let mut n: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
            n.sort();
            n
        };
        assert!(prepare(&exe, b"broken", |_| false).unwrap_err().contains("does not run"));
        assert_eq!(names(), ["Perfect Pix.exe"]);
        for round in 0..3 {
            let new = prepare(&exe, format!("new {round}").as_bytes(), |p| p.exists()).unwrap();
            swap(&exe, &new).unwrap();
            assert_eq!(std::fs::read_to_string(&exe).unwrap(), format!("new {round}"));
            assert_eq!(names(), ["Perfect Pix.exe", "Perfect Pix.replaced.exe"]);
        }
        assert!(swap(&exe, &dir.join("missing.exe")).is_err());
        assert_eq!(std::fs::read_to_string(&exe).unwrap(), "new 2", "a failed swap must leave the program");
        clean_up(&exe);
        assert_eq!(names(), ["Perfect Pix.exe"]);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(prepare(&exe, b"x", |_| true).unwrap_err().contains("cannot be written"));
    }
}
