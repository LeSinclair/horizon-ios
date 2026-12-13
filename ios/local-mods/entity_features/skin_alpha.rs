fn skin_alpha(width: u32, height: u32, rgba: &[u8]) -> std::ops::ControlFlow<Option<Vec<u8>>> {
    // ETF's "Allow skin transparency": a 64x64 skin keeps its see-through pixels where no vanilla
    // model face reads (the base layer's unused corners), so EMF player models that draw extra
    // parts from there (Fresh Moves' eyes, brows, lashes) show nothing instead of black boxes.
    // Every face a vanilla model draws stays opaque, as in vanilla. 64x32 skins: vanilla's path.
    if width != 64 || height != 64 || rgba.len() < 64 * 64 * 4 {
        return std::ops::ControlFlow::Continue(());
    }
    let mut img = rgba[..64 * 64 * 4].to_vec();
    // (x0, y0, x1, y1): the base-layer faces of head, body, wide arms and legs.
    const DRAWN: [(usize, usize, usize, usize); 9] = [
        (8, 0, 24, 8),    // head top/bottom
        (0, 8, 32, 16),   // head sides
        (4, 16, 12, 20),  // right leg top/bottom
        (20, 16, 36, 20), // body top/bottom
        (44, 16, 52, 20), // right arm top/bottom
        (0, 20, 56, 32),  // right leg, body, right arm sides
        (20, 48, 28, 52), // left leg top/bottom
        (36, 48, 44, 52), // left arm top/bottom
        (16, 52, 48, 64), // left leg, left arm sides
    ];
    for (x0, y0, x1, y1) in DRAWN {
        for y in y0..y1 {
            for x in x0..x1 {
                img[(y * 64 + x) * 4 + 3] = 255;
            }
        }
    }
    std::ops::ControlFlow::Break(Some(img))
}
