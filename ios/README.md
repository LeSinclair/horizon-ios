# Horizon on iPhone and iPad (experimental)

An unofficial iOS build of Horizon, played with **touch controls** or a **controller**. It compiles
for `aarch64-apple-ios` (checked on Linux with `cargo check`); it has not been run on a device yet.

## What's in it

| Part | Where |
|---|---|
| Controllers through Apple's GameController framework (gilrs has no iOS backend): PS5/PS4, Xbox, Switch Pro, MFi | `crates/horizon-ios`, fed into `game/pad.rs` |
| Game folder = the app's Documents (shown in Files: *On My iPhone › Horizon*): saves, options, logs | `main.rs` `ios_folders` |
| Prepared resources from `Documents/resources/` or inside the app | `game.rs` `GameOptions::parse` |
| The world fills the screen; the GUI keeps to the safe area (notch / Dynamic Island, home indicator) | `hud.rs` `set_safe_area`, `hud.wgsl`, `window.rs` `safe_area_insets` |
| No status bar, home indicator hidden, edge swipes need a second swipe | `window.rs` `ios_attributes` |
| Metal only; no Vulkan/OpenGL, no X11/Wayland clipboard | `cfg(target_vendor = "apple")` in horizon-hdr and the renderer |
| Touch controls after Bedrock Edition's (see below) | `horizon-client-input/src/touch.rs` (gestures, tested), `game/touch.rs` (glue, drawing) |
| Button hints after Java Edition's controller mods: Controllable's bar along the bottom of menus, MidnightControls' action indicators beside the hotbar | `pad_hints.rs`, `game/pad_menu.rs` `draw_pad_hints`; `buttonHints:off\|menus\|always` in `horizon-controller.txt` (default `always` on iOS, `off` elsewhere) |

Horizon's existing controller UI does the rest: focus navigation through every screen (or a
virtual pointer), its on-screen keyboard for text fields, and button glyphs in the controller's
own symbols.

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

| In menus and inventories | |
|---|---|
| Click | tap |
| Drag (sliders, stacks) | hold still a moment, then move |
| Scroll | a quick swipe up or down |
| Right click (split a stack) | tap with two fingers |
| Type | tap a text field: the iPhone keyboard opens |

The settings page has Bedrock's options: Touch Controls (Auto/On/Off; On also works on a
touchscreen computer), Control Scheme, Joystick (Fixed/Floating), Swap Jump/Sneak, Touch
Sensitivity, Invert Y-Axis, Button Size, Interface Opacity, the Sneak Button (toggle/hold) and
Auto-Jump. `horizon-ctl options touch` opens it.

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

- Touch controls: no layout editor (Bedrock's "Customize Touch Controls"), no emotes, and the
  button labels are text, not Bedrock's icons.
- iOS closes apps that use too much memory; keep the render distance modest (8 or less).
- No system clipboard, narrator, Discord presence or opening links.
- Untested on a device: expect fixes after the first run (the log is in
  *On My iPhone › Horizon › logs*).
