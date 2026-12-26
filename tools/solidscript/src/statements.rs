//! Statement syntax is contextual. A label like 'frame' can be a component,
//! and 'joint' can still qualify a call on the right side of an assignment.
use super::{Error, ExprId, ExprKind, Item, Kind, Parser, ViewPlacement, at};
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Part,
    Assembly,
    Sketch,
    Drawing,
    Sheet,
    Config,
    Pose,
    Pattern,
}

impl Parser<'_> {
    fn next_is(&self, text: &str) -> bool {
        self.tokens.get(self.pos + 1).is_some_and(|t| t.text == text)
    }

    pub(super) fn reference(&mut self) -> Result<ExprId, Error> {
        let value = self.expression()?;
        self.check_reference(value)?;
        Ok(value)
    }

    fn check_reference(&self, value: ExprId) -> Result<(), Error> {
        let start = self.expressions.get(value).map_or(self.end, |e| e.span.start);
        let mut current = value;
        loop {
            match self.expressions.get(current).map(|e| &e.kind) {
                Some(ExprKind::Name) => return Ok(()),
                Some(ExprKind::Member { base, .. } | ExprKind::Index { base, .. }) => current = *base,
                _ => return Err(at(self.source, start, "expected a name, role or indexed reference")),
            }
        }
    }

    fn call(&mut self) -> Result<ExprId, Error> {
        let start = self.token().start;
        let value = self.expression()?;
        if !matches!(self.expressions.get(value).map(|e| &e.kind), Some(ExprKind::Call { .. })) {
            return Err(at(self.source, start, "expected a call"));
        }
        Ok(value)
    }

    fn link(&mut self, scope: Scope) -> Result<ExprId, Error> {
        match (scope, self.peek()) {
            (Scope::Assembly, "part" | "assembly" | "sketch") | (Scope::Part, "sketch") if self.next_is("(") => {}
            (Scope::Part, "part") if self.pd && self.next_is("(") => {}
            _ => return Err(self.error("expected a supported link constructor")),
        }
        let start = self.token().start;
        let id = self.call()?;
        if let Some(ExprKind::Call { args, .. }) = self.expressions.get(id).map(|e| &e.kind)
            && let Some(arg) = args.first()
            && arg.label.is_none()
            && let Some(path) = self.expressions.get(arg.value)
            && matches!(path.kind, ExprKind::String)
            && path.span.len() > 2
        {
            return Ok(id);
        }
        Err(at(self.source, start, "link requires a nonempty quoted path first"))
    }

    pub(super) fn block(&mut self, scope: Scope) -> Result<Vec<Item>, Error> {
        self.need("{", "expected '{'")?;
        self.lines();
        let mut names = HashSet::new();
        let mut items = Vec::new();
        while !self.take("}") {
            if self.peek().is_empty() {
                return Err(self.error("expected '}'"));
            }
            let legacy = self.peek() == "@";
            if legacy {
                self.legacy_id()?;
            }
            let start = self.token().start;
            let mut item = Item {
                parameter: None,
                kind: Kind::Feature,
                name: String::new(),
                name_span: None,
                span: start..start,
                rhs: start..start,
                values: Vec::new(),
                children: Vec::new(),
            };
            self.statement(scope, &mut item)?;
            item.span.end = self.end;
            if item.rhs.end <= item.rhs.start {
                item.rhs.end = self.end;
            }
            if legacy && matches!(item.kind, Kind::Param | Kind::Let | Kind::Check | Kind::Require | Kind::Override | Kind::Suppress | Kind::Standard)
            {
                return Err(at(self.source, start, "this statement cannot have an id"));
            }
            if !item.name.is_empty() && !names.insert(item.name.clone()) {
                return Err(at(self.source, start, "duplicate name"));
            }
            if !self.take(";") && !matches!(self.peek(), "\n" | "}") {
                return Err(self.error("expected statement boundary"));
            }
            self.lines();
            items.push(item);
        }
        Ok(items)
    }

    fn item_name(&mut self, item: &mut Item) -> Result<(), Error> {
        let start = self.token().start;
        item.name = self.name()?.to_owned();
        item.name_span = Some(start..self.end);
        Ok(())
    }

    fn binding(&mut self, item: &mut Item) -> Result<(), Error> {
        self.item_name(item)?;
        self.need("=", "expected '=' after name")?;
        item.rhs.start = self.token().start;
        Ok(())
    }

    fn statement(&mut self, scope: Scope, item: &mut Item) -> Result<(), Error> {
        use Scope::*;
        let word = self.peek();
        let model = matches!(scope, Part | Assembly);
        let geometry = model || scope == Sketch;
        let drawing = matches!(scope, Drawing | Sheet);
        let variant = matches!(scope, Config | Pose);
        if self.next_is("=") {
            self.binding(item)?;
            if variant {
                item.kind = Kind::Override;
            } else if geometry && self.peek() == "pattern" && !self.next_is(".") && !self.next_is("(") {
                item.kind = Kind::Pattern;
                self.advance();
                item.values.push(self.expression()?);
                self.need("at", "expected 'at' before pattern stations")?;
            } else {
                item.kind = match scope {
                    Assembly => Kind::Occurrence,
                    Sketch => Kind::Entity,
                    Drawing | Sheet => Kind::Annotation,
                    _ => Kind::Feature,
                };
            }
            item.values.push(self.expression()?);
            if item.kind == Kind::Occurrence && self.take("at") {
                item.values.push(self.expression()?);
            }
            return Ok(());
        }

        if scope == Pattern
            || (scope == Assembly
                && self.next_is("(")
                && matches!(
                    word,
                    "rigid"
                        | "revolute"
                        | "slider"
                        | "cylindrical"
                        | "pin_slot"
                        | "planar"
                        | "ball"
                        | "parallel"
                        | "perpendicular"
                        | "angle"
                        | "point_on_plane"
                        | "point_on_line"
                        | "line_on_plane"
                        | "gear"
                        | "rack_pinion"
                        | "screw"
                        | "cam"
                        | "motion_link"
                        | "contact"
                        | "rigid_group"
                ))
        {
            item.kind = if scope == Pattern { Kind::Feature } else { Kind::Relation };
            item.rhs.start = self.token().start;
            item.values.push(self.call()?);
            return Ok(());
        }

        self.advance();
        item.rhs.start = self.token().start;
        item.kind = match word {
            "param" if !variant => {
                self.item_name(item)?;
                let mut spec = super::Parameter::default();
                if self.take(":") {
                    spec.kind = Some(self.name()?.to_owned());
                }
                self.need("=", "expected '=' after parameter")?;
                item.rhs.start = self.token().start;
                item.values.push(self.expression()?);
                item.rhs.end = self.end;
                if self.take("in") {
                    let range = self.expression()?;
                    spec.range = Some(range);
                    item.values.push(range);
                }
                if self.peek().starts_with('"') {
                    let pos = self.token().start;
                    self.advance();
                    spec.label = Some(pos..self.end);
                }
                item.parameter = Some(spec);
                Kind::Param
            }
            "let" if !variant => {
                self.binding(item)?;
                item.values.push(self.expression()?);
                Kind::Let
            }
            "frame" | "datum" | "tolerance" if model && self.pd => {
                self.binding(item)?;
                item.values.push(self.call()?);
                match word {
                    "frame" => Kind::Frame,
                    "datum" => Kind::Datum,
                    _ => Kind::Tolerance,
                }
            }
            "close" | "physics" | "fit" | "arm" | "pose" if scope == Assembly && self.pd => {
                self.binding(item)?;
                item.values.push(self.expression()?);
                match word {
                    "close" => Kind::Close,
                    "physics" => Kind::Physics,
                    "fit" => Kind::Fit,
                    "arm" => Kind::Arm,
                    _ => Kind::Pose,
                }
            }
            "check" | "require" if !variant => {
                if self.labeled() {
                    self.item_name(item)?;
                    self.advance();
                    item.rhs.start = self.token().start;
                }
                item.values.push(self.expression()?);
                if word == "check" { Kind::Check } else { Kind::Require }
            }
            "sketch" if model => {
                self.item_name(item)?;
                self.need("on", "expected 'on' before the sketch support")?;
                item.rhs.start = self.token().start;
                item.values.push(self.expression()?);
                if self.pd && self.take("at") {
                    item.values.push(self.expression()?);
                }
                item.children = self.block(Sketch)?;
                Kind::Sketch
            }
            "constrain" | "keep" if scope == Sketch => {
                if word == "constrain" {
                    item.values.push(self.call()?);
                    Kind::Constraint
                } else {
                    item.values.push(self.expression()?);
                    Kind::Keep
                }
            }
            "pattern" if geometry => {
                self.binding(item)?;
                item.values.push(self.expression()?);
                item.children = self.block(Pattern)?;
                if item.children.is_empty() {
                    return Err(self.error("expected a pattern seed"));
                }
                Kind::Pattern
            }
            "use" if model => {
                self.binding(item)?;
                item.values.push(self.link(scope)?);
                Kind::Use
            }
            "joint" | "mate" | "relation" if scope == Assembly => {
                self.binding(item)?;
                item.values.push(self.call()?);
                match word {
                    "joint" => Kind::Joint,
                    "mate" => Kind::Mate,
                    _ => Kind::Relation,
                }
            }
            "ground" if scope == Assembly => {
                item.values.push(self.reference()?);
                Kind::Ground
            }
            "config" | "pose" if model && (word == "config" || scope == Assembly) => {
                self.item_name(item)?;
                item.rhs.start = self.token().start;
                item.children = self.block(if word == "pose" { Pose } else { Config })?;
                if word == "pose" { Kind::Pose } else { Kind::Config }
            }
            "suppress" if geometry || scope == Config => {
                item.values.push(self.reference()?);
                Kind::Suppress
            }
            "override" if !self.pd && (variant || geometry) => {
                item.values.push(self.reference()?);
                if geometry && self.take("{") {
                    self.lines();
                    self.need("offset", "expected offset in instance override")?;
                    self.need("=", "expected '=' before offset")?;
                    item.rhs.start = self.token().start;
                    item.values.push(self.expression()?);
                    item.rhs.end = self.end;
                    self.take(";");
                    self.lines();
                    self.need("}", "expected '}' after offset")?;
                    Kind::InstanceOverride
                } else {
                    if !variant && scope != Assembly {
                        return Err(self.error("expected an instance override block"));
                    }
                    self.need("=", "expected '=' after override target")?;
                    item.values.push(self.expression()?);
                    Kind::Override
                }
            }
            "output" if geometry => {
                item.values.push(self.expression()?);
                Kind::Output
            }
            "material" if model && self.pd => {
                self.material(item)?;
                Kind::Material
            }
            "color" if model && self.pd => {
                if !self.peek().starts_with('"') {
                    item.values.push(self.expression()?);
                }
                let color = self.peek();
                if !color
                    .strip_prefix("\"#")
                    .and_then(|s| s.strip_suffix('"'))
                    .is_some_and(|s| s.len() == 6 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                {
                    return Err(self.error("expected quoted #RRGGBB color"));
                }
                self.quoted_value(item)?;
                Kind::Color
            }
            "mass" | "com" if model && self.pd => {
                item.values.push(self.expression()?);
                if word == "mass" { Kind::Mass } else { Kind::CenterOfMass }
            }
            "bought" if model && self.pd => {
                item.rhs.start = self.end;
                Kind::Bought
            }
            "designation" if model && self.pd => {
                self.quoted_value(item)?;
                Kind::Designation
            }
            "made" | "or" if model && self.pd => {
                if word == "or" {
                    self.need("made", "expected 'made' after 'or'")?;
                }
                self.fabrication(item)?;
                if word == "or" && self.take(",") {
                    self.need("material", "expected material after ','")?;
                    self.material(item)?;
                }
                if word == "made" { Kind::Fabrication } else { Kind::Alternative }
            }
            "material" | "appearance" if model || scope == Config => {
                let first = self.expression()?;
                item.values.push(first);
                if self.take("=") {
                    self.check_reference(first)?;
                    item.values.push(self.expression()?);
                }
                if word == "material" { Kind::Material } else { Kind::Appearance }
            }
            _ if drawing => self.drawing_statement(scope, word, item)?,
            _ => return Err(at(self.source, item.span.start, "unexpected statement in this block")),
        };
        Ok(())
    }

    fn quoted_value(&mut self, item: &mut Item) -> Result<(), Error> {
        if !self.peek().starts_with('"') || self.peek().len() <= 2 {
            return Err(self.error("expected nonempty quoted string"));
        }
        item.values.push(self.string_value());
        Ok(())
    }

    fn material(&mut self, item: &mut Item) -> Result<(), Error> {
        self.quoted_value(item)?;
        if self.take("(") {
            self.need("density", "expected density")?;
            self.need(":", "expected ':' after density")?;
            item.values.push(self.expression()?);
            self.need(")", "expected ')' after density")?;
        }
        Ok(())
    }

    fn fabrication(&mut self, item: &mut Item) -> Result<(), Error> {
        self.need("by", "expected 'by' before manufacturing process")?;
        loop {
            if self.peek().starts_with('"') {
                self.quoted_value(item)?;
            } else if matches!(
                self.peek(),
                "print"
                    | "machine"
                    | "mill"
                    | "turn"
                    | "laser"
                    | "waterjet"
                    | "plasma"
                    | "cnc_router"
                    | "router"
                    | "saw"
                    | "shear"
                    | "cut"
                    | "carve"
                    | "bend"
                    | "fold"
                    | "spin"
                    | "stamp"
                    | "form"
                    | "forge"
                    | "thermoform"
                    | "mold"
                    | "injection_mold"
                    | "cast"
                    | "layup"
                    | "weld"
                    | "braze"
                    | "solder"
                    | "glue"
                    | "sew"
                    | "papercraft"
                    | "heat_treat"
                    | "drill"
                    | "thread"
                    | "grind"
                    | "engrave"
                    | "coat"
            ) {
                item.values.push(self.name_value());
            } else {
                return Err(self.error("expected manufacturing step or quoted custom step"));
            }
            if !self.take("then") {
                break;
            }
        }
        if self.take("as") {
            self.quoted_value(item)?;
        }
        Ok(())
    }

    fn drawing_statement(&mut self, scope: Scope, word: &str, item: &mut Item) -> Result<Kind, Error> {
        let kind = match word {
            "standard" if scope == Scope::Drawing => Kind::Standard,
            "sheet" if scope == Scope::Drawing => {
                if self.next_is("=") {
                    self.binding(item)?;
                    item.values.push(self.expression()?);
                    item.children = self.block(Scope::Sheet)?;
                    return Ok(Kind::Sheet);
                }
                Kind::Sheet
            }
            "view" | "section" | "detail" => {
                self.item_name(item)?;
                item.rhs.start = self.token().start;
                let placement = match word {
                    "section" => {
                        self.need("through", "expected section cut after 'through'")?;
                        None
                    }
                    "detail" => {
                        self.need("of", "expected detail target after 'of'")?;
                        None
                    }
                    _ => {
                        let mode = match self.peek() {
                            "at" => ViewPlacement::At,
                            "above" => ViewPlacement::Above,
                            "below" => ViewPlacement::Below,
                            "beside" => ViewPlacement::Beside,
                            "left_of" => ViewPlacement::LeftOf,
                            "right_of" => ViewPlacement::RightOf,
                            "from" => ViewPlacement::From,
                            _ => return Err(self.error("expected a view placement")),
                        };
                        self.advance();
                        Some(mode)
                    }
                };
                let absolute = placement == Some(ViewPlacement::At);
                item.values.push(if placement.is_some() && !absolute { self.reference()? } else { self.expression()? });
                let at = absolute || self.take("at");
                if at && !absolute {
                    item.values.push(self.expression()?);
                }
                let scale = self.take("scale");
                if scale {
                    item.values.push(self.expression()?);
                }
                return Ok(match placement {
                    Some(placement) => Kind::View { placement, at, scale },
                    None if word == "section" => Kind::Section { at, scale },
                    None => Kind::Detail { at, scale },
                });
            }
            "dimension" => {
                item.values.push(self.expression()?);
                let tolerance = self.take("tolerance");
                if tolerance {
                    item.values.push(self.expression()?);
                }
                let at = self.take("at");
                if at {
                    item.values.push(self.expression()?);
                }
                return Ok(Kind::Dimension { tolerance, at });
            }
            "note" | "bom" => {
                if word == "note" {
                    item.values.push(self.expression()?);
                }
                self.need("at", "expected 'at' before annotation position")?;
                item.values.push(self.expression()?);
                return Ok(if word == "note" { Kind::Note } else { Kind::Bom });
            }
            "annotation" => Kind::Annotation,
            _ => return Err(at(self.source, item.span.start, "unexpected drawing statement")),
        };
        item.values.push(self.expression()?);
        Ok(kind)
    }
}
