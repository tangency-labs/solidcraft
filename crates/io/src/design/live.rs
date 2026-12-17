//! The design a running app sends of what it shows now (a docking host giving its design to the
//! app docked in it): its container with the model cache of its final state only, written as one
//! job of small steps (docs/design-container.md, "A live sender's model"). The parts are the
//! ones a save writes, by the same functions; only the order of the work and the cache's
//! records differ.

use super::json_pieces::JsonPieces;
use super::native_cache::{BodyEncodings, Encoded, Encoder, Layout};
use super::*;
use sha2::{Digest, Sha256};
use solidcraft_doc::{FinalStateRecords, Model, SavedModel};

/// The Deflate level of a live design's model cache: the lowest. Its bytes travel in memory to the
/// app beside, never to disk, and the time to deflate them is the time the app waits.
const LIVE_CACHE_LEVEL: u8 = *SAVED_MODEL_LEVELS.start();

/// A design's container being written for an app beside the one that shows it ([`Self::step`]).
pub struct LiveDesign {
    doc: Arc<Document>,
    /// The model the design shows, when a cache may keep it.
    model: Option<Model>,
    /// The bodies the last design was written with ([`BodyEncodings`]), for this one.
    encodings: BodyEncodings,
    writer: Option<PackageWriter>,
    stage: Stage,
}

/// Where a live design's writing is.
enum Stage {
    /// The design checked, then each feature's record (`features` so far).
    Begin,
    Features(Vec<Value>),
    /// `document.json` written out a piece at a time, and hashed as it is.
    Document {
        pieces: JsonPieces,
        bytes: Vec<u8>,
        hash: Sha256,
    },
    /// `document.json` and the parts beside it taken.
    Beside {
        document: Vec<u8>,
        digest: String,
    },
    /// Whether the model's final state is kept, and from where its records are written.
    Model {
        document: Vec<u8>,
        digest: String,
    },
    /// The final state's records, a body or a feature at a time.
    Records {
        document: Vec<u8>,
        digest: String,
        records: Box<FinalStateRecords>,
    },
    /// Its bodies encoded, a batch at a time.
    Encode {
        document: Vec<u8>,
        digest: String,
        saved: SavedModel,
        encoder: Encoder,
    },
    /// The payload, a slice at a time, and hashed as it is.
    Payload {
        digest: String,
        saved: SavedModel,
        encoded: Encoded,
        layout: Layout,
        at: usize,
        data: Vec<u8>,
        hash: Sha256,
    },
    /// The manifest written out a piece at a time.
    Manifest {
        pieces: JsonPieces,
        bytes: Vec<u8>,
        data: Vec<u8>,
    },
    /// The parts deflated and written, a piece at a time.
    Write,
    Done,
}

impl Stage {
    /// What a step of this stage does, for whoever times the steps.
    fn name(&self) -> &'static str {
        match self {
            Stage::Begin => "begin",
            Stage::Features(_) => "features",
            Stage::Document { .. } => "document",
            Stage::Beside { .. } => "beside",
            Stage::Model { .. } => "model",
            Stage::Records { .. } => "records",
            Stage::Encode { .. } => "encode",
            Stage::Payload { .. } => "payload",
            Stage::Manifest { .. } => "manifest",
            Stage::Write => "write",
            Stage::Done => "done",
        }
    }
}

impl LiveDesign {
    /// The job writing `doc`'s container, with `model`'s final state as its model cache when
    /// given (it must be `doc`'s evaluation: [`Model::final_state_records`] says when a cache may
    /// keep it). `encodings` are the last design's ([`Self::into_encodings`]).
    pub fn new(doc: Arc<Document>, model: Option<Model>, encodings: BodyEncodings) -> Self {
        let mut writer = PackageWriter::new();
        writer.defer();
        LiveDesign { doc, model, encodings, writer: Some(writer), stage: Stage::Begin }
    }

    /// Write on while `more` says there is time for another step, told after each which stage it
    /// was of (`"features"`, `"encode"`, ...): the container once it is written (`None` while it is
    /// not).
    pub fn step(&mut self, more: &mut dyn FnMut(&'static str) -> bool) -> Option<Result<Vec<u8>>> {
        with_saved_model_level(Some(LIVE_CACHE_LEVEL), || {
            loop {
                let ran = self.stage.name();
                match self.advance() {
                    Ok(Some(bytes)) => return Some(Ok(bytes)),
                    Err(e) => {
                        self.stage = Stage::Done;
                        return Some(Err(e));
                    }
                    Ok(None) if matches!(self.stage, Stage::Done) => return Some(Err(invalid("the design was written already"))),
                    Ok(None) => {}
                }
                if !more(ran) {
                    return None;
                }
            }
        })
    }

    /// The bodies encoded so far, the last design's included: for the next design, whether this
    /// one was written to its end or cancelled.
    pub fn into_encodings(self) -> BodyEncodings {
        match self.stage {
            Stage::Encode { encoder, .. } => encoder.into_encodings(self.encodings),
            _ => self.encodings,
        }
    }

    /// One step; the container's bytes after the last.
    fn advance(&mut self) -> Result<Option<Vec<u8>>> {
        let writer = self.writer.as_mut().ok_or_else(|| invalid("the design was written already"))?;
        let doc = &*self.doc;
        self.stage = match std::mem::replace(&mut self.stage, Stage::Done) {
            Stage::Begin => {
                check_writable(doc)?;
                Stage::Features(Vec::with_capacity(doc.features.len()))
            }
            Stage::Features(mut features) => match doc.features.get(features.len()) {
                Some(feature) => {
                    features.push(feature_record(writer, None, feature, DesignCompression::Fast)?);
                    Stage::Features(features)
                }
                None => Stage::Document {
                    pieces: JsonPieces::new(document_record(writer, doc, features, DesignCompression::Fast)?),
                    bytes: Vec::new(),
                    hash: Sha256::new(),
                },
            },
            Stage::Document { mut pieces, mut bytes, mut hash } => {
                let from = bytes.len();
                let more = pieces.write_piece(&mut bytes).map_err(invalid)?;
                hash.update(bytes.get(from..).unwrap_or_default());
                if more {
                    Stage::Document { pieces, bytes, hash }
                } else {
                    Stage::Beside { document: bytes, digest: format!("{:x}", hash.finalize()) }
                }
            }
            Stage::Beside { document, digest } => {
                writer.part_owned("document.json", document.clone(), true)?;
                beside_document(writer, doc, false)?;
                Stage::Model { document, digest }
            }
            Stage::Model { document, digest } => match self.model.as_ref().and_then(|model| model.final_state_records(doc)) {
                Some(records) => Stage::Records { document, digest, records: Box::new(records) },
                None => {
                    log::info!("the live design goes without its model: it is not the design's evaluation, or no cache keeps it");
                    Stage::Write
                }
            },
            Stage::Records { document, digest, mut records } => {
                let model = self.model.as_ref().ok_or_else(|| invalid("live design model"))?;
                match records.step(model, doc) {
                    Some(true) => Stage::Records { document, digest, records },
                    Some(false) => {
                        let saved = (*records).finish(model, doc);
                        let encoder = Encoder::new(&saved, &self.encodings, batch());
                        Stage::Encode { document, digest, saved, encoder }
                    }
                    None => {
                        log::info!("the live design goes without its model: a record of its final state could not be written");
                        Stage::Write
                    }
                }
            }
            Stage::Encode { document, digest, saved, mut encoder } => {
                if encoder.step() {
                    Stage::Encode { document, digest, saved, encoder }
                } else {
                    let encoded = encoder.finish(&saved, &document, Some(&mut self.encodings))?;
                    let every: Vec<usize> = (0..saved.bodies.len()).collect();
                    match (encoded.failure(), encoded.layout(&every)) {
                        (Some(failure), _) => {
                            log::info!("the live design goes without its model: {failure}");
                            Stage::Write
                        }
                        (None, Err(e)) => {
                            log::info!("the live design goes without its model: {e}");
                            Stage::Write
                        }
                        (None, Ok(layout)) => Stage::Payload { digest, saved, encoded, layout, at: 0, data: Vec::new(), hash: Sha256::new() },
                    }
                }
            }
            Stage::Payload { digest, saved, encoded, layout, at, mut data, mut hash } => match layout.order.get(at) {
                Some(&s) => {
                    let slice = encoded.slice(s).ok_or_else(|| invalid("cached body"))?;
                    data.extend_from_slice(slice);
                    hash.update(slice);
                    Stage::Payload { digest, saved, encoded, layout, at: at + 1, data, hash }
                }
                None => {
                    let mut manifest = layout.manifest(&saved.records, digest, format!("{:x}", hash.finalize()))?;
                    manifest.model = None;
                    let mut value = serde_json::to_value(&manifest).map_err(invalid)?;
                    if let Some(fields) = value.as_object_mut() {
                        fields.insert("model".into(), saved.records);
                    }
                    Stage::Manifest { pieces: JsonPieces::new(value), bytes: Vec::new(), data }
                }
            },
            Stage::Manifest { mut pieces, mut bytes, data } => {
                if pieces.write_piece(&mut bytes).map_err(invalid)? {
                    Stage::Manifest { pieces, bytes, data }
                } else if bytes.len() > native_cache::max_manifest() {
                    log::info!("the live design goes without its model: its manifest is {} MB", bytes.len() >> 20);
                    Stage::Write
                } else {
                    let [manifest, payload] = native_cache::ENTRIES;
                    writer.part_owned(manifest, bytes, true)?;
                    writer.part_owned(payload, data, true)?;
                    Stage::Write
                }
            }
            Stage::Write => {
                if writer.write_deferred(&mut || false)? {
                    let writer = self.writer.take().ok_or_else(|| invalid("the design was written already"))?;
                    return writer.finish().map(Some);
                }
                Stage::Write
            }
            Stage::Done => Stage::Done,
        };
        Ok(None)
    }
}

/// How many bodies are encoded together: as many as the machine runs at once (one in a browser
/// page, which gives Rust no thread of its own).
fn batch() -> usize {
    std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_doc::{Expr, FeatureKind, Operation};

    /// Boxes along x, `lengths` long; a length of 0 fails.
    fn boxes(lengths: &[&str]) -> Document {
        let mut doc = Document::new("live design");
        for (i, length) in lengths.iter().enumerate() {
            let corner = [Expr::from((40.0 * i as f64).to_string()), Expr::from("0"), Expr::from("0")];
            let kind = FeatureKind::Box {
                corner,
                length: (*length).into(),
                width: "10".into(),
                height: "10".into(),
                centred: false,
                operation: Operation::NewBody,
                turn: None,
            };
            doc.add_feature(kind, None).unwrap();
        }
        doc
    }

    /// The job run a step per call to its end, and what it leaves the next one.
    fn written(doc: &Document, model: &Model, encodings: BodyEncodings) -> (Vec<u8>, BodyEncodings, usize) {
        let mut job = LiveDesign::new(Arc::new(doc.clone()), Some(model.clone()), encodings);
        let mut steps = 0;
        let bytes = loop {
            steps += 1;
            if let Some(bytes) = job.step(&mut |_| false) {
                break bytes.unwrap();
            }
        };
        (bytes, job.into_encodings(), steps)
    }

    /// A live design opens as the design with its final state, its failing feature's error kept
    /// and nothing evaluated; the next design encodes only the body that changed.
    #[test]
    fn a_live_design_carries_its_final_state_and_reuses_its_encodings() {
        let doc = boxes(&["10", "0", "10"]);
        let mut model = Model::new();
        model.evaluate(&doc);
        assert!(model.results[1].error.is_some());
        let before = native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get);
        let (bytes, encodings, steps) = written(&doc, &model, BodyEncodings::default());
        assert_eq!(native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get) - before, 2);
        assert!(steps > 10, "a step at a time: {steps}");
        let (read, saved) = crate::read_design_with_live_model(&bytes).unwrap();
        assert_eq!(read.features.len(), 3);
        let saved = saved.expect("the model cache");
        let taken = Model::adopt_final_from_live_sender(&read, &saved).unwrap();
        assert_eq!(taken.last_recomputed, 0);
        assert_eq!(taken.results[1].error, model.results[1].error);
        assert_eq!(taken.state().bodies.len(), 2);

        let changed = boxes(&["10", "0", "12"]);
        let mut again = Model::new();
        again.evaluate(&changed);
        let mut model = model;
        model.evaluate(&changed);
        let before = native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get);
        let (bytes, _, _) = written(&changed, &model, encodings);
        assert_eq!(native_cache::ENCODED_UNIQUE.with(std::cell::Cell::get) - before, 1, "only the changed box is encoded");
        let (read, saved) = crate::read_design_with_live_model(&bytes).unwrap();
        let taken = Model::adopt_final_from_live_sender(&read, &saved.unwrap()).unwrap();
        let volume = |m: &Model| m.state().bodies.iter().map(|b| b.body.volume_at(1e-3).unwrap_or(0.0)).sum::<f64>();
        assert!((volume(&taken) - volume(&again)).abs() < 1e-6);
    }
}
