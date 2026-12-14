# Horizon on iPhone and iPad (experimental)

An unofficial iOS build of Horizon, played with **touch controls** or a **controller**. It compiles
for `aarch64-apple-ios` (checked on Linux with `cargo check`); it has not been run on a device yet.

## What's in it

| Part | Where |
|---|---|
| Controllers through Apple's GameController framework (gilrs has no iOS backend): PS5/PS4, Xbox, Switch Pro, MFi | `crates/horizon-ios`, fed into `game/pad.rs` |
| Game folder = the app's Documents (shown in Files: *On My iPhone › Horizon*): saves, options, logs | `main.rs` `ios_folders` |
| Prepared resources from `Documents/resources/` or `GameFiles/` inside the app (not `resources/`: codesign takes it for `Resources/`) | `game.rs` `GameOptions::parse` |
| The world fills the screen; the GUI keeps to the safe area (notch / Dynamic Island, home indicator) | `hud.rs` `set_safe_area`, `hud.wgsl`, `window.rs` `safe_area_insets` |
| No status bar, home indicator hidden, edge swipes need a second swipe | `window.rs` `ios_attributes` |
| Metal only; no Vulkan/OpenGL, no X11/Wayland clipboard | `cfg(target_vendor = "apple")` in horizon-hdr and the renderer |
| Up to 120 FPS on ProMotion: frames drawn from the loop (not UIKit's 60 Hz `drawRect:`), a CADisplayLink asking for 120 Hz, `CADisableMinimumFrameDurationOnPhone` | `game.rs`, `horizon-ios` `window_ready` |
| The keyboard's Return/Tab (typed as "\n"/"\t") are Enter/Tab; no autocorrection or automatic capitals | `game.rs` `follow_keymap`, `horizon-ios` `plain_keyboard` |
| Server SRV redirects (hypixel.net → mc.hypixel.net) through the system resolver: apps can't read `/etc/resolv.conf` | `horizon-ios` `dns_query_srv`, `horizon-protocol` `set_system_srv_query` |
| Touch controls after Bedrock Edition's (see below) | `horizon-client-input/src/touch.rs` (gestures, tested), `game/touch.rs` (glue, drawing) |
| System clipboard (copy and paste in text fields; a Paste button beside Send in chat) | `horizon-ios` `copy_text`/`paste_text`, `clipboard.rs` |
| Screenshots also go to Photos (**Screenshots to Photos**, iPhone page; asks once, add-only) | `horizon-ios` `save_to_photos`, `game/chat.rs` `finish_screenshot` |
| Home screen quick actions (hold the app icon): **Continue World** (the world saved last) and **Join Last Server** (`lastServer` in horizon.txt); from a cold start the launcher presses Play itself | `Info.plist` `UIApplicationShortcutItems`, `horizon-ios` `imp/system.rs`, `game/ios_input.rs` |
| Volume buttons as input (**Volume Buttons**: Off, Screenshot, Hotbar, Use / Attack, Jump / Sneak, Swap Hands / Drop, Perspective, Chat / Inventory; up/down = the two halves; actions held ~110 ms so a tick sees them; only while playing; iOS's volume pop-up hidden, the volume put back after each press) | `horizon-client-render` `phone.rs` `VolumeButtons::actions`, `game/ios_input.rs` |
| **Invite links**: pause menu › Invite (top right) shares `horizonmc://join?server=<address>` and its QR code; the address is the server played on, or the world's Play with Friends code (`friend:<code>`; started on the first tap). Opening the link joins (warm or cold start, as a quick action) | `Info.plist` `CFBundleURLTypes`, `horizon-ios` `invite_link`/`parse_invite`, `imp/ui.rs` `share_invite`, `game/phone.rs` `invite` |
| **Gyro Recenter** (Touch Controls › Gyro Aim, 0–100 %, default 50 %): while the phone is held turned past a small dead zone, the view keeps turning gently that way so the player can straighten the phone without losing aim; quick moves are left alone | `game/feel.rs` `Recenter`, `touchGyroRecenter` |
| **Bridging Assist** (Buttons and Moving, on by default): with a full block in hand, Use past an edge places the block under the feet toward the walking direction (Bedrock-style); singleplayer and own worlds only, not while flying | `game/bridging.rs`, `touchBridging` |
| **Home screen widget** (small/medium/large): Continue the last world (`horizonmc://continue`), favourite servers with live player counts (Server List Ping from the widget). The game writes `widget.json` + icons into the App Group when it goes to the background. Needs the App Group (SideStore/AltStore give one; not in LiveContainer; one extra App ID on free Apple IDs) | `Widget/`, `game/widget.rs`, `horizon-ios` `extras.rs` `app_group_dir` |
| **Skin** card (launcher Setup): the account's skin spinning (drawn texel by texel), a new 64×64/64×32 PNG from Photos or Files, Classic/Slim arms (guessed), uploaded to Mojang (`POST /minecraft/profile/skins`) | `skin_change.rs`, `launcher.rs` `skin_card`, `extras.rs` `pick_image` |
| **App icon** (launcher About): 8 home screen icons (Horizon, Light, Terracotta, Sunset, Grass, Ocean, Blossom, Mono) via `setAlternateIconName`; the sets come from `tools/app_icons.py` | `launcher.rs` `APP_ICONS`, `Assets.xcassets/AppIcon-*` |
| **Save & Exit to Home** (pause screen, top right beside Invite): saves the world (or leaves the server) as a window close does, then goes to the home screen (`-[UIApplication suspend]`) and ends | `game/phone.rs` `home_click`, `horizon-ios` `go_home` |
| **F3** (pause screen, top right left of Save & Exit to Home): the debug screen on/off, shown over the pause menu and in game | `game/phone.rs` `f3_click`, `draw_f3_button` |
| Launcher **Exit** (sidebar, beside the logo): to the home screen and ends | `launcher.rs` `Hit::Exit`, `Action::Quit` |
| **Hold to Paste** in every text box (game and launcher): a still press of ~0.45 s in a focused field shows a Paste bubble; tapping it types the clipboard in (`ime_commit`, so every field that takes typing takes it) | `game/touch.rs` `touch_paste_tap`, `launcher.rs` `paste_bubble` |
| Chat **Tab** button (left of Paste): the Tab key, completing the command, argument or player name being typed; further taps cycle the suggestions | `game/touch.rs` `ChatButton::Tab` |
| Grouped settings: Touch Controls (Buttons and Moving, Looking Around, Gyro Aim, Look and Feel) and the iPhone page (Performance, Battery and Heat, Screen, iPhone Features, For Bug Reports) | `options_ui.rs` `Row::Header`, `graphics_ui/video.rs` `VRow::Heading` |
| Tutorial fix: "Look around" counts every turn (swipes, gyro, sticks, arrow keys), not only the mouse | `game/perspective.rs` `turn_player` |
| iPad mouse and keyboard: pointer locked while playing, the mouse turns the view, left/right/middle = attack/use/pick, the wheel = hotbar; keyboard keys as on a computer (in menus the pointer clicks as touches) | `horizon-ios` `poll_mouse`/`keys_down`/`set_pointer_locked`, `game/ios_input.rs` |
| Control Center, a call or Siri pause a world in play (no save; the home screen also saves) | `game.rs` `suspended`, `game/phone.rs` `went_inactive` |
| iOS's memory warning lowers the render distance at once (memory guard) | `game.rs` `memory_warning`, `phone.rs` `warn_memory` |
| Battery and clock in the pause menu's corner (**Battery and Clock**, iPhone page) | `game/phone.rs` `draw_pause_info` |
| App updates: once a run the launcher checks GitHub's latest release; a newer one shows a card (Update now / Later), and with **Auto-update** (About tab, default on) it installs after 5 s by handing the .ipa to SideStore (`sidestore://install?url=`) or AltStore, else opens the release page. iOS lets no app replace itself. **Check for updates** sits beside Play (it turns into "Update to X" when one is out; the line under it names the update line and the last result). **Update lines** (About › Updates): **Release** = GitHub's latest release; **Nightly** = the `nightly` pre-release that CI replaces after every push (the newer of it and the latest release is offered). Test builds are `<latest release>.<CI run>`, so a later release still wins. **In LiveContainer** (`LC_HOME_PATH` set) SideStore would install a second, separate Horizon, so instead the .ipa link is copied and a card explains + › Install from URL › Replace (data stays); in its multitask mode (`LP_HOME_PATH`) `livecontainer://install?url=` is opened too; no auto-update countdown there | `app_update.rs`, `launcher.rs` `draw_update`, `horizon-ios` `install_update`, `app-update.txt` |
| Touch controls hide (Auto) while an iPad keyboard or mouse is used, as for a controller; the next touch brings them back | `game/touch.rs` `touch_shown` (`touch.hardware`), `game/ios_input.rs` |
| iPad ⌘ shortcuts (hold ⌘ to see the list): ⌘T chat, ⌘/ command, ⌘S screenshot, ⌘D debug screen, ⌘F perspective, ⌘H hide HUD, ⌘P pause | `horizon-ios` `set_key_commands` (UIKeyCommand on winit's view controller), `game/ios_input.rs` `COMMANDS` |
| **Charging Boost** (iPhone page, off by default): the Max preset while plugged in; the replaced settings (kept in horizon.txt `chargingBoostSaved`, so a closed app still gets them back) return when unplugged | `game/ios_input.rs` `ios_charging_boost` |
| **Follow iOS Settings** (iPhone page, on): the first start picks iOS's language; Reduce Motion turns menu animations off; the launcher uses the light palette while iOS is in light mode (the menus keep their UI Style) | `phone.rs` `ios_language`/`menu_animations`, `settings.rs` `load`, `ui_theme.rs` `color::set_light`, `horizon-ios` `imp/ui.rs` |
| Siri suggestions and Spotlight: opening a world or joining a server donates an NSUserActivity ("Continue <world>", "Join <server>"); tapping one does what the quick action does | `horizon-ios` `donate_activity`, `continueUserActivity` in `imp/system.rs`, `Info.plist` `NSUserActivityTypes` |
| **Game on External Display** (iPhone page, on): with a TV or monitor connected (AirPlay or cable) the game moves to it full screen, the phone shows the position and chat; play with a controller. Off = mirroring | `game/ios_input.rs` `ios_external_display`, `horizon-ios` `set_companion` |
| Nearby play (MultipeerConnectivity, no shared Wi-Fi): a world opened to LAN is also advertised to iPhones/iPads nearby; they show in the multiplayer screen's LAN list as "<name> (nearby)" and join through a local relay (TCP bytes over the peer session) | `horizon-ios` `imp/nearby.rs`, `lan/discovery.rs` (`Pinger`, `Scanner::sync_nearby`), `game/remote.rs` (`nearby:<id>`), `Info.plist` `NSBonjourServices` |
| Launcher **Get mods › Modrinth**: resource packs and shaders from modrinth.com: live search, order chips (Best match/Downloads/Follows/Newest/Updated), "26.3 only", Groups chips (Modrinth tags: categories, features, resolution/performance), pages (Previous/Next, 20/50/100 per page), each pack's icon (webp/png/gif → atlas pack-icon slots), author, downloads, follows, last update; Get installs the newest file for 26.3 (else the newest) into `resourcepacks/` or `shaderpacks/` | `modrinth.rs`, `launcher.rs` `draw_modrinth` |
| In game: **Get Packs...** (resource pack screen footer) and **Get Shaders...** (Shader Packs page, middle of the upper row) open the same Modrinth finder with vanilla widgets (search field typed with the phone keyboard: winit's Unidentified-key text and IME commits now reach the Options screens; Sort and Groups panels, 26.3 only, `<` `>` pages, 20/50/100 per page, icons, ↓downloads ♥follows · updated · 26.3, tooltip with the full description); Done goes back and the new pack is listed. The options' search boxes now bring up the phone keyboard in a world too | `horizon-client-render` `modrinth.rs` (moved), `modrinth_screen.rs`, `pack_screen.rs` `get_more`, `graphics_ui/video.rs` `iris_buttons`, `options_ui.rs` `Page::Modrinth`, `game/ime.rs` |
| Launcher **About › Send log**: a zip of `latest.log`, `debug.log`, the newest crash report, the newest MetricKit reports and `horizon-phone.txt` (game folder and instance), shared with the share sheet; saved in `logs/` | `log_bundle.rs`, `Action::ShareFile` |
| **Gyro Recenter** now also stops pulling while the phone turns or a swipe moves against the pull (straightening the phone back no longer fights it) | `game/feel.rs` `Recenter::step` |
| **Safe start**: after Horizon stopped without closing normally (crash, killed), the launcher offers "Start safely": built-in mods off and the Battery preset for that start | `safe_start.rs` (`.horizon-running`), `mod_list::set_safe_mode`, launcher `Modal::SafeStart` |
| **Double-Tap Sprint** (Touch Controls, on): two quick pushes forward on the joystick sprint | `horizon-client-input` `touch.rs`, `touchDoubleTapSprint` |
| **Bow Aim Assist** (Touch Controls, singleplayer only): while drawing a bow, crossbow or trident with touch, the aim drifts gently onto the hostile mob nearest the crosshair (7°, 48 blocks, in sight), leading for arrow drop | `game/feel.rs` `aim_assist`, `touchAimAssist` |
| **Best Tool** (Touch Controls): holding attack on a block picks the hotbar's best tool for it; letting go switches back | `game/touch.rs` `touch_best_tool`, `touchBestTool` |
| **Inventory on touch**: Sort buttons show with touch; double tap on an item moves every stack of it to the other side; tapping a stack outlines the slot and shows its details beside the inventory (as on Bedrock) | `game/tweaks.rs`, `game/touch.rs` `touch_same_item_slots`/`draw_touch_item_details` |
| **Tap to move** (touch, as Bedrock): a tapped stack stays drawn in its slot (outlined) instead of floating at the finger until the next tap puts it somewhere; while a finger is down it follows as before | `game/touch.rs` `touch_resting_slot`, `game.rs` `draw_carried` |
| **Mod compiler** (Get mods › Native): sends the wish list (`native-mods.json`) to a compiler server (default `192.168.1.162:26840`, tap the card to change; `~/Claude/projects/horizon-compiler`), which runs `.github/workflows/ios-custom.yml` (native_mods.py `--extra` + vendored `ios/tools/horizon-mixins`) and serves the .ipa; the app downloads it and opens the share sheet (LiveContainer: Replace) | `mod_compiler.rs`, `launcher.rs` `draw_compiler` |
| **Favourite servers**: the star at a server row's bottom right pins it to the top (`horizon-favourite-servers.txt`); the list re-pings every 30 s while open | `multiplayer.rs` `toggle_favourite`, `REFRESH` |
| **Low battery** (not charging): at 20 % and 10 % the world saves and a notice suggests the Battery preset | `game/phone.rs` `phone_battery_warning` |
| **Mod settings on touch**: launcher › mod › Settings lists a built-in mod's settings (native settings files, `config/<id>*.json/toml/properties/cfg/txt`) as switches, − / + and text fields, written at once | `mod_config.rs`, launcher `Modal::ModSettings` |
| **Live Log** (iPhone page, off): the newest 10 log lines over the game, coloured by level | `logging::recent`, `game/phone.rs` `draw_log_viewer` |
| **Portrait Mode** (iPhone page, off, experimental): lets the game turn upright; off = landscape only | `game/ios_input.rs` `ios_orientation`, `Info.plist` orientations |
| **Camera Sky** (iPhone page, off, experimental): the back camera behind a see-through sky (not underwater); asks for the camera once | `horizon-ios` `imp/camera.rs`, `gfx.rs` `camera_sky` (`PostMultiplied` surface) |
| **Menu buttons as on iOS**: a button is pressed while the finger is on it (10 GUI px of slack), sliding off lets go and back on takes it again, and it clicks when the finger lifts on it, also after a long hold (which shows the tooltip). On a list with a scroll bar an up-or-down swipe scrolls instead | `horizon-client-input` `touch.rs` `MenuMode::Track`/`menu_on_button`, `ui::scrollbar_shown` |
| **Chat only on a tap**: a finger landing on the chat's lines opens the chat only if it lifts within 300 ms without moving; a swipe or hold there looks around or mines as anywhere else | `game/touch.rs` `chat_tap`, `touch_chat_hand_over` |
| **Thumb Menus** (Touch Controls › Look and Feel, on): the title screen's and pause menu's buttons move to the bottom, upside down (Singleplayer / Back to Game lowest); the world list's Play/Create row swaps with the bottom row | `options_ui::thumb_menus`/`thumb_flip`, `title.rs` `buttons`, `game/screens.rs` `pause_buttons`, `touchThumbMenus` |
| **Chat above the keyboard**: while the chat is open, the chat and its input sit on the on-screen keyboard's top edge | `horizon-ios` `imp/keyboard.rs` `keyboard_height`, `game/chat.rs` `chat_keyboard_lift` |
| **Back from the background on a server**: away longer than 12 s (servers drop a player after 15 s without an answer) it joins the server again at once; a lost connection within 30 s of coming back rejoins too, whether Auto Reconnect is on or not (no more "End of stream") | `game/phone.rs` `came_back`, `reconnect.rs` `Tracker::resume`, `game/extras.rs` `reconnect_after` |
| Button hints after Java Edition's controller mods: Controllable's bar along the bottom of menus, MidnightControls' action indicators beside the hotbar | `pad_hints.rs`, `game/pad_menu.rs` `draw_pad_hints`; `buttonHints:off\|menus\|always` in `horizon-controller.txt` (default `always` on iOS, `off` elsewhere) |

Horizon's existing controller UI does the rest: focus navigation through every screen (or a
virtual pointer), its on-screen keyboard for text fields, and button glyphs in the controller's
own symbols.

## The launcher

The app starts in its own launcher (`crates/horizon-client/src/launcher.rs`), after a short intro
(`intro.rs`, with Kenney's CC0 interface sounds):

- **Instances**: the default one is the Documents folder itself (your settings stay where they
  were); New instance makes `Documents/instances/<name>/` with a copy of the default's
  `options.txt`/`horizon.txt`. Each instance has its own settings and mods. `saves`,
  `resourcepacks`, `shaderpacks` and `screenshots` are links to the Documents folder's, so every
  instance sees the same worlds and packs.
- **Mods**: `Documents/mods/` is the library (drop `.hmod` files in with the Files app, or press
  Get on **Get mods**, which downloads from Horizon's registry and checks size, SHA-256 and
  signature like the desktop launcher). A switch turns a mod on per instance: its file is copied
  into the instance's `horizon-mods/` and turned on in its `horizon-mods.txt`.
- **Native mods** are Rust built into the app, so the phone can only queue them
  (`Documents/native-mods.json`). `build.sh` runs `native_mods.py`, which reads that queue from the
  plugged-in phone, downloads and checks each `.hnmod`, applies the ones that fit with
  horizon-mixins (built once into `~/horizon-native/tools`) to a copy of the source in
  `~/horizon-native/stage`, and builds that. Mods that don't apply are left out with the reason.
  Built-in native mods can be switched off per instance; Remove takes one out at the next build.
- Play runs a short animation (the loading screen's night spreads out of the button) into
  Horizon's loading screen. Quit on the title screen goes back to the launcher; playing another
  instance with different content mods needs the app reopened (their registries load once a run).
- Loading screens are Horizon's own animation (`loading_screen.rs`); `loadingScreens:vanilla` in
  an instance's `horizon.txt` brings Minecraft's back. `startupIntro:off` skips the intro.
- **Screen Transitions** is a built-in mod (Mods tab, Options › Mods), on by default: the loading
  screen builds its logo, its words cross-fade, and it splits open along the horizon when loading
  ends. Switching it off writes `mod.screen_transitions:false`.
- `build.sh --queue FILE` builds with a native-mod queue file instead of reading the phone's.
- **Mods on touch**: the Mods button (right of the camera button at the top) opens Mod Controls:
  every key the built-in mods use (and their mouse-wheel steps) can be pressed there or **pinned**
  as a button down the right edge, held like the key (`game/mod_touch.rs`). Unbound mod keys get a
  spare F13–F25 key. Every built-in native mod starts off (`launcher::apply_mobile_defaults`; a mod a
  later build adds starts off too); each can be switched on per instance.
- The launcher's **Setup** tab: Microsoft sign-in (device code, `msa.rs`; the account must own
  Minecraft: Java Edition), then the game files Mojang serves are downloaded from Mojang
  (`game_files.rs`: the pinned client jar's assets/data, and the asset index's sounds, languages,
  fonts, panorama and built-in packs, each checked by SHA-1). The files only the Java exporters make
  still come from a computer (copy its prepared 26.3 folder minus assets and data).
- The launcher shows each mod's summary on its row; a tap on the row opens its whole description
  (from the registry; `native_mods.py` builds them into the app for the built-in ones).
- Leaving a server closes Screen Transitions' halves over the world, then opens them on the
  server list. Video Settings › Shader Packs is laid out as Iris's screen (Shaders: Enabled, the
  list, Apply, Cancel, Done; picks wait for Apply), and Open Shader Pack Folder opens Files there.
- Quit in a game started from the launcher goes back to it; any instance can be played next
  (only a different set of content mods needs the app reopened).
- **Local native mods**: a `ios/release-mods.json` entry with `"path"` (instead of `url`/`sha256`)
  is a mod kept in this repo, `ios/local-mods/<id>/` (manifest + helpers, packed by
  `native_mods.py`). Entity Features (ETF skin glow/blink + EMF part names, layers,
  `is_gliding`; from `horizon-patched-mods`) is one. Hooks in crates below
  horizon-client-render (horizon-optifine) aren't gated; the mod's client hooks are.
- Since the merge of upstream fdc87ae (2026-12-13) the registry mods made for older Horizon need
  `ios/mod-patches/<id>-<ver>/N-compat-fdc87ae.patch` (moved functions, `horizon_client_lib::`
  paths, changed structs); smartf3 lost its LAN-guest crosshair line (no `guest_hit` upstream).
- A switched-off native mod is still compiled in, so `native_mods.py` starts each of its hooks
  with `mod_list::native_gate("<id>")` (the instance's `mod.<id>:false`); only its Options › Mods
  row and settings page run. Its brightness hooks start from the player's own each frame.
- The Native mods tab groups the built-in mods by `launcher::native_category` (a test fails when a
  mod in `ios/release-mods.json` has no section) under a search field. One mod per feature is
  built in (dropped duplicates: appleskin_horizon, fullbright, freecam_plus, fair_freecam,
  classic_zoom, lookat, jei). Different content mods than the run loaded: a Reopen dialog whose
  Close Horizon button exits the app.
- Touch menus: `options_ui::touch_widening` spreads the option screens' and pause menu's columns
  up to 1.5x (buttons 22 tall where rows have gaps; `TOUCH_WIDE` set by `touch_frame`); a menu
  tap within 6 GUI px of a button snaps onto it (`snap_to_target`); when the finger lifts the
  pointer moves off screen so hover tooltips go (not while carrying a stack). Try it on Linux:
  `HORIZON_SAFE_AREA=141,0,141,63 horizon-client --width 2532 --height 1170` with
  `touchControls:on` in horizon-controller.txt (screenshots via `--control-socket` + `screenshot`).
- Resource packs' `core/lightmap.fsh` (Fullbright packs) draw the lightmap on the GPU
  (`pack_lightmap.rs`); Horizon Extras' fullbright still wins.
- Mods made for other Horizon revisions get small API fixes from `ios/mod-patches/<id>-<version>/`
  (applied by native_mods.py; listed as modified in the credits).

## Performance (the iPhone page)

Video Settings starts on an **iPhone** page (`graphics_ui/video.rs` `Tab::Phone`; settings in
`horizon-phone.txt`, `horizon-client-render/src/phone.rs`; run-time part `game/phone.rs`; system
calls `crates/horizon-ios/src/imp/perf.rs`):

- **Performance Preset**: Battery Saver (30 FPS, render 6, 70 %), Balanced (60, 8, 85 %), Smooth
  (120, 6, 70 %), Max (120, 8, 100 %), Custom. Presets write the ordinary settings (Max Framerate,
  Render/Simulation Distance, Resolution Scale, MetalFX); changing one of them makes it Custom.
- **MetalFX Upscaling**: under 100 % Resolution Scale, Apple's spatial scaler upscales the world
  instead of the copy pass stretching it (`world_post.rs` `metalfx_upscale`: the frame so far is
  submitted as its own command buffer, then MetalFX's through wgpu-hal, then the rest; TAA wins
  when it is on). Greyed out where `MTLFXSpatialScalerDescriptor supportsDevice:` says no; one
  failure turns it off for the run (logged).
- **Dynamic Resolution**: down 5 % a second (to 60 % of Resolution Scale) while frames take over
  90 % of the cap's time, back up under 65 %.
- **Heat Protection** (`NSProcessInfo.thermalState`): Serious → 60 FPS, 85 %; Critical → 30 FPS,
  70 %; one step back after 30 s cooler. **Follow Low Power Mode**: 30 FPS, 85 %.
- **Calm Menus**: the title screen and a paused game at 60 FPS at most.
- **Memory Guard** (`os_proc_available_memory`): under 350 MB left, Render Distance −2 (to 4 at
  least, saved) with a toast, at most every 20 s.
- **Metal Performance HUD** (`CAMetalLayer.developerHUDProperties`) and **MetricKit Reports**
  (JSON into the instance folder's `diagnostics/`, readable in Files).
- **Throttle Indicator**: a dot top right while playing: orange hot, red very hot, yellow Low
  Power Mode. The status line also shows the battery (`UIDevice.batteryLevel`, charging).
- The launcher's **Performance:** button (beside Rename) cycles the instance's preset; it is
  saved with `applyAtStart:true` in `horizon-phone.txt` and written into the settings when the
  game next loads them (`phone::take_launcher_preset`).
- **Screen Margin X / Y** (0-10 % of the short side each, `screenMarginX`/`screenMarginY` in
  `horizon-phone.txt`; an old `screenMargin` sets both): the GUI keeps that far from the
  left/right and top/bottom edges, or the safe area's inset where larger (`hud::gui_insets`); the
  HUD, menus, touch buttons and indicator move in with it. Quads and tiled backgrounds that cover
  the whole GUI stretch out to the window (`HudBatch::bleed`), so backgrounds, tints, the loading
  screens and overlays still fill the screen (the notch's sides too). Plain fills and tiled
  textures also run out at each GUI edge they touch (`bleed_edges`: list backgrounds, header and
  footer lines, chat background); textured quads (sprites, text) never stretch. Changing a
  margin tints the margin terracotta for 1.5 s with a line where the GUI ends
  (`hud::margin_preview`, `game/phone.rs`).
- **Idle Battery Saver** (`idleSaver`, default on): 60 s without input in a world → 10 FPS and a
  55 % dim until the next touch (`Governor::idle`).
- **Background save**: going to the home screen / app switcher (`WindowEvent::Occluded(true)`)
  pauses a world in play and saves it (`went_to_background`), so iOS killing the app loses nothing.
- Touch page extras (`horizon-controller.txt`): **Touch Button Style** (`touchStyle`, the in-game
  buttons only: classic, rounded
  and blocky (the resource pack's button sprite), all with icons; labels keep ≥ 75 % alpha at any
  opacity), **Haptics** (`touchHaptics`, default on: medium only for a hit that lands
  (`attack_mob` when `hurt_by_player` lands, a LAN guest hit, a server attack at full charge) and
  a broken block; buttons, place, sprint, sneak, hotbar and damage don't; `horizon_ios::haptic`), **Gyro Aim** (`touchGyro`, 0 = off, 50 % = 1:1; Core Motion device
  motion, yaw about gravity + pitch, phone-as-a-window; `game/feel.rs`, `Motion::look`),
  **Gyro Only While Aiming** (`touchGyroAim`: only while using a bow, crossbow, trident or
  spyglass). Rounded buttons use Horizon's palette (`horizon_theme::DARK`: violet accent when
  held); the margin preview too. Sliding a finger along the hotbar selects the slot under it
  (quick swipe; a slide never drops).
- **Share World** (Edit World, replaces Open World Folder on iOS): Make Backup's .zip, then the
  share sheet (`horizon_ios::share_file`, UIActivityViewController). **Import**: a world .zip
  opened with Horizon (Info.plist `CFBundleDocumentTypes` public.zip-archive; a runtime
  `HorizonAppDelegate` with `application:openURL:options:`, as winit sets no delegate) is copied
  into saves; the world list unpacks every .zip in saves and `Inbox` (`import_zips`: the
  level.dat nearest the top marks the world; non-worlds → `.zip.failed`). Files: drop a .zip
  into Horizon › saves works too. **Import World...** (world list, top right): the Files picker for
  world .zips (several at once), copied into saves the same way (`files.rs` `pick_world_zips`).
- **UI Style** (Options › Horizon, top row, and the Touch page; `uiStyle` in
  horizon-graphics.txt, all platforms; `horizon_client::ui_style`): Minecraft (vanilla sprites),
  Horizon (flat dark plates, violet accent), iPhone (pill buttons on dark frosted glass, iOS slider
  with an accent fill and slim knob, rounded fields, grouped list card, violet gradient
  backgrounds, thin scroll indicator, rounded tooltips). Restyled centrally where widget sprites
  are drawn (`ui::nine_slice`/`blit_sprite`, `HudBatch::sprite_scaled`, `hud_layout` sprites, the
  title buttons) and in `menu_background`/`list_background`/`separators`; vanilla layouts stay.
  The touch Blocky style bypasses it (`nine_slice_vanilla`). Checked offscreen (nested KWin).
  More styles: Clay (charcoal/ivory/terracotta), OLED Black, Sunset, Ocean; each style is one
  `Look` table in ui_style.rs. **Menu Animations** (`menuAnimations`, default on): buttons ease
  into their highlight (~120 ms) with a breathing glow, a touched slider knob grows, a new screen
  fades in from the style's background (`draw_transition`, new = most widget labels changed),
  gradient tops drift (14 s).
- **Hold on a menu button** (`MenuMode::Peek`, `menu_on_button`): only hovers (tooltip), lifting
  clicks nothing; moving on after the hold scrolls. Taps click; holds elsewhere still drag.
- **Inventory touch** (`touch::InventoryTouch`, `game/touch.rs inventory_touch_down`): tap =
  click; double tap = put back + shift-click (quick move); slide from a stack = drag and drop
  (let go off the slots → back to its slot); hold 350 ms = half the stack, then slide to place
  it; with a stack carried, slide = spread evenly, hold then slide = one per slot; second finger
  tap = right click; tap outside the window with nothing carried = close. The carried stack
  draws 14 px above the finger while dragging.
- Live Activity: not built (needs a SwiftUI widget extension + a Swift ActivityKit bridge in the
  Rust binary, an extra App ID per sideload, and nothing to test it on without a Mac).
- Two presets, separate (`gamepad::PadPreset`, `gamepad::TouchPreset`), not stored: matching
  values name the preset, anything else is Custom.
  - **Speed Preset** (Settings > Controller and > Touch): Default, Precise, Fast, Relaxed set the
    stick's look speed, the touch swipe speed, both deadzones, the trigger point and the sneak
    button.
  - **Button Preset** (Settings > Touch): Default, Precise, Fast, Big, Raised set the scheme,
    floating joystick, button size, opacity and the walking layout (positions and per-button
    sizes; other situations cleared). A test keeps every preset's buttons on screen and apart
    on 3 GUI sizes.
- MetalFX keeps scalers for the last 4 sizes, so Dynamic Resolution's steps reuse them.
- Always on: the display link's frame rate range follows the frame cap (ProMotion drops to the
  game's rate instead of 120 Hz), Game Mode (`GCSupportsGameMode` + the games category), chunk
  workers at utility QoS (`horizon-threads`), 2 frames in flight.
- The governor's changes (cap, resolution) are never saved; the page's last line shows them.
- Not done: MetalFX frame interpolation (iOS 26, newer chips than the A15 may be needed) and the
  increased-memory-limit entitlement (free Apple IDs can't sign it).
- `ios/tools/check-ios.sh` runs `cargo check --target aarch64-apple-ios` on Linux: mimalloc and
  ring want Apple's SDK, so `tools/fake-ios-cc` stands in for the C compiler (empty objects).

## A release for sideloading stores

`ios/make_ipa.sh [--queue native-mods.json] [--out DIR]` makes an unsigned `Horizon-<version>.ipa`
(no game files, no signature: AltStore, SideStore or Sideloadly sign it with the player's Apple
ID), `credits/` (CREDITS.md, every mod's and crate's license; also inside the app, shown in
Files › Horizon › Credits and the launcher's About tab), `horizon-ios-source.tar.gz` (the
complete source of the build, which the GPL/LGPL mods require to be offered) and
`altstore-source.json` (fill in the .ipa's and icon's addresses after uploading).

## Touch controls

Laid out and behaving like Minecraft: Bedrock Edition's touch controls. On by default on iPhone
and iPad; they hide while a controller is playing and come back at the next touch. Settings:
**Options › Controls › Touch Controls...** (stored in `horizon-controller.txt`).

| Control scheme | Moving | Aiming |
|---|---|---|
| Joystick & Tap (default) | joystick bottom left | the finger: tap or hold on what you want, no crosshair |
| Joystick & Crosshair | joystick bottom left | the crosshair in the middle, plus Hit and Use buttons |
| Classic D-Pad | arrows bottom left, Sneak in the middle, diagonals while forward is held, double-tap forward to sprint | the finger, like Joystick & Tap |

| While playing | |
|---|---|
| Look | swipe anywhere free |
| Tap | attacks a mob, otherwise uses or places |
| Hold | breaks the block (keep holding to keep mining; you can still look around). With a bow, food or a shield it uses them instead |
| Sprint | push the joystick past its ring towards the front (or double-tap forward on the D-pad) |
| Jump, Sneak | bottom right (Sneak toggles); Up and Down instead while flying or swimming, Exit while riding |
| Hotbar | tap a slot; hold it to drop the item. `...` beside the hotbar opens the inventory |
| Chat, Pause, View | top middle |
| Emotes | the smiley left of Chat opens a wheel of 8 lines: tap one to send it, hold one to set it to your last chat line (`touchEmotes` in horizon.txt; `game/emotes.rs`) |

| In menus and inventories | |
|---|---|
| Click | tap |
| Drag (sliders, stacks) | hold still a moment, then move |
| Scroll | a quick swipe up or down (the list follows the finger; a fling keeps it going) |
| Right click (split a stack) | tap with two fingers |
| Split a stack evenly | with a stack picked up, slide over the slots |
| Type | tap a text field: the iPhone keyboard opens |

The settings page has Bedrock's options: Touch Controls (Auto/On/Off; On also works on a
touchscreen computer), Control Scheme, Joystick (Fixed/Floating), Swap Jump/Sneak, Touch
Sensitivity, Invert Y-Axis, Button Size, Interface Opacity, the Sneak Button (toggle/hold) and
Auto-Jump. `horizon-ctl options touch` opens it. **Customize Layout...** at its top opens the
layout editor: drag any button (the joystick or D-pad, Jump, Sneak, Sprint, Hit, Use, Chat, Pause,
View, the inventory's button, the Mods button) where you want it; Reset puts the touched one back
(Reset All, with none touched); Done keeps it (`touchLayout` in `horizon-controller.txt`, as
fractions of the screen so it fits other sizes; `game/touch_editor.rs`).

Native mods hear the stick as W, A, S and D (and the buttons as their keys), so a freecam flies with
it and Keystrokes lights up; while a mod takes the movement keys (a freecam's camera flying), the
stick stops moving the player (`game/stick_keys.rs`).

Try the phone layout on a computer: `HORIZON_SAFE_AREA=150,0,150,60 horizon-client ...` and
`buttonHints:always` in `horizon-controller.txt`.

## Building (on a Mac)

1. Install Xcode, open it once, add your Apple ID (Xcode › Settings › Accounts). Note your
   **Team ID** there (a free "Personal Team" works; its apps expire after 7 days).
2. `curl https://sh.rustup.rs -sSf | sh` and `brew install xcodegen`.
3. On the iPhone: plug it in, tap *Trust*, turn on *Settings › Privacy & Security › Developer Mode*.
4. ```sh
   ios/build.sh --team YOURTEAMID --resources path/to/.local/horizon-client/26.3
   ```
   (`--resources` puts the ~700 MB of prepared files inside the app. Without it, copy that
   folder into *On My iPhone › Horizon* with the Files app and name it `resources`.)
5. First launch: *Settings › General › VPN & Device Management* › trust your Apple ID.
6. Pair a controller in *Settings › Bluetooth*, then open Horizon.

The prepared resources come from your own copy of Minecraft: Java Edition 26.3, prepared on a
computer (`horizon-prepare`, or the launcher's `versions/<tag>/.local/horizon-client/26.3`).
Never share them.

## Known gaps

- Touch controls: Freecam+ reads the keyboard's own events, so the stick doesn't fly it (Freecam and Fair
  Freecam do).
- iOS closes apps that use too much memory; keep the render distance modest (8 or less).
- No narrator or Discord presence. No Game Center or iCloud world sync: both need a paid
  developer account's entitlements, which a sideloaded build can't have.
- The log is in *On My iPhone › Horizon › logs*.
