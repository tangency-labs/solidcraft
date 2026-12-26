//! The layups of composite parts, read from small files written here by hand after the published
//! schemas. Each expected value is one the file's text states, or a sum of such values.

use super::{
    AreaExtent, Book, ConstituentKind, FileLayups, Found, Index, LayupArea, LayupFinding, LayupFindingKind as Kind, LayupPly, LayupTable,
    LayupTableKind, MAX_COUNTS, MAX_ROWS, MAX_WORK, ReferenceKind, StatedLayup, areas, mentioned, plies, properties_read, read,
};
use crate::p21;

/// Millimetres (#1), degrees (#2), a context of both (#6) and the part "Panel" (#12, its formation
/// #11). Its ply table (#20) has the frame "rosette" (#31), with its x axis along +Y and its axis
/// along +Z, as its direction (#30). "Carbon tape" (#42) is the material.
const PART: &str = "\
#1=( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) );
#2=( CONVERSION_BASED_UNIT('DEGREE',#3) NAMED_UNIT(#5) PLANE_ANGLE_UNIT() );
#3=PLANE_ANGLE_MEASURE_WITH_UNIT(PLANE_ANGLE_MEASURE(0.0174532925199433),#4);
#4=( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );
#5=DIMENSIONAL_EXPONENTS(0.,0.,0.,0.,0.,0.,0.);
#6=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('','3D') );
#7=APPLICATION_CONTEXT('managed model based 3d engineering');
#8=PRODUCT_CONTEXT('',#7,'mechanical');
#9=PRODUCT_DEFINITION_CONTEXT('part definition',#7,'design');
#10=PRODUCT('P-1','Panel','',(#8));
#11=PRODUCT_DEFINITION_FORMATION('','',#10);
#12=PRODUCT_DEFINITION('panel','',#11,#9);
#13=PRODUCT_DEFINITION_SHAPE('','',#12);
#20=PLY_LAMINATE_TABLE('ply table','',#11,#9);
#21=MAKE_FROM_USAGE_OPTION('','','',#12,#20,1,'',#22);
#22=MEASURE_WITH_UNIT(COUNT_MEASURE(1.),#23);
#23=( NAMED_UNIT(#5) SI_UNIT($,.RADIAN.) );
#30=REINFORCEMENT_ORIENTATION_BASIS('',(#31),#6);
#31=( AXIS2_PLACEMENT_3D(#33,#34) CARTESIAN_11() GEOMETRIC_REPRESENTATION_ITEM() PLACEMENT(#32) REPRESENTATION_ITEM('rosette') );
#32=CARTESIAN_POINT('',(1.,2.,3.));
#33=DIRECTION('',(0.,0.,1.));
#34=DIRECTION('',(0.,2.,0.));
#35=PROPERTY_DEFINITION('orientation','',#20);
#36=PROPERTY_DEFINITION_REPRESENTATION(#35,#30);
#40=PRODUCT('M-1','Carbon tape','',(#8));
#41=PRODUCT_DEFINITION_FORMATION('','',#40);
#42=PRODUCT_DEFINITION('','',#41,#9);
#43=PRODUCT_RELATED_PRODUCT_CATEGORY('filament assembly','',(#40));
";

/// Ply `n` (#n04, named "Ply n") of `mm` of the material at `degrees` to the direction #30.
fn ply(n: u64, mm: f64, degrees: f64) -> String {
    format!(
        "#{n}02=PRODUCT('PLY-{n}','Ply {n}','',(#8));\n#{n}03=PRODUCT_DEFINITION_FORMATION('','',#{n}02);\n\
         #{n}04=PRODUCT_DEFINITION('','',#{n}03,#9);\n#{n}06=MAKE_FROM_USAGE_OPTION('','','',#{n}04,#42,1,'',#22);\n\
         #{n}07=PROPERTY_DEFINITION('thickness','',#{n}04);\n#{n}08=REPRESENTATION('thickness',(#{n}09),#6);\n\
         #{n}09=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE({mm:?}),#1);\n\
         #{n}10=PROPERTY_DEFINITION_REPRESENTATION(#{n}07,#{n}08);\n\
         #{n}11=PROPERTY_DEFINITION('orientation','',#{n}04);\n#{n}12=PLY_ANGLE_REPRESENTATION('',(#{n}13),#6);\n\
         #{n}13=MEASURE_REPRESENTATION_ITEM('angle',PLANE_ANGLE_MEASURE({degrees:?}),#2);\n\
         #{n}14=PROPERTY_DEFINITION_REPRESENTATION(#{n}11,#{n}12);\n#{n}15=PLY_ORIENTATION_ANGLE('','',#30,#{n}12);\n\
         #{n}16=PRODUCT_RELATED_PRODUCT_CATEGORY('ply','',(#{n}02));\n"
    )
}

/// Layer `n` (#n00, "L n") with ply `n`, after `#before`.
fn layer(n: u64, before: u64) -> String {
    format!(
        "#{n}00=PLY_LAMINATE_SEQUENCE_DEFINITION('L{n}','',#11,#9);\n\
         #{n}01=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{before},#{n}00,$);\n\
         #{n}05=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{n}00,#{n}04,$);\n"
    )
}

/// The panel with four plies of 0.125 mm at 0°, 45°, -45° and 90°, from the base surface outwards.
fn panel() -> String {
    let mut out = PART.to_string();
    for (n, degrees) in [(1, 0.0), (2, 45.0), (3, -45.0), (4, 90.0)] {
        out += &ply(n, 0.125, degrees);
        out += &layer(n, if n == 1 { 20 } else { (n - 1) * 100 });
    }
    out
}

/// A count the file states for `#of`, in entities numbered from `#first`.
fn stated(first: u64, of: u64, what: &str, value: &str) -> String {
    let [a, b, c] = [first + 1, first + 2, first + 3];
    format!(
        "#{first}=PROPERTY_DEFINITION('composite validation property','',#{of});\n#{a}=PROPERTY_DEFINITION_REPRESENTATION(#{first},#{b});\n\
         #{b}=REPRESENTATION('',(#{c}),#6);\n#{c}=INTEGER_REPRESENTATION_ITEM('{what}',{value});\n"
    )
}

fn text(entities: &str) -> String {
    format!(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','','');\n\
         FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));\nENDSEC;\nDATA;\n{entities}ENDSEC;\nEND-ISO-10303-21;\n"
    )
}

fn layups(entities: &str) -> FileLayups {
    read(&p21::parse(&text(entities)).unwrap())
}

/// The layup of a file that describes one.
fn layup(entities: &str) -> StatedLayup {
    let read = layups(entities);
    assert_eq!(read.not_read, Vec::<String>::new());
    let [one] = <[StatedLayup; 1]>::try_from(read.parts).unwrap();
    one
}

/// The table of a file with one.
fn table(entities: &str) -> LayupTable {
    let [one] = <[LayupTable; 1]>::try_from(layup(entities).tables).unwrap();
    one
}

/// `entities` with `from`, which they have once, changed to `to`.
fn with(entities: &str, from: &str, to: &str) -> String {
    assert_eq!(entities.matches(from).count(), 1, "{from}");
    entities.replace(from, to)
}

fn degrees(plies: &[LayupPly]) -> Vec<Option<f64>> {
    plies.iter().map(|p| p.angle.map(|a| (a.to_degrees() * 1e6).round() / 1e6)).collect()
}

fn ids(plies: &[LayupPly]) -> Vec<u64> {
    plies.iter().map(|p| p.id).collect()
}

fn kinds(findings: &[LayupFinding]) -> Vec<Kind> {
    findings.iter().map(|f| f.kind).collect()
}

/// Issue 36640's laminate: four plies of 0.125 mm at 0°, 45°, -45° and 90° are listed in the order
/// of the chain and are 0.5 mm thick, each with its material and the direction its angle is from.
#[test]
fn four_plies_are_listed_in_their_order() {
    let read = layup(&panel());
    assert_eq!((read.part, read.name.as_str()), (Some(12), "Panel"));
    assert_eq!((read.findings.len(), read.counts.len(), read.areas.len()), (0, 0, 0));
    let table = &read.tables[0];
    assert_eq!((table.kind, table.record.as_str(), table.name.as_str()), (LayupTableKind::Plies, "PLY_LAMINATE_TABLE", "ply table"));
    assert_eq!((table.layers, table.findings.len()), (4, 0));
    assert_eq!(table.thickness(), Some(0.5));
    assert_eq!(degrees(&table.plies), [Some(0.0), Some(45.0), Some(-45.0), Some(90.0)]);
    assert_eq!(ids(&table.plies), [104, 204, 304, 404]);
    for (i, ply) in table.plies.iter().enumerate() {
        let n = i + 1;
        assert_eq!((ply.layer, ply.name.clone(), ply.layer_name.clone()), (n, format!("Ply {n}"), format!("L{n}")));
        assert_eq!((ply.kind, ply.thickness, ply.findings.len()), (ConstituentKind::Ply, Some(0.125), 0));
        let material = ply.material.as_ref().unwrap();
        assert_eq!((material.name.as_str(), material.number.as_str(), material.category.as_str()), ("Carbon tape", "M-1", "filament_assembly"));
        let reference = ply.reference.as_ref().unwrap();
        assert_eq!((reference.id, reference.name.as_str(), reference.kind), (30, "rosette", ReferenceKind::Frame));
        assert_eq!(reference.origin, Some([1.0, 2.0, 3.0]));
        assert_eq!((reference.direction, reference.normal), (Some([0.0, 1.0, 0.0]), Some([0.0, 0.0, 1.0])));
    }
}

/// The order is the chain's and not that of the entities: with the middle layers swapped in the
/// chain the list changes, and the thickness does not.
#[test]
fn swapped_middle_plies_change_the_list() {
    let mut swapped = with(&panel(), "'',#100,#200,$)", "'',#100,#300,$)");
    swapped = with(&swapped, "'',#200,#300,$)", "'',#300,#200,$)");
    swapped = with(&swapped, "'',#300,#400,$)", "'',#200,#400,$)");
    let table = table(&swapped);
    assert_eq!(degrees(&table.plies), [Some(0.0), Some(-45.0), Some(45.0), Some(90.0)]);
    assert_eq!((table.thickness(), table.findings.len()), (Some(0.5), 0));
}

/// A zone where one ply ends: its table chains three of the part's plies, which are 0.375 mm. The
/// links carry the zone's description, as both tables use the same plies; a second zone with all
/// four is told apart by them.
#[test]
fn a_zone_lists_the_plies_found_there() {
    let zone = |first: u64, name: &str, plies: &[u64]| {
        let mut out = format!("#{first}=THICKNESS_LAMINATE_TABLE('','{name}',#11,#9);\n");
        let mut before = first;
        for (i, ply) in plies.iter().enumerate() {
            out += &format!("#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','{name}',#{before},#{ply},$);\n", first + 1 + i as u64);
            before = *ply;
        }
        out
    };
    let read = layup(&(panel() + &zone(900, "zone A", &[104, 204, 404]) + &zone(950, "zone B", &[104, 204, 304, 404])));
    let zones: Vec<_> = read.tables.iter().map(|t| (t.kind, t.description.as_str(), ids(&t.plies), t.thickness(), t.findings.len())).collect();
    assert_eq!(zones[0], (LayupTableKind::Plies, "", vec![104, 204, 304, 404], Some(0.5), 0));
    assert_eq!(zones[1], (LayupTableKind::Zone, "zone A", vec![104, 204, 404], Some(0.375), 0));
    assert_eq!(zones[2], (LayupTableKind::Zone, "zone B", vec![104, 204, 304, 404], Some(0.5), 0));
    assert_eq!(read.tables[1].plies.iter().map(|p| p.layer).collect::<Vec<_>>(), [1, 2, 3]);
}

/// Without descriptions two zones that go on differently after one ply cannot be told apart: the
/// list ends there and says so.
#[test]
fn a_fork_in_the_chain_is_not_guessed() {
    let forked = panel()
        + "#900=THICKNESS_LAMINATE_TABLE('','',#11,#9);\n#901=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#900,#104,$);\n\
           #902=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#104,#204,$);\n#903=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#104,#304,$);\n";
    let zone = &layup(&forked).tables[1];
    assert_eq!((ids(&zone.plies), kinds(&zone.findings), zone.thickness()), (vec![104], vec![Kind::BrokenChain], None));
    assert_eq!(zone.findings[0].detail, "2 follow \"Ply 1\" (#104), \"Ply 2\" (#204) among them, and the file does not say which is next");
}

/// Two plies side by side in one layer are two rows of it and count once for the thickness.
#[test]
fn plies_side_by_side_are_one_layer() {
    let beside = panel() + &ply(5, 0.125, 45.0) + "#505=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#200,#504,$);\n";
    let table = table(&beside);
    assert_eq!(ids(&table.plies), [104, 204, 504, 304, 404]);
    assert_eq!(table.plies.iter().map(|p| p.layer).collect::<Vec<_>>(), [1, 2, 2, 3, 4]);
    assert_eq!(table.thickness(), Some(0.5));
}

/// A file that states five plies and has four gets a message; one that states four, as an integer
/// or as `4.0`, gets none.
#[test]
fn a_stated_count_is_compared_with_the_rows() {
    for value in ["4", "4.0"] {
        let read = layup(&(panel() + &stated(900, 12, "number of plies", value) + &stated(910, 20, "number of plies", value)));
        assert_eq!((read.counts[0].stated, read.counts[0].read, read.findings.len()), (4, Some(4), 0));
        assert_eq!((read.tables[0].counts[0].read, read.tables[0].findings.len()), (Some(4), 0));
    }
    let of_part = layup(&(panel() + &stated(900, 12, "number of plies", "5")));
    assert_eq!(kinds(&of_part.findings), [Kind::CountDiffers]);
    assert_eq!(of_part.findings[0].detail, "the file states 5 plies, and 4 were read");
    let of_table = table(&(panel() + &stated(900, 20, "number of plies", "5")));
    assert_eq!(kinds(&of_table.findings), [Kind::CountDiffers]);
    let of_layer = table(&(panel() + &stated(900, 300, "number of plies", "2")));
    assert_eq!(kinds(&of_layer.findings), [Kind::CountDiffers]);
    assert_eq!(of_layer.findings[0].detail, "layer \"L3\" (#300): the file states 2 plies, and 1 was read");
    // The other counts of the part: 1 table, 4 layers, no core, 1 material, 4 angles, 1 direction.
    let names = ["tables", "sequences", "cores", "materials", "orientations", "rosettes"];
    let all: String = names
        .iter()
        .zip([1, 4, 0, 1, 4, 1])
        .enumerate()
        .map(|(i, (n, v))| stated(900 + 10 * i as u64, 12, &format!("number of {n}"), &v.to_string()))
        .collect();
    let read = layup(&(panel() + &all));
    assert_eq!((read.counts.len(), read.findings.len()), (6, 0));
    assert!(read.counts.iter().all(|c| c.read.and_then(|n| i64::try_from(n).ok()) == Some(c.stated)));
}

/// A frame missing for one ply is said on that ply, as is one that is not in the file.
#[test]
fn an_angle_without_its_direction_is_said_on_the_ply() {
    let none = table(&with(&panel(), "#315=PLY_ORIENTATION_ANGLE('','',#30,#312);\n", ""));
    let found: Vec<_> = none.plies.iter().map(|p| (p.name.as_str(), kinds(&p.findings))).collect();
    assert_eq!(found, [("Ply 1", vec![]), ("Ply 2", vec![]), ("Ply 3", vec![Kind::AngleWithoutReference]), ("Ply 4", vec![])]);
    assert_eq!((degrees(&none.plies)[2], &none.plies[2].reference), (Some(-45.0), &None));
    assert_eq!(none.thickness(), Some(0.5));
    let missing = table(&with(&panel(), "'',#30,#312)", "'',#39,#312)"));
    assert_eq!(kinds(&missing.plies[2].findings), [Kind::AngleWithoutReference]);
    assert_eq!(missing.plies[2].findings[0].detail, "the direction its angle starts from cannot be read: #39 is not in the file");
}

/// Two angles from one direction, in one representation or in two, or two from none: the file does
/// not say which is right, so none is given. One angle written twice is one, and one that cannot be
/// read beside one that can is said.
#[test]
fn angles_that_contradict_are_not_chosen_from() {
    let first = |file: String| table(&file).plies[0].clone();
    let second = |value: &str| format!("#113,#117),#6);\n#117=MEASURE_REPRESENTATION_ITEM('angle',PLANE_ANGLE_MEASURE({value}),#2);\n");
    let beside = |value: &str| with(&panel(), "#113),#6);\n", &second(value));
    let apart = panel()
        + "#120=PROPERTY_DEFINITION('orientation','',#104);\n#121=PROPERTY_DEFINITION_REPRESENTATION(#120,#122);\n\
           #122=PLY_ANGLE_REPRESENTATION('',(#123),#6);\n#123=MEASURE_REPRESENTATION_ITEM('angle',PLANE_ANGLE_MEASURE(30.),#2);\n\
           #124=PLY_ORIENTATION_ANGLE('','',#30,#122);\n";
    let untied = with(&beside("30."), "#115=PLY_ORIENTATION_ANGLE('','',#30,#112);\n", "");
    for (file, from) in [(beside("30."), "from one direction"), (apart.clone(), "from one direction"), (untied, "and no direction for them")] {
        let ply = first(file);
        assert_eq!((ply.angle, ply.reference, ply.thickness), (None, None, Some(0.125)));
        assert_eq!(kinds(&ply.findings), [Kind::Ambiguous]);
        assert!(ply.findings[0].detail.contains(&format!("several angles {from}, 0° and 30° among them")), "{}", ply.findings[0].detail);
    }
    let twice = first(beside("0."));
    assert_eq!((twice.angle, twice.findings.len()), (Some(0.0), 0));
    // The same angle and another direction: each is right from its own.
    let two = apart.replace("('','',#30,#122)", "('','',#38,#122)") + "#38=REINFORCEMENT_ORIENTATION_BASIS('other',(#31),#6);\n";
    assert_eq!((first(two.clone()).angle, first(two).findings.len()), (Some(0.0), 0));
    let unreadable = first(beside("1.E999"));
    assert_eq!((unreadable.angle, kinds(&unreadable.findings)), (Some(0.0), vec![Kind::NotRead]));
}

/// An angle from a direction the table does not name is given with it, and said.
#[test]
fn a_direction_of_another_table_is_said() {
    let other = with(&panel(), "'',#30,#312)", "'',#38,#312)") + "#38=REINFORCEMENT_ORIENTATION_BASIS('other',(#31),#6);\n";
    let ply = &table(&other).plies[2];
    assert_eq!((kinds(&ply.findings), ply.reference.as_ref().map(|r| r.id)), (vec![Kind::ReferenceNotOfTable], Some(38)));
}

/// The other ways to give a direction: a curve with an angle to add, counted backwards; a pole; a
/// cylinder; points; and a rule that is only named.
#[test]
fn every_kind_of_direction_is_named() {
    let basis = "#31=( AXIS2_PLACEMENT_3D(#33,#34) CARTESIAN_11() GEOMETRIC_REPRESENTATION_ITEM() PLACEMENT(#32) REPRESENTATION_ITEM('rosette') );\n";
    let of = |item: &str| table(&with(&panel(), basis, item)).plies[0].reference.clone().unwrap();
    let line = "BOUNDED_CURVE() CURVE()";
    let curve = of(&format!(
        "#31=( {line} CURVE_11() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('guide') );\n#37=REPRESENTATION('',(#31,#38,#39),#6);\n\
         #38=MEASURE_REPRESENTATION_ITEM('fiber_11_offset',PLANE_ANGLE_MEASURE(30.),#2);\n#39=BOOLEAN_REPRESENTATION_ITEM('reverse',.T.);\n"
    ));
    assert_eq!((curve.kind, curve.name.as_str(), curve.reversed), (ReferenceKind::Curve, "guide", Some(true)));
    assert!((curve.offset.unwrap() - 30.0_f64.to_radians()).abs() < 1e-12);
    assert_eq!((curve.origin, curve.direction), (None, None));
    let pole = of(&basis.replace("CARTESIAN_11", "POLAR_11"));
    assert_eq!((pole.kind, pole.origin, pole.direction), (ReferenceKind::Pole, Some([1.0, 2.0, 3.0]), None));
    let cylinder = of(&format!("#31=( {line} CYLINDRICAL_11() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('') );\n"));
    assert_eq!(cylinder.kind, ReferenceKind::Cylinder);
    assert_eq!(of("#31=POINT_ARRAY('',(#32));\n").kind, ReferenceKind::Points);
    let named = of("#31=USER_DEFINED_11('along the spar');\n");
    assert_eq!((named.kind, named.name.as_str()), (ReferenceKind::UserDefined, "along the spar"));
}

/// Lengths and angles are taken in the units the file names: inches here, and radians. Without a
/// unit there is no value, never a guess.
#[test]
fn values_are_read_in_their_units() {
    let inch = "#50=( CONVERSION_BASED_UNIT('INCH',#51) LENGTH_UNIT() NAMED_UNIT(#5) );\n#51=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(25.4),#1);\n";
    let mut other = with(
        &panel(),
        "#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.125),#1)",
        "#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.005),#50)",
    );
    other = with(&other, "PLANE_ANGLE_MEASURE(90.0),#2)", "PLANE_ANGLE_MEASURE(1.5),#4)");
    other = with(
        &other,
        "#209=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.125),#1)",
        "#209=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.125),#99)",
    );
    let table = table(&(other + inch));
    assert!((table.plies[0].thickness.unwrap() - 0.127).abs() < 1e-12);
    assert!((table.plies[3].angle.unwrap() - 1.5).abs() < 1e-12);
    assert_eq!((table.plies[1].thickness, kinds(&table.plies[1].findings)), (None, vec![Kind::NotRead]));
    assert_eq!(table.thickness(), None);
}

/// Each thing a ply can lack is said on it: a material, a material's name, a thickness, an angle.
#[test]
fn what_a_ply_lacks_is_said() {
    let lacking = |from: &str, to: &str| kinds(&table(&with(&panel(), from, to)).plies[0].findings);
    assert_eq!(lacking("#106=MAKE_FROM_USAGE_OPTION('','','',#104,#42,1,'',#22);\n", ""), [Kind::NoMaterial]);
    assert_eq!(lacking("'',#104,#42,1", "'',#104,#99,1"), [Kind::NoMaterial]);
    assert_eq!(lacking("PRODUCT('M-1','Carbon tape'", "PRODUCT('M-1',''"), [Kind::MaterialWithoutName]);
    assert_eq!(lacking("PRODUCT('M-1','Carbon tape'", "PRODUCT('',$"), [Kind::MaterialWithoutName]);
    assert_eq!(lacking("#110=PROPERTY_DEFINITION_REPRESENTATION(#107,#108);\n", ""), [Kind::NoThickness]);
    assert_eq!(lacking("#114=PROPERTY_DEFINITION_REPRESENTATION(#111,#112);\n", ""), [Kind::NoAngle]);
    // Two lengths, neither or one of them called a thickness.
    let two = "(#109,#117),#6);\n#117=MEASURE_REPRESENTATION_ITEM('width',LENGTH_MEASURE(300.),#1);\n";
    let unnamed = panel().replace("'thickness'", "''");
    let ply = |file: &str| table(&with(file, "(#109),#6);\n", two)).plies[0].clone();
    assert_eq!((ply(&unnamed).thickness, kinds(&ply(&unnamed).findings)), (None, vec![Kind::Ambiguous]));
    let named = with(&unnamed, "#109=MEASURE_REPRESENTATION_ITEM(''", "#109=MEASURE_REPRESENTATION_ITEM('ply thickness'");
    assert_eq!((ply(&named).thickness, ply(&named).findings.len()), (Some(0.125), 0));
}

/// The first edition of the standard gives directions in another form. It is said and not read.
#[test]
fn directions_of_the_first_edition_are_said() {
    let old = with(&panel(), "#114=PROPERTY_DEFINITION_REPRESENTATION(#111,#112);\n", "#114=LAID_DEFINED_TRANSFORMATION('','',#32,#32);\n");
    let ply = &table(&old).plies[0];
    assert_eq!(kinds(&ply.findings), [Kind::NotRead]);
    assert!(ply.findings[0].detail.contains("LAID_DEFINED_TRANSFORMATION"));
}

/// A core keeps its place in the list, with its material, and says that no more of it is read. It
/// is no ply to count.
#[test]
fn a_core_stays_in_the_list() {
    let core = with(&panel(), "#216=PRODUCT_RELATED_PRODUCT_CATEGORY('ply'", "#216=PRODUCT_RELATED_PRODUCT_CATEGORY('processed core'");
    let read = layup(&(core + &stated(900, 12, "number of plies", "3") + &stated(910, 12, "number of cores", "1")));
    let row = &read.tables[0].plies[1];
    assert_eq!((row.kind, row.layer, kinds(&row.findings)), (ConstituentKind::Core, 2, vec![Kind::NotAPly]));
    assert_eq!(row.material.as_ref().map(|m| m.name.as_str()), Some("Carbon tape"));
    assert_eq!((read.findings.len(), read.tables[0].thickness()), (0, None));
}

/// A chain that breaks off names the layers behind the break; one without a first layer, one to an
/// entity that is not there and one that comes back to itself say so and end.
#[test]
fn a_broken_chain_is_said() {
    let cut = table(&with(&panel(), "#301=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#200,#300,$);\n", ""));
    assert_eq!((ids(&cut.plies), kinds(&cut.findings), cut.thickness()), (vec![104, 204], vec![Kind::BrokenChain], None));
    assert_eq!(cut.findings[0].detail, "2 layers of the part are not in the chain: \"L3\" (#300) and 1 more");
    let gone = table(&with(&panel(), "'',#300,#400,$)", "'',#300,#499,$)"));
    assert_eq!((ids(&gone.plies), kinds(&gone.findings)), (vec![104, 204, 304], vec![Kind::BrokenChain, Kind::BrokenChain]));
    assert_eq!(gone.findings[0].detail, "after \"L3\" (#300) comes #499, which is not in the file");
    let headless = table(&with(&panel(), "'',#20,#100,$)", "'',#12,#100,$)"));
    assert_eq!((headless.plies.len(), kinds(&headless.findings)), (0, vec![Kind::BrokenChain, Kind::BrokenChain]));
    for back in [100, 300, 400] {
        let circle = table(&(panel() + &format!("#900=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#400,#{back},$);\n")));
        assert_eq!((ids(&circle.plies), kinds(&circle.findings)), (vec![104, 204, 304, 404], vec![Kind::BrokenChain]), "{back}");
        assert_eq!(circle.thickness(), None);
    }
    let empty = table(&with(&panel(), "'',#300,#304,$)", "'',#12,#304,$)"));
    assert_eq!((empty.layers, kinds(&empty.findings)), (4, vec![Kind::EmptyLayer]));
}

/// The kinds of table that are not read are listed and said; their stated counts are kept, and are
/// compared with nothing.
#[test]
fn other_kinds_of_table_are_listed_and_not_read() {
    let kinds_of = [
        ("PERCENTAGE_LAMINATE_TABLE", LayupTableKind::Percentage),
        ("COMPOSITE_ASSEMBLY_TABLE", LayupTableKind::Assembly),
        ("SMEARED_MATERIAL_DEFINITION", LayupTableKind::Smeared),
        ("PART_LAMINATE_TABLE", LayupTableKind::Unstated),
    ];
    for (record, kind) in kinds_of {
        let of_table =
            PART.replace("PLY_LAMINATE_TABLE", record) + &stated(900, 20, "number of plies", "9") + &stated(910, 12, "number of plies", "9");
        let read = layup(&of_table);
        let table = &read.tables[0];
        assert_eq!((table.kind, table.record.as_str(), kinds(&table.findings)), (kind, record, vec![Kind::TableNotRead]));
        assert_eq!((table.counts[0].stated, table.counts[0].read, read.counts[0].read), (9, None, None));
        assert_eq!(read.findings.len(), 0);
    }
}

/// A no-splice area on ply 2 and a strategy point on the table: two entries with their kinds, the
/// ply and the table they are of, the place of one and "no place given" for the other, and the
/// number of the document that specifies the area.
#[test]
fn areas_with_a_rule_are_listed() {
    let areas = "\
#900=PRODUCT('NS-1','No splice at the hole','',(#8));
#901=PRODUCT_DEFINITION_FORMATION('','',#900);
#902=NO_SPLICE_AREA('','',#901,#9);
#903=PRODUCT_DEFINITION_RELATIONSHIP('','','',#204,#902);
#904=PRODUCT_DEFINITION_SHAPE('','',#902);
#905=SHAPE_ASPECT('hole','round the hole',#904,.F.);
#906=SHAPE_DEFINITION_REPRESENTATION(#907,#908);
#907=PRODUCT_DEFINITION_SHAPE('','',#905);
#908=SHAPE_REPRESENTATION('',(#909),#6);
#909=CARTESIAN_POINT('',(7.,8.,9.));
#910=PRODUCT('DOC-7','Splice rules','',(#8));
#911=PRODUCT_DEFINITION_FORMATION('','',#910);
#912=NO_SPLICE_AREA_LLAI_SPECIFICATION('','',#911,#9);
#913=PRODUCT_DEFINITION_RELATIONSHIP('','','',#902,#912);
#920=STRATEGY_POINT('start here','',#11,#9);
";
    let read = layup(&(panel() + areas));
    let [area, point] = read.areas.as_slice() else { panic!("{:?}", read.areas) };
    assert_eq!((area.kind.as_str(), area.record.as_str(), area.extent), ("no_splice_area", "NO_SPLICE_AREA", Some(AreaExtent::Area)));
    assert_eq!((area.name.as_str(), area.table, area.layer, area.ply), ("No splice at the hole", Some(20), Some(2), Some(204)));
    let place = &area.places[0];
    assert_eq!((place.name.as_str(), place.description.as_str(), place.point), ("hole", "round the hole", Some([7.0, 8.0, 9.0])));
    assert_eq!(place.geometry, ["CARTESIAN_POINT"]);
    assert_eq!((area.documents[0].number.as_str(), area.documents[0].name.as_str(), area.documents.len()), ("DOC-7", "Splice rules", 1));
    assert_eq!(area.findings, []);
    assert_eq!((point.kind.as_str(), point.name.as_str(), point.extent), ("strategy_point", "start here", Some(AreaExtent::Point)));
    assert_eq!((point.table, point.ply), (Some(20), None));
    assert_eq!(point.findings, [LayupFinding { kind: Kind::NoPlace, detail: "no place given".into() }]);
    // The plies stay as they are: an area is no row.
    assert_eq!((read.tables[0].plies.len(), read.tables[0].findings.len()), (4, 0));
}

/// An area the file ties to several plies or tables is given with the first, and the others are
/// named. What a relationship says goes before a shape the area shares.
#[test]
fn an_area_of_several_plies_says_so() {
    let area = |ties: &str| layup(&(panel() + "#900=NO_SPLICE_AREA('no splice','',#11,#9);\n" + ties)).areas[0].clone();
    let tie = |id: u64, to: u64| format!("#{id}=PRODUCT_DEFINITION_RELATIONSHIP('','','',#900,#{to});\n");
    let found = |area: &LayupArea, kind: Kind| area.findings.iter().find(|f| f.kind == kind).map(|f| f.detail.clone());
    let one = area(&(tie(901, 204) + &tie(902, 204)));
    assert_eq!((one.ply, found(&one, Kind::Ambiguous)), (Some(204), None));
    let two = area(&(tie(901, 204) + &tie(902, 304)));
    let said = "the file ties it to 2 plies: the first is given here, not \"Ply 3\" (#304)";
    assert_eq!((two.ply, two.layer, found(&two, Kind::Ambiguous).as_deref()), (Some(204), Some(2), Some(said)));
    // The shape of ply 3, and a relationship with ply 2 or with the table.
    let shape = "#910=PRODUCT_DEFINITION_SHAPE('','',#304);\n#911=SHAPE_DEFINITION_REPRESENTATION(#910,#912);\n\
                 #912=SHAPE_REPRESENTATION('',(#32),#6);\n#913=PRODUCT_DEFINITION_SHAPE('','',#900);\n#914=SHAPE_DEFINITION_REPRESENTATION(#913,#912);\n";
    assert_eq!(area(shape).ply, Some(304));
    let both = area(&(tie(901, 204) + shape));
    assert_eq!((both.ply, found(&both, Kind::Ambiguous)), (Some(204), None));
    let of_table = area(&(tie(901, 20) + shape));
    assert_eq!((of_table.table, of_table.ply), (Some(20), None));
}

/// A place whose one point the file gives twice, as the aspect's shape and as an item of it, is
/// still that point. A document given twice is one.
#[test]
fn what_an_area_names_twice_is_one() {
    let twice = "\
#900=NO_SPLICE_AREA('no splice','',#11,#9);
#901=PRODUCT_DEFINITION_SHAPE('','',#900);
#902=SHAPE_ASPECT('hole','',#901,.F.);
#903=PRODUCT_DEFINITION_SHAPE('','',#902);
#904=SHAPE_DEFINITION_REPRESENTATION(#903,#905);
#905=SHAPE_REPRESENTATION('',(#32),#6);
#906=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#902,#905,#32);
#910=DOCUMENT('DOC-7','Splice rules','',$);
#911=DOCUMENT('DOC-8','More rules','',$);
#912=APPLIED_DOCUMENT_REFERENCE(#910,'',(#900));
#913=APPLIED_DOCUMENT_REFERENCE(#911,'',(#900));
#914=APPLIED_DOCUMENT_REFERENCE(#910,'',(#900));
";
    let area = layup(&(panel() + twice)).areas[0].clone();
    assert_eq!((area.places[0].point, area.places[0].geometry.len()), (Some([1.0, 2.0, 3.0]), 1));
    assert_eq!(area.documents.iter().map(|d| d.number.as_str()).collect::<Vec<_>>(), ["DOC-7", "DOC-8"]);
}

/// The properties whose values the list has are known, so that an import calls no other one read:
/// not a second length of a ply that states its thickness, and none of a table that is not read.
#[test]
fn the_properties_in_the_list_are_known() {
    let of = |file: &str| {
        let mut read: Vec<u64> = properties_read(&p21::parse(&text(file)).unwrap()).into_iter().collect();
        read.sort_unstable();
        read
    };
    let whole = [35, 107, 111, 207, 211, 307, 311, 407, 411];
    assert_eq!(of(&panel()), whole);
    let width = "#120=PROPERTY_DEFINITION('roll width','',#104);\n#121=PROPERTY_DEFINITION_REPRESENTATION(#120,#122);\n\
                 #122=REPRESENTATION('',(#123),#6);\n#123=MEASURE_REPRESENTATION_ITEM('',LENGTH_MEASURE(300.),#1);\n";
    assert_eq!(of(&(panel() + width)), whole);
    let counted = panel() + &stated(900, 12, "number of plies", "4") + &stated(910, 12, "number of holes", "4");
    assert_eq!(of(&counted), [&whole[..], &[900]].concat());
    // On the shape of the ply rather than on the ply itself.
    let on_shape = with(&panel(), "#107=PROPERTY_DEFINITION('thickness','',#104)", "#107=PROPERTY_DEFINITION('thickness','',#125)")
        + "#125=PRODUCT_DEFINITION_SHAPE('','',#104);\n";
    assert_eq!(of(&on_shape), whole);
    assert_eq!(of(&with(&panel(), "=PLY_LAMINATE_TABLE(", "=PERCENTAGE_LAMINATE_TABLE(")), Vec::<u64>::new());
}

/// A rule the file calls its own is "user defined", in its words. A record this reader does not
/// know is shown by its name and never as one of those. One tied to nothing says so.
#[test]
fn unknown_areas_keep_their_record() {
    let area = |entity: &str| {
        let read = layup(&(panel() + "#900=PRODUCT('X','','',(#8));\n#901=PRODUCT_DEFINITION_FORMATION('','',#900);\n" + entity));
        read.areas[0].clone()
    };
    let own = area("#902=USER_DEFINED_LLAI('','keep dry',#11,#9);\n");
    assert_eq!((own.kind.as_str(), own.user_type.as_str(), own.extent), ("user_defined", "keep dry", None));
    let unknown = area("#902=( AREA_BASED_LLAI() LIMITED_LENGTH_AREA_INDICATOR() PEEL_PLY_AREA() PRODUCT_DEFINITION('','x',#11,#9) );\n");
    assert_eq!((unknown.kind.as_str(), unknown.record.as_str(), unknown.extent), ("other", "PEEL_PLY_AREA", Some(AreaExtent::Area)));
    assert_eq!(unknown.user_type, "");
    let read =
        layups(&(panel() + "#900=PRODUCT('X','','',(#8));\n#901=PRODUCT_DEFINITION_FORMATION('','',#900);\n#902=CORE_SAMPLE('','',#901,#9);\n"));
    let loose = read.parts.iter().flat_map(|p| &p.areas).next().unwrap();
    assert_eq!(kinds(&loose.findings), [Kind::NotTied, Kind::NoPlace]);
}

/// Layers of no table are not lost without a word, and a table that no part is made from is listed
/// on its own.
#[test]
fn what_belongs_to_nothing_is_said() {
    let alone = with(&with(&panel(), "#20=PLY_LAMINATE_TABLE('ply table','',#11,#9);\n", ""), "'',#20,#100,$)", "'',#12,#100,$)");
    let read = layups(&alone);
    assert_eq!((read.parts.len(), read.not_read), (0, vec!["4 layers are in no table: \"L1\" (#100) and 3 more".to_string()]));
    let table = layup("#20=PLY_LAMINATE_TABLE('ply table','',#11,#9);\n");
    assert_eq!((table.part, table.tables.len(), kinds(&table.findings)), (None, 1, vec![Kind::NotTied]));
}

/// A file without a layup has nothing to say, and is told by its text.
#[test]
fn a_file_without_a_layup_has_none() {
    let plain = "#10=PRODUCT('P-1','Panel','',());\n#11=PRODUCT_DEFINITION_FORMATION('','',#10);\n#12=PRODUCT_DEFINITION('','',#11,$);\n";
    assert!(layups(plain).is_empty());
    assert!(!mentioned(&text(plain)));
    assert!(mentioned(&text(&panel())));
    assert!(mentioned(&text("#1=STRATEGY_POINT('','',#2,#3);\n")));
}

/// A value too large for a number, a ply below zero and a unit that is no unit are not read. A
/// `NAN` is no Part 21 number, so such a file is refused as a whole.
#[test]
fn values_that_are_no_numbers_are_not_read() {
    for (from, to) in [
        ("#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.125)", "#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(1.E999)"),
        ("#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.125)", "#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(-1.)"),
        ("#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE(0.125)", "#109=MEASURE_REPRESENTATION_ITEM('thickness',LENGTH_MEASURE($)"),
        ("PLANE_ANGLE_MEASURE(0.0),#2)", "PLANE_ANGLE_MEASURE(1.E999),#2)"),
    ] {
        let ply = table(&with(&panel(), from, to)).plies[0].clone();
        assert_eq!(kinds(&ply.findings), [Kind::NotRead], "{to}");
        assert!(ply.thickness.is_none() || ply.angle.is_none(), "{to}");
    }
    assert!(p21::parse(&text(&with(&panel(), "PLANE_ANGLE_MEASURE(0.0),#2)", "PLANE_ANGLE_MEASURE(NAN),#2)"))).is_err());
    // A frame whose axes are no directions.
    let flat = table(&with(&panel(), "DIRECTION('',(0.,2.,0.))", "DIRECTION('',(0.,0.,0.))"));
    assert!(flat.plies.iter().all(|p| kinds(&p.findings) == [Kind::AngleWithoutReference]));
}

/// Every reference of the panel in turn left dangling, and every entity in turn left out: whatever
/// is missing, the reader comes back with an answer.
#[test]
fn any_missing_entity_is_survived() {
    let areas = "#900=NO_SPLICE_AREA('','',#11,#9);\n#901=PRODUCT_DEFINITION_SHAPE('','',#900);\n#902=SHAPE_ASPECT('','',#901,.F.);\n";
    let whole = panel() + areas + &stated(910, 12, "number of plies", "4");
    let lines: Vec<&str> = whole.lines().collect();
    for (i, line) in lines.iter().enumerate() {
        let without: String = lines.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, l)| format!("{l}\n")).collect();
        let read = layups(&without);
        assert!(read.parts.iter().map(|p| p.tables.len()).sum::<usize>() <= 1);
        let id = line.split('=').next().unwrap();
        for (at, _) in whole.match_indices(id).filter(|(at, _)| !whole[at + id.len()..].starts_with(|c: char| c.is_ascii_digit() || c == '=')) {
            layups(&format!("{}#99999{}", &whole[..at], &whole[at + id.len()..]));
        }
    }
}

/// A table of very many layers that all hold one ply ends at the limit and says so. It is not
/// counted as broken, and no sum is given.
#[test]
fn very_many_rows_end_at_the_limit() {
    let n = MAX_ROWS + 5;
    let mut many = PART.to_string() + &ply(1, 0.125, 0.0);
    let mut before = 20;
    for i in 0..n {
        let id = 1000 + 3 * i;
        many += &format!(
            "#{id}=PLY_LAMINATE_SEQUENCE_DEFINITION('','',#11,#9);\n#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{before},#{id},$);\n\
             #{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{id},#104,$);\n",
            id + 1,
            id + 2
        );
        before = id;
    }
    let table = table(&many);
    assert_eq!((table.plies.len(), kinds(&table.findings), table.thickness()), (MAX_ROWS, vec![Kind::TooMany], None));
}

/// Many tables that share one long chain would take the product of both to follow: each layer
/// counts, with a ply or without, and the tables that are cut short say so.
#[test]
fn many_tables_on_one_chain_do_not_run_on() {
    let (tables, layers) = (1500_u64, 1500_u64);
    assert!(tables * layers > MAX_ROWS as u64);
    let mut many = PART.to_string();
    for i in 0..layers {
        let id = 1000 + 2 * i;
        many += &format!("#{id}=PLY_LAMINATE_SEQUENCE_DEFINITION('','',#11,#9);\n");
        if i + 1 < layers {
            many += &format!("#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{id},#{},$);\n", id + 1, id + 2);
        }
    }
    for i in 0..tables {
        let id = 100_000 + 2 * i;
        many += &format!("#{id}=PLY_LAMINATE_TABLE('','',#11,#9);\n#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#{id},#1000,$);\n", id + 1);
    }
    let read = layups(&many);
    let tables_read: Vec<&LayupTable> = read.parts.iter().flat_map(|p| &p.tables).collect();
    assert_eq!(tables_read.len(), tables as usize + 1);
    let whole = MAX_ROWS / layers as usize;
    let cut = tables_read.iter().filter(|t| kinds(&t.findings).contains(&Kind::TooMany)).count();
    // The part's own table (#20) has no layer here.
    assert_eq!(cut, tables as usize - whole);
}

/// Many plies that share one long list of values would take the product of both to read: the work
/// is capped, and that some of it is missing is said.
#[test]
fn many_plies_on_one_list_do_not_run_on() {
    let n = 1500_u64;
    assert!(n * n > MAX_WORK as u64);
    let items: Vec<String> = (0..n).map(|_| "#32".to_string()).collect();
    let mut many = panel() + &format!("#900=REPRESENTATION('',({}),#6);\n", items.join(","));
    for i in 0..n {
        let id = 10_000 + 4 * i;
        many += &format!(
            "#{id}=PRODUCT_DEFINITION('','',#103,#9);\n#{}=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#100,#{id},$);\n\
             #{}=PROPERTY_DEFINITION('','',#{id});\n#{}=PROPERTY_DEFINITION_REPRESENTATION(#{},#900);\n",
            id + 1,
            id + 2,
            id + 3,
            id + 2
        );
    }
    let read = layups(&many);
    // The first layer has them all, and the chain ends there.
    let table = &read.parts[0].tables[0];
    assert_eq!((table.plies.len(), kinds(&table.findings)), (n as usize + 1, vec![Kind::TooMany]));
    assert!(read.not_read.iter().any(|n| n.contains("more often than is followed")), "{:?}", read.not_read);
    // What was not looked at is not called missing.
    assert!(kinds(&table.plies[n as usize].findings).contains(&Kind::TooMany));
    assert!(!kinds(&table.plies[n as usize].findings).contains(&Kind::NoAngle));
}

/// What a place names counts against that limit before it is looked at. What no longer fits is left
/// out and said, and a point that is left over is not given as the whole place.
#[test]
fn a_place_ends_at_the_work_limit() {
    let entities = "\
#910=NO_SPLICE_AREA('no splice','',#11,#9);
#911=PRODUCT_DEFINITION_SHAPE('','',#910);
#912=SHAPE_ASPECT('hole','',#911,.F.);
#913=PRODUCT_DEFINITION_SHAPE('','',#912);
#914=SHAPE_DEFINITION_REPRESENTATION(#913,#915);
#915=SHAPE_REPRESENTATION('',(#32),#6);
#916=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#912,#915,(#921,#922,#923));
#917=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#912,#915,(#924,#925));
#921=KIND_1('');
#922=KIND_2('');
#923=KIND_3('');
#924=KIND_4('');
#925=KIND_5('');
";
    let ex = p21::parse(&text(&(panel() + entities))).unwrap();
    let found = Found::scan(&ex);
    let index = Index::new(&ex, &found);
    // The area as read when `left` more references may be followed, and how many it took.
    let area = |left: usize| {
        let mut book = Book::new(&ex, &found, &index);
        book.work = MAX_WORK - left;
        let (_, area) = book.area(910);
        (area, book.work + left - MAX_WORK)
    };
    let (whole, needed) = area(MAX_WORK);
    assert_eq!(whole.places[0].geometry, ["CARTESIAN_POINT", "KIND_1", "KIND_2", "KIND_3", "KIND_4", "KIND_5"]);
    let mut lengths = Vec::new();
    for left in 0..=needed {
        let area = area(left).0;
        let geometry = area.places.first().map_or(0, |p| p.geometry.len());
        assert!(geometry <= left, "{left}: {geometry}");
        assert_eq!(kinds(&area.findings).contains(&Kind::TooMany), left < needed, "{left}: {:?}", area.findings);
        assert_eq!(area.places.first().and_then(|p| p.point), None, "{left}");
        lengths.push(geometry);
    }
    lengths.dedup();
    // The point alone, then each list as a whole or not at all.
    assert_eq!(lengths, [0, 1, 4, 6]);
}

/// What one ply, material, part or place lists is capped too, as every row that names it repeats
/// it: angles to very many directions, documents, counts and kinds of geometry.
#[test]
fn long_lists_are_cut() {
    let n = 3000_u64;
    let list = |of: &str| (0..n).map(|_| of.to_string()).collect::<Vec<_>>().join(",");
    let mut many = with(&panel(), "PLY_ANGLE_REPRESENTATION('',(#113),#6)", &format!("PLY_ANGLE_REPRESENTATION('',({}),#6)", list("#113")));
    let (mut counts, mut kinds_of_geometry) = (Vec::new(), Vec::new());
    for i in 0..n {
        let id = 10_000 + 5 * i;
        many += &format!(
            "#{id}=PLY_ORIENTATION_ANGLE('','',#30,#112);\n#{}=DOCUMENT('S-{i}','','',#9);\n\
             #{}=APPLIED_DOCUMENT_REFERENCE(#{},'',(#42));\n#{}=INTEGER_REPRESENTATION_ITEM('number of plies',{i});\n\
             #{}=KIND_{i}('');\n",
            id + 1,
            id + 2,
            id + 1,
            id + 3,
            id + 4
        );
        counts.push(format!("#{}", id + 3));
        kinds_of_geometry.push(format!("#{}", id + 4));
    }
    many += &format!(
        "#900=PROPERTY_DEFINITION('composite validation property','',#12);\n#901=PROPERTY_DEFINITION_REPRESENTATION(#900,#902);\n\
         #902=REPRESENTATION('',({}),#6);\n#910=NO_SPLICE_AREA('','',#11,#9);\n#911=PRODUCT_DEFINITION_SHAPE('','',#910);\n\
         #912=SHAPE_ASPECT('','',#911,.F.);\n#913=GEOMETRIC_ITEM_SPECIFIC_USAGE('','',#912,#902,({}));\n",
        counts.join(","),
        kinds_of_geometry.join(",")
    );
    let layup = layup(&many);
    assert_eq!(layup.counts.len(), MAX_COUNTS);
    assert_eq!(layup.areas[0].places[0].geometry.len(), areas::MAX_GEOMETRY);
    let ply = &layup.tables[0].plies[0];
    assert_eq!((ply.angle, ply.reference.as_ref().map(|r| r.id)), (Some(0.0), Some(30)));
    assert_eq!(ply.material.as_ref().unwrap().specifications.len(), plies::MAX_SPECIFICATIONS);
}

/// An area on a ply in a zone's table and in the part's is on the part's row; of a ply that the
/// part's table has twice, no row is given.
#[test]
fn an_area_finds_the_one_row_of_its_ply() {
    let area = "#900=NO_SPLICE_AREA('','',#11,#9);\n#901=PRODUCT_DEFINITION_RELATIONSHIP('','','',#900,#204);\n";
    let tied = |entities: String| {
        let area = layup(&(entities + area)).areas[0].clone();
        (area.table, area.layer, area.ply)
    };
    assert_eq!(tied(panel()), (Some(20), Some(2), Some(204)));
    let zone = "#50=THICKNESS_LAMINATE_TABLE('zone','Z',#11,#9);\n#51=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','Z',#50,#204,$);\n";
    assert_eq!(tied(panel() + zone), (Some(20), Some(2), Some(204)));
    assert_eq!(tied(panel() + "#52=NEXT_ASSEMBLY_USAGE_OCCURRENCE('','','',#300,#204,$);\n"), (None, None, Some(204)));
}
