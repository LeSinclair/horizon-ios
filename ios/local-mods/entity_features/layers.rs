fn layers(name: &str) -> std::ops::ControlFlow<String> {
    use std::ops::ControlFlow::{Break, Continue};
    // The baby happy ghast's gear has models of its own, not the adult's on a baby.
    if matches!(name, "happy_ghast_baby_harness" | "happy_ghast_baby_ropes") {
        return Break(format!("{name}#main"));
    }
    // Babies go through the adult's name (`zombie_baby_helmet` -> `zombie_helmet`).
    if name.contains("_baby") {
        return Continue(());
    }
    // `<model>_helmet` etc.: the armour layers of the model (`zombie#helmet`).
    for slot in ["helmet", "chestplate", "leggings", "boots"] {
        if let Some(model) = name.strip_suffix(slot).and_then(|m| m.strip_suffix('_'))
            && !model.is_empty()
        {
            return Break(format!("{model}#{slot}"));
        }
    }
    // The horses' saddles (pig, strider and nautilus are in Horizon's own table).
    if let Some(model) = name.strip_suffix("_saddle")
        && matches!(model, "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse" | "camel" | "camel_husk")
    {
        return Break(format!("{model}#saddle"));
    }
    Continue(())
}
