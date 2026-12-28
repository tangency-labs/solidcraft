//! Stage on-demand compressed message catalogs (`locales/<id>.tbl.z`, plus `<id>.reading.tbl.z`
//! for right-to-left catalogs) into a built web site directory so `apps/solidcraft-web` can fetch
//! a non-English language only when selected instead of embedding all tables in the wasm.

use std::path::Path;

use solidcraft_ui_text::catalog_build;

/// Build and write every non-English locale's compressed numbered table (`<dir>/locales/<id>.tbl.z`),
/// plus `<id>.reading.tbl.z` for right-to-left catalogs (`ar`, `fa`, `he`), calling the same
/// catalog loader and table packer as `crates/ui-egui/build.rs`.
pub fn stage(root: &Path, site: &Path) -> Result<usize, String> {
    let catalogs = catalog_build::load_merged_catalogs(&root.join("assets/locales"), &root.join("crates/ui-text/locales"), |_| {})?;
    catalog_build::write_numbered_tables(&catalogs, &site.join("locales"), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stage_writes_all_non_english_tables_and_rtl_reading_tables() {
        let dir = std::env::temp_dir().join(format!("solidcraft-web-locales-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let count = stage(&crate::root(), &dir).unwrap();
        // 43 non-English tables (including fa, sk, sr-Latn) + ar/fa/he reading tables.
        assert!(count >= 45, "expected at least 45 staged locale files, got {count}");
        assert!(!dir.join("locales/en.tbl.z").exists(), "English stays embedded in wasm");
        for expected in [
            "fr.tbl.z",
            "ja.tbl.z",
            "sk.tbl.z",
            "sr-Latn.tbl.z",
            "ar.tbl.z",
            "ar.reading.tbl.z",
            "fa.tbl.z",
            "fa.reading.tbl.z",
            "he.tbl.z",
            "he.reading.tbl.z",
        ] {
            assert!(dir.join("locales").join(expected).is_file(), "missing {expected}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
