//! An scx body as the model cache keeps it: scx's own record of it (`scx_record`), under the
//! version that wrote it.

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
    let bytes = scx_record::encode(b.brep()).map_err(|e| sorted("store", e.kind(), e))?;
    Ok(StoredBody { version: version(), bytes })
}

pub(crate) fn read(stored: &StoredBody) -> Result<ScxBody, BackendError> {
    let own = version();
    if stored.version != own {
        return Err(BackendError::Invalid(format!("a body stored by scx {}, not {own}", stored.version)));
    }
    let body = scx_record::decode(&stored.bytes, &Document::default(), scx_record::Limits::DEFAULT).map_err(|e| sorted("restore", e.kind(), e))?;
    Ok(ScxBody::hold(body))
}
