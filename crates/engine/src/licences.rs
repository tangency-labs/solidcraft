//! SolidCraft's licence texts and the third-party licences, built into every program so a single
//! downloaded executable carries them (Help ▸ About ▸ Licences, `solidcraft-cli licences`).
//! THIRD-PARTY-LICENSES.txt is written by `cargo xtask licences` and checked by `cargo xtask ci`.

use crate::packed_text::PackedText;

static LICENSE_MIT: PackedText = PackedText::new(include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/LICENSE-MIT.z")));
static LICENSE_APACHE: PackedText = PackedText::new(include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/LICENSE-APACHE.z")));
static NOTICE: PackedText = PackedText::new(include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/NOTICE.z")));
static THIRD_PARTY: PackedText = PackedText::new(include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/THIRD-PARTY-LICENSES.txt.z")));

/// LICENSE-MIT, unpacked when it is first read.
pub fn license_mit() -> crate::Result<&'static str> {
    LICENSE_MIT.get()
}

/// LICENSE-APACHE, unpacked when it is first read.
pub fn license_apache() -> crate::Result<&'static str> {
    LICENSE_APACHE.get()
}

/// NOTICE, unpacked when it is first read.
pub fn notice() -> crate::Result<&'static str> {
    NOTICE.get()
}

/// THIRD-PARTY-LICENSES.txt, unpacked when it is first read.
pub fn third_party() -> crate::Result<&'static str> {
    THIRD_PARTY.get()
}

/// Everything, as one text.
pub fn all() -> crate::Result<String> {
    let (notice, mit, apache, third_party) = (notice()?, license_mit()?, license_apache()?, third_party()?);
    let rule = "=".repeat(80);
    Ok(format!(
        "SolidCraft is licensed under the MIT License or the Apache License, Version 2.0, at your option.\n\n{rule}\nNOTICE\n{rule}\n\n{notice}\n{rule}\nLICENSE-MIT\n{rule}\n\n{mit}\n{rule}\nLICENSE-APACHE\n{rule}\n\n{apache}\n{rule}\n{third_party}"
    ))
}

#[cfg(test)]
mod tests {
    use crate::packed_text::unpack;

    #[test]
    fn the_licences_are_built_in() {
        assert!(super::license_mit().unwrap().contains("MIT License") && super::license_apache().unwrap().contains("Apache License"));
        let third_party = super::third_party().unwrap();
        assert!(third_party.contains("wgpu") && third_party.contains("egui"));
        assert!(super::all().unwrap().contains("NOTICE"));
    }

    #[test]
    fn the_licences_unpack_to_their_source_files() {
        for (text, source) in [
            (super::license_mit(), include_str!(concat!(env!("OUT_DIR"), "/package-inputs/LICENSE-MIT"))),
            (super::license_apache(), include_str!(concat!(env!("OUT_DIR"), "/package-inputs/LICENSE-APACHE"))),
            (super::notice(), include_str!(concat!(env!("OUT_DIR"), "/package-inputs/NOTICE"))),
            (super::third_party(), include_str!(concat!(env!("OUT_DIR"), "/package-inputs/THIRD-PARTY-LICENSES.txt"))),
        ] {
            assert!(text.unwrap() == source, "a licence differs from its source: {:?}", source.lines().next());
        }
    }

    #[test]
    fn a_damaged_packed_text_is_an_error() {
        let packed = include_bytes!(concat!(env!("OUT_DIR"), "/package-inputs/NOTICE.z"));
        assert!(unpack(packed).is_ok());
        for length in [0, 7, 8, 9, packed.len() / 2, packed.len() - 5] {
            assert!(unpack(&packed[..length]).is_err(), "cut to {length} bytes");
        }
        // A recorded length that is not the text's: one byte short, one long, and none.
        let length = u64::from_le_bytes(packed[..8].try_into().unwrap());
        for wrong in [length - 1, length + 1, 0] {
            let mut changed = packed.to_vec();
            changed[..8].copy_from_slice(&wrong.to_le_bytes());
            assert!(unpack(&changed).is_err(), "recorded length {wrong}");
        }
    }
}
