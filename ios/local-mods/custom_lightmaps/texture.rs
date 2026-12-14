fn texture(
    renderer: &mut Renderer,
    encoder: &mut wgpu::CommandEncoder,
    sky: &Sky,
    darkness: f32,
    gamma: f32,
    night_vision: f32,
    flicker: f32,
    boss_darken: f32,
) -> std::ops::ControlFlow<()> {
    let Some(mut pixels) =
        hz_lightmap::pixels(sky, darkness, gamma, night_vision, flicker, boss_darken)
    else {
        return std::ops::ControlFlow::Continue(());
    };
    if renderer.fullbright {
        pixels.fill(255);
    }
    if pixels == renderer.lightmap_pixels && renderer.lightmap_uploaded {
        return std::ops::ControlFlow::Break(());
    }
    renderer.uploads.texture(
        encoder,
        wgpu::TexelCopyTextureInfo {
            texture: &renderer.lightmap,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        16,
        16,
        &pixels,
    );
    renderer.lightmap_pixels = pixels;
    renderer.lightmap_uploaded = true;
    std::ops::ControlFlow::Break(())
}
