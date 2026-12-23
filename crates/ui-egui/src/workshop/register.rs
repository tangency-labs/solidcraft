//! Open Workshop links in this SolidCraft (Windows): where `solidcraft://` links go now, and a
//! per-user registration that points them at the running program.
//!
//! Only the MSI registers the scheme (`assets/platforms/windows/solidcraft-registry.wxi`); a
//! portable build registers nothing, so Preferences › General › Workshop links writes the same
//! values under `HKCU\Software\Classes\solidcraft`, never under HKLM. Windows merges both into
//! `HKCR`, the current user's key winning, which is the order [`LinkRegistry::command`] reads.
//! Other platforms keep their packaging's registration; Preferences says so in a note.
//!
//! The registry sits behind [`LinkRegistry`] so the states and the button are tested with a fake.

use std::path::{Path, PathBuf};

use crate::{SolveApp, ui_kit};

/// Where `solidcraft://` links go, as far as the registry says.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkState {
    /// To the running program.
    Here,
    /// To another program (the path its command starts with).
    Elsewhere(PathBuf),
    /// Nowhere: no handler, or one whose command names no program.
    Nothing,
}

/// The registry's `solidcraft` handler.
pub trait LinkRegistry: Send {
    /// Whether this platform registers the scheme from the app; false shows a note that the package does.
    fn supported(&self) -> bool;
    /// The effective handler's `shell\open\command` default value (the current user's, else the
    /// machine's), or None without one.
    fn command(&self) -> Option<String>;
    /// Write the current user's handler for `exe`; never the machine's.
    fn set(&mut self, exe: &Path) -> Result<(), String>;
}

/// The values of the user's handler, in the shape of the MSI's: `(subkey, value name, value)`,
/// `""` being the default value.
pub fn values(exe: &Path) -> Vec<(&'static str, &'static str, String)> {
    let exe = plain(&exe.to_string_lossy());
    vec![
        ("", "", "URL:SolidCraft".to_owned()),
        ("", "URL Protocol", String::new()),
        (r"DefaultIcon", "", format!("\"{exe}\",0")),
        (r"shell\open\command", "", open_command(Path::new(&exe))),
    ]
}

/// The command a link starts: the program, then `--open-url` and the link.
pub fn open_command(exe: &Path) -> String {
    format!("\"{}\" --open-url \"%1\"", plain(&exe.to_string_lossy()))
}

/// The path without Windows' `\\?\` long-path prefix (`\\?\UNC\server\share` is `\\server\share`).
fn plain(path: &str) -> String {
    if let Some(unc) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{unc}");
    }
    path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
}

/// The program a handler command starts: the quoted path, else the first word. None for an
/// empty or unterminated command, or a first word with a stray quote.
pub fn program(command: &str) -> Option<PathBuf> {
    let command = command.trim();
    let exe = match command.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?.0,
        None => command.split_whitespace().next()?,
    };
    (!exe.is_empty() && !exe.contains('"')).then(|| PathBuf::from(exe))
}

/// How two program paths compare: Windows paths (a drive or a backslash) ignore case, the slash
/// kind and the long-path prefix; others compare as they are.
fn key(path: &Path) -> String {
    let s = path.to_string_lossy();
    let windows = s.contains('\\') || s.as_bytes().get(1) == Some(&b':');
    if windows { plain(&s).replace('/', r"\").to_lowercase() } else { s.into_owned() }
}

/// Where links go for a handler `command`, seen from the program at `exe`.
pub fn classify(command: Option<&str>, exe: &Path) -> LinkState {
    match command.and_then(program) {
        None => LinkState::Nothing,
        Some(p) if key(&p) == key(exe) => LinkState::Here,
        Some(p) => LinkState::Elsewhere(p),
    }
}

/// The user's registry, on Windows.
#[cfg(windows)]
pub struct WindowsRegistry;

#[cfg(windows)]
const KEY: &str = r"Software\Classes\solidcraft";

#[cfg(windows)]
impl LinkRegistry for WindowsRegistry {
    fn supported(&self) -> bool {
        true
    }

    fn command(&self) -> Option<String> {
        use winreg::RegKey;
        use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .find_map(|hive| RegKey::predef(hive).open_subkey(format!(r"{KEY}\shell\open\command")).ok())
            .and_then(|key| key.get_value::<String, _>("").ok())
    }

    fn set(&mut self, exe: &Path) -> Result<(), String> {
        use winreg::RegKey;
        use winreg::enums::HKEY_CURRENT_USER;
        let user = RegKey::predef(HKEY_CURRENT_USER);
        for (sub, name, value) in values(exe) {
            let path = if sub.is_empty() { KEY.to_owned() } else { format!(r"{KEY}\{sub}") };
            let (key, _) = user.create_subkey(&path).map_err(|e| format!("{path}: {e}"))?;
            key.set_value(name, &value).map_err(|e| format!("{path}: {e}"))?;
        }
        Ok(())
    }
}

/// The registry where the app does not register the scheme itself.
pub struct NoRegistry;

impl LinkRegistry for NoRegistry {
    fn supported(&self) -> bool {
        false
    }
    fn command(&self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &Path) -> Result<(), String> {
        Err("Workshop links are registered by this platform's package.".to_owned())
    }
}

fn system() -> Box<dyn LinkRegistry> {
    #[cfg(windows)]
    {
        Box::new(WindowsRegistry)
    }
    #[cfg(not(windows))]
    {
        Box::new(NoRegistry)
    }
}

/// The Preferences row's state: what the registry said when the page opened or after the last
/// write (not read again every frame), the open question and the last write's error.
pub(crate) struct Links {
    registry: Box<dyn LinkRegistry>,
    /// The running program.
    exe: Option<PathBuf>,
    state: Option<LinkState>,
    /// The frame the row last drew in: a gap means the page was closed, so it reads again.
    drawn: u64,
    /// Asking whether to take the links from another program.
    confirm: bool,
    error: Option<String>,
}

impl Default for Links {
    fn default() -> Self {
        Self::new(system(), std::env::current_exe().ok())
    }
}

impl Links {
    pub(crate) fn new(registry: Box<dyn LinkRegistry>, exe: Option<PathBuf>) -> Self {
        Self { registry, exe, state: None, drawn: 0, confirm: false, error: None }
    }

    pub(crate) fn state(&self) -> Option<&LinkState> {
        self.state.as_ref()
    }

    pub(crate) fn asking(&self) -> bool {
        self.confirm
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Read the registry now.
    pub(crate) fn refresh(&mut self) {
        let command = self.registry.command();
        self.state = Some(match &self.exe {
            Some(exe) => classify(command.as_deref(), exe),
            None => LinkState::Nothing,
        });
    }

    /// The button: writes straight away, but asks first while the links go to another program.
    pub(crate) fn press(&mut self) {
        if matches!(self.state, Some(LinkState::Elsewhere(_))) && !self.confirm {
            self.confirm = true;
        } else {
            self.write();
        }
    }

    /// Cancel the question.
    pub(crate) fn cancel(&mut self) {
        self.confirm = false;
    }

    /// Point the links at the running program, then read the registry again.
    pub(crate) fn write(&mut self) {
        self.confirm = false;
        self.error = match &self.exe {
            Some(exe) => self.registry.set(exe).err(),
            None => Some(tr!("workshop.links_no_program").to_string()),
        };
        self.refresh();
    }
}

/// Preferences › General › Workshop links. Where the app does not register the scheme, a note
/// says the package does.
pub(crate) fn prefs_section(app: &mut SolveApp, ui: &mut egui::Ui) {
    if !app.workshop.links.registry.supported() {
        ui_kit::settings_section(ui, "workshop_links", tr!(app, "workshop.links_title"), |ui| {
            ui_kit::settings_inline_note(ui, tr!("workshop.links_package"));
        });
        return;
    }
    let frame = ui.ctx().cumulative_frame_nr();
    let links = &mut app.workshop.links;
    if links.state.is_none() || frame > links.drawn + 1 {
        links.refresh();
    }
    links.drawn = frame;
    ui_kit::settings_section(ui, "workshop_links", tr!(app, "workshop.links_title"), |ui| {
        let links = &mut app.workshop.links;
        let (status, here) = match links.state() {
            Some(LinkState::Here) => (tr!("workshop.links_here").to_string(), true),
            Some(LinkState::Elsewhere(path)) => (tr!("workshop.links_elsewhere", path = &path.display().to_string()), false),
            _ => (tr!("workshop.links_nothing").to_string(), false),
        };
        ui_kit::settings_inline_note(ui, &status);
        if let (true, Some(LinkState::Elsewhere(path))) = (links.asking(), links.state()) {
            ui_kit::settings_inline_note(ui, &tr!("workshop.links_ask", path = &path.display().to_string()));
            let (mut yes, mut no) = (false, false);
            ui.horizontal(|ui| {
                yes = ui_kit::button(ui, tr!("ui.yes"), ui_kit::Button::Normal).clicked();
                no = ui_kit::button(ui, tr!("ui.cancel"), ui_kit::Button::Normal).clicked();
            });
            if yes {
                links.write();
            } else if no {
                links.cancel();
            }
        } else {
            let button = ui_kit::button(ui, tr!("workshop.links_button"), ui_kit::Button::Enabled(!here));
            crate::scenario::publish_target("prefs:workshop_links", button.rect);
            if button.clicked() {
                links.press();
            }
        }
        if let Some(error) = links.error() {
            ui_kit::text(ui, error, ui_kit::Text::Error("workshop_links_error"));
        }
    });
}
