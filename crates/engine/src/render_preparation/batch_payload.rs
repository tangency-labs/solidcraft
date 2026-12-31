//! Owned shared command data. Only public Vec/String capacities are retained;
//! no serde_json object allocation survives conversion into the plan.
use crate::{EngineError, Result};
use serde_json::{Number, Value};
use solidcraft_render::job::CancelToken;
use std::mem::size_of;

fn bad(message: &str) -> EngineError {
    EngineError::Other(message.into())
}
fn add(a: u64, b: usize) -> Result<u64> {
    a.checked_add(u64::try_from(b).map_err(|_| bad("batch payload byte overflow"))?).ok_or_else(|| bad("batch payload byte overflow"))
}
#[derive(Clone, Copy)]
enum Numeric {
    Signed(i64),
    Unsigned(u64),
    Float(u64),
}
impl Numeric {
    fn capture(value: Number) -> Result<Self> {
        if value.is_i64() {
            return value.as_i64().map(Self::Signed).ok_or_else(|| bad("batch signed number"));
        }
        if value.is_u64() {
            return value.as_u64().map(Self::Unsigned).ok_or_else(|| bad("batch unsigned number"));
        }
        if value.is_f64() {
            return value.as_f64().filter(|n| n.is_finite()).map(|n| Self::Float(n.to_bits())).ok_or_else(|| bad("batch finite number"));
        }
        Err(bad("batch command number is not representable without changing its value"))
    }
    fn value(self) -> Result<Value> {
        Ok(Value::Number(match self {
            Self::Signed(v) => v.into(),
            Self::Unsigned(v) => v.into(),
            Self::Float(v) => Number::from_f64(f64::from_bits(v)).ok_or_else(|| bad("batch stored number"))?,
        }))
    }
}
enum Node {
    Pending(Value),
    Null,
    Bool(bool),
    Number(Numeric),
    String(String),
    Array { begin: usize, end: usize },
    Object { begin: usize, end: usize },
}
struct Edge {
    key: Option<String>,
    child: usize,
}
#[derive(Clone, Copy)]
pub(crate) struct Counts {
    nodes: usize,
    edges: usize,
    strings: u64,
}
impl Counts {
    pub(crate) fn bytes(self) -> Result<u64> {
        let bytes = self
            .nodes
            .checked_mul(size_of::<Node>())
            .and_then(|n| self.edges.checked_mul(size_of::<Edge>()).and_then(|e| n.checked_add(e)))
            .ok_or_else(|| bad("batch arena storage overflow"))?;
        add(self.strings, bytes)
    }
}

// This is the existing serde_json command parser nesting envelope, not a
// material/light/shot count. Valid typed rendering commands are shallower.
const JSON_DEPTH: usize = 128;
enum Frame<'a> {
    Array(std::slice::Iter<'a, Value>),
    Object(serde_json::map::Iter<'a>),
}
fn cancelled(cancel: &CancelToken) -> Result<()> {
    cancel.check().map_err(crate::render_jobs::job_error)
}
pub(crate) fn count(value: &Value, cancel: &CancelToken) -> Result<Counts> {
    let mut counts = Counts { nodes: 0, edges: 0, strings: 0 };
    count_into(&mut counts, value, JSON_DEPTH, cancel)?;
    Ok(counts)
}

/// Charge the outer array and each request exactly as if they were counted
/// together. Keep only the first command needed for the initial submission.
pub(crate) fn count_rows(mut rows: impl ExactSizeIterator<Item = Result<Value>>, cancel: &CancelToken) -> Result<(Value, Counts)> {
    cancelled(cancel)?;
    let mut counts = Counts { nodes: 1, edges: rows.len(), strings: 0 };
    let first = rows.next().ok_or_else(|| bad("missing first saved request"))??;
    count_into(&mut counts, &first, JSON_DEPTH - 1, cancel)?;
    for row in rows {
        count_into(&mut counts, &row?, JSON_DEPTH - 1, cancel)?;
    }
    Ok((first, counts))
}

fn count_into(counts: &mut Counts, value: &Value, limit: usize, cancel: &CancelToken) -> Result<()> {
    let mut storage: [Option<Frame<'_>>; JSON_DEPTH] = std::array::from_fn(|_| None);
    let stack = storage.get_mut(..limit).ok_or_else(|| bad("batch arena nesting limit"))?;
    let mut depth = 0;
    let mut next = Some(value);
    loop {
        cancelled(cancel)?;
        if let Some(value) = next.take() {
            counts.nodes = counts.nodes.checked_add(1).ok_or_else(|| bad("batch arena node overflow"))?;
            match value {
                Value::String(v) => counts.strings = add(counts.strings, v.capacity())?,
                Value::Array(v) => {
                    counts.edges = counts.edges.checked_add(v.len()).ok_or_else(|| bad("batch arena edge overflow"))?;
                    *stack.get_mut(depth).ok_or_else(|| bad("batch request exceeds the existing JSON nesting envelope"))? =
                        Some(Frame::Array(v.iter()));
                    depth += 1;
                }
                Value::Object(v) => {
                    counts.edges = counts.edges.checked_add(v.len()).ok_or_else(|| bad("batch arena edge overflow"))?;
                    *stack.get_mut(depth).ok_or_else(|| bad("batch request exceeds the existing JSON nesting envelope"))? =
                        Some(Frame::Object(v.iter()));
                    depth += 1;
                }
                _ => {}
            }
        }
        while depth != 0 && next.is_none() {
            match stack.get_mut(depth - 1).and_then(Option::as_mut).ok_or_else(|| bad("batch arena traversal"))? {
                Frame::Array(iter) => next = iter.next(),
                Frame::Object(iter) => {
                    if let Some((key, value)) = iter.next() {
                        counts.strings = add(counts.strings, key.capacity())?;
                        next = Some(value);
                    }
                }
            }
            if next.is_none() {
                *stack.get_mut(depth - 1).ok_or_else(|| bad("batch arena traversal pop"))? = None;
                depth -= 1;
            }
        }
        if next.is_none() {
            return Ok(());
        }
    }
}

pub(crate) struct Payload {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    strings: u64,
}
impl Payload {
    /// Caller reserves Counts::bytes plus its fixed plan/rows/scope backing
    /// before this new bulk allocation. The old command Value is caller-owned
    /// metadata and is dismantled here on the preparation worker.
    pub(crate) fn new(value: Value, counts: Counts, cancel: &CancelToken) -> Result<Self> {
        let mut payload = Self::allocate(counts, cancel)?;
        payload.append(value, cancel)?;
        payload.finish(counts)
    }

    /// The outer array's edges are contiguous. Each child's complete subtree
    /// is moved into the funded arena before requesting another row.
    pub(crate) fn from_rows(rows: impl ExactSizeIterator<Item = Result<Value>>, counts: Counts, cancel: &CancelToken) -> Result<Self> {
        let len = rows.len();
        if len == 0 || counts.nodes <= len || counts.edges < len {
            return Err(bad("batch row count exceeds reservation"));
        }
        let mut payload = Self::allocate(counts, cancel)?;
        payload.nodes.push(Node::Array { begin: 0, end: len });
        payload.edges.resize_with(len, || Edge { key: None, child: 0 });
        let mut rows = rows;
        for index in 0..len {
            let row = rows.next().ok_or_else(|| bad("missing saved batch row"))??;
            let edge = payload.edges.get_mut(index).ok_or_else(|| bad("batch row index exceeds reservation"))?;
            edge.child = payload.nodes.len();
            payload.append(row, cancel)?;
        }
        payload.finish(counts)
    }

    fn allocate(counts: Counts, cancel: &CancelToken) -> Result<Self> {
        cancelled(cancel)?;
        let mut nodes = Vec::new();
        let mut edges = Vec::new();
        nodes.try_reserve_exact(counts.nodes).map_err(|_| bad("could not allocate batch arena nodes"))?;
        edges.try_reserve_exact(counts.edges).map_err(|_| bad("could not allocate batch arena edges"))?;
        if nodes.capacity() != counts.nodes || edges.capacity() != counts.edges {
            return Err(bad("batch arena capacity exceeds its reservation"));
        }
        Ok(Self { nodes, edges, strings: 0 })
    }

    fn append(&mut self, value: Value, cancel: &CancelToken) -> Result<()> {
        let Self { nodes, edges, strings } = self;
        let mut at = nodes.len();
        if at == nodes.capacity() {
            return Err(bad("batch arena root exceeds reservation"));
        }
        nodes.push(Node::Pending(value));
        while at < nodes.len() {
            cancelled(cancel)?;
            let slot = nodes.get_mut(at).ok_or_else(|| bad("batch arena pending node"))?;
            let Node::Pending(value) = std::mem::replace(slot, Node::Null) else {
                return Err(bad("batch arena node already resolved"));
            };
            let begin = edges.len();
            let resolved = match value {
                Value::Null => Node::Null,
                Value::Bool(v) => Node::Bool(v),
                Value::Number(v) => Node::Number(Numeric::capture(v)?),
                Value::String(v) => {
                    *strings = add(*strings, v.capacity())?;
                    Node::String(v)
                }
                Value::Array(values) => {
                    for value in values {
                        cancelled(cancel)?;
                        if nodes.len() == nodes.capacity() || edges.len() == edges.capacity() {
                            return Err(bad("batch arena array exceeds reservation"));
                        }
                        let child = nodes.len();
                        nodes.push(Node::Pending(value));
                        edges.push(Edge { key: None, child });
                    }
                    Node::Array { begin, end: edges.len() }
                }
                Value::Object(values) => {
                    for (key, value) in values {
                        cancelled(cancel)?;
                        if nodes.len() == nodes.capacity() || edges.len() == edges.capacity() {
                            return Err(bad("batch arena object exceeds reservation"));
                        }
                        let child = nodes.len();
                        nodes.push(Node::Pending(value));
                        *strings = add(*strings, key.capacity())?;
                        edges.push(Edge { key: Some(key), child });
                    }
                    Node::Object { begin, end: edges.len() }
                }
            };
            *nodes.get_mut(at).ok_or_else(|| bad("batch arena resolved slot"))? = resolved;
            at += 1;
        }
        Ok(())
    }

    fn finish(self, counts: Counts) -> Result<Self> {
        if self.nodes.len() != counts.nodes || self.edges.len() != counts.edges || self.strings != counts.strings {
            return Err(bad("batch arena accounting disagrees with conversion"));
        }
        Ok(self)
    }
    pub(crate) fn heap_bytes(&self) -> Result<u64> {
        add(
            self.strings,
            self.nodes
                .capacity()
                .checked_mul(size_of::<Node>())
                .and_then(|n| self.edges.capacity().checked_mul(size_of::<Edge>()).and_then(|e| n.checked_add(e)))
                .ok_or_else(|| bad("batch arena actual capacity overflow"))?,
        )
    }
    /// Saved shots share one funded arena. Decode only the current row, leaving
    /// later requests frozen even if the corresponding setups are edited.
    pub(crate) fn shot(&self, index: usize, cancel: &CancelToken) -> Result<Value> {
        let Some(Node::Array { begin, end }) = self.nodes.first() else {
            return self.value(cancel);
        };
        let row = self.edges.get(*begin..*end).and_then(|rows| rows.get(index)).ok_or_else(|| bad("missing saved shot request"))?;
        self.node_value(row.child, 1, cancel)
    }

    /// Exactly one per-shot raw command Value is reconstructed on the worker.
    /// Like individual command metadata it remains caller-owned, is moved into
    /// Prepared.params, and retires on that worker. It is not decoded renderer
    /// storage or a second retained common batch request.
    pub(crate) fn value(&self, cancel: &CancelToken) -> Result<Value> {
        self.node_value(0, 0, cancel)
    }
    fn node_value(&self, at: usize, depth: usize, cancel: &CancelToken) -> Result<Value> {
        cancelled(cancel)?;
        if depth > JSON_DEPTH {
            return Err(bad("batch arena stored nesting"));
        }
        let copy = |text: &str| -> Result<String> {
            let mut value = String::new();
            value.try_reserve_exact(text.len()).map_err(|_| bad("could not copy batch command text"))?;
            value.push_str(text);
            Ok(value)
        };
        Ok(match self.nodes.get(at).ok_or_else(|| bad("batch arena stored index"))? {
            Node::Null => Value::Null,
            Node::Bool(v) => Value::Bool(*v),
            Node::Number(v) => v.value()?,
            Node::String(v) => Value::String(copy(v)?),
            Node::Array { begin, end } => {
                let entries = self.edges.get(*begin..*end).ok_or_else(|| bad("batch arena array range"))?;
                let mut values = Vec::new();
                values.try_reserve_exact(entries.len()).map_err(|_| bad("could not copy batch command array"))?;
                for edge in entries {
                    values.push(self.node_value(edge.child, depth + 1, cancel)?);
                }
                Value::Array(values)
            }
            Node::Object { begin, end } => {
                let entries = self.edges.get(*begin..*end).ok_or_else(|| bad("batch arena object range"))?;
                let mut values = serde_json::Map::new();
                for edge in entries {
                    let key = edge.key.as_deref().ok_or_else(|| bad("batch arena object key"))?;
                    values.insert(copy(key)?, self.node_value(edge.child, depth + 1, cancel)?);
                }
                Value::Object(values)
            }
            Node::Pending(_) => return Err(bad("batch arena conversion incomplete")),
        })
    }
}

#[cfg(test)]
pub(crate) fn test_element_bytes() -> (usize, usize) {
    (size_of::<Node>(), size_of::<Edge>())
}
#[cfg(test)]
impl Payload {
    pub(crate) fn test_capacities(&self) -> (usize, usize, u64) {
        (self.nodes.capacity(), self.edges.capacity(), self.strings)
    }
}

#[cfg(test)]
#[test]
fn batch_arena_saved_rows_match_eager_capacity_and_roundtrip_at_limit() {
    use serde_json::json;
    let token = CancelToken::default();
    let rows = || {
        (0..solidcraft_doc::render_settings::MAX_RENDER_SETUPS)
            .map(|i| Ok(json!({"settings":{"row":i,"lights":[null,{"id":u64::MAX,"yaw":-0.0}],"name":format!("Shot {i}")}})))
    };
    let expected = Value::Array(rows().collect::<Result<Vec<_>>>().unwrap());
    let eager = count(&expected, &token).unwrap();
    let (first, counts) = count_rows(rows(), &token).unwrap();
    assert_eq!(counts.bytes().unwrap(), eager.bytes().unwrap());
    assert_eq!(first, expected[0]);
    let arena = Payload::from_rows(rows(), counts, &token).unwrap();
    assert_eq!(arena.test_capacities(), (eager.nodes, eager.edges, eager.strings));
    assert_eq!(arena.value(&token).unwrap(), expected);
    for (i, row) in rows().enumerate() {
        let restored = arena.shot(i, &token).unwrap();
        assert_eq!(restored, row.unwrap());
        assert_eq!(restored["settings"]["lights"][1]["yaw"].as_f64().unwrap().to_bits(), (-0.0_f64).to_bits());
    }
}

#[cfg(test)]
#[test]
fn batch_arena_saved_rows_refuse_capacity_drift_and_mid_build_cancellation() {
    let token = CancelToken::default();
    let rows = || (0..3).map(|_| Ok(Value::String(String::with_capacity(16))));
    let (_, counts) = count_rows(rows(), &token).unwrap();
    // Same serialized text, different actual capacity. Do not settle the lease.
    let changed = (0..3).map(|_| Ok(Value::String(String::with_capacity(32))));
    assert!(Payload::from_rows(changed, counts, &token).is_err());
    let mut produced = 0;
    let cancelled_rows = rows().inspect(|_| {
        produced += 1;
        if produced == 2 {
            token.cancel();
        }
    });
    assert!(Payload::from_rows(cancelled_rows, counts, &token).is_err());
    assert_eq!(produced, 2, "do not materialize the tail after cancellation");
}
