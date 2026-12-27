//! Existing notified topology edits on the provider's actual bodies.

use super::{invalid, EntityRef, InsertionBody, InsertionGeometry, OperandObject, Result};
use crate::topology::proto_topology::p3::BrepGlue;
use crate::topology::{EdgeId, VertexId};
use crate::Kernel;

pub(super) fn body_role(object: OperandObject) -> Result<InsertionBody> {
    let (role, EntityRef::Brep(_)) =
        InsertionGeometry::topology(object).ok_or_else(|| invalid("unknown body role"))?
    else {
        return Err(invalid("handle is not a B-rep"));
    };
    Ok(role)
}
pub(super) fn vertex(role: InsertionBody, object: OperandObject) -> Result<VertexId> {
    let (actual, EntityRef::Vertex(id)) =
        InsertionGeometry::topology(object).ok_or_else(|| invalid("unknown Vertex role"))?
    else {
        return Err(invalid("handle is not a Vertex"));
    };
    if actual != role {
        return Err(invalid("Vertex is not in the actual B-rep"));
    }
    Ok(id)
}
fn edge(role: InsertionBody, object: OperandObject) -> Result<EdgeId> {
    let (actual, EntityRef::Edge(id)) =
        InsertionGeometry::topology(object).ok_or_else(|| invalid("unknown Edge role"))?
    else {
        return Err(invalid("handle is not an Edge"));
    };
    if actual != role {
        return Err(invalid("Edge is not in the actual B-rep"));
    }
    Ok(id)
}

impl InsertionGeometry<'_> {
    /// Native p7 `SetCurve(TRUE, TRUE, TRUE)`, followed by `SetOwner` on the actual copy.
    pub(super) fn replace_filleting_curve(
        &mut self,
        object: OperandObject,
        mut curve: super::Curve,
    ) -> Result<()> {
        let (role, EntityRef::Edge(edge)) = Self::topology(object)
            .ok_or_else(|| invalid("filleting Curve target has no actual body"))?
        else {
            return Err(invalid("filleting Curve target is not an Edge"));
        };
        self.with_edit(role, |body, env| {
            let old_ref = match body.edge_mut(edge)?.curve.as_mut() {
                Some(old) => Some(crate::topology::brep::p9::issue_curve_identity(
                    edge, old, env,
                )?),
                None => None,
            };
            let new_ref = crate::topology::brep::p9::issue_curve_identity(edge, &mut curve, env)?;
            let body_ref = (env.key_of)(EntityRef::Brep(crate::topology::BrepId::from_index(0)));
            crate::error::ignore_status(crate::topology::edge::set_curve_with_body_identity(
                body,
                edge,
                Some(curve),
                crate::topology::edge::SetCurveOptions {
                    delete_old_curve: true,
                    dbg_warn_leaks: true,
                    call_notify: true,
                },
                env,
                [Some(new_ref), old_ref],
                body_ref,
            ))?;
            let owner = (env.key_of)(EntityRef::Edge(edge));
            let installed = body
                .edge_mut(edge)?
                .curve
                .as_mut()
                .ok_or_else(|| invalid("native SetCurve did not retain its actual Curve"))?;
            if installed.notify_key() != Some(new_ref.key)
                || installed.type_code() != new_ref.type_code
            {
                return Err(invalid(
                    "SetCurve retained a different Curve after notification failure",
                ));
            }
            let (_, change) = installed.set_owner(Some(owner), None);
            body.set_geometry_owner_key(EntityRef::Edge(edge), Some(owner));
            if let Some(change) = change {
                crate::error::ignore_status(crate::geom::a_object::notify(
                    env.attributes,
                    env.context.as_deref_mut(),
                    crate::geom::object::NotifyOperation::ChangeOwner,
                    new_ref,
                    change.new_owner,
                    change.new_owner_brep,
                    change.old_owner,
                ))?;
            }
            Ok(())
        })
    }
    /// Squeeze an actual edge through the existing notified producer.
    /// # Errors
    /// Cross-body operands or the original squeeze failure.
    pub fn brep_squeeze_edge(
        &mut self,
        k: &mut Kernel,
        body: OperandObject,
        object: OperandObject,
        survivor: OperandObject,
    ) -> Result<()> {
        let role = body_role(body)?;
        let object = edge(role, object)?;
        let survivor = vertex(role, survivor)?;
        self.with_edit(role, |body, env| {
            crate::topology::brep::p3::squeeze_edge(k, body, env, object, survivor)
        })
    }
}

impl BrepGlue<OperandObject> for InsertionGeometry<'_> {
    fn glue_vertices(
        &mut self,
        k: &mut Kernel,
        body: OperandObject,
        first: OperandObject,
        second: OperandObject,
        wires: Option<&[OperandObject]>,
    ) -> Result<()> {
        let role = body_role(body)?;
        let first = vertex(role, first)?;
        let second = vertex(role, second)?;
        let wires = wires
            .map(|items| {
                items
                    .iter()
                    .map(|&object| edge(role, object))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        self.with_edit(role, |body, env| {
            let identity = (env.key_of)(EntityRef::Brep(crate::topology::BrepId::from_index(0)));
            crate::topology::brep::p5::glue_with_body_identity(
                k,
                body,
                Some(first),
                Some(second),
                wires.as_deref(),
                env,
                identity,
            )
        })
    }
    fn delete_edge(
        &mut self,
        k: &mut Kernel,
        body: OperandObject,
        object: OperandObject,
    ) -> Result<()> {
        let role = body_role(body)?;
        let id = edge(role, object)?;
        self.with_edit(role, |body, env| {
            let identity = (env.key_of)(EntityRef::Brep(crate::topology::BrepId::from_index(0)));
            let mut delete = crate::topology::brep::p4::DeleteEnv::from_notify(env);
            crate::topology::brep::p4::delete_edge_with_body_identity(
                k,
                body,
                &mut delete,
                id,
                None,
                identity,
            )
        })
    }
    fn collapse_closed_edge(
        &mut self,
        k: &mut Kernel,
        body: OperandObject,
        object: OperandObject,
    ) -> Result<()> {
        let role = body_role(body)?;
        let id = edge(role, object)?;
        self.with_edit(role, |body, env| {
            crate::topology::brep::p3::collapse_closed_edge(k, body, env, id)
        })
    }
}

impl crate::intersect::curve_class::p6::MergeIntervalBrep<OperandObject> for InsertionGeometry<'_> {
    fn merge_context(
        &mut self,
        _object: OperandObject,
    ) -> Option<crate::intersect::curve_class::p6::MergeContext<'_, OperandObject>> {
        // The legacy infallible callback cannot represent an actual new Curve identity.
        None
    }
    fn merge_context_with_curve_identity(
        &mut self,
        object: OperandObject,
    ) -> Option<crate::intersect::curve_class::p6::MergeContextWithIdentity<'_, OperandObject>>
    {
        let (role, target) = Self::topology(object)?;
        if !matches!(
            target,
            EntityRef::Vertex(_) | EntityRef::Edge(_) | EntityRef::Face(_) | EntityRef::Region(_)
        ) {
            return None;
        }
        let key_of = self.topology_keys.as_ref()?.key_of(role);
        let body = match role {
            InsertionBody::Target => &mut *self.target,
            InsertionBody::Pseudo => self.pseudo.brep_mut(),
            InsertionBody::Intermediate => &mut *self.intermediate,
        };
        let notifications = self.notifications.as_mut()?;
        crate::topology::brep::p3::seed_records_since(notifications.records, body, key_of);
        Some(
            crate::intersect::curve_class::p6::MergeContextWithIdentity {
                brep: body,
                target,
                handle: Box::new(move |entity| Self::handle(role, entity)),
                notifications: crate::topology::edge::NotifyEnv {
                    records: notifications.records,
                    attributes: notifications.attributes,
                    context: Some(notifications.context),
                    key_of,
                },
                curve_identity: crate::topology::brep::p9::CurveIdentity::Actual(
                    &crate::topology::brep::p9::issue_curve_identity,
                ),
            },
        )
    }
    fn growth_is_bounded(&self) -> bool {
        // The fillet surface is a new construction: its δ (its approximation to the exact
        // rolling-ball surface) is not carried by the edge's or the face's tolerance, so
        // their sum is not a certificate for the gap this merge measures. Keep the native
        // growth until the blend carries its δ (validity §8).
        false
    }
}
