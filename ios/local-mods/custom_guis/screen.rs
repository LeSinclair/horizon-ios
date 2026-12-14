fn screen(game: &mut crate::game::Game<'_>) {
    use crate::game::stations::Kind;
    let block = game
        .container
        .map(|k| game.res.facts().get(game.world.block(k.0, k.1, k.2)).name.clone());
    let full = block.as_deref().unwrap_or("");
    let bare = full.strip_prefix("minecraft:").unwrap_or(full);
    let container = if let Some(station) = game.station.as_ref() {
        match station.kind {
            Kind::Enchanting => "enchantment",
            Kind::Anvil => "anvil",
            Kind::Grindstone => "grindstone",
            Kind::Smithing => "smithing",
            Kind::Stonecutter => "stonecutter",
            Kind::Merchant => "villager",
            Kind::Beacon => "beacon",
            Kind::Cartography => "cartography_table",
            Kind::Loom => "loom",
        }
    } else if game.mount_active() {
        "horse"
    } else if game.creative_inventory_open() {
        "creative"
    } else if block.is_some() {
        match bare {
            b if b.ends_with("shulker_box") => "shulker_box",
            b if b.ends_with("chest") => "chest",
            "dispenser" | "dropper" => "dispenser",
            "crafting_table" => "crafting",
            "enchanting_table" => "enchantment",
            b if b.ends_with("anvil") => "anvil",
            "furnace" | "blast_furnace" | "smoker" | "hopper" | "brewing_stand" | "barrel"
            | "crafter" | "beacon" | "grindstone" | "stonecutter" | "loom"
            | "cartography_table" => bare,
            _ => "",
        }
    } else if game.craft_size == 3 {
        "crafting"
    } else {
        "inventory"
    };
    let entity = game
        .container
        .and_then(|k| game.world.block_entities.get(&k));
    let levels = match entity {
        Some(BlockEntity::Beacon(b)) => Some(b.levels),
        _ => None,
    };
    let custom = game
        .remote_menu_title()
        .map(|t| t.plain())
        .or_else(|| Some(game.container_title(String::new())))
        .filter(|n| !n.is_empty());
    let feet = game
        .player
        .as_ref()
        .map(|p| [p.position.x, p.position.y, p.position.z]);
    let biome = feet.map(|p| game.biome_at(p).to_owned());
    let context = horizon_client::hud::hz_guis::Context {
        container,
        block: bare,
        name: custom,
        biome,
        y: feet.map(|p| p[1].floor() as i32),
        large: game.chest_rows().is_some_and(|rows| rows > 3),
        levels,
    };
    horizon_client::hud::hz_guis::apply(&mut game.gui.atlas, &context);
}
