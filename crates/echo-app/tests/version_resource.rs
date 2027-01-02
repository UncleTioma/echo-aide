use std::fs;
use std::path::Path;

fn read_u16(buf: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([buf[at], buf[at + 1]])
}

fn read_u32(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

fn find_rsrc_entry(pe: &[u8], rsrc_base: usize, dir_offset: usize, target_id: u16) -> u32 {
    let dir = rsrc_base + dir_offset;
    let named = read_u16(pe, dir + 12) as usize;
    let id_count = read_u16(pe, dir + 14) as usize;
    let entries = dir + 16 + named * 8;
    for i in 0..id_count {
        let entry = entries + i * 8;
        let id = read_u32(pe, entry);
        if id == u32::from(target_id) {
            return read_u32(pe, entry + 4);
        }
    }
    panic!("resource id {target_id} not found");
}

fn extract_rt_version(pe: &[u8]) -> Vec<u8> {
    assert_eq!(&pe[0..2], b"MZ");
    let pe_off = read_u32(pe, 0x3C) as usize;
    assert_eq!(&pe[pe_off..pe_off + 4], b"PE\0\0");
    let coff = pe_off + 4;
    let num_sections = read_u16(pe, coff + 2) as usize;
    let opt_size = read_u16(pe, coff + 16) as usize;
    let opt = coff + 20;
    let data_dir_off = match read_u16(pe, opt) {
        0x010B => opt + 96,
        0x020B => opt + 112,
        other => panic!("unexpected PE optional header magic: {other:#x}"),
    };
    let rsrc_rva = read_u32(pe, data_dir_off + 16);
    assert_ne!(rsrc_rva, 0, "missing .rsrc data directory");
    let sections = opt + opt_size;
    let rva_to_offset = |rva: u32| -> usize {
        for i in 0..num_sections {
            let sec = sections + i * 40;
            let vsize = read_u32(pe, sec + 8);
            let va = read_u32(pe, sec + 12);
            let raw_size = read_u32(pe, sec + 16);
            let raw_ptr = read_u32(pe, sec + 20);
            let span = vsize.max(raw_size);
            if rva >= va && rva < va + span {
                return (raw_ptr + (rva - va)) as usize;
            }
        }
        panic!("RVA {rva:#x} not inside any section");
    };
    let rsrc_base = rva_to_offset(rsrc_rva);
    let type_off = find_rsrc_entry(pe, rsrc_base, 0, 16);
    assert_ne!(type_off & 0x8000_0000, 0);
    let name_off = find_rsrc_entry(pe, rsrc_base, (type_off & 0x7FFF_FFFF) as usize, 1);
    assert_ne!(name_off & 0x8000_0000, 0);
    let lang_off = find_rsrc_entry(pe, rsrc_base, (name_off & 0x7FFF_FFFF) as usize, 0x0409);
    assert_eq!(lang_off & 0x8000_0000, 0);
    let data_entry = rsrc_base + lang_off as usize;
    let data_rva = read_u32(pe, data_entry);
    let data_size = read_u32(pe, data_entry + 4) as usize;
    let data_off = rva_to_offset(data_rva);
    pe[data_off..data_off + data_size].to_vec()
}

struct VersionBlock<'a> {
    key: String,
    value_type: u16,
    value_len: u16,
    value: &'a [u8],
    children: Vec<VersionBlock<'a>>,
}

fn decode_utf16_le(bytes: &[u8]) -> String {
    assert_eq!(bytes.len() % 2, 0);
    let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().copied().map(u16::from_le_bytes).collect();
    String::from_utf16(&units).expect("valid UTF-16")
}

fn parse_block(buf: &[u8]) -> (VersionBlock<'_>, usize) {
    let total_len = read_u16(buf, 0) as usize;
    let value_len = read_u16(buf, 2);
    let value_type = read_u16(buf, 4);
    let mut pos = 6;
    let mut key_units = Vec::new();
    loop {
        let unit = read_u16(buf, pos);
        pos += 2;
        if unit == 0 {
            break;
        }
        key_units.push(unit);
    }
    let key = String::from_utf16(&key_units).expect("valid key UTF-16");
    pos = pos.next_multiple_of(4);
    let val_bytes = if value_type == 1 { usize::from(value_len) * 2 } else { usize::from(value_len) };
    let value = &buf[pos..pos + val_bytes];
    pos += val_bytes;
    let mut children = Vec::new();
    while pos.next_multiple_of(4) < total_len {
        pos = pos.next_multiple_of(4);
        let (child, child_len) = parse_block(&buf[pos..total_len]);
        children.push(child);
        pos += child_len;
    }
    assert_eq!(pos, total_len);
    (VersionBlock { key, value_type, value_len, value, children }, total_len)
}

#[test]
fn exe_has_expected_version_resource() {
    let exe = fs::read(Path::new(env!("CARGO_BIN_EXE_echo-aide"))).expect("read built echo-aide.exe");
    let raw = extract_rt_version(&exe);
    let (root, parsed_len) = parse_block(&raw);
    assert!(parsed_len <= raw.len());
    assert_eq!(root.key, "VS_VERSION_INFO");
    assert_eq!(root.value_type, 0);
    assert_eq!(root.value_len, 52);

    let major: u16 = env!("CARGO_PKG_VERSION_MAJOR").parse().unwrap();
    let minor: u16 = env!("CARGO_PKG_VERSION_MINOR").parse().unwrap();
    let patch: u16 = env!("CARGO_PKG_VERSION_PATCH").parse().unwrap();
    let expected_ms = (u32::from(major) << 16) | u32::from(minor);
    let expected_ls = u32::from(patch) << 16;

    assert_eq!(read_u32(root.value, 0), 0xFEEF_04BD);
    assert_eq!(read_u32(root.value, 4), 0x0001_0000);
    assert_eq!(read_u32(root.value, 8), expected_ms);
    assert_eq!(read_u32(root.value, 12), expected_ls);
    assert_eq!(read_u32(root.value, 16), expected_ms);
    assert_eq!(read_u32(root.value, 20), expected_ls);
    assert_eq!(read_u32(root.value, 32), 0x0004_0004);
    assert_eq!(read_u32(root.value, 36), 1);

    let string_file_info = root.children.iter().find(|c| c.key == "StringFileInfo").expect("StringFileInfo");
    let string_table = string_file_info
        .children
        .iter()
        .find(|c| c.key.eq_ignore_ascii_case("040904B0"))
        .expect("040904B0 StringTable");

    let pairs: Vec<(String, String)> = string_table
        .children
        .iter()
        .map(|entry| {
            assert_eq!(entry.value_type, 1);
            assert_eq!(usize::from(entry.value_len) * 2, entry.value.len());
            let decoded = decode_utf16_le(entry.value);
            let text = decoded.strip_suffix('\0').expect("NUL-terminated string").to_string();
            (entry.key.clone(), text)
        })
        .collect();

    let pkg_ver = env!("CARGO_PKG_VERSION");
    let expected = [
        ("CompanyName", "Echo"),
        ("FileDescription", "Echo Aide"),
        ("FileVersion", pkg_ver),
        ("InternalName", "echo-aide"),
        ("LegalCopyright", "GPL-3.0-only"),
        ("OriginalFilename", "echo-aide.exe"),
        ("ProductName", "Echo Aide"),
        ("ProductVersion", pkg_ver),
    ];
    for (key, val) in expected {
        let found = pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str());
        assert_eq!(found, Some(val), "mismatch for {key}");
    }

    let var_file_info = root.children.iter().find(|c| c.key == "VarFileInfo").expect("VarFileInfo");
    let translation = var_file_info.children.iter().find(|c| c.key == "Translation").expect("Translation");
    assert_eq!(translation.value_type, 0);
    assert_eq!(translation.value_len, 4);
    assert_eq!(read_u16(translation.value, 0), 0x0409);
    assert_eq!(read_u16(translation.value, 2), 1200);
}

#[cfg(target_env = "msvc")]
#[test]
fn imported_libraries_use_the_system_directory() {
    let pe = fs::read(env!("CARGO_BIN_EXE_echo-aide")).unwrap();
    let pe_offset = read_u32(&pe, 0x3C) as usize;
    let coff = pe_offset + 4;
    let opt = coff + 20;
    let (directories, dependent_flags) = match read_u16(&pe, opt) {
        0x010B => (opt + 96, 54),
        0x020B => (opt + 112, 78),
        other => panic!("unexpected PE optional header magic: {other:#x}"),
    };
    let config_rva = read_u32(&pe, directories + 10 * 8);
    assert_ne!(config_rva, 0, "load configuration is present");
    let sections = opt + read_u16(&pe, coff + 16) as usize;
    for i in 0..read_u16(&pe, coff + 2) as usize {
        let section = sections + i * 40;
        let address = read_u32(&pe, section + 12);
        let size = read_u32(&pe, section + 8).max(read_u32(&pe, section + 16));
        if config_rva >= address && config_rva - address < size {
            let config = (read_u32(&pe, section + 20) + config_rva - address) as usize;
            assert!(read_u32(&pe, config) as usize >= dependent_flags + 2);
            assert_eq!(read_u16(&pe, config + dependent_flags), 0x800);
            return;
        }
    }
    panic!("load configuration is inside a PE section");
}
