//! Machine-readable feedback for direct file editing. One JSON object on
//! stdout even for a malformed source. A receipt names the exact inputs read.
use super::{Inputs, USAGE};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

const SCHEMA: &str = "solidscript-lab/check-1";

fn digest(data: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(data))
}

fn inspect(args: &[String]) -> Result<(u8, Value), String> {
    let [file, queries @ ..] = args else { return Err(USAGE.to_owned()) };
    if queries.len() > 1 {
        return Err(USAGE.to_owned());
    }
    let path = Path::new(file);
    let inputs = Inputs::load(path)?;
    let readings = inputs.snapshot().check(queries.first().map(String::as_str))?;
    if Inputs::load(path)? != inputs {
        return Err("input revision changed during check".into());
    }
    let failures = readings.iter().filter(|r| r.passed == Some(false)).count();
    let requirements = readings.iter().filter(|r| r.required).count();
    let results = readings
        .iter()
        .map(|r| {
            let status = match (r.required, r.passed) {
                (_, None) => "measured",
                (_, Some(true)) => "pass",
                (true, Some(false)) => "fail",
                (false, Some(false)) => "warn",
            };
            json!({
                "label":r.label, "status":status,"required":r.required,"line":r.line,
                "detail":r.detail,"evidence":r.evidence,
            })
        })
        .collect::<Vec<_>>();
    let body = json!({
        "schema":SCHEMA,"file":file,
        "source_digest": digest(inputs.source.as_bytes()),
        "base_digest":inputs.base.as_deref().map(digest),
        "identity_digest":inputs.ids.as_deref().map(digest),
        "requirements":requirements,"failed_comparisons":failures,
        "readings":results,
    });
    Ok((u8::from(failures > 0), body))
}

pub(super) fn report(args: &[String]) -> ExitCode {
    let (code, value) = inspect(args).unwrap_or_else(|message| {
        (
            3,
            json!({
                "schema": SCHEMA, "file":args.first(), "error":message,
            }),
        )
    });
    if writeln!(std::io::stdout().lock(), "{value}").is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::from(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn receipt_records_sources_measures_and_failed_queries() {
        let rail = "../../docs/solidscript/examples/rail.solid".to_owned();
        let (code, body) = inspect(&[rail.clone(), "edge_margin(ports, stock) > 10mm".into()]).unwrap();
        assert_eq!(code, 1);
        assert_eq!(body["requirements"], 1);
        assert_eq!(body["failed_comparisons"], 1);
        assert_eq!(body["readings"][0]["line"], 19);
        assert_eq!(body["readings"][0]["status"], "pass");
        assert_eq!(body["readings"][1]["status"], "warn");
        let left = &body["readings"][1]["evidence"]["left"];
        assert!((left["value"].as_f64().unwrap() - 9.0).abs() < 1e-6);
        assert_eq!(left["unit"], "mm");
        assert_eq!(left["witness"]["slot"], 0);
        assert_eq!(left["witness"]["side"], "left");
        assert_eq!(body["source_digest"], digest(&std::fs::read(&rail).unwrap()));
        assert!(inspect(&[rail, "missing(stock)".into()]).unwrap_err().contains("edge_margin"));
    }
}
