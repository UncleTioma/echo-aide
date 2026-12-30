//! Links the program icon into echo-aide.exe: shortcuts, the taskbar and Explorer read it from
//! the exe. The `.res` is written here because rc.exe is not on every build machine.

use std::path::PathBuf;
use std::{env, fs};

const ICON: &str = "../echo-platform/assets/echo.ico";
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;

/// One resource with numeric type and id, padded to 4 bytes.
fn resource(out: &mut Vec<u8>, kind: u16, id: u16, data: &[u8]) {
    out.extend((data.len() as u32).to_le_bytes());
    out.extend(32u32.to_le_bytes());
    for number in [kind, id] {
        out.extend([0xFF, 0xFF]);
        out.extend(number.to_le_bytes());
    }
    // Data version, memory flags, neutral language, version, characteristics.
    out.extend([0u8; 16]);
    out.extend(data);
    out.resize(out.len().next_multiple_of(4), 0);
}

fn res_file(ico: &[u8]) -> Vec<u8> {
    let u16_at = |at: usize| u16::from_le_bytes([ico[at], ico[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes([ico[at], ico[at + 1], ico[at + 2], ico[at + 3]]) as usize;
    let mut out = Vec::new();
    // The empty resource that marks a 32-bit .res file.
    resource(&mut out, 0, 0, &[]);
    let count = u16_at(4);
    let mut group = ico[..6].to_vec();
    for i in 0..count {
        let entry = 6 + 16 * i as usize;
        let (size, at) = (u32_at(entry + 8), u32_at(entry + 12));
        resource(&mut out, RT_ICON, i + 1, &ico[at..at + size]);
        // The group entry ends with the icon id where the file has an offset.
        group.extend(&ico[entry..entry + 12]);
        group.extend((i + 1).to_le_bytes());
    }
    resource(&mut out, RT_GROUP_ICON, 1, &group);
    out
}

fn main() {
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rerun-if-changed=build.rs");
    let ico = fs::read(ICON).expect("the program icon");
    let path = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("echo-icon.res");
    fs::write(&path, res_file(&ico)).expect("write the icon resource");
    println!("cargo:rustc-link-arg-bins={}", path.display());
}
