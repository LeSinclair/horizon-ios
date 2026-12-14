fn title_layout(title: &Title, w: f32, h: f32) -> std::ops::ControlFlow<Vec<Button>> {
    use std::ops::ControlFlow;
    if !matches!(title.mode, Mode::Main) || title.rules.borrow().is_some() {
        return ControlFlow::Continue(());
    }
    // The main menu's buttons as vanilla has them, moved: four rows (Singleplayer, Multiplayer,
    // Realms, Options | Quit) in a centred column, Friends, Language and Accessibility
    // stacked to its right.
    let (w, h) = (w.ceil(), h.ceil());
    let x = crate::hud::hz_motion::column_x(w);
    // Thumb Menus (Horizon iOS): the column at the bottom.
    #[cfg(target_os = "ios")]
    let thumb = crate::options_ui::thumb_menus();
    #[cfg(not(target_os = "ios"))]
    let thumb = false;
    let top = (h / 4.0).floor() + 48.0;
    let y = if thumb { (h - 14.0 - 92.0).floor().max(top) } else { top };
    let b = |x: f32, y: f32, w: f32, label: String, enabled: bool, id: u8| Button {
        x,
        y,
        w,
        label,
        enabled,
        id,
        icon: None,
        trailing: None,
        action: None,
    };
    let multiplayer = title.allows_multiplayer;
    // Horizon iOS: the Microsoft account's button takes Realms' place.
    #[cfg(target_os = "ios")]
    let third = b(x, y + 48.0, 200.0, sign_in_label(), true, 140);
    #[cfg(not(target_os = "ios"))]
    let third = b(x, y + 48.0, 200.0, lang::get_or("menu.online", "Minecraft Realms"), multiplayer, 8);
    let mut buttons = vec![
        b(x, y, 200.0, lang::get_or("menu.singleplayer", "Singleplayer"), true, 1),
        b(x, y + 24.0, 200.0, lang::get_or("menu.multiplayer", "Multiplayer"), multiplayer, 4),
        third,
        b(x, y + 72.0, 98.0, lang::get_or("menu.options", "Options..."), true, 3)
            .does(crate::widgets::Action::Options),
        b(x + 102.0, y + 72.0, 98.0, lang::get_or("menu.quit", "Quit Game"), true, 2)
            .does(crate::widgets::Action::Exit),
    ];
    for (i, (key, plain, id, icon)) in [
        ("gui.friends.open", "Friends", 5, "friends/friends"),
        ("options.language", "Language...", 6, "icon/language"),
        ("options.accessibility", "Accessibility Settings...", 7, "icon/accessibility"),
    ]
    .into_iter()
    .enumerate()
    {
        let mut button = b(x + 204.0, y + i as f32 * 24.0, 20.0, lang::get_or(key, plain), true, id);
        button.icon = Some((icon, 15.0));
        buttons.push(button);
    }
    ControlFlow::Break(buttons)
}
