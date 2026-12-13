fn store(game: &mut crate::game::Game<'_>, location: &String, rgba: &Vec<u8>) {
    use horizon_optifine::emissive::etf_skins;
    // Only downloaded skins, and not the sprites made here (they come through again).
    if !location.starts_with("skins/") || location.contains('#') {
        return;
    }
    let Some(made) = etf_skins::generate(rgba) else {
        etf_skins::forget(location);
        return;
    };
    for (suffix, image) in made.images() {
        game.store_skin(format!("{location}{suffix}"), image);
    }
    etf_skins::register(location, &made);
}
