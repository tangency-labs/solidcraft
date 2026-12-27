//! SolidCraft's built-in themes: the theme files in `themes/`, embedded at build time (`build.rs`),
//! for the kit's theme files (`solidcraft_ui_kit::theme_files`). Their per-tab surfaces (`tabs`) are
//! keyed by SolidCraft's tab names; under a host whose tab table lacks one, that tab's surfaces are
//! left out and the theme loads.

// `BUILTIN_PACKED_DATA` and `BUILTIN_PACKED_INDEX`, sorted by id.
include!(concat!(env!("OUT_DIR"), "/builtin_themes.rs"));

/// Inflate the packed built-in theme bundle once and return `(id, JSON text)` pairs sorted by id.
pub fn builtin_sources() -> Vec<(&'static str, &'static str)> {
    static INFLATED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let text = INFLATED.get_or_init(|| solidcraft_ui_text::inflate_zlib_str(BUILTIN_PACKED_DATA).unwrap_or_default()).as_str();
    BUILTIN_PACKED_INDEX.iter().filter_map(|&(id, start, end)| Some((id, text.get(start..end)?))).collect()
}

/// Install the built-in themes into the kit, once per process, before preferences are read or the
/// first frame; later calls find them installed.
pub fn install() {
    solidcraft_ui_kit::theme_files::install_builtin_packed(BUILTIN_PACKED_DATA, BUILTIN_PACKED_INDEX);
}
