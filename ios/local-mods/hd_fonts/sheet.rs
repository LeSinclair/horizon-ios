fn sheet(
    root: &Path,
    p: &serde_json::Value,
    sheets: &HashMap<String, Rect>,
    pixels: &[u8],
    atlas: (u32, u32),
    metrics_only: bool,
) -> std::ops::ControlFlow<HashMap<char, BitmapGlyph>> {
    use std::cell::Cell;
    use std::ops::ControlFlow;
    thread_local! {
        /// Inside the call this hook makes itself.
        static INSIDE: Cell<bool> = const { Cell::new(false) };
    }
    if INSIDE.with(Cell::get) {
        return ControlFlow::Continue(());
    }
    let file = p["file"].as_str().unwrap_or("");
    let stem = match file.strip_prefix("minecraft:").unwrap_or(file) {
        "font/ascii.png" => "ascii",
        "font/ascii_sga.png" => "ascii_sga",
        _ => return ControlFlow::Continue(()),
    };
    let folder = root.join("assets/minecraft/optifine/font");
    let png = folder.join(format!("{stem}.png")).is_file();
    let properties = std::fs::read_to_string(folder.join(format!("{stem}.properties")))
        .map(|text| horizon_optifine::Properties::parse(&text))
        .ok();
    if !png && properties.is_none() {
        return ControlFlow::Continue(());
    }
    let mut provider = p.clone();
    if png {
        // `textures/../optifine/font/<stem>.png`: not in the atlas, so read from the file.
        provider["file"] = serde_json::Value::from(format!("minecraft:../optifine/font/{stem}.png"));
    }
    INSIDE.with(|i| i.set(true));
    let mut glyphs = load_bitmap(root, &provider, sheets, pixels, atlas, metrics_only);
    INSIDE.with(|i| i.set(false));
    let Some(properties) = properties else {
        return ControlFlow::Break(glyphs);
    };
    // The sheet's characters by position (16 to a row): `width.N` names the Nth.
    let cells: Vec<char> = p["chars"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r.as_str())
        .flat_map(str::chars)
        .collect();
    let bold = properties
        .get("offsetBold")
        .and_then(|v| v.trim().parse::<f32>().ok());
    for glyph in glyphs.values_mut() {
        let glyph = match glyph {
            BitmapGlyph::Atlas(g) => g,
            BitmapGlyph::Sheet(s) => &mut s.glyph,
        };
        if let Some(bold) = bold {
            glyph.offset = bold;
        }
    }
    for (key, value) in properties.with_prefix("width.") {
        let (Ok(index), Ok(width)) = (key.trim().parse::<usize>(), value.trim().parse::<f32>())
        else {
            continue;
        };
        let Some(c) = cells.get(index) else {
            continue;
        };
        if let Some(glyph) = glyphs.get_mut(c) {
            let glyph = match glyph {
                BitmapGlyph::Atlas(g) => g,
                BitmapGlyph::Sheet(s) => &mut s.glyph,
            };
            // OptiFine's widths count the gap after the character, as vanilla's advance does.
            glyph.advance = width.clamp(0.0, 8.0);
        }
    }
    ControlFlow::Break(glyphs)
}
