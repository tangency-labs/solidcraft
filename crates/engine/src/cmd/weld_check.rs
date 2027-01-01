//! `inspect.weld_check` (#24180 W69): the welds checked in the model, their beads coloured by their grade in the view.
use super::CommandSpec;
use crate::params::bad;
use crate::schema::weld_check::{WeldCheckParams, WeldChecked, WeldGrade};
use crate::schema::{TypedContract, output_schema_for};
use crate::status_items::StatusId;
use crate::{Result, Session};
use serde_json::Value;

const CMD: &str = "inspect.weld_check";
const CONTRACT: TypedContract<WeldCheckParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Weld Check", crate::checked!("inspect.weld_check", weld_check))
    .at("SOLID", "INSPECT")
    .icon("weld_check")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<WeldChecked>)
    .params(
        "enabled?: bool (omitted: toggle); colours each weld's beads by how it stands in the model: green nothing off, yellow a notice, red past \
         a standard's last limit, not built or with a closed space without a hole. vents?: bool: true reads the vent and drain holes of welded \
         parts whose finish says hot dip galvanised (ISO 14713-2), slow on a large weldment and read only when asked, false stops that. \
         clear?: true turns the check off → \
         enabled, ok, notice, fault (how many welds of each), findings: [{weld, number, label?, rule, grade, \
         value?, limit?, unit?, source?, text}], the worst first, building?: true while beads are still being built, vents?: unread, reading \
         (ask again, without vents) or read, until a part or a bead changes. A check of the model, \
         not of the welds made; nothing is saved",
    )];

fn weld_check(s: &mut Session, p: &Value) -> Result<Value> {
    let params: WeldCheckParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.clear == Some(true) && params.enabled == Some(true) {
        return Err(bad(CMD, "`clear` turns the check off: leave out `enabled`"));
    }
    let enabled = params.clear != Some(true) && params.enabled.unwrap_or(!s.weld_check());
    s.set_weld_check(enabled);
    s.status_slot(StatusId::WeldCheck, enabled);
    if enabled {
        s.status_activated(StatusId::WeldCheck);
    }
    // with no window that draws the beads nothing has built them; those a window is building are not waited for
    if enabled && !s.weld_beads_building() {
        let world = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        s.with_weld_beads(world);
    }
    match params.vents {
        Some(true) if enabled => s.read_weld_vents(),
        None if enabled => {}
        _ => s.stop_weld_vents(),
    }
    let ((grades, findings), vents) = s.weld_checked();
    let count = |grade: WeldGrade| grades.values().filter(|g| **g == grade).count();
    let checked = WeldChecked {
        enabled,
        ok: count(WeldGrade::Ok),
        notice: count(WeldGrade::Notice),
        fault: count(WeldGrade::Fault),
        findings: findings.to_vec(),
        building: s.weld_beads_building(),
        vents,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(checked).map_err(|e| bad(CMD, e.to_string()))
}
