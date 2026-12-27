//! Draws the app icon with the app's own renderer and packs it, a manifest and version
//! information into a resource file for the linker. No resource compiler needed.
#![allow(dead_code, unused_imports)] // the app uses the rest

#[path = "src/codec/mod.rs"]
mod codec;
#[path = "src/gfx/mod.rs"]
mod gfx;

use std::path::Path;

const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity type="win32" name="PerfectPix" version="1.0.0.0"/>
  <dependency><dependentAssembly>
    <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0"
      processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
  </dependentAssembly></dependency>
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges>
    <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
  </requestedPrivileges></security></trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application>
    <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
  </application></compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings>
    <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
  </windowsSettings></application>
</assembly>
"#;

#[derive(Default)]
struct Bytes(Vec<u8>);

impl Bytes {
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend(v.to_le_bytes());
        self
    }
    fn raw(&mut self, v: &[u8]) -> &mut Self {
        self.0.extend(v);
        self
    }
    fn text(&mut self, s: &str) -> &mut Self {
        s.encode_utf16().chain([0]).for_each(|c| {
            self.u16(c);
        });
        self
    }
    fn align(&mut self) -> &mut Self {
        self.0.resize(self.0.len().next_multiple_of(4), 0);
        self
    }

    /// One entry of a `.res` file, named by number.
    fn resource(&mut self, kind: u16, id: u16, data: &[u8]) {
        self.u32(data.len() as u32).u32(32);
        self.u16(0xFFFF).u16(kind).u16(0xFFFF).u16(id);
        self.u32(0).u16(0x1030).u16(if kind == 0 { 0 } else { 0x0409 }).u32(0).u32(0);
        self.raw(data).align();
    }

    /// A version block: a name, a value, and children, prefixed with the total length.
    fn block(&mut self, key: &str, text: bool, value_len: u16, value: &[u8], children: &[Bytes]) {
        let mut b = Bytes::default();
        b.u16(0).u16(value_len).u16(text as u16).text(key).align().raw(value);
        for c in children {
            b.align().raw(&c.0);
        }
        let n = b.0.len() as u16;
        b.0[..2].copy_from_slice(&n.to_le_bytes());
        self.raw(&b.0);
    }
}

/// Icon images: PNG for the large one, classic bitmaps for the rest, which every shell reads.
fn icon_image(size: i32) -> Vec<u8> {
    let b = gfx::icons::app_icon(size);
    if size >= 256 {
        return codec::png::encode(&b);
    }
    let mut o = Bytes::default();
    o.u32(40).u32(size as u32).u32(size as u32 * 2).u16(1).u16(32);
    (0..6).for_each(|_| {
        o.u32(0);
    });
    for y in (0..size).rev() {
        b.row(y).iter().for_each(|&p| {
            o.u32(p);
        });
    }
    // The mask that predates alpha. All zero: transparency comes from the alpha channel.
    o.raw(&vec![0; (size as usize).div_ceil(32) * 4 * size as usize]);
    o.0
}

fn version_info() -> Bytes {
    let part = |k: &str| std::env::var(format!("CARGO_PKG_VERSION_{k}")).unwrap().parse::<u32>().unwrap();
    let (major, minor, patch) = (part("MAJOR"), part("MINOR"), part("PATCH"));
    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let mut fixed = Bytes::default();
    fixed.u32(0xFEEF_04BD).u32(0x1_0000);
    for _ in 0..2 {
        fixed.u32(major << 16 | minor).u32(patch << 16);
    }
    fixed.u32(0x3F).u32(0).u32(0x4_0004).u32(1).u32(0).u32(0).u32(0);

    let strings = [
        ("FileDescription", "PerfectPix"), // what Task Manager shows
        ("FileVersion", &version),
        ("InternalName", "perfectpix"),
        ("OriginalFilename", "perfectpix.exe"),
        ("ProductName", "PerfectPix"),
        ("ProductVersion", &version),
    ];
    let strings = strings.map(|(k, v)| {
        let (mut b, mut value) = (Bytes::default(), Bytes::default());
        value.text(v);
        b.block(k, true, v.len() as u16 + 1, &value.0, &[]);
        b
    });
    let (mut table, mut string_info) = (Bytes::default(), Bytes::default());
    table.block("040904B0", true, 0, &[], &strings);
    string_info.block("StringFileInfo", true, 0, &[], &[table]);
    let (mut translation, mut var_info) = (Bytes::default(), Bytes::default());
    translation.block("Translation", false, 4, &[0x09, 0x04, 0xB0, 0x04], &[]);
    var_info.block("VarFileInfo", true, 0, &[], &[translation]);
    let mut all = Bytes::default();
    all.block("VS_VERSION_INFO", false, fixed.0.len() as u16, &fixed.0, &[string_info, var_info]);
    all
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/gfx");
    println!("cargo:rerun-if-changed=src/codec");
    if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc") {
        return; // other linkers want a different format; the app runs without it
    }
    // Libraries the app is linked to come from System32 only, whatever lies next to the app.
    // CETCOMPAT makes the processor check that functions return to where they were called.
    for option in ["/DEPENDENTLOADFLAG:0x800", "/CETCOMPAT"] {
        println!("cargo:rustc-link-arg-bins={option}");
    }
    let mut res = Bytes::default();
    res.resource(0, 0, &[]);
    let sizes = [16, 20, 24, 32, 40, 48, 64, 256];
    let mut group = Bytes::default();
    group.u16(0).u16(1).u16(sizes.len() as u16);
    for (i, size) in sizes.into_iter().enumerate() {
        let data = icon_image(size);
        let id = i as u16 + 1;
        group.u8(size as u8).u8(size as u8).u8(0).u8(0).u16(1).u16(32).u32(data.len() as u32).u16(id);
        res.resource(RT_ICON, id, &data);
    }
    res.resource(RT_GROUP_ICON, 1, &group.0);
    res.resource(RT_VERSION, 1, &version_info().0);
    res.resource(RT_MANIFEST, 1, MANIFEST.as_bytes());
    let out = Path::new(&std::env::var("OUT_DIR").unwrap()).join("app.res");
    std::fs::write(&out, res.0).unwrap();
    println!("cargo:rustc-link-arg-bins={}", out.display());
}
