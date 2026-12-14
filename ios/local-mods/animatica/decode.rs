fn decode(path: &Path, name: &str) -> std::ops::ControlFlow<Result<crate::sprite_cache::Decoded>> {
    use std::cell::Cell;
    thread_local! {
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }
    if INSIDE.with(Cell::get) || !hz_animatica::animates(name) {
        return std::ops::ControlFlow::Continue(());
    }
    INSIDE.with(|i| i.set(true));
    let base = Sprites::decode_file(path, name);
    INSIDE.with(|i| i.set(false));
    match base {
        Ok(mut decoded) => {
            hz_animatica::animate(path, name, &mut decoded);
            std::ops::ControlFlow::Break(Ok(decoded))
        }
        Err(e) => std::ops::ControlFlow::Break(Err(e)),
    }
}
