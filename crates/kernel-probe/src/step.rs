//! The probe's own reader of STEP files: axis-aligned boxes in millimetres, with the file's face of each
//! side. It knows enough of the format for the files SolidCraft writes of a box, and leaves any other
//! solid out by name. Of one called `Sharp` it notes that a corner is sharp.

use std::collections::BTreeMap;
use std::sync::Arc;

use solidcraft_kernel_api::{
    BackendError, BackendId, CheckedInRead, HeldBody, HeldImport, ImportIssue, ImportReport, ImportedBody, IssueKind, Note, StepImport, StepImporter,
    StepNode, StepRead, StepSource, register_step_importer, step_import::whole_text,
};

use crate::{ProbeBox, ProbeKernel, axis_side};

/// The file's entities: per number, the name and what follows it.
struct Entities<'a>(BTreeMap<u64, (&'a str, &'a str)>);

impl<'a> Entities<'a> {
    fn of(text: &'a str) -> Entities<'a> {
        let entity = |line: &'a str| {
            let (id, what) = line.trim().strip_prefix('#')?.split_once('=')?;
            let (name, rest) = what.trim().split_once('(')?;
            Some((id.trim().parse().ok()?, (name.trim(), rest)))
        };
        Entities(text.split(';').filter_map(entity).collect())
    }

    /// The entities `id` names, in its order.
    fn named_by(&self, id: u64) -> Vec<u64> {
        let rest = self.0.get(&id).map_or("", |(_, rest)| rest);
        rest.split('#').skip(1).filter_map(|part| part.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect()
    }

    /// The entities called `name` that `from` leads to.
    fn below(&self, from: u64, name: &str) -> Vec<u64> {
        let (mut seen, mut next) = (std::collections::BTreeSet::new(), vec![from]);
        while let Some(id) = next.pop() {
            if seen.insert(id) {
                next.extend(self.named_by(id));
            }
        }
        seen.into_iter().filter(|id| self.0.get(id).is_some_and(|(called, _)| *called == name)).collect()
    }

    /// The three numbers of a point or direction.
    fn numbers(&self, id: u64) -> Option<[f64; 3]> {
        let (_, inside) = self.0.get(&id)?.1.split_once('(')?;
        let numbers: Vec<f64> = inside.split(')').next()?.split(',').map(|n| n.trim().parse().ok()).collect::<Option<_>>()?;
        numbers.try_into().ok()
    }

    /// The box `solid` is, with the file's face of each of the probe's.
    fn a_box(&self, solid: u64) -> Option<(ProbeBox, Vec<u64>)> {
        let corners: Option<Vec<[f64; 3]>> = self.below(solid, "VERTEX_POINT").iter().map(|&v| self.numbers(*self.named_by(v).first()?)).collect();
        let corners = corners.filter(|c| c.len() == 8)?;
        let far = |k: usize, of: fn(f64, f64) -> f64, from: f64| corners.iter().map(|c| c[k]).fold(from, of);
        let min = [0, 1, 2].map(|k| far(k, f64::min, f64::INFINITY));
        let max = [0, 1, 2].map(|k| far(k, f64::max, f64::NEG_INFINITY));
        let of = |face: u64| {
            // Named last, after the loops, whose edges name the planes on their other side too.
            let plane = self.named_by(face).pop().filter(|id| self.0.get(id).is_some_and(|(called, _)| *called == "PLANE"))?;
            let axes = *self.named_by(plane).first()?;
            let [at, normal, ..] = self.named_by(axes)[..] else { return None };
            let (at, normal) = (self.numbers(at)?, self.numbers(normal)?);
            let k = (0..3).find(|&k| normal[k].abs() == 1.0)?;
            (0..6).find(|&f| axis_side(f) == (k, usize::from(at[k] == max[k])) && (at[k] == min[k] || at[k] == max[k]))
        };
        let mut faces = [None; 6];
        for face in self.below(solid, "ADVANCED_FACE") {
            let side = faces.get_mut(of(face)?)?;
            if side.replace(face).is_some() {
                return None;
            }
        }
        let faces = faces.into_iter().collect::<Option<Vec<u64>>>()?;
        let square = corners.iter().all(|c| (0..3).all(|k| c[k] == min[k] || c[k] == max[k]));
        Some((ProbeBox::new(min, max).filter(|_| square)?, faces))
    }
}

impl ProbeKernel {
    /// The probe in a program that has its reader too.
    #[must_use]
    pub fn that_reads_step() -> Arc<ProbeKernel> {
        register_step_importer(BackendId(crate::NAME), Arc::new(ProbeKernel));
        Arc::new(ProbeKernel)
    }
}

impl StepImporter for ProbeKernel {
    fn read(&self, source: &dyn StepSource, how: &StepRead<'_>) -> Result<HeldImport, BackendError> {
        let text = whole_text(source)?;
        let file = Entities::of(&text);
        let solids: Vec<u64> = file.0.iter().filter(|(_, (name, _))| *name == "MANIFOLD_SOLID_BREP").map(|(id, _)| *id).collect();
        if solids.is_empty() {
            return Err(BackendError::Unsupported("a STEP file with no solid".into()));
        }
        let (mut bodies, mut items, mut issues) = (Vec::new(), Vec::new(), Vec::new());
        for (at, &solid) in solids.iter().enumerate().filter(|(at, _)| how.body_index.is_none_or(|only| only == *at)) {
            let name = file.0.get(&solid).and_then(|(_, rest)| rest.split('\'').nth(1)).unwrap_or_default().to_owned();
            let Some((mut body, mut face_origin)) = file.a_box(solid) else {
                issues.push(ImportIssue {
                    kind: IssueKind::NotImported,
                    item: Some(solid),
                    detail: format!("{name} (#{solid}, solid {at}) is no box: not imported"),
                    part: name,
                    paths: Vec::new(),
                    faces: 0,
                    times: 1,
                });
                continue;
            };
            if name == "Sharp" {
                body = body.noting(vec![Note { text: "one corner is sharp".into(), at: Vec::new() }]);
            }
            // The probe lists its last face first.
            face_origin.reverse();
            items.push(solid);
            bodies.push(ImportedBody {
                source_item: solid,
                face_origin,
                face_numbers: None,
                name,
                common_face_name: None,
                body: (Arc::new(body) as Arc<dyn HeldBody>).into(),
                color: None,
                path: Vec::new(),
                instance: None,
                closed: true,
                file_faces: 6,
                refused: None,
                hidden: false,
                layer: None,
                material: None,
            });
        }
        let one = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        let root = StepNode {
            name: bodies.first().map(|b| b.name.clone()).unwrap_or_default(),
            occurrence: None,
            transform: one,
            metadata: solidcraft_kernel_api::StepMetadata::default(),
            bodies: (0..bodies.len()).collect(),
            items,
            left_out: Vec::new(),
            children: Vec::new(),
        };
        Ok(StepImport {
            tree: vec![root],
            warnings: issues.iter().map(|issue| issue.detail.clone()).collect(),
            report: ImportReport { parts: solids.len(), solids: bodies.len(), issues, single_root: true, split_edges: 0, checks: CheckedInRead },
            bodies,
            representations: Vec::new(),
            step_tasks: Vec::new(),
            schema: String::new(),
            system: String::new(),
            preprocessor: String::new(),
            description: String::new(),
            author: String::new(),
            organization: String::new(),
            authors: Vec::new(),
            organizations: Vec::new(),
            file_name: String::new(),
            time_stamp: String::new(),
            authorization: String::new(),
        })
    }
}
