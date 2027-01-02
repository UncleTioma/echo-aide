//! Links the program icon into echo-aide.exe: shortcuts, the taskbar and Explorer read it from
//! the exe. The `.res` is written here because rc.exe is not on every build machine.

use std::path::PathBuf;
use std::{env, fs};

const ICON: &str = "../echo-platform/assets/echo.ico";
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const LANG_EN_US: u16 = 0x0409;
const CODEPAGE_UNICODE: u16 = 1200;

/// One resource with numeric type, id and language, padded to 4 bytes.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, lang: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for number in [kind, id] {
        out.extend([0xFF, 0xFF]);
        out.extend(number.to_le_bytes());
    }
    // Data version, memory flags, language, version, characteristics.
    out.extend(0u32.to_le_bytes());
    out.extend(0u16.to_le_bytes());
    out.extend(lang.to_le_bytes());
    out.extend([0u8; 8]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn utf16_nul(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity((text.len() + 1) * 2);
    for unit in text.encode_utf16().chain(std::iter::once(0)) {
        out.extend(unit.to_le_bytes());
    }
    out
}

fn version_block(key: &str, value_type: u16, value_len: u16, value: &[u8], children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend([0u8; 2]);
    out.extend(value_len.to_le_bytes());
    out.extend(value_type.to_le_bytes());
    out.extend(utf16_nul(key));
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend(value);
    for child in children {
        out.resize(out.len().next_multiple_of(4), 0);
        out.extend(child);
    }
    let len = (out.len() as u16).to_le_bytes();
    out[0..2].copy_from_slice(&len);
    out
}

fn fixed_file_info(ver: [u16; 4]) -> [u8; 52] {
    let ms = ((ver[0] as u32) << 16) | (ver[1] as u32);
    let ls = ((ver[2] as u32) << 16) | (ver[3] as u32);
    let fields: [u32; 13] = [0xFEEF_04BD, 0x0001_0000, ms, ls, ms, ls, 0x3F, 0, 0x0004_0004, 1, 0, 0, 0];
    let mut out = [0u8; 52];
    for (dst, src) in out.as_chunks_mut::<4>().0.iter_mut().zip(fields) {
        *dst = src.to_le_bytes();
    }
    out
}

fn version_string(key: &str, value: &str) -> Vec<u8> {
    let encoded = utf16_nul(value);
    version_block(key, 1, (encoded.len() / 2) as u16, &encoded, &[])
}

fn version_info() -> Vec<u8> {
    let pkg_ver = env::var("CARGO_PKG_VERSION").expect("CARGO_PKG_VERSION");
    let numeric = [
        env::var("CARGO_PKG_VERSION_MAJOR").expect("CARGO_PKG_VERSION_MAJOR").parse().expect("major"),
        env::var("CARGO_PKG_VERSION_MINOR").expect("CARGO_PKG_VERSION_MINOR").parse().expect("minor"),
        env::var("CARGO_PKG_VERSION_PATCH").expect("CARGO_PKG_VERSION_PATCH").parse().expect("patch"),
        0,
    ];
    let strings = [
        version_string("CompanyName", "Echo"),
        version_string("FileDescription", "Echo Aide"),
        version_string("FileVersion", &pkg_ver),
        version_string("InternalName", "echo-aide"),
        version_string("LegalCopyright", "GPL-3.0-only"),
        version_string("OriginalFilename", "echo-aide.exe"),
        version_string("ProductName", "Echo Aide"),
        version_string("ProductVersion", &pkg_ver),
    ];
    let table_key = format!("{LANG_EN_US:04X}{CODEPAGE_UNICODE:04X}");
    let string_table = version_block(&table_key, 1, 0, &[], &strings);
    let string_file_info = version_block("StringFileInfo", 1, 0, &[], &[string_table]);
    let mut translation = Vec::with_capacity(4);
    translation.extend(LANG_EN_US.to_le_bytes());
    translation.extend(CODEPAGE_UNICODE.to_le_bytes());
    let var = version_block("Translation", 0, 4, &translation, &[]);
    let var_file_info = version_block("VarFileInfo", 1, 0, &[], &[var]);
    let fixed = fixed_file_info(numeric);
    version_block("VS_VERSION_INFO", 0, fixed.len() as u16, &fixed, &[string_file_info, var_file_info])
}

fn res_file(ico: &[u8]) -> Vec<u8> {
    let u16_at = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    let mut out = Vec::new();
    // The empty resource that marks a 32-bit .res file.
    resource(&mut out, 0, 0, 0, &[]);
    let count = u16_at(4);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let entry = 6 + 16 * i as usize;
        let (size, at) = (u32_at(entry + 8), u32_at(entry + 12));
        resource(&mut out, RT_ICON, i + 1, 0, &ico[at..at + size]);
        // The group entry ends with the icon id where the file has an offset.
        group.extend(&ico[entry..entry + 12]);
        group.extend((i + 1).to_le_bytes());
    }
    resource(&mut out, RT_GROUP_ICON, 1, 0, &group);
    resource(&mut out, RT_VERSION, 1, LANG_EN_US, &version_info());
    out
}

fn main() {
    if env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
        println!("cargo:rustc-link-arg-bin=echo-aide=/DEPENDENTLOADFLAG:0x800");
    }
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    let ico = fs::read(ICON).expect("the program icon");
    let path = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("echo-icon.res");
    fs::write(&path, res_file(&ico)).expect("write the icon resource");
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
