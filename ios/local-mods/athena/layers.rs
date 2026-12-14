fn layers(text: &str) -> std::ops::ControlFlow<std::result::Result<Vec<String>, String>> {
    // A pack's Athena definition has only an air variant: the block keeps the layers below it.
    if !text.contains("\"athena:loader\"") {
        return std::ops::ControlFlow::Continue(());
    }
    let value: serde_json::Value = match serde_json::from_str(text) {
        Ok(v) => v,
        Err(e) => return std::ops::ControlFlow::Break(Err(e.to_string())),
    };
    let Some(serde_json::Value::Array(layers)) = value.get(crate::packs::BLOCKSTATE_LAYERS) else {
        // Only the Athena file: nothing below to keep.
        return std::ops::ControlFlow::Continue(());
    };
    let kept: Vec<String> = layers
        .iter()
        .filter(|layer| layer.get("athena:loader").is_none())
        .map(serde_json::Value::to_string)
        .collect();
    if kept.is_empty() {
        return std::ops::ControlFlow::Continue(());
    }
    std::ops::ControlFlow::Break(Ok(kept))
}
