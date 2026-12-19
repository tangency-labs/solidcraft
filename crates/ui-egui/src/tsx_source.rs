//! File revisions for the opt-in TSX panel. Never replace the active engine document.
//! All filesystem and child-process work belongs on the worker.
use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

mod parts;
pub(crate) use parts::Parts;

const LIMIT: usize = 64 * 1024 * 1024;
const HISTORY: usize = 16;
type Create = fn(&Path, &[u8]) -> io::Result<()>;

#[derive(Clone, Debug)]
pub struct Revision {
    pub path: PathBuf,
    pub text: String,
    pub(crate) parts: Parts,
    build: Option<(PathBuf, [u8; 32])>,
}

fn check_path(path: &Path) -> io::Result<()> {
    if !path.is_absolute() || path.extension().is_none_or(|s| !s.eq_ignore_ascii_case("tsx")) {
        return Err(io::Error::other("Use an absolute .tsx path"));
    }
    Ok(())
}

fn regular(path: &Path) -> io::Result<File> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("Expected a regular file"));
    }
    File::open(path)
}

fn read(path: &Path) -> io::Result<String> {
    check_path(path)?;
    let mut text = String::new();
    regular(path)?.take((LIMIT + 1) as u64).read_to_string(&mut text)?;
    if text.len() > LIMIT || text.contains('\0') {
        return Err(io::Error::other("Expected UTF-8 source of at most 64 MiB without NUL"));
    }
    Ok(text)
}

fn fingerprint(path: &Path) -> io::Result<[u8; 32]> {
    let mut digest = Sha256::new();
    if io::copy(&mut regular(path)?, &mut digest)? == 0 {
        return Err(io::Error::other("Empty design"));
    }
    Ok(digest.finalize().into())
}

impl Revision {
    pub fn open(path: PathBuf) -> io::Result<Self> {
        let text = read(&path)?;
        Ok(Self { parts: Parts::index(&text), text, path, build: None })
    }

    fn check(&self) -> io::Result<()> {
        if read(&self.path)? != self.text {
            return Err(io::Error::other("Source changed on disk. Reopen it before continuing."));
        }
        Ok(())
    }

    pub fn save_as(&self, path: PathBuf, text: String, create: Create) -> io::Result<Self> {
        check_path(&path)?;
        if text.len() > LIMIT || text.contains('\0') {
            return Err(io::Error::other("Invalid or oversized source"));
        }
        self.check()?;
        create(&path, text.as_bytes())?;
        let saved = Self { parts: Parts::index(&text), text, path, build: None };
        saved.check()?;
        Ok(saved)
    }

    pub fn design(&self) -> Option<&Path> {
        self.build.as_ref().map(|(path, _)| path.as_path())
    }

    pub fn verify(&self) -> io::Result<()> {
        self.check()?;
        if let Some((path, expected)) = &self.build
            && (read(&path.with_file_name("plate.tsx"))? != self.text || fingerprint(path)? != *expected)
        {
            return Err(io::Error::other("Built files changed. Rebuild before opening."));
        }
        Ok(())
    }

    // Each build gets its own directory. Even a runtime which replaces its output can
    // never be pointed at an existing design by entering a path in the panel.
    pub fn build(mut self, create: Create, run: impl FnOnce(&Path, &Path) -> io::Result<PathBuf>) -> io::Result<Self> {
        self.check()?;
        let parent = self.path.parent().ok_or_else(|| io::Error::other("Missing source directory"))?;
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_nanos();
        let dir = parent.join(format!("tsx-build-{}-{nonce}", std::process::id()));
        fs::create_dir(&dir)?;
        let input = dir.join("plate.tsx");
        let output = dir.join("plate.sc");
        create(&input, self.text.as_bytes())?;
        let output = run(&input, &output)?;
        let hash = fingerprint(&output)?;
        self.build = Some((output, hash));
        self.verify()?;
        Ok(self)
    }
}

/// Both executables come from trusted configuration, never the source file or PATH.
/// Keep the reader's native container as-is. Older readers wrote JSON even with an
/// .sc extension. Only those need a second CLI pass to produce the native cache.
pub fn run_reader(reader: &Path, input: &Path, output: &Path) -> io::Result<PathBuf> {
    let cli = std::env::var_os("SOLIDCRAFT_CLI").map(PathBuf::from).ok_or_else(|| io::Error::other("Set SOLIDCRAFT_CLI"))?;
    for (path, program) in [(reader, "solidcraft-tsx"), (cli.as_path(), "solidcraft-cli")] {
        let name = format!("{program}{}", std::env::consts::EXE_SUFFIX);
        if !path.is_absolute() || path.file_name() != Some(std::ffi::OsStr::new(&name)) {
            return Err(io::Error::other(format!("Expected an absolute path to {name}")));
        }
    }
    run(Command::new(reader).env_remove("SOLIDCRAFT_TSX_ASSET").env("SOLIDCRAFT_CLI", &cli).arg(input).arg("--out").arg(output))?;
    let mut magic = [0; 4];
    regular(output)?.read_exact(&mut magic)?;
    if magic == *b"PK\x03\x04" {
        return link_build(input, output);
    }
    if !magic.starts_with(b"{") {
        return Err(io::Error::other("Unexpected reader output"));
    }
    let cached = output.with_file_name("cached.sc");
    run(Command::new(cli).args(["run", "--in"]).arg(output).arg("--save").arg(&cached).arg("--quiet"))?;
    regular(&cached)?.read_exact(&mut magic)?;
    if magic != *b"PK\x03\x04" {
        return Err(io::Error::other("Expected a native design container"));
    }
    link_build(input, &cached)
}

/// Bind a verified build to a dedicated, integrity-checked source entry. Copy the
/// compressed model, document, thumbnails and all other entries without decoding them.
pub(crate) fn link_build(input: &Path, output: &Path) -> io::Result<PathBuf> {
    use std::io::{Cursor, Write};
    let text = read(input)?;
    let preview = || Ok(output.to_owned());
    if regular(output)?.metadata()?.len() > 256 * 1024 * 1024 {
        return preview();
    }
    let bytes = fs::read(output)?;
    let doc = solidcraft_engine::io::read_design(&bytes).map_err(io::Error::other)?;
    let Ok(metadata) = solidcraft_engine::solid_code::initial(&doc, &text) else { return preview() };
    let Some((record, source_path, source)) = solidcraft_engine::io::code_generator_part(&metadata).map_err(io::Error::other)? else {
        return preview();
    };
    let mut zip = zip::ZipArchive::new(Cursor::new(&bytes)).map_err(io::Error::other)?;
    let mut dest = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut found = false;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(io::Error::other)?;
        if entry.name().map_err(io::Error::other)? == "container.json" {
            if found || entry.size() > 4096 {
                return preview();
            }
            let mut header: serde_json::Value = serde_json::from_reader(&mut entry).map_err(io::Error::other)?;
            let obj = header.as_object_mut().ok_or_else(|| io::Error::other("Invalid container header"))?;
            if obj.contains_key("generator") {
                return preview();
            }
            obj.insert("generator".into(), record.clone());
            let encoded = serde_json::to_vec(&header).map_err(io::Error::other)?;
            if encoded.len() > 4096 {
                return preview();
            }
            dest.start_file("container.json", zip::write::SimpleFileOptions::default()).map_err(io::Error::other)?;
            dest.write_all(&encoded)?;
            found = true;
        } else {
            let name = entry.name().map_err(io::Error::other)?;
            if name.starts_with("provenance/") || name == source_path {
                return preview();
            }
            dest.raw_copy_file(entry).map_err(io::Error::other)?;
        }
    }
    if !found {
        return preview();
    }
    dest.start_file(source_path, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated))
        .map_err(io::Error::other)?;
    dest.write_all(source.as_bytes())?;
    let result = dest.finish().map_err(io::Error::other)?.into_inner();
    let check = solidcraft_engine::io::read_design(&result).map_err(io::Error::other)?;
    if solidcraft_engine::solid_code::verified(&check).ok() != Some(text.as_str()) {
        return Err(io::Error::other("Source verification failed"));
    }
    let path = output.with_file_name("linked.sc");
    solidcraft_engine::io::safe_write::create_atomic(&path, &result)?;
    Ok(path)
}

fn run(command: &mut Command) -> io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    let mut error = Vec::new();
    if let Some(stderr) = child.stderr.take() {
        let _ = stderr.take(4096).read_to_end(&mut error);
    }
    let status = child.wait()?;
    if !status.success() {
        return Err(io::Error::other(format!("{status} {}", String::from_utf8_lossy(&error))));
    }
    Ok(())
}

/// A separate private recovery directory can be supplied by a preview launcher.
/// No source path or design file is ever the destination of a draft checkpoint.
#[derive(Default)]
pub(crate) struct Recovery {
    pub path: Option<PathBuf>,
    last: Option<[u8; 32]>,
}

impl Recovery {
    pub fn record(&mut self, draft: &str) -> io::Result<()> {
        use solidcraft_engine::io::safe_write::{create_atomic, write_atomic_no_follow};
        let Some(dir) = std::env::var_os("SOLIDCRAFT_TSX_RECOVERY_DIR").map(PathBuf::from) else {
            return Ok(());
        };
        if !dir.is_absolute() || !dir.is_dir() {
            return Err(io::Error::other("Missing Code recovery directory"));
        }
        let digest: [u8; 32] = Sha256::digest(draft.as_bytes()).into();
        if self.last == Some(digest) {
            return Ok(());
        }
        if let Some(path) = self.path.as_ref().filter(|path| fingerprint(path).ok() == self.last) {
            write_atomic_no_follow(path, draft.as_bytes())?;
        } else {
            let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_err(io::Error::other)?.as_nanos();
            let path = dir.join(format!("draft-{}-{nonce}.tsx", std::process::id()));
            create_atomic(&path, draft.as_bytes())?;
            self.path = Some(path);
        }
        self.last = Some(digest);
        Ok(())
    }
}

/// Only verified operations advance the cursor. Unsaved text has its own editor undo.
#[derive(Default)]
pub struct History {
    pub past: Vec<Revision>,
    pub current: Option<Revision>,
    pub future: Vec<Revision>,
}

#[derive(Clone, Copy)]
pub enum Change {
    Open,
    Save,
    Build,
    Back,
    Forward,
    Check,
}

impl History {
    pub fn accept(&mut self, change: Change, next: Revision) {
        let old = self.current.replace(next);
        match change {
            Change::Open => {
                self.past.clear();
                self.future.clear();
            }
            Change::Save | Change::Forward => {
                if matches!(change, Change::Save) {
                    self.future.clear();
                } else {
                    self.future.pop();
                }
                if let Some(old) = old {
                    self.past.push(old);
                    if self.past.len() > HISTORY {
                        self.past.remove(0);
                    }
                }
            }
            Change::Back => {
                self.past.pop();
                if let Some(old) = old {
                    self.future.push(old);
                }
            }
            Change::Build | Change::Check => {}
        }
    }
}

#[cfg(test)]
#[path = "tsx_source/tests.rs"]
mod tests;
