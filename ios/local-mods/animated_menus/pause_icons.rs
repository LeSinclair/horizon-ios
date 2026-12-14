fn pause_icons(
    value: [(f32, f32, &'static str); 4],
    w: f32,
    h: f32,
    links: bool,
    additions: bool,
    split: bool,
) -> [(f32, f32, &'static str); 4] {
    let rows = 4 + usize::from(links || additions) + usize::from(split);
    let mut icons = value;
    // Thumb Menus (Horizon iOS): the column at the bottom.
    #[cfg(target_os = "ios")]
    let thumb = horizon_client::options_ui::thumb_menus();
    #[cfg(not(target_os = "ios"))]
    let thumb = false;
    let (x, y) = horizon_client::hud::hz_motion::pause_column(w, h, rows, thumb);
    for (i, icon) in icons.iter_mut().enumerate() {
        icon.0 = x + 212.0;
        icon.1 = y + 24.0 * i as f32;
    }
    icons
}
