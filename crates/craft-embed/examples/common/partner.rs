//! Which app a stand-in opens inside it.

/// The app to open inside: `--partner PATH` names any program that runs as a guest (SolidCraft,
/// FieldCraft), else `default` beside this one. `--open` opens it as soon as the window is up.
pub fn from_args(default_label: &str, default_binary: &str) -> Option<craft_embed::app::Partner> {
    let args: Vec<String> = std::env::args().collect();
    let open_at_start = args.iter().any(|arg| arg == "--open");
    let chosen = args.iter().position(|arg| arg == "--partner").and_then(|at| args.get(at + 1)).map(std::path::PathBuf::from);
    let partner = match chosen {
        Some(executable) => {
            let label = executable.file_stem().map_or_else(|| "the partner".to_owned(), |stem| stem.to_string_lossy().into_owned());
            craft_embed::app::Partner { label, executable, tool_sets: Vec::new(), open_at_start: false }
        }
        None => craft_embed::app::Partner::sibling(default_label, default_binary)?,
    };
    Some(craft_embed::app::Partner { open_at_start, ..partner })
}
