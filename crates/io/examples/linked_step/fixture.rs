//! Deterministic linked Part 21 data. Only the driver requests the large sizes.

use std::fmt::Write as _;

use solidcraft_kernel::{ExportBody, StepHeader, box_solid, guard, step_export_bodies};
use solidcraft_values::Vec3;

pub const PARTS: usize = 256;
pub const OCCURRENCES: usize = 10_000;
pub const MEMBER_BYTES: usize = 5 << 20;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

/// Each document has a distinct product id, solid name and height in mm.
/// A comment changes the byte workload without changing the model or the
/// entity count. This measures large transfers, not complex topology.
pub fn member(index: usize, bytes: usize) -> Result<Vec<u8>> {
    if index >= PARTS || bytes > MEMBER_BYTES {
        return Err("invalid STEP fixture size".into());
    }
    let name = format!("pin-{index:03}");
    let header = StepHeader {
        part_number: name.clone(),
        revision: "B".into(),
        file_name: format!("{name}.step"),
        time_stamp: "2026-01-01T00:00:00".into(),
        ..Default::default()
    };
    let text = guard("STEP fixture", || {
        let block = box_solid(Vec3::ZERO, Vec3::new(2., 3., (index + 1) as f64))?;
        step_export_bodies(&[ExportBody { name, body: &block, color: None }], &header)
    })?;
    let (before, after) = text.split_once("END-ISO-10303-21;").ok_or("missing STEP terminator")?;
    let padding = bytes.checked_sub(text.len() + 4).ok_or("STEP fixture exceeds requested size")?;
    let mut out = Vec::new();
    out.extend_from_slice(before.as_bytes());
    out.extend_from_slice(b"/*");
    out.extend(std::iter::repeat_n(b'x', padding));
    out.extend_from_slice(b"*/END-ISO-10303-21;");
    out.extend_from_slice(after.as_bytes());
    Ok(out)
}

/// A flat assembly: occurrence i uses definition i modulo parts. The parent
/// names frames before defining them. Both parents use the same member folder.
pub fn parent(parts: usize, occurrences: usize, missing: Option<usize>) -> Result<String> {
    if !(1..=PARTS).contains(&parts) || !(1..=OCCURRENCES).contains(&occurrences) || missing.is_some_and(|i| i >= parts) {
        return Err("invalid STEP assembly size".into());
    }
    let mut out = String::from(
        "ISO-10303-21;
HEADER;
FILE_DESCRIPTION(('Linked pins'),'2;1');
FILE_NAME('assembly.step','2026-01-01T00:00:00',(''),(''),'SolidCraft','SolidCraft','');
FILE_SCHEMA(('AUTOMOTIVE_DESIGN'));
ENDSEC;
DATA;
#1=APPLICATION_CONTEXT('automotive design');
#2=PRODUCT_CONTEXT('',#1,'mechanical');
#3=PRODUCT_DEFINITION_CONTEXT('part definition',#1,'design');
#4=DOCUMENT_TYPE('digital file');
#5=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));
#6=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#5))REPRESENTATION_CONTEXT('',''));
#7=AXIS2_PLACEMENT_3D('',#8,$,$);
#8=CARTESIAN_POINT('',(0.,0.,0.));
#10=PRODUCT('A','Pins','',(#2));
#11=PRODUCT_DEFINITION_FORMATION('A','',#10);
#12=PRODUCT_DEFINITION('design','',#11,#3);
#13=PRODUCT_DEFINITION_SHAPE('','',#12);
#14=SHAPE_DEFINITION_REPRESENTATION(#13,#15);
#15=SHAPE_REPRESENTATION('Pins',(#7",
    );
    for i in 0..occurrences {
        write!(out, ",#{}", 10_000 + i * 10 + 1)?;
    }
    out.push_str("),#6);\n");
    for i in 0..parts {
        let id = 1000 + i * 10;
        let file = if missing == Some(i) { "absent" } else { "pin" };
        writeln!(out, "#{id}=PRODUCT('pin-{i:03}','Pin {i}','',(#2));")?;
        writeln!(out, "#{}=PRODUCT_DEFINITION_FORMATION('B','',#{id});", id + 1)?;
        writeln!(out, "#{}=PRODUCT_DEFINITION_WITH_ASSOCIATED_DOCUMENTS('design','',#{},#3,(#{}));", id + 2, id + 1, id + 3)?;
        writeln!(out, "#{}=DOCUMENT_FILE('parts/{file}-{i:03}.step','',$,#4,'',$);", id + 3)?;
        writeln!(out, "#{}=SHAPE_REPRESENTATION('',(#7),#6);", id + 4)?;
        writeln!(out, "#{}=PRODUCT_DEFINITION_SHAPE('','',#{});", id + 5, id + 2)?;
        writeln!(out, "#{}=SHAPE_DEFINITION_REPRESENTATION(#{},#{});", id + 6, id + 5, id + 4)?;
    }
    for i in 0..occurrences {
        let id = 10_000 + i * 10;
        let part = 1000 + i % parts * 10;
        writeln!(out, "#{id}=CARTESIAN_POINT('',({}.,{}.,0.));", i % 100 * 10, i / 100 * 10)?;
        writeln!(out, "#{}=AXIS2_PLACEMENT_3D('',#{id},$,$);", id + 1)?;
        writeln!(out, "#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('{i}','Pin {i}','',#12,#{},$);", id + 2, part + 2)?;
        writeln!(out, "#{}=PRODUCT_DEFINITION_SHAPE('','',#{});", id + 3, id + 2)?;
        writeln!(out, "#{}=ITEM_DEFINED_TRANSFORMATION('','',#7,#{});", id + 4, id + 1)?;
        writeln!(
            out,
            "#{}=(REPRESENTATION_RELATIONSHIP('','',#{},#15)REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#{})SHAPE_REPRESENTATION_RELATIONSHIP());",
            id + 5,
            part + 4,
            id + 4
        )?;
        writeln!(out, "#{}=CONTEXT_DEPENDENT_SHAPE_REPRESENTATION(#{},#{});", id + 6, id + 5, id + 3)?;
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    Ok(out)
}
