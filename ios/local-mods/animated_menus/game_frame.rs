fn game_frame(value: HudBatch, game: &mut crate::game::Game<'_>) -> HudBatch {
    let cursor = game.cursor;
    let mut batch = value;
    horizon_client::hud::hz_motion::after_frame(&mut batch, cursor);
    batch
}
