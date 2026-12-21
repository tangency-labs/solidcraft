// Included with the additive ui-v3 adapter; older panel interfaces remain unchanged.
pub(super) fn control_tree(tree: wit::ControlTree) -> Result<model::ControlsSpec> {
    fn bad(reason: &str) -> HostError {
        HostError::InvalidInput { field: "ui.controls".into(), reason: reason.into() }
    }
    fn visit(index: u32, nodes: &[wit::ControlNode], seen: &mut BTreeSet<u32>, depth: usize) -> Result<Value> {
        if depth >= model::CONTROLS_MAX_DEPTH {
            return Err(limit("ui.controls: at most 16 levels deep"));
        }
        if !seen.insert(index) {
            return Err(bad("control nodes must form a tree, without cycles or shared children"));
        }
        let node = nodes.get(index as usize).ok_or_else(|| bad("control child index is out of range"))?;
        if node.props.len() > 32 {
            return Err(limit("ui.controls: at most 32 props per node"));
        }
        let mut object = serde_json::Map::new();
        object.insert("control".into(), Value::String(node.control.clone()));
        object.insert("id".into(), Value::String(node.id.clone()));
        for prop in &node.props {
            let value = match &prop.value {
                wit::PropValue::Flag(value) => Value::Bool(*value),
                wit::PropValue::Number(value) => {
                    serde_json::Number::from_f64(*value).map(Value::Number).ok_or_else(|| bad("numbers must be finite"))?
                }
                wit::PropValue::Text(value) => Value::String(value.clone()),
                wit::PropValue::Bind(value) => serde_json::json!({"bind": value}),
            };
            if prop.name == "children" || object.insert(prop.name.clone(), value).is_some() {
                return Err(bad("duplicate or reserved control prop"));
            }
        }
        if !node.children.is_empty() {
            let children = node.children.iter().map(|child| visit(*child, nodes, seen, depth + 1)).collect::<Result<Vec<_>>>()?;
            object.insert("children".into(), Value::Array(children));
        }
        Ok(Value::Object(object))
    }
    if tree.nodes.len() > model::MAX_WIDGETS {
        return Err(limit("ui.controls: at most 512 nodes"));
    }
    let mut seen = BTreeSet::new();
    let root = visit(tree.root, &tree.nodes, &mut seen, 0)?;
    if seen.len() != tree.nodes.len() {
        return Err(bad("control tree contains unreachable nodes"));
    }
    Ok(model::ControlsSpec { root })
}
