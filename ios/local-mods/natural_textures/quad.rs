fn quad(
    mesher: &Mesher<'_>,
    out: &mut SectionMesh,
    solid_leaves: bool,
    tile: TileLayer,
    v: &mut [TerrainVertex; 4],
    by_sprite: bool,
    tint: Option<u32>,
) -> std::ops::ControlFlow<()> {
    match crate::mesher::hz_natural::quad(tile, v, by_sprite) {
        Some(Some(other)) => {
            mesher.quad_as(out, solid_leaves, other, *v, by_sprite, tint);
            std::ops::ControlFlow::Break(())
        }
        Some(None) => std::ops::ControlFlow::Break(()),
        None => std::ops::ControlFlow::Continue(()),
    }
}
