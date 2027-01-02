//! An scx body as the model cache keeps it: scx's own record of it (`scx_record`), under the
//! version that wrote it. Before it stand the edges a face was split along on purpose, which the record
//! does not hold: how many, and the place of each in scx's id order.

use scx_brep::Document;
use solidcraft_kernel_api::{BackendError, StoredBody};

use crate::RELEASE;
use crate::body::ScxBody;
use crate::refusal::sorted;

/// What bodies are stored under: the scx release that computed them and the format they are written
/// in. A body of any other version is a cache miss.
pub(crate) fn version() -> String {
    format!("{RELEASE}, record {}", scx_record::FORMAT_VERSION)
}

pub(crate) fn write(b: &ScxBody) -> Result<StoredBody, BackendError> {
    let record = scx_record::encode(b.brep()).map_err(|e| sorted("store", e.kind(), e))?;
    let lines = b.split_lines().iter().map(|&e| b.ids().edge(e)).collect::<Result<Vec<u64>, _>>()?;
    let mut bytes = (lines.len() as u64).to_le_bytes().to_vec();
    bytes.extend(lines.iter().flat_map(|line| line.to_le_bytes()));
    bytes.extend(record);
    Ok(StoredBody { version: version(), bytes })
}

pub(crate) fn read(stored: &StoredBody) -> Result<ScxBody, BackendError> {
    let own = version();
    if stored.version != own {
        return Err(BackendError::Invalid(format!("a body stored by scx {}, not {own}", stored.version)));
    }
    let cut_short = || BackendError::Invalid("a stored body that does not say which edges its faces were split along".into());
    let mut rest = stored.bytes.as_slice();
    let mut number = || {
        let (first, after) = rest.split_first_chunk::<8>()?;
        rest = after;
        Some(u64::from_le_bytes(*first))
    };
    let count = number().ok_or_else(cut_short)?;
    // Read one by one: a count larger than the bytes ends at their end.
    let mut places = Vec::new();
    for _ in 0..count {
        places.push(number().ok_or_else(cut_short)?);
    }
    let body = scx_record::decode(rest, &Document::default(), scx_record::Limits::DEFAULT).map_err(|e| sorted("restore", e.kind(), e))?;
    let body = ScxBody::hold(body);
    let line = |&place: &u64| usize::try_from(place).ok().and_then(|i| body.ids().edges.get(i)).copied().ok_or_else(cut_short);
    let lines = places.iter().map(line).collect::<Result<Vec<_>, _>>()?;
    Ok(body.with_split_lines(lines))
}
