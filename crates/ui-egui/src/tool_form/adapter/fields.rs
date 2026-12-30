//! Snapshot and write through the same borrowed binding. Each arm defines both
//! the advertised type and the only conversion allowed on the way back.
use super::*;
use crate::tool_form::{Accessory as A, Content as C, Control as K, Element as E, Numeric as N};
use crate::ui_intent::{Availability, Cardinality, ChoiceOption, CommitPolicy, TextRole, ValueData as Data, ValueNode, ValueType as Ty};
use std::ops::RangeInclusive;

pub(super) fn text(s: &str) -> Text {
    Text::User(solidcraft_ui_text::tr_label(s).to_owned())
}
pub(super) fn deferred(label: &str) -> NodeKind {
    NodeKind::Deferred { key: label.to_owned(), placeholder: Some(text(label)) }
}
pub(super) fn action(label: &str) -> NodeKind {
    deferred(label)
}

pub(super) fn child(parent: &NodeId, key: &str) -> Option<NodeId> {
    parent
        .child(key)
        .or_else(|_| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (parent, key).hash(&mut h);
            NodeId::new(format!("{}/field:{:x}", parent.as_str().split('/').next().unwrap_or_default(), h.finish()))
        })
        .ok()
}

struct Binding<'a> {
    panel: &'a mut Panel,
    id: &'a NodeId,
    enabled: bool,
    help: Option<&'a str>,
}

impl Binding<'_> {
    fn value(&mut self, label: &str, ty: Ty, mut value: Data, mut write: impl FnMut(&Data) -> bool) -> NodeKind {
        let p = &mut self.panel;
        let mut revision = 0;
        if let Some((prior, rev)) = p.previous.remove(self.id) {
            revision = rev.saturating_add(u64::from(prior != value));
            if prior != value && !p.expressions.contains_key(self.id) {
                p.live.remove(self.id);
            }
        }
        let commit = match ty {
            Ty::Text | Ty::Expression | Ty::Search => CommitPolicy::OnSubmit,
            Ty::Number { .. } | Ty::Integer { .. } | Ty::Length => CommitPolicy::OnRelease,
            _ => CommitPolicy::OnChange,
        };
        // Coalesce consecutive Live values for this binding. A terminal edit
        // waits until the controller has had a chance to settle the preview.
        let available = p.phase.is_none();
        while available
            && p.pending.front().is_some_and(|e| e.intent.node == *self.id && (p.phase.is_none() || e.intent.phase == Phase::Live))
            && let Some(edit) = p.pending.pop_front()
        {
            let phase = edit.intent.phase;
            let candidate = match &edit.intent.act {
                Act::Set(v) if phase == Phase::Cancel => p.live.get(self.id).filter(|old| std::mem::discriminant(*old) == std::mem::discriminant(v)),
                Act::Set(v) => Some(v),
                _ => None,
            };
            // The scrub controller restores its source expression. Its evaluated
            // value may lie outside the slider range, which limits new edits.
            let restore_expression = phase == Phase::Cancel && p.expressions.contains_key(self.id);
            if self.enabled
                && let Some(next) = candidate
                && (restore_expression || write(next))
            {
                let next = next.clone();
                if phase == Phase::Live {
                    p.live.entry(self.id.clone()).or_insert_with(|| value.clone());
                } else {
                    p.live.remove(self.id);
                }
                revision = revision.saturating_add(u64::from(next != value));
                value = next;
                p.phase = Some(phase);
                let _ = edit.receipt.set(Status::Handled);
                if phase != Phase::Live {
                    break;
                }
            } else {
                let _ = edit.receipt.set(Status::Invalid);
            }
        }
        let availability = if self.enabled { Availability::Enabled } else { Availability::Disabled(text(self.help.unwrap_or(label))) };
        NodeKind::Value(ValueNode { label: Some(text(label)), ty, value, revision, availability, commit, help: self.help.map(text) })
    }

    fn string(&mut self, label: &str, v: &mut String, ty: Ty, limit: usize) -> NodeKind {
        let value = match ty {
            Ty::Expression => Data::Expression(v.clone()),
            Ty::Search => Data::Search(v.clone()),
            _ => Data::Text(v.clone()),
        };
        let tag = std::mem::discriminant(&value);
        self.value(label, ty, value, |next| {
            let (Data::Expression(s) | Data::Text(s) | Data::Search(s)) = next else { return false };
            if std::mem::discriminant(next) != tag || s.len() > 65536 || s.chars().count() > limit {
                return false;
            }
            if matches!(next, Data::Expression(_)) && (s.len() > 4096 || s.trim().parse::<f64>().is_ok_and(|x| !x.is_finite() || x.abs() > 1e15)) {
                return false;
            }
            v.clone_from(s);
            true
        })
    }

    fn toggle(&mut self, label: &str, v: &mut bool) -> NodeKind {
        self.value(label, Ty::Bool, Data::Bool(*v), |next| {
            let Data::Bool(b) = next else { return false };
            *v = *b;
            true
        })
    }

    fn choice<'a>(&mut self, label: &str, v: &mut usize, labels: impl Iterator<Item = &'a str>) -> NodeKind {
        self.choice_except(label, v, labels, &[])
    }

    /// [`Self::choice`] with the reason each option can't be chosen now, in the order of `labels`
    /// (empty when all can): such an option is listed as unavailable, and a write of it is invalid.
    fn choice_except<'a>(&mut self, label: &str, v: &mut usize, labels: impl Iterator<Item = &'a str>, refused: &[Option<&str>]) -> NodeKind {
        let why = |i: usize| refused.get(i).copied().flatten();
        let options: Vec<_> = labels
            .enumerate()
            .map(|(i, s)| ChoiceOption {
                id: i.to_string(),
                label: text(s),
                icon: None,
                availability: why(i).map_or(Availability::Enabled, |why| Availability::Disabled(text(why))),
            })
            .collect();
        let current = options.get(*v).map(|o| o.id.clone()).into_iter().collect();
        let count = options.len();
        self.value(label, Ty::Choice { options, cardinality: Cardinality::One }, Data::Choice(current), |next| {
            let Data::Choice(ids) = next else { return false };
            let [id] = ids.as_slice() else { return false };
            let Ok(i) = id.parse::<usize>() else { return false };
            if i >= count || i.to_string() != *id || why(i).is_some() {
                return false;
            }
            *v = i;
            true
        })
    }

    fn number(&mut self, label: &str, v: &mut f64, range: &RangeInclusive<f64>, step: Option<f64>, unit: Option<&str>) -> NodeKind {
        let bound = |x: &f64| x.is_finite().then_some(*x);
        let ty = Ty::Number {
            min: bound(range.start()),
            max: bound(range.end()),
            step: step.filter(|x| x.is_finite() && *x > 0.),
            unit: unit.map(str::to_owned),
        };
        self.value(label, ty, Data::Number(*v), |next| {
            let Data::Number(x) = next else { return false };
            if !x.is_finite() || x.abs() > 1e15 || !range.contains(x) {
                return false;
            }
            *v = *x;
            true
        })
    }

    fn integer<T: Copy + Into<i64> + TryFrom<i64> + PartialOrd>(&mut self, label: &str, v: &mut T, range: &RangeInclusive<T>) -> NodeKind {
        let ty = Ty::Integer { min: Some((*range.start()).into()), max: Some((*range.end()).into()) };
        self.value(label, ty, Data::Integer((*v).into()), |next| {
            let Data::Integer(x) = next else { return false };
            let Ok(x) = T::try_from(*x) else { return false };
            if !range.contains(&x) {
                return false;
            }
            *v = x;
            true
        })
    }
}

fn group(label: Option<&str>, children: Vec<Node>) -> NodeKind {
    NodeKind::Group { purpose: GroupPurpose::Section, label: label.map(text), children }
}

impl Panel {
    pub(super) fn field(&mut self, parent: &NodeId, field: &mut Field<'_>, enabled: bool) -> Option<Node> {
        let id = child(parent, field.id)?;
        let enabled = enabled && field.enabled;
        let before = self.phase;
        let text_pair = matches!(field.element, E::Control(K::TextPair { .. }));
        let mut b = Binding { panel: self, id: &id, enabled, help: field.help };
        let kind = match &mut field.element {
            E::Section { label, children, .. }
            | E::Reference { label, children, .. }
            | E::Group { label, children, .. }
            | E::Accessory(A::CountedSection { label, children, .. }) => {
                group(Some(label), children.iter_mut().filter_map(|f| self.field(&id, f, enabled)).collect())
            }
            E::Accessory(A::Scroll { children, .. }) => group(None, children.iter_mut().filter_map(|f| self.field(&id, f, enabled)).collect()),
            E::Accessory(A::Managed { children, locked }) => {
                group(None, children.iter_mut().filter_map(|f| self.field(&id, f, enabled && !*locked)).collect())
            }
            E::Expression { label, value, .. }
            | E::Step { label, value, .. }
            | E::Accessory(A::ValidatedExpression { label, value, .. } | A::Checked { label, value, .. })
            | E::Control(K::FocusedExpression { label, value, .. } | K::Count { label, value, .. }) => b.string(label, value, Ty::Expression, 4096),
            E::Text { label, value, changed, .. } => {
                let kind = b.string(label, value, Ty::Text, 65536);
                if before != self.phase
                    && let Some(flag) = changed.take()
                {
                    *flag = true;
                }
                kind
            }
            E::Accessory(A::InitialFocus { label, text, expression }) => {
                b.string(label, text, if *expression { Ty::Expression } else { Ty::Text }, 65536)
            }
            E::Accessory(A::Dimension { label, value, .. }) => b.string(label.unwrap_or(field.id), value, Ty::Expression, 4096),
            E::Accessory(A::TextAction { label, value, .. }) | E::Control(K::Multiline { label, value, .. }) => {
                b.string(label, value, Ty::Text, 65536)
            }
            E::Content(C::Multiline { label, value, limit, .. }) => b.string(label, value, Ty::Text, *limit),
            E::Content(C::Filter { label, query, .. }) => b.string(label, query, Ty::Search, 65536),
            E::Toggle(label, value) | E::Accessory(A::LabeledToggle { label, value, .. }) => b.toggle(label, value),
            E::Binary { label, value, options } => {
                let mut index = usize::from(**value);
                let kind = b.choice(label, &mut index, options.iter().copied());
                **value = index == 1;
                kind
            }
            E::Choice { label, selected, options, refused, picked, .. } => {
                let kind = b.choice_except(label, selected, options.iter().copied(), refused);
                if before != self.phase
                    && let Some(flag) = picked.take()
                {
                    *flag = true;
                }
                kind
            }
            E::Content(C::GroupedChoice { label, selected, options, .. })
            | E::Accessory(A::HoleChoices { label, selected, options, .. })
            | E::Control(K::TextAlignment { label, selected, names: options, .. }) => b.choice(label, selected, options.iter().copied()),
            E::Control(K::Icons { label, selected, labels, .. }) => b.choice(label, selected, labels.iter().copied()),
            E::Control(K::SymbolChoices { label, selected, choices }) => b.choice(label, selected, choices.iter().map(|o| o.label.as_str())),
            E::Accessory(A::SpotLooks { labels, selected }) => b.choice(field.id, selected, labels.iter().copied()),
            E::Control(K::FullWidthSegments { selected, options, .. }) => b.choice(field.id, selected, options.iter().copied()),
            E::Accessory(A::IconChoice { label, selected, options }) => b.choice(label, selected, options.iter().map(|o| o.0)),
            E::Accessory(A::PickList { label, selected, choices }) => b.choice(label, selected, choices.iter().map(|o| o.0)),
            E::Numeric(N::Integer(label, v, range, _)) => b.integer(label, *v, range),
            E::Numeric(N::Unsigned(label, v, range, ..)) => b.integer(label, *v, range),
            E::Numeric(N::Number(label, v, range, step, unit)) => b.number(label, v, range, Some(*step), Some(unit)),
            E::Numeric(N::BoundedLength(label, v, _, _, range, _)) => b.value(label, Ty::Length, Data::Length(**v), |next| {
                let Data::Length(x) = next else { return false };
                if !x.is_finite() || x.abs() > 1e15 || !range.contains(x) {
                    return false;
                }
                **v = *x;
                true
            }),
            E::Numeric(N::Continuous(label, v, range)) | E::Control(K::Slider { label, value: v, range, .. }) => {
                b.number(label, v, range, None, None)
            }
            E::Control(K::Scrub { value, range, .. }) => b.number(field.id, value, range, None, None),
            E::Control(K::TimeSlider { label, value, last, .. }) => b.number(label, value, &(0.0..=f64::from(*last)), None, None),
            E::Control(K::Pair { label, values, axes, .. } | K::TextPair { label, values, captions: axes, .. }) => {
                let ty = if text_pair { Ty::Text } else { Ty::Expression };
                group(
                    Some(label),
                    values
                        .iter_mut()
                        .zip(*axes)
                        .enumerate()
                        .filter_map(|(i, (v, name))| {
                            let id = child(&id, &i.to_string())?;
                            let kind = Binding { panel: self, id: &id, enabled, help: field.help }.string(name, v, ty.clone(), 4096);
                            Some(Node { id, kind, hints: Default::default() })
                        })
                        .collect(),
                )
            }
            E::Accessory(A::WeldSize(section)) => group(
                None,
                section
                    .rows
                    .iter_mut()
                    .filter_map(|row| {
                        let id = child(&id, row.name)?;
                        let label = format!("ui.weld.dim.{}", row.name);
                        let kind = Binding { panel: self, id: &id, enabled, help: row.hint }.string(&label, row.value, Ty::Expression, 4096);
                        Some(Node { id, kind, hints: Default::default() })
                    })
                    .collect(),
            ),
            E::Accessory(A::HoleFigure { dimensions, .. }) => group(
                None,
                dimensions
                    .iter_mut()
                    .filter_map(|(dim, name, v)| {
                        let id = child(&id, &format!("{dim:?}"))?;
                        let kind = Binding { panel: self, id: &id, enabled, help: field.help }.string(name, v, Ty::Expression, 4096);
                        Some(Node { id, kind, hints: Default::default() })
                    })
                    .collect(),
            ),
            E::Control(K::Actions { buttons }) => group(
                None,
                buttons
                    .iter()
                    .filter_map(|(target, label, _, _)| Some(Node { id: child(&id, target)?, kind: action(label), hints: Default::default() }))
                    .collect(),
            ),
            E::Action { label, .. } => action(label),
            E::Hint(s)
            | E::Status(s, _)
            | E::Accessory(A::Notice { message: s, .. } | A::InactiveGroup(s))
            | E::Content(C::Note(s) | C::Error(s) | C::ReadOnly(s) | C::Caption(s)) => NodeKind::Text { role: TextRole::Note, text: text(s) },
            E::Content(C::Heading(s)) | E::Accessory(A::GroupHeading(s)) => NodeKind::Text { role: TextRole::Heading, text: text(s) },
            E::Content(C::Divider) | E::Accessory(A::WeldReferenceLine { .. }) => NodeKind::Separator,
            E::Value(label, s)
            | E::Accessory(
                A::BelowNote { label, text: s }
                | A::WeldTexture { label, note: s, .. }
                | A::SavedChoice { label, display: s, .. }
                | A::Removable { label, summary: s, .. }
                | A::Catalog { label, current: s, .. },
            )
            | E::Control(K::Pick { label, text: s, .. }) => NodeKind::Readout { label: text(label), value: Text::User((*s).to_owned()) },
            E::Accessory(A::Named { caption, items, .. }) => {
                let names: Vec<&str> = items.iter().map(|(_, name)| name.as_str()).collect();
                NodeKind::Readout { label: text(caption), value: Text::User(names.join(", ")) }
            }
            E::Accessory(A::GeometryPick(p, ..)) => deferred(p.label),
            E::Accessory(
                A::ImageChoice { label, .. }
                | A::FilteredChoice { label, .. }
                | A::CheckRow { label, .. }
                | A::ColorWheel { label, .. }
                | A::ColorWheelToggle { label, .. }
                | A::Paint { label, .. }
                | A::Disclosure { label, .. }
                | A::ModelPreview { fallback: label, .. }
                | A::Palette { hint: label, .. },
            )
            | E::Numeric(N::Resettable(label, ..))
            | E::Content(C::Disclosure { label, .. } | C::Link { label, .. } | C::ReportSection { label, .. })
            | E::Control(
                K::Keyframes { label, .. }
                | K::MixedIcons { label, .. }
                | K::OptionRow { label, .. }
                | K::Search { label, .. }
                | K::Emphasis { label, .. }
                | K::Toggles { label, .. },
            ) => deferred(label),
            E::Accessory(A::Readouts { .. } | A::List { .. } | A::Swatches { .. } | A::ColourGrid { .. })
            | E::Content(C::Report(_))
            | E::Control(K::Playback { .. } | K::Plot { .. } | K::Results { .. }) => deferred(field.id),
        };
        if before != self.phase
            && matches!(field.element, E::Content(C::Multiline { .. }) | E::Control(K::TimeSlider { .. } | K::Slider { .. } | K::Scrub { .. }))
        {
            self.signal = Some(field.id.to_owned());
        }
        Some(Node { id, kind, hints: Default::default() })
    }
}
