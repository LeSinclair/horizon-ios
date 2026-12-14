fn menu_frame(value: (), batch: &mut HudBatch, menu: &crate::game::Loading) {
    let cursor = menu.menu.cursor;
    horizon_client::hud::hz_motion::after_frame(batch, cursor);
    value
}
