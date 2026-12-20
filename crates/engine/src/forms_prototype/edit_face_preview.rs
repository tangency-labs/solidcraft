//! The exact preview of an Edit Face opened in Form mode: the edit Finish adds
//! (`surface.edit_face`'s field over the face's own net), made from where the cage's points are
//! now, never the Form's subdivision surface of the net, which looks squarer than the result.
//!
//! [`EditFacePreview::take`] reads the session on the window thread (cheap: a body clone and
//! the moves); [`EditFacePreview::compute`] does the kernel work, on a worker.
use super::{EditFaceSource, Form};
use crate::doc::forms::Placement;
use crate::kernel::nets::{FieldLocks, PointMove};
use solidcraft_kernel::api::Vec3;

/// Each net point's move: the move of the cage point that stands for it, in the body's frame,
/// as `{"at": [i, j], "by": [x, y, z]}` (`surface.edit_face`'s moves). An unmoved point is left
/// out. The Form's placement is included: a move of every point is kept as the placement, not
/// in the cage.
pub(crate) fn net_moves(form: &Form, source: &EditFaceSource) -> Vec<serde_json::Value> {
    let placed: Vec<Vec3> = form.control_positions().into_iter().map(|p| source.frame.local_point(p)).collect();
    let columns = source.count[1].max(1);
    source
        .point_of
        .iter()
        .enumerate()
        .filter_map(|(n, &id)| {
            let (now, then) = (placed.get(id)?, source.start.get(id)?);
            let by = *now - *then;
            // An unmoved point read back through a turned placement is off by round-off only.
            let moved = by.x.abs().max(by.y.abs()).max(by.z.abs()) > 1e-9;
            moved.then(|| serde_json::json!({"at": [n / columns, n % columns], "by": by}))
        })
        .collect()
}

/// What the exact preview needs, taken from the session.
#[derive(Clone)]
pub struct EditFacePreview {
    body: crate::kernel::Body,
    face: usize,
    moves: Vec<PointMove>,
    locks: FieldLocks,
    frame: Placement,
}

impl EditFacePreview {
    /// The preview's input when the open Form is an Edit Face: `None` for any other Form (or
    /// none). `Some(Err)` names why there is no preview (the body or face is gone, the locks or
    /// moves don't read), which Finish would refuse in the same words.
    pub fn take(session: &crate::Session) -> Option<Result<Self, String>> {
        let form = session.forms_prototype.as_ref()?;
        let source = form.edit_face.as_ref()?;
        Some(Self::read(session, form, source))
    }

    fn read(session: &crate::Session, form: &Form, source: &EditFaceSource) -> Result<Self, String> {
        let moves = net_moves(form, source);
        let moves = if moves.is_empty() {
            Vec::new()
        } else {
            crate::schema::edit_face::point_moves(Some(&serde_json::Value::Array(moves))).ok_or(crate::schema::edit_face::MOVES)?
        };
        let locks = crate::schema::edit_face::field_locks(Some(&source.locks)).ok_or(crate::schema::edit_face::LOCKS)?;
        let model = session.model.state();
        let mb = model.body(&source.body).ok_or_else(|| format!("no body `{}`", source.body))?;
        let at = Vec3::new(source.face[0], source.face[1], source.face[2]);
        let face = solidcraft_doc::appearance::one_face_at(mb, at)
            .map_err(|held| solidcraft_doc::appearance::one_face_problem(&source.body, at, &held))?;
        Ok(Self { body: mb.body.clone(), face, moves, locks, frame: source.frame.clone() })
    }

    /// The body as Finish would leave it, placed where the session shows it. With no point
    /// moved it is the body as it is. A refusal is the kernel's, in the words Finish gives.
    pub fn compute(&self) -> Result<crate::kernel::Body, String> {
        let edited = if self.moves.is_empty() {
            self.body.clone()
        } else {
            let refusal = |why: &dyn std::fmt::Display, code: &str| format!("{why} ({code})");
            let field = crate::kernel::nets::face_field(&self.body, self.face, &self.moves, self.locks).map_err(|why| refusal(&why, why.code()))?;
            crate::kernel::nets::field_face(&self.body, self.face, &field).map_err(|why| refusal(&why, why.code()))?
        };
        Ok(edited)
    }

    /// Where the session shows the body: a point of [`Self::compute`]'s body, which is in the
    /// body's own frame, goes to `frame().point(p)`.
    pub fn frame(&self) -> &Placement {
        &self.frame
    }
}
