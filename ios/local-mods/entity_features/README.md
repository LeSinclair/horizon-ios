# Entity Features (ETF + EMF in Rust)

Written from the Entity Texture Features / Entity Model Features docs (skin guide, OptiFine CEM names), not
their Java source. Horizon already draws OptiFine random/emissive textures and CEM models; this mod adds what
packs like Fresh Animations and ETF skins still missed.

## Player skins (ETF)
`store.rs` hooks `Game::store_skin`. A downloaded 64×64 skin with the ETF marker (top-left 4×4 at 0,16) gets:
- **Emissive**: a magenta marker choice picks feature box n (56..64, 16+8(n−1)); skin pixels with a colour from
  that box glow (`#etf_e` sprite → Horizon's emissive overlay, full bright).
- **Blinking**: choice #1 = type 1–5 (whole face from 0,0/24,0 + hat 32,0/56,0, or eye lines from 12,16/36,16 at
  the row picked by choice #4); `#etf_blink` / `#etf_blink2` sprites → Horizon's blink table.
Logic + 4 tests: `etf_skins.rs` (a pub module in horizon-optifine's emissive.rs). Checked against the guide's
example skins (alex, robot, ghost, slime, chicken, coat, blink options): all detected as intended.

- **Skin transparency** (`skin_alpha.rs`, ETF's "Allow skin transparency"): 64x64 skins keep see-through pixels
  outside the vanilla faces (Horizon made the whole base layer opaque → Fresh Moves' eyes were black boxes).

## Models (EMF)
- `part_names.rs`: OptiFine → vanilla part names the renderer lacked (guardian body, salmon fins, wolf mane,
  pufferfish, tropical fish fins, horse armour/saddle neck+mouth, happy ghast harness).
- `layers.rs`: `<mob>_helmet|chestplate|leggings|boots`, `<horse…>_saddle`, happy ghast baby harness/ropes.
- `gliding_name.rs` / `gliding_value.rs`: the `is_gliding` animation variable.

## Not done (renderer has no such layer/model yet)
Cape and elytra CEM, wolf collar, warm/cold pig + chicken variants, mob heads, spider `body2`, villager baby
bodywear, piglin baby jacket, per-part `.jem` textures, `render.*` variables; ETF enchant glint, jacket,
villager nose, transparency on drawn faces and skins other than 64×64.

## Test
`./dev.py check entity_features` → `./dev.py test entity_features` (2026-12-10: all pass except horizon-client-render, which segfaults in parallel and fails 2 frame-gen interpolation float checks; code this mod doesn't touch)
