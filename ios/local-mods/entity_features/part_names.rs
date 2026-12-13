fn part_names(model: &str, part: &str) -> std::ops::ControlFlow<String> {
    let equine = |m: &str| {
        let base = m
            .strip_suffix("_armor")
            .or_else(|| m.strip_suffix("_saddle"))
            .unwrap_or(m);
        matches!(base, "horse" | "donkey" | "mule" | "skeleton_horse" | "zombie_horse")
    };
    let to = match (model, part) {
        // GuardianModel's root is the head: OptiFine's `body`.
        ("guardian" | "elder_guardian", "body") => "head",
        ("happy_ghast_harness", "body") => "harness",
        ("salmon" | "salmon_small" | "salmon_large", "tail") => "back_fin",
        ("salmon" | "salmon_small" | "salmon_large", "fin_back_1") => "top_front_fin",
        ("salmon" | "salmon_small" | "salmon_large", "fin_back_2") => "top_back_fin",
        ("wolf" | "wolf_armor", "mane") => "upper_body",
        ("puffer_fish_small", "tail") => "back_fin",
        ("puffer_fish_small", "eye_right") => "right_eye",
        ("puffer_fish_small", "eye_left") => "left_eye",
        ("tropical_fish_pattern_a" | "tropical_fish_pattern_b", "fin_top" | "fin_back") => {
            "top_fin"
        }
        (m, "neck") if equine(m) && m.contains('_') => "head_parts",
        (m, "mouth") if equine(m) && m.contains('_') => "upper_mouth",
        _ => return std::ops::ControlFlow::Continue(()),
    };
    std::ops::ControlFlow::Break(to.to_owned())
}
