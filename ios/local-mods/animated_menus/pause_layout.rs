fn pause_layout(
    value: Vec<(f32, f32, f32, &'static str, u8, bool)>,
    w: f32,
    h: f32,
) -> Vec<(f32, f32, f32, &'static str, u8, bool)> {
    let mut v = value;
    // The vanilla grid's rows without the gap the icon row left: Back to Game, Advancements |
    // Statistics, the server's dialog or links, the guest settings, Options | World Options,
    // Disconnect.
    let extras: Vec<u8> = v
        .iter()
        .map(|b| b.4)
        .filter(|id| matches!(id, 11 | 14 | 30))
        .collect();
    let rows = 4 + extras.len();
    // Thumb Menus (Horizon iOS): the column at the bottom.
    #[cfg(target_os = "ios")]
    let thumb = horizon_client::options_ui::thumb_menus();
    #[cfg(not(target_os = "ios"))]
    let thumb = false;
    let (x, y) = horizon_client::hud::hz_motion::pause_column(w, h, rows, thumb);
    let low = y + 48.0 + 24.0 * extras.len() as f32;
    for b in &mut v {
        let (bx, by, bw) = match b.4 {
            0 => (x, y, 204.0),
            4 => (x, y + 24.0, 98.0),
            3 => (x + 106.0, y + 24.0, 98.0),
            id @ (11 | 14 | 30) => {
                let row = extras.iter().position(|e| *e == id).unwrap_or(0);
                (x, y + 48.0 + 24.0 * row as f32, 204.0)
            }
            1 => (x, low, 98.0),
            9 => (x + 106.0, low, 98.0),
            2 => (x, low + 24.0, 204.0),
            _ => continue,
        };
        (b.0, b.1, b.2) = (bx, by, bw);
    }
    v
}
