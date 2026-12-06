//! IFC's exchange data and writer, using SolidCore's ISO 10303-21 parser.
//!
//! Schema-agnostic: entities are kept as a name plus a list of loosely typed
//! attribute values. The IFC-specific meaning lives in `export` and `import`.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use solidcraft_kernel::services::p21;

use crate::watch::{Unwatched, Watch, stopped};

/// One attribute value of a STEP entity instance.
#[derive(Debug, Clone, PartialEq)]
pub enum StepValue {
    /// `$` — unset.
    Null,
    /// `*` — derived in a subtype.
    Derived,
    Integer(i64),
    Real(f64),
    /// Decoded string (without the surrounding quotes).
    Str(String),
    /// `.ENUMVALUE.` (without the dots); booleans arrive as `T`/`F`.
    Enum(String),
    /// Binary data, without its double quotes.
    Binary(String),
    /// `#id` reference.
    Ref(u64),
    List(Vec<StepValue>),
    /// Typed value, e.g. `IFCLABEL('x')`.
    Typed(String, Box<StepValue>),
}

impl StepValue {
    pub fn as_ref_id(&self) -> Option<u64> {
        match self {
            StepValue::Ref(id) => Some(*id),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            StepValue::Str(s) => Some(s),
            StepValue::Typed(_, inner) => inner.as_str(),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            StepValue::Real(r) => Some(*r),
            StepValue::Integer(i) => Some(*i as f64),
            StepValue::Typed(_, inner) => inner.as_f64(),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[StepValue]> {
        match self {
            StepValue::List(l) => Some(l),
            _ => None,
        }
    }

    pub fn as_enum(&self) -> Option<&str> {
        match self {
            StepValue::Enum(e) => Some(e),
            _ => None,
        }
    }
}

/// One `#id = NAME(...);` instance.
#[derive(Debug, Clone, PartialEq)]
pub struct StepEntity {
    pub id: u64,
    /// Upper-case entity name, e.g. `IFCWALL`.
    pub name: String,
    pub attrs: Vec<StepValue>,
}

impl StepEntity {
    pub fn attr(&self, i: usize) -> &StepValue {
        self.attrs.get(i).unwrap_or(&StepValue::Null)
    }
}

/// A parsed STEP file: header fields we care about plus the data section.
#[derive(Debug, Clone, Default)]
pub struct StepFile {
    pub schema: String,
    pub description: String,
    pub name: String,
    pub entities: BTreeMap<u64, StepEntity>,
}

impl StepFile {
    pub fn get(&self, id: u64) -> Option<&StepEntity> {
        self.entities.get(&id)
    }

    pub fn deref<'a>(&'a self, v: &StepValue) -> Option<&'a StepEntity> {
        self.entities.get(&v.as_ref_id()?)
    }

    /// All instances of one entity type (upper-case name).
    pub fn of_type<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a StepEntity> {
        self.entities.values().filter(move |e| e.name == name)
    }
}

// ---------------------------------------------------------------------------
// Tokenizer / parser
// ---------------------------------------------------------------------------

pub fn parse(input: &str) -> Result<StepFile, String> {
    parse_watched(input, &Unwatched)
}

/// [`parse`], told to its `watch` as it goes and stopped when the watch asks.
pub fn parse_watched(input: &str, watch: &dyn Watch) -> Result<StepFile, String> {
    struct Progress<'a>(&'a dyn Watch);
    impl p21::Progress for Progress<'_> {
        fn cancelled(&self) -> bool {
            self.0.cancelled()
        }
        fn progress(&self, _: &'static str, done: usize, total: usize) {
            self.0.progress("parsing", done, total);
        }
    }
    stopped(watch)?;
    watch.progress("parsing", 0, input.len());
    let parsed = p21::parse_compact_with(input, Some(&Progress(watch))).map_err(|error| match error {
        p21::Error::Cancelled => crate::watch::CANCELLED.to_string(),
        other => other.to_string(),
    })?;
    stopped(watch)?;
    if let Some(id) = parsed.duplicates.first() {
        return Err(format!("IFC contains a duplicate STEP entity #{id}"));
    }
    let mut file = StepFile {
        schema: parsed.schemas.first().cloned().unwrap_or_default(),
        description: parsed.description,
        name: parsed.header.file_name,
        entities: BTreeMap::new(),
    };
    for (at, (id, mut entity)) in parsed.entities.into_iter().enumerate() {
        if at.is_multiple_of(1024) {
            stopped(watch)?;
        }
        if entity.records.len() != 1 {
            return Err(format!("IFC complex STEP entity #{id} is not supported"));
        }
        let record = entity.records.pop().ok_or_else(|| format!("IFC entity #{id} has no record"))?;
        let attrs = record.params.into_iter().map(value_from_record).collect::<Result<_, _>>()?;
        file.entities.insert(id, StepEntity { id, name: record.name, attrs });
    }
    stopped(watch)?;
    Ok(file)
}

fn value_from_record(value: p21::Param) -> Result<StepValue, String> {
    Ok(match value {
        p21::Param::Null => StepValue::Null,
        p21::Param::Derived => StepValue::Derived,
        p21::Param::Int(value) => StepValue::Integer(value),
        p21::Param::Real(value) if value.is_finite() => StepValue::Real(value),
        p21::Param::Real(_) => StepValue::Null,
        p21::Param::Str(value) => StepValue::Str(value),
        p21::Param::Enum(value) => StepValue::Enum(value),
        p21::Param::Binary(value) => StepValue::Binary(value),
        p21::Param::Ref(value) => StepValue::Ref(value),
        p21::Param::List(values) => StepValue::List(values.into_iter().map(value_from_record).collect::<Result<_, _>>()?),
        p21::Param::Typed(name, mut values) => {
            if values.len() != 1 {
                return Err(format!("IFC typed value {name} requires exactly one parameter"));
            }
            let value = values.pop().ok_or_else(|| format!("IFC typed value {name} has no parameter"))?;
            StepValue::Typed(name, Box::new(value_from_record(value)?))
        }
    })
}

// ---------------------------------------------------------------------------
// Writer
// ---------------------------------------------------------------------------

/// Incremental STEP writer: allocate ids, add entities, render the file.
pub struct StepWriter {
    next_id: u64,
    lines: Vec<String>,
    version: crate::schema::IfcVersion,
    file_name: String,
    author: String,
    organization: String,
}

impl StepWriter {
    pub fn new(version: crate::schema::IfcVersion, file_name: &str) -> Self {
        StepWriter { next_id: 1, lines: Vec::new(), version, file_name: file_name.to_string(), author: String::new(), organization: String::new() }
    }

    pub fn set_author(&mut self, author: &str, organization: &str) {
        self.author = author.to_string();
        self.organization = organization.to_string();
    }

    /// Add one entity; returns its `#id`.
    pub fn add(&mut self, name: &str, attrs: &[StepValue]) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let mut line = format!("#{id}= {name}(");
        for (i, a) in attrs.iter().enumerate() {
            if i > 0 {
                line.push(',');
            }
            write_value(&mut line, a);
        }
        line.push_str(");");
        self.lines.push(line);
        id
    }

    /// The id the next `add` will allocate.
    pub fn peek_next_id(&self) -> u64 {
        self.next_id
    }

    pub fn finish(self) -> String {
        let mut out = String::new();
        out.push_str("ISO-10303-21;\nHEADER;\n");
        let _ = writeln!(
            out,
            "FILE_DESCRIPTION(('ViewDefinition [{}]'),'2;1');",
            match self.version {
                crate::schema::IfcVersion::Ifc2x3 => "CoordinationView_V2.0",
                _ => "ReferenceView_V1.2",
            }
        );
        let _ = writeln!(
            out,
            "FILE_NAME('{}','',('{}'),('{}'),'SolidCraft {}','SolidCraft','');",
            escape(&self.file_name),
            escape(&self.author),
            escape(&self.organization),
            env!("CARGO_PKG_VERSION"),
        );
        let _ = writeln!(out, "FILE_SCHEMA(('{}'));", self.version.schema_name());
        out.push_str("ENDSEC;\nDATA;\n");
        for line in &self.lines {
            out.push_str(line);
            out.push('\n');
        }
        out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        out
    }
}

fn write_value(out: &mut String, v: &StepValue) {
    match v {
        StepValue::Null => out.push('$'),
        StepValue::Derived => out.push('*'),
        StepValue::Integer(i) => {
            let _ = write!(out, "{i}");
        }
        StepValue::Real(r) => {
            let _ = write!(out, "{}", fmt_real(*r));
        }
        StepValue::Str(s) => {
            out.push('\'');
            out.push_str(&escape(s));
            out.push('\'');
        }
        StepValue::Enum(e) => {
            let _ = write!(out, ".{e}.");
        }
        StepValue::Binary(value) => {
            let _ = write!(out, "\"{value}\"");
        }
        StepValue::Ref(id) => {
            let _ = write!(out, "#{id}");
        }
        StepValue::List(items) => {
            out.push('(');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, item);
            }
            out.push(')');
        }
        StepValue::Typed(name, inner) => {
            out.push_str(name);
            out.push('(');
            write_value(out, inner);
            out.push(')');
        }
    }
}

/// STEP reals always carry a decimal point.
fn fmt_real(r: f64) -> String {
    if r.fract() == 0.0 && r.abs() < 1e15 {
        format!("{r:.0}.")
    } else {
        let s = format!("{r}");
        if s.contains('.') || s.contains('e') || s.contains('E') { s } else { format!("{s}.") }
    }
}

/// Encode a string for a STEP file: quotes and backslashes doubled, and
/// everything outside printable ASCII as `\X2\…\X0\` UTF-16 code units.
fn escape(s: &str) -> String {
    let mut out = String::new();
    let mut wide: Vec<u16> = Vec::new();
    fn flush(out: &mut String, wide: &mut Vec<u16>) {
        if !wide.is_empty() {
            out.push_str("\\X2\\");
            for unit in wide.drain(..) {
                let _ = write!(out, "{unit:04X}");
            }
            out.push_str("\\X0\\");
        }
    }
    for ch in s.chars() {
        if ch.is_ascii() && !ch.is_ascii_control() {
            flush(&mut out, &mut wide);
            match ch {
                '\'' => out.push_str("''"),
                '\\' => out.push_str("\\\\"),
                other => out.push(other),
            }
        } else {
            wide.extend_from_slice(ch.encode_utf16(&mut [0u16; 2]));
        }
    }
    flush(&mut out, &mut wide);
    out
}

fn write_attrs(out: &mut String, attrs: &[StepValue]) {
    for (i, a) in attrs.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        write_value(out, a);
    }
}

/// One entity as its line in a STEP file, under its own id.
pub fn entity_line(entity: &StepEntity) -> String {
    let mut line = format!("#{}= {}(", entity.id, entity.name);
    write_attrs(&mut line, &entity.attrs);
    line.push_str(");");
    line
}

/// One complex entity instance as its line in a STEP file: its partial records in the order
/// given, which ISO 10303-21 wants alphabetical.
pub(crate) fn complex_line(id: u64, records: &[(&str, &[StepValue])]) -> String {
    let mut line = format!("#{id}=(");
    for (name, attrs) in records {
        line.push_str(name);
        line.push('(');
        write_attrs(&mut line, attrs);
        line.push(')');
    }
    line.push_str(");");
    line
}

/// A whole STEP file from ready entity lines.
pub fn file_text(schema: &str, file_name: &str, lines: &[String]) -> String {
    let mut out = String::from("ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\n");
    let _ = writeln!(out, "FILE_NAME('{}','',(''),(''),'','','');", escape(file_name));
    let _ = writeln!(out, "FILE_SCHEMA(('{}'));\nENDSEC;\nDATA;", escape(schema));
    for line in lines {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
    out
}

// Convenience constructors used by the exporter.
pub fn s(v: &str) -> StepValue {
    StepValue::Str(v.to_string())
}
pub fn r(v: f64) -> StepValue {
    StepValue::Real(v)
}
pub fn i(v: i64) -> StepValue {
    StepValue::Integer(v)
}
pub fn e(v: &str) -> StepValue {
    StepValue::Enum(v.to_string())
}
pub fn rf(id: u64) -> StepValue {
    StepValue::Ref(id)
}
pub fn list(items: Vec<StepValue>) -> StepValue {
    StepValue::List(items)
}
pub fn typed(name: &str, inner: StepValue) -> StepValue {
    StepValue::Typed(name.to_string(), Box::new(inner))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::IfcVersion;

    #[test]
    fn writer_output_parses_back() {
        let mut w = StepWriter::new(IfcVersion::Ifc4, "test.ifc");
        let p = w.add("IFCCARTESIANPOINT", &[list(vec![r(0.0), r(1.5), r(-2.0)])]);
        w.add("IFCWALL", &[s("0123456789ABCDEFGHIJKL"), StepValue::Null, s("Wall with 'quote'"), rf(p), e("ELEMENT")]);
        let text = w.finish();
        let f = parse(&text).unwrap();
        assert_eq!(f.schema, "IFC4");
        let wall = f.of_type("IFCWALL").next().unwrap();
        assert_eq!(wall.attr(2).as_str(), Some("Wall with 'quote'"));
        let pt = f.deref(wall.attr(3)).unwrap();
        assert_eq!(pt.name, "IFCCARTESIANPOINT");
        assert_eq!(pt.attr(0).as_list().unwrap()[1].as_f64(), Some(1.5));
        assert_eq!(wall.attr(4).as_enum(), Some("ELEMENT"));
    }

    #[test]
    fn parser_handles_typed_values_comments_and_nulls() {
        let text = "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('n','t',('a'),('o'),'p','s','');\nFILE_SCHEMA(('IFC2X3'));\nENDSEC;\nDATA;\n/* comment */\n#1= IFCPROPERTYSINGLEVALUE('Load',$,IFCREAL(1.2E1),*);\nENDSEC;\nEND-ISO-10303-21;\n";
        let f = parse(text).unwrap();
        assert_eq!(f.schema, "IFC2X3");
        let p = f.get(1).unwrap();
        assert_eq!(p.attr(0).as_str(), Some("Load"));
        assert_eq!(p.attr(1), &StepValue::Null);
        assert_eq!(p.attr(2).as_f64(), Some(12.0));
        assert_eq!(p.attr(3), &StepValue::Derived);
    }

    #[test]
    fn parser_refuses_excessively_nested_values() {
        let nested = format!("{}${}", "(".repeat(130), ")".repeat(130));
        let text = format!("ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1= IFCWALL({nested});\nENDSEC;\nEND-ISO-10303-21;\n");
        let error = parse(&text).expect_err("deeply nested values must be refused");
        assert!(error.contains("nested too deeply"), "{error}");
    }

    #[test]
    fn duplicate_entities_are_rejected_instead_of_overwriting_geometry() {
        let text = file_text("IFC4", "duplicate.ifc", &["#1=IFCCARTESIANPOINT((0.,0.,0.));".into(), "#1=IFCCARTESIANPOINT((5.,0.,0.));".into()]);
        assert!(parse(&text).unwrap_err().contains("duplicate STEP entity #1"));
    }

    #[test]
    fn strings_keep_non_ascii_characters() {
        let text = "ISO-10303-21;\nHEADER;\nFILE_SCHEMA(('IFC4'));\nENDSEC;\nDATA;\n#1= IFCWALL('g',$,'Stěna č. 1 – ''jih''');\nENDSEC;\nEND-ISO-10303-21;\n";
        let f = parse(text).unwrap();
        assert_eq!(f.get(1).unwrap().attr(2).as_str(), Some("Stěna č. 1 – 'jih'"));
    }

    #[test]
    fn reals_always_carry_a_decimal_point() {
        assert_eq!(fmt_real(5.0), "5.");
        assert_eq!(fmt_real(-0.25), "-0.25");
        assert_eq!(fmt_real(1e20), "100000000000000000000.");
    }
}
