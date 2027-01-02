//! The Windows resources of solidcraft.exe (its icon, its manifest and its version resource), written as a
//! compiled resource file (`.res`) with no resource compiler. The MSVC linker takes a `.res` as an
//! input as it is, so `build.rs` passes this file to the link. Shared with
//! `tests/windows_resources.rs`, which reads the file back.
//!
//! The layout is the one `rc.exe` writes for
//!
//! ```text
//! 1 ICON "solidcraft.ico"
//! 1 24 "solidcraft.exe.manifest"
//! 1 VERSIONINFO ... (see `version_info`)
//! ```
//!
//! with its default language (0x0409, U.S. English): an empty first entry, one `RT_ICON` per image
//! of the `.ico` (ids 1, 2, ...), the `RT_GROUP_ICON` named 1 that lists them, `RT_MANIFEST` 1,
//! then `RT_VERSION` 1.
//! Formats: "Resource File Formats" and "VS_VERSIONINFO" in Microsoft's Win32 documentation.

/// `RT_ICON`, `RT_GROUP_ICON`, `RT_VERSION` and `RT_MANIFEST`.
const RT_ICON: u16 = 3;
const RT_GROUP_ICON: u16 = 14;
const RT_VERSION: u16 = 16;
const RT_MANIFEST: u16 = 24;
/// `MAKELANGID(LANG_ENGLISH, SUBLANG_ENGLISH_US)`, `rc.exe`'s language when none is given.
const LANGUAGE: u16 = 0x0409;
/// The memory flags `rc.exe` gives each kind: `MOVEABLE | DISCARDABLE` for an icon image,
/// `MOVEABLE | PURE | DISCARDABLE` for an icon group, `MOVEABLE | PURE` for a manifest and a version resource.
const ICON_FLAGS: u16 = 0x1010;
const GROUP_ICON_FLAGS: u16 = 0x1030;
const MANIFEST_FLAGS: u16 = 0x0030;
const VERSION_FLAGS: u16 = 0x0030;

/// The `.res` file: the icon images of `ico` (the bytes of a `.ico` file), the program's
/// `manifest` (its XML, under id 1, the one Windows reads for a program) and the version resource
/// for the package version `version`.
pub fn resource_file(ico: &[u8], manifest: &[u8], version: &str) -> Result<Vec<u8>, String> {
    let images = icon_images(ico)?;
    let mut out = Vec::new();
    // Every `.res` starts with an empty entry (type 0, name 0), which marks the file as 32-bit.
    entry(&mut out, 0, 0, 0, 0, &[]);
    for (n, image) in images.iter().enumerate() {
        let id = u16::try_from(n + 1).map_err(|_| "too many icon images")?;
        entry(&mut out, RT_ICON, id, ICON_FLAGS, LANGUAGE, image.data);
    }
    let mut group = Vec::new();
    put16(&mut group, 0); // reserved
    put16(&mut group, 1); // 1: icons
    put16(&mut group, u16::try_from(images.len()).map_err(|_| "too many icon images")?);
    for (n, image) in images.iter().enumerate() {
        group.extend_from_slice(&image.dir[..12]); // width, height, colours, reserved, planes, bits, size
        put16(&mut group, u16::try_from(n + 1).map_err(|_| "too many icon images")?);
    }
    entry(&mut out, RT_GROUP_ICON, 1, GROUP_ICON_FLAGS, LANGUAGE, &group);
    entry(&mut out, RT_MANIFEST, 1, MANIFEST_FLAGS, LANGUAGE, manifest);
    entry(&mut out, RT_VERSION, 1, VERSION_FLAGS, LANGUAGE, &version_info(version));
    Ok(out)
}

/// One image of a `.ico` file: its 16-byte directory entry and its bytes.
struct IconImage<'a> {
    dir: &'a [u8],
    data: &'a [u8],
}

/// The images of a `.ico` file, in its order. `Err` when it is not one, or an entry points
/// outside the file.
fn icon_images(ico: &[u8]) -> Result<Vec<IconImage<'_>>, String> {
    let word = |at: usize| ico.get(at..at + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    if word(0) != Some(0) || word(2) != Some(1) {
        return Err("the icon is not a .ico file".into());
    }
    let count = usize::from(word(4).ok_or("the icon is not a .ico file")?);
    (0..count)
        .map(|n| {
            let dir = ico.get(6 + 16 * n..6 + 16 * (n + 1)).ok_or("the .ico directory is cut short")?;
            let size = u32::from_le_bytes([dir[8], dir[9], dir[10], dir[11]]) as usize;
            let offset = u32::from_le_bytes([dir[12], dir[13], dir[14], dir[15]]) as usize;
            let data = offset.checked_add(size).and_then(|end| ico.get(offset..end)).ok_or("a .ico image lies outside the file")?;
            Ok(IconImage { dir, data })
        })
        .collect()
}

/// One resource: its header (type and name as ordinals) and its data, padded to 4 bytes.
fn entry(out: &mut Vec<u8>, kind: u16, name: u16, flags: u16, language: u16, data: &[u8]) {
    put32(out, data.len() as u32); // DataSize
    put32(out, 32); // HeaderSize: these fields, with the type and name as ordinals
    put16(out, 0xFFFF);
    put16(out, kind);
    put16(out, 0xFFFF);
    put16(out, name);
    put32(out, 0); // DataVersion
    put16(out, flags);
    put16(out, language);
    put32(out, 0); // Version
    put32(out, 0); // Characteristics
    out.extend_from_slice(data);
    pad4(out);
}

/// The Windows version resource (what Explorer's Details tab shows and what a launcher reads).
/// `FileVersion` and `ProductVersion` are the package version verbatim (`0.25.1`, `0.26.0-rc.1`):
/// ArtCraft's launcher parses the `ProductVersion` string as semver, so a fourth `.0` would not
/// read. The binary file and product versions need four numbers and take the leading
/// `major.minor.patch`. This is the resource `rc.exe` compiles from
///
/// ```text
/// 1 VERSIONINFO
/// FILEVERSION major,minor,patch,0
/// PRODUCTVERSION major,minor,patch,0
/// FILEOS 0x40004
/// FILETYPE 0x1
/// { BLOCK "StringFileInfo" { BLOCK "040904B0" { VALUE "CompanyName", "SolidCraft contributors" ... } }
///   BLOCK "VarFileInfo" { VALUE "Translation", 0x0409, 1200 } }
/// ```
pub fn version_info(version: &str) -> Vec<u8> {
    let mut numbers = version.split(['-', '+']).next().unwrap_or("").split('.').map(|p| p.parse::<u16>().unwrap_or(0));
    let mut next = || numbers.next().unwrap_or(0);
    let (major, minor, patch) = (u32::from(next()), u32::from(next()), u32::from(next()));
    let mut fixed = Vec::new();
    for value in [
        0xFEEF_04BD,         // dwSignature
        0x0001_0000,         // dwStrucVersion
        major << 16 | minor, // dwFileVersionMS
        patch << 16,         // dwFileVersionLS
        major << 16 | minor, // dwProductVersionMS
        patch << 16,         // dwProductVersionLS
        0,                   // dwFileFlagsMask
        0,                   // dwFileFlags
        0x0004_0004,         // dwFileOS: VOS_NT_WINDOWS32
        1,                   // dwFileType: VFT_APP
        0,                   // dwFileSubtype
        0,                   // dwFileDateMS
        0,                   // dwFileDateLS
    ] {
        put32(&mut fixed, value);
    }
    let strings = [
        ("CompanyName", "SolidCraft contributors"),
        ("FileDescription", "SolidCraft, parametric 3D CAD"),
        ("FileVersion", version),
        ("InternalName", "solidcraft"),
        ("OriginalFilename", "solidcraft.exe"),
        ("ProductName", "SolidCraft"),
        ("ProductVersion", version),
    ];
    let strings: Vec<Vec<u8>> = strings.iter().map(|(key, text)| node(key, Value::Text(text), &[])).collect();
    let table = node("040904B0", Value::None, &strings);
    let string_file_info = node("StringFileInfo", Value::None, &[table]);
    let mut translation = Vec::new();
    put16(&mut translation, 0x0409); // U.S. English
    put16(&mut translation, 1200); // Unicode
    let var = node("Translation", Value::Binary(&translation), &[]);
    let var_file_info = node("VarFileInfo", Value::None, &[var]);
    node("VS_VERSION_INFO", Value::Binary(&fixed), &[string_file_info, var_file_info])
}

/// The value of a version-resource node.
enum Value<'a> {
    /// A block: no value, only children (`wType` 1).
    None,
    /// A string value, with its terminating NUL (`wType` 1; the length counts UTF-16 units).
    Text(&'a str),
    /// Binary data (`wType` 0; the length counts bytes).
    Binary(&'a [u8]),
}

/// One version-resource node: `wLength`, `wValueLength`, `wType`, the key (UTF-16, NUL-ended), the
/// value and the children, each starting on a 4-byte boundary. `wLength` covers everything up to
/// the end of the last child, without the padding after it.
fn node(key: &str, value: Value<'_>, children: &[Vec<u8>]) -> Vec<u8> {
    let mut out = vec![0; 6];
    utf16z(&mut out, key);
    pad4(&mut out);
    let (value_length, kind) = match value {
        Value::None => (0, 1),
        Value::Text(text) => {
            let start = out.len();
            utf16z(&mut out, text);
            ((out.len() - start) / 2, 1)
        }
        Value::Binary(bytes) => {
            out.extend_from_slice(bytes);
            (bytes.len(), 0)
        }
    };
    for child in children {
        pad4(&mut out);
        out.extend_from_slice(child);
    }
    let length = out.len() as u16;
    out[0..2].copy_from_slice(&length.to_le_bytes());
    out[2..4].copy_from_slice(&(value_length as u16).to_le_bytes());
    out[4..6].copy_from_slice(&(kind as u16).to_le_bytes());
    out
}

fn utf16z(out: &mut Vec<u8>, text: &str) {
    for unit in text.encode_utf16().chain([0]) {
        put16(out, unit);
    }
}

fn pad4(out: &mut Vec<u8>) {
    while !out.len().is_multiple_of(4) {
        out.push(0);
    }
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}
