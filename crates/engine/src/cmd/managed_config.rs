//! Administrative configuration signing, shared by scripts and the CLI.
use super::CommandSpec;
use crate::schema::managed_config::{ConfigReply, KeygenParams, SignParams, VerifyParams};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session, config_signing};
use serde_json::Value;
use solidcraft_io::vfs;
use std::io::Write;
use std::path::Path;
const KEYGEN: TypedContract<KeygenParams> = TypedContract::new();
const SIGN: TypedContract<SignParams> = TypedContract::new();
const VERIFY: TypedContract<VerifyParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("config.keygen", "Create Configuration Signing Key", crate::checked!("config.keygen", keygen))
        .icon("shield")
        .params("out (a new file for the private key; the public key goes beside it in <out>.pub, and neither file may exist yet) → {path, public_key}: makes the Ed25519 key pair an organization signs its configuration document with")
        .noundo()
        .contract(&KEYGEN)
        .output(output_schema_for::<ConfigReply>),
    CommandSpec::new("config.sign", "Sign Configuration", crate::checked!("config.sign", sign))
        .icon("shield")
        .params("document (a JSON configuration file, at most 256 KB); key (the private key file from config.keygen) → {path}: writes the signature to <document>.sig, which is published beside the document")
        .noundo()
        .contract(&SIGN)
        .output(output_schema_for::<ConfigReply>),
    CommandSpec::new("config.verify", "Verify Configuration", crate::checked!("config.verify", verify))
        .icon("shield")
        .params("document (the configuration file, its signature beside it in <document>.sig); public_key (the text of the .pub file) → {path} when the signature matches the document, an error when it does not")
        .noundo()
        .contract(&VERIFY)
        .output(output_schema_for::<ConfigReply>),
];
fn arg<'a>(p: &'a Value, name: &str) -> Result<&'a str> {
    p.get(name).and_then(Value::as_str).ok_or_else(|| crate::params::bad("config", format!("missing {name}")))
}
fn error(e: impl std::fmt::Display) -> crate::EngineError {
    crate::params::bad("config", e.to_string())
}
fn read(path: &str, max: usize) -> Result<Vec<u8>> {
    vfs::read(path, max).map_err(error)
}
fn reply(path: &str, public_key: Option<String>) -> Result<Value> {
    serde_json::to_value(ConfigReply { path: path.into(), public_key }).map_err(error)
}
fn keygen(_: &mut Session, p: &Value) -> Result<Value> {
    let out = arg(p, "out")?;
    let pub_path = format!("{out}.pub");
    // Both files are asked for before the first is written, so a refusal leaves neither behind.
    vfs::check_write(out).map_err(error)?;
    vfs::check_write(&pub_path).map_err(error)?;
    let (private, public) = config_signing::keypair().map_err(error)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(out).map_err(error)?;
    file.write_all(private.as_bytes()).map_err(error)?;
    file.sync_all().map_err(error)?;
    let mut pub_file = std::fs::OpenOptions::new().write(true).create_new(true).open(pub_path).map_err(error)?;
    pub_file.write_all(public.as_bytes()).map_err(error)?;
    pub_file.sync_all().map_err(error)?;
    reply(out, Some(public))
}
fn sign(_: &mut Session, p: &Value) -> Result<Value> {
    let document = arg(p, "document")?;
    let bytes = read(document, 256 * 1024)?;
    let _: Value = serde_json::from_slice(&bytes).map_err(error)?;
    let private = read(arg(p, "key")?, 128)?;
    let private = std::str::from_utf8(&private).map_err(error)?;
    let signature = config_signing::sign(&bytes, private).map_err(error)?;
    let path = format!("{document}.sig");
    vfs::check_write(&path).map_err(error)?;
    solidcraft_io::safe_write::write_atomic(Path::new(&path), signature.as_bytes(), false).map_err(error)?;
    reply(&path, None)
}
fn verify(_: &mut Session, p: &Value) -> Result<Value> {
    let document = arg(p, "document")?;
    let bytes = read(document, 256 * 1024)?;
    let signature = read(&format!("{document}.sig"), 256)?;
    config_signing::verify(&bytes, std::str::from_utf8(&signature).map_err(error)?, arg(p, "public_key")?).map_err(error)?;
    reply(document, None)
}
