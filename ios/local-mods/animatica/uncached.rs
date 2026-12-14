fn uncached(sprites: &mut Sprites, root: &Path, name: &str) -> std::ops::ControlFlow<Result<u32>> {
    if !hz_animatica::animates(name) {
        return std::ops::ControlFlow::Continue(());
    }
    let decoded = match sprites.ready.remove(name) {
        Some(decoded) => Ok(decoded),
        None => Sprites::decode(root, name),
    };
    std::ops::ControlFlow::Break(decoded.and_then(|d| sprites.register(root, name, d)))
}
