//! solidcraft.exe's Windows resources (build.rs, `build/windows_res.rs`): the `.res` file the build
//! writes with no resource compiler, read back field by field.

#[path = "../build/windows_res.rs"]
#[allow(dead_code)]
mod windows_res;

const ICO: &[u8] = include_bytes!("../../../assets/icons/app/windows/exports/solidcraft-executable.ico");
const MANIFEST: &[u8] = include_bytes!("../solidcraft.exe.manifest");

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// One resource of a `.res`: type, name, memory flags, language and data.
struct Entry<'a> {
    kind: u16,
    name: u16,
    flags: u16,
    language: u16,
    data: &'a [u8],
}

fn entries(res: &[u8]) -> Vec<Entry<'_>> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < res.len() {
        let (size, header) = (u32_at(res, at) as usize, u32_at(res, at + 4) as usize);
        assert_eq!(header, 32, "type and name are ordinals");
        assert_eq!((u16_at(res, at + 8), u16_at(res, at + 12)), (0xFFFF, 0xFFFF));
        assert_eq!(u32_at(res, at + 16), 0, "DataVersion");
        out.push(Entry {
            kind: u16_at(res, at + 10),
            name: u16_at(res, at + 14),
            flags: u16_at(res, at + 20),
            language: u16_at(res, at + 22),
            data: &res[at + header..at + header + size],
        });
        at += header + size.next_multiple_of(4);
    }
    assert_eq!(at, res.len(), "the last entry ends the file");
    out
}

/// A version-resource node: key, `wType`, value and children.
struct Node {
    key: String,
    kind: u16,
    value: Vec<u8>,
    children: Vec<Node>,
}

fn node(b: &[u8]) -> Node {
    let (length, value_length, kind) = (u16_at(b, 0) as usize, u16_at(b, 2) as usize, u16_at(b, 4));
    let b = &b[..length];
    let mut at = 6;
    let mut key = Vec::new();
    while u16_at(b, at) != 0 {
        key.push(u16_at(b, at));
        at += 2;
    }
    at = (at + 2).next_multiple_of(4);
    let value_bytes = if kind == 1 { value_length * 2 } else { value_length };
    let value = b[at..at + value_bytes].to_vec();
    at += value_bytes;
    let mut children = Vec::new();
    while at.next_multiple_of(4) < b.len() {
        at = at.next_multiple_of(4);
        let child_length = u16_at(b, at) as usize;
        children.push(node(&b[at..at + child_length]));
        at += child_length;
    }
    Node { key: String::from_utf16(&key).unwrap(), kind, value, children }
}

fn text(value: &[u8]) -> String {
    let units: Vec<u16> = value.chunks(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
    assert_eq!(units.last(), Some(&0), "a string value ends in NUL");
    String::from_utf16(&units[..units.len() - 1]).unwrap()
}

#[test]
fn the_exe_carries_every_icon_image_and_a_group_that_lists_them() {
    let res = windows_res::resource_file(ICO, MANIFEST, "0.69.0").unwrap();
    let entries = entries(&res);
    let images = u16_at(ICO, 4) as usize;
    assert!(images >= 7, "the .ico has its 16 to 256 pixel images");
    assert_eq!(entries.len(), 1 + images + 3, "the empty entry, the images, the group, the manifest and the version");
    assert!(entries[0].kind == 0 && entries[0].name == 0 && entries[0].data.is_empty());
    for (n, entry) in entries[1..=images].iter().enumerate() {
        let dir = &ICO[6 + 16 * n..6 + 16 * (n + 1)];
        let (size, offset) = (u32_at(dir, 8) as usize, u32_at(dir, 12) as usize);
        assert_eq!((entry.kind, entry.name as usize), (3, n + 1), "RT_ICON {}", n + 1);
        assert_eq!((entry.flags, entry.language), (0x1010, 0x0409));
        assert_eq!(entry.data, &ICO[offset..offset + size], "image {} is the .ico's own bytes", n + 1);
    }
    let group = &entries[1 + images];
    assert_eq!((group.kind, group.name, group.flags, group.language), (14, 1, 0x1030, 0x0409));
    assert_eq!((u16_at(group.data, 0), u16_at(group.data, 2), u16_at(group.data, 4) as usize), (0, 1, images));
    assert_eq!(group.data.len(), 6 + 14 * images);
    for n in 0..images {
        let line = &group.data[6 + 14 * n..6 + 14 * (n + 1)];
        assert_eq!(&line[..12], &ICO[6 + 16 * n..6 + 16 * n + 12], "group line {} copies the .ico's", n + 1);
        assert_eq!(u16_at(line, 12) as usize, n + 1, "and names RT_ICON {}", n + 1);
    }
}

/// Without it the window and every rebuild wait for each other in the allocator once a long
/// session has left many large free blocks (why: solidcraft.exe.manifest).
#[test]
fn the_exe_asks_windows_for_the_segment_heap() {
    let res = windows_res::resource_file(ICO, MANIFEST, "0.69.0").unwrap();
    let entries = entries(&res);
    let manifests: Vec<_> = entries.iter().filter(|entry| entry.kind == 24).collect();
    assert_eq!(manifests.len(), 1, "one RT_MANIFEST");
    assert_eq!((manifests[0].name, manifests[0].flags, manifests[0].language), (1, 0x0030, 0x0409), "Windows reads id 1 for a program");
    assert_eq!(manifests[0].data, MANIFEST, "the file's own bytes");
    let heap = r#"<heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>"#;
    assert!(std::str::from_utf8(MANIFEST).unwrap().contains(heap));
}

#[test]
fn the_version_resource_reads_as_explorer_and_launchers_expect() {
    let res = windows_res::resource_file(ICO, MANIFEST, "0.26.0-rc.1").unwrap();
    let entries = entries(&res);
    let version = entries.last().unwrap();
    assert_eq!((version.kind, version.name, version.flags, version.language), (16, 1, 0x0030, 0x0409));
    let root = node(version.data);
    assert_eq!(u16_at(version.data, 0) as usize, version.data.len(), "the root's length is the whole resource");
    assert_eq!((root.key.as_str(), root.kind, root.value.len()), ("VS_VERSION_INFO", 0, 52));
    let fixed: Vec<u32> = root.value.chunks(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    // Signature, structure version, file version 0.26.0.0 and product version 0.26.0.0, no flags,
    // VOS_NT_WINDOWS32, VFT_APP.
    assert_eq!(fixed, [0xFEEF_04BD, 0x0001_0000, 26, 0, 26, 0, 0, 0, 0x0004_0004, 1, 0, 0, 0]);
    assert_eq!(root.children.len(), 2);
    let strings = &root.children[0];
    assert_eq!((strings.key.as_str(), strings.kind, strings.children.len()), ("StringFileInfo", 1, 1));
    let table = &strings.children[0];
    assert_eq!(table.key, "040904B0");
    let values: Vec<(String, String)> = table.children.iter().map(|s| (s.key.clone(), text(&s.value))).collect();
    let expected = [
        ("CompanyName", "SolidCraft contributors"),
        ("FileDescription", "SolidCraft, parametric 3D CAD"),
        ("FileVersion", "0.26.0-rc.1"),
        ("InternalName", "solidcraft"),
        ("OriginalFilename", "solidcraft.exe"),
        ("ProductName", "SolidCraft"),
        // A launcher parses this one as semver: the package version verbatim, no fourth number.
        ("ProductVersion", "0.26.0-rc.1"),
    ];
    assert_eq!(values, expected.map(|(k, v)| (k.to_string(), v.to_string())));
    assert!(table.children.iter().all(|s| s.kind == 1));
    let var = &root.children[1];
    assert_eq!((var.key.as_str(), var.children.len()), ("VarFileInfo", 1));
    let translation = &var.children[0];
    assert_eq!((translation.key.as_str(), translation.kind), ("Translation", 0));
    assert_eq!(translation.value, [0x09, 0x04, 0xB0, 0x04], "U.S. English, Unicode (1200)");
}

#[test]
fn the_binary_version_takes_major_minor_patch() {
    let fixed = |version: &str| {
        let root = node(&windows_res::version_info(version));
        root.value.chunks(4).skip(2).take(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect::<Vec<_>>()
    };
    assert_eq!(fixed("1.2.3"), [1 << 16 | 2, 3 << 16, 1 << 16 | 2, 3 << 16]);
    assert_eq!(fixed("0.69.0+build.7"), [69, 0, 69, 0]);
    assert_eq!(fixed("2"), [2 << 16, 0, 2 << 16, 0]);
    assert_eq!(fixed("not a version"), [0, 0, 0, 0]);
}

#[test]
fn a_file_that_is_not_an_icon_is_refused() {
    assert!(windows_res::resource_file(b"not an icon", MANIFEST, "0.69.0").is_err());
    // A directory entry that points past the end of the file.
    let mut cut = ICO[..6 + 16].to_vec();
    cut[4] = 1;
    assert!(windows_res::resource_file(&cut, MANIFEST, "0.69.0").is_err());
}
