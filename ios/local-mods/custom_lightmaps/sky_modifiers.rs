fn sky_modifiers(
    environment: &Environment,
    ticks: i64,
    biome_sky: Option<[f32; 3]>,
    biome_fog: Option<[f32; 3]>,
) -> std::ops::ControlFlow<Sky> {
    use std::cell::Cell;
    thread_local! {
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }
    if INSIDE.with(Cell::get) || !crate::gfx::hz_lightmap::has_modifiers() {
        return std::ops::ControlFlow::Continue(());
    }
    INSIDE.with(|i| i.set(true));
    let mut sky = environment.sample(ticks, biome_sky, biome_fog);
    INSIDE.with(|i| i.set(false));
    crate::gfx::hz_lightmap::modify(&mut sky);
    std::ops::ControlFlow::Break(sky)
}
