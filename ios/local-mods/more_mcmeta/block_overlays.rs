fn block_overlays(root: &Path, sprites: &mut Sprites) -> std::ops::ControlFlow<Vec<(String, String)>> {
    use std::cell::Cell;
    thread_local! {
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }
    if INSIDE.with(Cell::get) {
        return std::ops::ControlFlow::Continue(());
    }
    INSIDE.with(|i| i.set(true));
    let mut pairs = load_optifine(root, sprites);
    INSIDE.with(|i| i.set(false));
    let blocks: Vec<String> = sprites
        .layers
        .keys()
        .filter(|n| n.split_once(':').is_some_and(|(_, p)| p.starts_with("block/")))
        .cloned()
        .collect();
    for (base, overlay) in horizon_optifine::emissive::hz_moremcmeta_overlays::blocks(root, &blocks) {
        if pairs.len() >= MAX - NATIVE {
            break;
        }
        if pairs.iter().any(|(b, _)| *b == base) {
            continue;
        }
        match sprites.try_insert(root, &overlay) {
            Ok(_) => pairs.push((base, overlay)),
            Err(e) => log::warn!("MoreMcmeta: overlay {overlay} skipped: {e}"),
        }
    }
    std::ops::ControlFlow::Break(pairs)
}
