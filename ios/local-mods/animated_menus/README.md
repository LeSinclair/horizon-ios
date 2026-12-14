# Animated Menus

Motion for Horizon's menus and HUD; the vanilla look stays (logo, panorama, splash, sprites).

| Where | What |
|---|---|
| Title screen | Buttons in a centred column (Singleplayer, Multiplayer, Realms / iOS account, Options \| Quit), the three icon buttons stacked beside it. `title_layout.rs` builds the list (HEAD on `Title::buttons`, so drawing, clicks and the controller agree). |
| Pause menu | Vanilla's grid, centred both ways, the icon row stacked beside it. `pause_layout.rs`, `pause_icons.rs`. |
| Every screen | Buttons, sliders, tabs and list rows (worlds, servers, settings) slide in staggered when they first show (list rows from the left, items on the far right from the right, everything else rises up), fade in, and grow 4 % under the cursor. Only the drawing moves. `motion.rs` `after_frame`, run at the end of `Game::hud` and the startup menu's frame; it reads the frame's widgets (`frame_widgets.rs`). |
| HUD | Hotbar selection glides; XP bar eases and a shine runs along it (every 6 s, and on XP gain); lost hearts/food fade, grow and drop, gained ones pop in. `motion.rs` `hotbar` / `experience` / `health`. |

Thumb Menus (Horizon iOS) put both columns at the bottom (`#[cfg(target_os = "ios")]`).
On Horizon iOS this mod is built in, off by default like the other built-in mods (`ios/local-mods/animated_menus`).
