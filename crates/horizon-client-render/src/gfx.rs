//! GPU renderer for streamed terrain sections, sky, block outline and HUD.
//! Section origins are supplied relative to the camera each frame so large
//! world coordinates keep full precision.
use crate::{
    Result, environment::Sky, graphics::GraphicsApi, hud::{HudBatch, HudRenderer},
    mesher::{SectionMesh, Sides, TerrainVertex, Vertex},
    section_mask::SectionMask, sprites::SpriteAnimation,
};
use glam::{DVec3, Mat4, Vec3, Vec4};
use std::{collections::HashMap, path::PathBuf, sync::Arc, time::Instant};
use wgpu::util::DeviceExt;
use winit::window::Window;
const CRUMBLING_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Dst,
        dst_factor: wgpu::BlendFactor::Src,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE,
};
/// `TerrainVertex` for `vs_terrain`: position, UV, layer, light, colour.
const TERRAIN_ATTRIBUTES: [wgpu::VertexAttribute; 5] = wgpu::vertex_attr_array![
    0 => Float32x3, 1 => Uint16x2, 2 => Uint16, 4 => Uint8x2, 3 => Unorm8x4
];
/// entity.wgsl after the OverlayTexture constants it reads.
fn entity_shader() -> String {
    crate::overlay::wgsl_constants() + include_str!("entity.wgsl")
}
#[cfg(test)]
mod crumbling_tests;
mod entity_batch;
mod entity_outline;
mod weather;
use entity_batch::EntityBatch;
pub use entity_batch::{
    DRAGON_RAYS_OVERLAY, ENERGY_SWIRL_OVERLAY, OIT_ENTITY, SHADOW_OVERLAY,
    TEXT_POLYGON_OFFSET_OVERLAY, TRANSLUCENT_GLINT_ITEM_OVERLAY,
    TRANSLUCENT_ITEM_OVERLAY, TRANSLUCENT_PARTICLE_OVERLAY, WATER_MASK_OVERLAY, mark_oit,
};
pub use view::{View, ViewSet};
/// Window.getAppropriateLineWidth, in framebuffer pixels.
pub fn outline_width(width: u32) -> f32 {
    2.5f32.max(width as f32 / 1920.0 * 2.5)
}
/// ScreenSize, stroke width and ProjectionType.PERSPECTIVE layering.
pub fn outline_params(width: u32, height: u32) -> [f32; 4] {
    [width as f32, height.max(1) as f32, outline_width(width), 1.0 - 1.0 / 4096.0]
}
/// Camera-relative segment endpoints; no shape expansion in vanilla 26.3.
pub fn outline_vertices(edges: &[[f64; 6]], camera: glam::DVec3) -> Vec<[f32; 6]> {
    edges
        .iter()
        .map(|e| std::array::from_fn(|i| (e[i] - camera.to_array()[i % 3]) as f32))
        .collect()
}
/// Whether the renderer should initialize its GPU occlusion pass.
///
/// Software adapters spend more time running the culling pass than drawing
/// the sections it removes. Keep the pass available for explicit A/B checks,
/// while leaving hardware adapters on the existing default.
fn gpu_culling_requested(info: &wgpu::AdapterInfo, env: Option<&str>) -> bool {
    env != Some("0") && (env.is_some() || info.device_type != wgpu::DeviceType::Cpu)
}
mod animate;
mod arena;
pub mod compositor;
mod cull;
mod end_sky;
mod flat;
mod frame_gen;
mod hdr;
mod hdr_stats;
pub use hdr::Calibration as HdrCalibration;
pub mod block_light;
pub mod lightning;
mod lod;
mod native_material;
mod native_pack;
mod native_post;
pub mod native_render;
mod native_shadow;
mod native_sky;
mod occlusion;
mod oit;
mod oit_features;
mod pack_atlas;
mod pack_center;
pub mod pack_draw;
mod pack_entities;
mod pack_hand;
mod pack_images;
mod pack_post;
mod pack_shadow;
mod pack_sky;
mod pack_textures;
pub(crate) mod pack_timing;
pub mod pack_uniforms;
mod pack_weather;
mod page_runs;
pub mod panorama;
mod readback;
mod resident;
mod stars;
mod sunrise_fan;
mod timing;
pub mod translucency;
pub(crate) mod upload;
mod view;
mod wgsl_prefix;
mod world_post;
/// A section's instance: its camera-relative origin and, in `w`, the step of
/// its fixed-point UVs (`terrain.wgsl`'s `terrain_uv`).
/// The world pass again after occlusion culling's test: it loads both
/// targets (phase 2 draws over phase 1, reading the test's results).
/// `LevelRenderer.addSkyPass`: fluids and camera effects block the sky pass.
fn sky_open(frame: &Frame) -> bool {
    !frame.sky_blocked
}
/// The Overworld-style sky (disc, sunset, stars, void) draws this frame.
fn sky_visible(frame: &Frame) -> bool {
    !frame.title && frame.skybox && sky_open(frame)
}
fn world_pass_after_culling<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    depth: &wgpu::TextureView,
    keep_depth: bool,
    timing: Option<&mut pack_timing::PassTiming>,
    name: &str,
) -> wgpu::RenderPass<'e> {
    encoder
        .begin_render_pass(
            &wgpu::RenderPassDescriptor {
                label: Some("Horizon world, after culling"),
                timestamp_writes: timing.and_then(|t| t.writes(name)),
                color_attachments: &[
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        resolve_target: None,
                        depth_slice: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Load,
                            store: wgpu::StoreOp::Store,
                        },
                    }),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: if keep_depth {
                            wgpu::StoreOp::Store
                        } else {
                            wgpu::StoreOp::Discard
                        },
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            },
        )
}
/// A section's instance: its camera-relative origin and its UV step, negated
/// past its fade code while it fades in over far terrain (`lod::instance`).
fn section_instance(origin: [f32; 3], fade: u32, visibility: f32) -> [f32; 4] {
    let step = 1.0 / crate::mesher::UV_STEPS;
    [
        origin[0],
        origin[1],
        origin[2],
        if fade == 0 {
            let faded = ((1.0 - visibility) * 8_388_608.0)
                .round()
                .clamp(0.0, 8_388_607.0) as u32;
            f32::from_bits(step.to_bits() | faded)
        } else {
            -(fade as f32 + step)
        },
    ]
}
/// `SectionRenderDispatcher.RenderSection.getVisibility`: how far through its fade-in a section
/// uploaded `elapsed_ms` ago is.
fn chunk_visibility(elapsed_ms: u64, fade_ms: u64) -> f32 {
    if elapsed_ms >= fade_ms { 1.0 } else { elapsed_ms as f32 / fade_ms as f32 }
}
/// `Util.toMillis`: `Mth.floor(seconds * 1000.0)`.
fn fade_millis(seconds: f32) -> u64 {
    (f64::from(seconds) * 1000.0).floor().max(0.0) as u64
}
/// `LevelRenderer.CHUNK_VISIBILITY_THRESHOLD`: a section's block entities wait for it.
const CHUNK_VISIBILITY_THRESHOLD: f32 = 0.3;
/// A new value for `Renderer::block_entity_revision`.
fn next_block_entity_revision() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    fog_color: [f32; 4],
    fog: [f32; 4],
    sky_color: [f32; 4],
    misc: [f32; 4],
    inverse_view: [[f32; 4]; 4],
    sunrise: [f32; 4],
    sun: [f32; 4],
    /// x: sky fog end, y: cloud fog end, z: dark disc (camera below the horizon),
    /// w: the glint strength (`GlintAlpha`).
    fog_ends: [f32; 4],
    /// Atlas rects (u0, v0, width, height) of end_sky.png and end_portal.png.
    end_portal_sprites: [[f32; 4]; 2],
    /// x: vanilla's `GameTime` uniform; y: nether cardinal lighting; z: how many
    /// `dynamic_lights` are set; w: the glint scroll clock (`Glint::scroll_ticks`).
    time: [f32; 4],
    /// Atlas rect of a destroy stage (entity.wgsl takes only its size: every stage's is the same,
    /// and each crack carries its own stage's origin).
    crumbling_sprite: [f32; 4],
    /// Framebuffer size, selection stroke width, perspective layering scale.
    outline_params: [f32; 4],
    /// Horizon Extras' dynamic lights: camera-relative position and level (`dynamic_light`).
    dynamic_lights: [[f32; 4]; crate::dynamic_light::MAX],
    colored_lights: [crate::dynamic_light::Colored; crate::dynamic_light::MAX],
    colored_count: [u32; 4],
    emissive_layers: [[u32; 4]; crate::native_emissive::MAX],
    emissive_count: [u32; 4],
    /// The sunrise fan's triangles as the sky shader tests them (`sunrise_fan::normals`).
    sunrise_fan: [[f32; 4]; 2 * sunrise_fan::TRIANGLES],
    /// x: `Options.textureFiltering` (0 none, 1 RGSS, 2 anisotropic); y: the sprite arrays' width.
    filtering: [f32; 4],
}
pub type SectionKey = (i32, i32, i32);
/// The water mirror's targets: the world as a camera mirrored about the water plane sees
/// it, at half the world's resolution (the material stage's `reflection`).
struct MirrorTarget {
    size: [u32; 2],
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
}
struct SectionGpu {
    /// Arena page and first vertex in it: solid quads, then translucent ones.
    page: u32,
    start: u64,
    solid: u32,
    /// Where the solid quads' buckets by facing side end (`mesher::Sides`).
    sides: Sides,
    translucent: u32,
    sort: translucency::SortState,
    sorted_indices: Option<(u32, u64)>,
    /// Its id for flat draws (`flat::Flat::add`), when they are on.
    flat_id: Option<u32>,
    /// When it began to fade in over the far terrain it replaces, which
    /// stays whole behind it until then: a section new where far tiles are
    /// drawn. Meshed again, it stays as it was.
    fading: Option<std::time::Instant>,
    /// When it began to fade out, its column gone over far terrain that
    /// stays behind it (`Renderer::leave_section`); released once it has.
    leaving: Option<std::time::Instant>,
    /// Animated sprite layers present in this section.
    animated_layers: Box<[u16]>,
}
/// Extracts the animated sprite layers present in a section mesh. Meshing
/// records the distinct layers, so uploading does not rescan every vertex.
pub(crate) fn collect_animated_layers(
    mesh: &SectionMesh,
    is_animated: impl Fn(u16) -> bool,
) -> Box<[u16]> {
    mesh.sprite_layers.iter().copied().filter(|&layer| is_animated(layer)).collect()
}
impl SectionGpu {
    /// Its fade code this frame (`lod::fade_code`), 0 once whole. `retiring`:
    /// its column has left the render distance, far terrain is coming in
    /// under it (`lod::HELD`).
    fn fade(&self, now: std::time::Instant, retiring: bool) -> u32 {
        match self.leaving {
            Some(since) => lod::fade_out_code(since, 0, now),
            None if retiring => lod::HELD,
            None => {
                self.fading
                    .and_then(|since| lod::fade_code(Some(since), 0, now))
                    .unwrap_or(0)
            }
        }
    }
}
/// Line segments the hit outline can hold.
const MAX_OUTLINE_EDGES: u64 = 256;
/// Staging buffer size for section meshes: a frame of uploads while
/// exploring fits in a few.
const SECTION_UPLOAD_CHUNK: u64 = 4 << 20;
/// Section copies are submitted early past this many staged bytes, which
/// bounds the staging memory frames that are not drawn can hold.
const SECTION_COPY_LIMIT: u64 = 64 << 20;
pub struct Frame<'a> {
    pub camera: DVec3,
    pub yaw: f32,
    pub pitch: f32,
    pub fov_degrees: f32,
    /// The camera entity's eye and view rotation (yaw, pitch): the camera's own except in a
    /// third-person view.
    pub eye: DVec3,
    pub eye_rotation: [f32; 2],
    /// The camera is the entity's eye: no third-person view.
    pub first_person: bool,
    /// The `GameRenderer.bobHurt`/`bobView` pose multiplied into the
    /// projection (`crate::camera::bob_matrix`).
    pub bob: Mat4,
    /// The spinning effect multiplied into the level's projection only
    /// (`crate::camera::spinning_effect_matrix`), not the hand's.
    pub spin: Mat4,
    pub sky: Sky,
    /// Block edits and chunk membership that can change the shader pack's shadow map.
    pub shadow_scene_revision: (u64, u64),
    /// Opt-in reuse of the shader pack's last shadow map when the key still matches
    /// (`horizon-graphics.txt` `shadowCache`; off by default).
    pub shadow_cache: bool,
    /// Iris's Max Shadow Distance, in blocks: how far a pack's shadow pass draws when the pack
    /// sets no `shadowDistanceRenderMul` (0: no shadows drawn).
    pub pack_shadow_distance: f32,
    /// Render distance in blocks (fog end).
    pub distance: f32,
    /// Full-detail terrain distance in blocks; distant LODs bypass the cave graph.
    pub detail_distance: f32,
    /// `Camera.depthFar`: the far plane (`crate::camera::depth_far`).
    pub depth_far: f32,
    pub underwater: bool,
    /// The y of the horizontal water plane around the camera, in world blocks, while one
    /// of Horizon's own packs reads the water mirror (`Game::water_plane`,
    /// `Renderer::wants_water_plane`).
    pub water_plane: Option<f32>,
    /// Skip sections the camera cannot see through open faces (vanilla's
    /// occlusion graph; off in spectator-like views inside blocks).
    pub cave_culling: bool,
    /// Title screen: only the dedicated panorama cube map and the HUD.
    pub title: bool,
    /// Lava, powder snow, blindness or darkness blocks the sky pass.
    pub sky_blocked: bool,
    /// Dimensions without a skybox (the Nether) clear to the fog colour.
    pub skybox: bool,
    /// The End: clear to black and draw the resident sky box behind the world.
    pub end_sky: bool,
    /// End sky atlas bounds (u0, v0, u1, v1); absent when the sprite is missing.
    pub end_sky_sprite: Option<[f32; 4]>,
    /// Environmental fog start/end (Nether 10..96), if any.
    pub environment_fog: Option<(f32, f32)>,
    pub water_fog: [f32; 3],
    /// `FogRenderer.setupFog` result; replaces the underwater/environment fields when set.
    pub fog: Option<crate::fog::FogData>,
    /// Camera eye below the horizon height and not under water (`shouldRenderDarkDisc`).
    pub dark_disc: bool,
    /// The hit block outline as line segments (from, to) in world space.
    pub outline: Vec<[f64; 6]>,
    /// `BlockOutlineRenderState.isTranslucent`: draw after translucent terrain.
    pub outline_after_terrain: bool,
    /// `BlockOutlineRenderState.highContrast`: a thick black outline under a bright one.
    pub outline_high_contrast: bool,
    /// `lines` with a colour and pixel width (`gizmos::camera_relative`):
    /// the fishing line and debug gizmos, depth tested, then gizmos drawn
    /// over everything.
    pub debug_lines: &'a [[f32; 8]],
    pub debug_lines_on_top: &'a [[f32; 8]],
    /// `DebugCrosshairRenderer`'s axes, camera relative like `debug_lines`:
    /// drawn after the hand at its projection, without the bob or fog.
    pub debug_crosshair: &'a [[f32; 8]],
    pub hud: &'a HudBatch,
    /// `GlintAlpha` (accessibility Glint Strength); the entity shader uses it
    /// for held/world items, independent of what the HUD batch last drew.
    pub glint_alpha: f32,
    /// The glint scroll clock (`Glint::scroll_ticks`): entity.wgsl's
    /// `ARMOR_ENTITY_GLINT_TEXTURING` phase.
    pub glint_ticks: f32,
    /// CardinalLighting.Type.NETHER, otherwise DEFAULT.
    pub nether_lighting: bool,
    /// Camera-relative entity geometry textured from the shared atlas.
    pub entities: &'a [Vertex],
    /// Which entity `entities`' vertices belong to: (first vertex, entity id), each run up
    /// to the next; id 0 for none. Frame generation follows these entities' own motion.
    pub entity_motion: &'a [(u32, u64)],
    /// The glowing entities' silhouettes in their team colours (`OutlineBufferSource`),
    /// outlined through walls after the hand.
    pub glowing: &'a [Vertex],
    /// Runs of `entities` by entity, while a shader pack draws them (`pack_draw::EntitySpan`).
    pub entity_spans: &'a [pack_draw::EntitySpan],
    pub weather: &'a [crate::weather::Vertex],
    pub weather_time: crate::weather::Time,
    /// Horizon Extras' dynamic lights, nearest first (`dynamic_light::select`); empty when off.
    pub dynamic_lights: &'a [[f32; 4]],
    pub colored_lights: &'a [crate::dynamic_light::Colored],
    pub emissive_layers: &'a [[u32; 4]],
    /// Cloud mesh inputs; geometry and GPU storage are retained by the renderer.
    pub clouds: Option<crate::clouds::Input<'a>>,
    /// Retained lightning bolts, drawn before the other additive entities.
    pub lightning: lightning::Input<'a>,
    /// Additive translucent geometry after lightning (dragon rays).
    pub additive: &'a [Vertex],
    /// Name tags over everything, without depth (`TEXT_SEE_THROUGH`).
    pub see_through: &'a [Vertex],
    /// Opaque entity quads only a native pack's shadow pass draws (the local player in first
    /// person).
    pub shadow_only: &'a [Vertex],
    /// Camera-relative sun and moon, or the animated End flash (additive,
    /// behind everything and after the resident End sky box).
    pub celestial: &'a [Vertex],
    /// The stars, drawn from their static buffer after the sun and moon:
    /// the sky's rotation (camera-relative world from star space) and the
    /// star brightness.
    pub stars: Option<(Mat4, f32)>,
    /// First-person hand and held item, drawn after clearing depth.
    pub hand: &'a [Vertex],
    /// `CameraRenderState.hudFov`: the hand's own field of view
    /// (`GameRenderer.render3dHud`).
    pub hand_fov_degrees: f32,
    /// Full-screen camera effects drawn over the world and hand, under the HUD.
    pub screen: &'a [crate::screen_effects::ScreenQuad],
    /// What a shader pack's uniforms need from the game.
    pub pack: pack_uniforms::PackInputs,
    /// The world border wall, when near enough to be drawn.
    pub border: Option<BorderDraw>,
    pub game_time: f32,
    /// `GlobalSettingsUniform` GameTime: (game time % 24000 + partial tick) / 24000.
    pub shader_game_time: f32,
    /// Atlas rects (u0, v0, width, height) of end_sky.png and end_portal.png
    /// (`rendertype_end_portal`'s Sampler0 and Sampler1).
    pub end_portal_sprites: [[f32; 4]; 2],
    /// A destroy-stage sprite: projected UVs repeat inside a rect of this size, from the
    /// origin each crack vertex carries (`breaking::stage_light`).
    pub crumbling_sprite: [f32; 4],
    pub ticks: u64,
    /// The darkness effect on the lightmap: the brightness it takes off the
    /// gamma option and the pulsing scale subtracted from the light.
    pub darkness: (f32, f32),
    /// Night vision (or conduit water vision) intensity on the lightmap.
    pub night_vision: f32,
    /// Torch flicker added to the block light factor of 1.4.
    pub block_flicker: f32,
    /// `lightmap.fsh` BossOverlayWorldDarkeningFactor (a wither's bar).
    pub boss_darken: f32,
    /// `Screen.extractBlurredBackground`: blur the frame by this radius
    /// (`menuBackgroundBlurriness`) before the screen is drawn over it.
    pub menu_blur: Option<f32>,
    /// `Options.chunkSectionFadeInTime`, in seconds: how long a section takes to fade in once
    /// uploaded (0 draws it whole at once).
    pub chunk_fade: f32,
    /// `GameRenderer.requestedPostEffects`: the chains that run over the world.
    pub post_effects: crate::post_chain::Request<'a>,
}
/// One frame of the world border wall (`WorldBorderRenderer.render`).
#[derive(Clone, Debug)]
pub struct BorderDraw {
    /// The cached wall buffer; uploaded only when `rebuilt`.
    pub vertices: [crate::border_render::BorderVertex; 16],
    pub rebuilt: bool,
    pub transforms: crate::border_render::BorderTransforms,
    /// Walls to draw (indices of four-vertex quads), nearest first.
    pub sides: Vec<usize>,
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BorderUniform {
    color: [f32; 4],
    offset: [f32; 4],
}
/// A frame to save as a PNG: F2's screenshot, an agent's `game_screenshot`,
/// or the icon the Select World list shows.
pub struct ScreenshotRequest {
    pub path: PathBuf,
    /// `GameRenderer.takeAutoScreenshot`: centre-crop the frame to a square
    /// and average it down to this size. `None` saves the frame as drawn.
    pub size: Option<[u32; 2]>,
    /// F2's: drawn at the game's resolution (Resolution Scale above 100%) times
    /// `Renderer::screenshot_quality`, not the window's.
    pub scaled: bool,
}
pub struct Renderer {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    /// The window's swapchain; `None` when rendering offscreen (`--offscreen`).
    surface: Option<wgpu::Surface<'static>>,
    /// The surface `release_surface` set aside for the renderer that replaces
    /// this one on the same device: reused, not created again, as a new
    /// surface for the window can come back lost (Wayland on Mesa).
    spare_surface: std::sync::Mutex<Option<wgpu::Surface<'static>>>,
    /// The offscreen colour target, sized like `config`.
    offscreen: Option<wgpu::Texture>,
    /// Offscreen submissions still on the GPU: at most two frames run ahead.
    in_flight: std::collections::VecDeque<wgpu::SubmissionIndex>,
    /// Splitscreen: the caller waits for the GPU once every player has submitted
    /// (`wait_in_flight`), so one player's work overlaps the GPU drawing another's.
    pub paced_elsewhere: bool,
    /// Which steps of the first frame on this device still go to the log
    /// (see `startup_step`).
    first_frame: FirstFrame,
    gpu_timer: Option<timing::GpuTimer>,
    /// GPU frame times (ms) read back since the caller last drained them.
    pub gpu_times: Vec<f32>,
    /// The last lightmap written, RGBA rows of sky level by block level
    /// (F3+4 shows it).
    pub lightmap_pixels: [u8; 16 * 16 * 4],
    /// Time the last `render` spent blocked on the GPU or the display
    /// (acquiring, presenting, offscreen pacing), excluded from CPU time.
    pub last_wait: std::time::Duration,
    /// CPU time of the last `render`, waits excluded.
    pub last_encode: std::time::Duration,
    /// What the system says about the window's display, watched only while HDR output
    /// is on; before `window`, so it's dropped first.
    display: DisplayWatch,
    /// The watch was just made: the settings' Auto values take what it reported.
    display_fresh: bool,
    window: Arc<Window>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Set by the device's lost callback. wgpu reports nothing else when an
    /// operation fails on a lost device (no error scope sees it).
    device_lost: Arc<std::sync::atomic::AtomicBool>,
    pub config: wgpu::SurfaceConfiguration,
    solid: wgpu::RenderPipeline,
    translucent: wgpu::RenderPipeline,
    /// Flat section draws (`flat`), where multi-draw is emulated.
    flat: Option<flat::Flat>,
    /// `flat` draws this frame's sections (off: the per-section draws).
    flat_on: bool,
    /// Occlusion culling of solid section draws, where the GPU's instance
    /// counts reach a multi-draw's entries (Vulkan, Metal).
    cull: Option<cull::Cull>,
    cull_on: bool,
    /// Solid quads facing away from the eye are left out (`mesher::Sides`).
    sides_on: bool,
    sky: wgpu::RenderPipeline,
    dark_disc: wgpu::RenderPipeline,
    lines: wgpu::RenderPipeline,
    lines_secondary: wgpu::RenderPipeline,
    /// Gizmo lines (`RenderTypes.linesTranslucentNoDepthWrite`) and the
    /// always-on-top ones.
    debug_lines: wgpu::RenderPipeline,
    debug_lines_on_top: wgpu::RenderPipeline,
    debug_line_buffer: wgpu::Buffer,
    debug_line_capacity: u64,
    /// The terrain resources with the debug crosshair's projection
    /// (`crosshair_globals`).
    crosshair_group: wgpu::BindGroup,
    crosshair_globals: wgpu::Buffer,
    /// The water mirror: its solid terrain pipeline, its camera's globals and their group,
    /// and its targets once drawn.
    solid_mirror: wgpu::RenderPipeline,
    mirror_globals: wgpu::Buffer,
    mirror_group: wgpu::BindGroup,
    mirror: Option<MirrorTarget>,
    entity_pipeline: wgpu::RenderPipeline,
    hdr_mark_pipeline: wgpu::RenderPipeline,
    hdr_mark_lightning_pipeline: wgpu::RenderPipeline,
    weather: weather::Weather,
    crumbling_pipeline: wgpu::RenderPipeline,
    shadow_blob_pipeline: wgpu::RenderPipeline,
    translucent_item_pipeline: wgpu::RenderPipeline,
    /// `RenderPipelines.WATER_MASK`: depth writes only, no colour.
    water_mask_pipeline: wgpu::RenderPipeline,
    cloud_pipeline: wgpu::RenderPipeline,
    cloud_mesh: crate::clouds::Mesh,
    cloud_buffer: wgpu::Buffer,
    cloud_capacity: u64,
    cloud_uniform: wgpu::Buffer,
    cloud_group: wgpu::BindGroup,
    additive_pipeline: wgpu::RenderPipeline,
    dragon_rays_pipeline: wgpu::RenderPipeline,
    /// `RenderPipelines.ENERGY_SWIRL`: additive, unlit, the sprite repeated within itself.
    energy_swirl_pipeline: wgpu::RenderPipeline,
    lightning_pipeline: wgpu::RenderPipeline,
    lightning: lightning::Renderer,
    see_through_pipeline: wgpu::RenderPipeline,
    text_polygon_offset_pipeline: wgpu::RenderPipeline,
    celestial_pipeline: wgpu::RenderPipeline,
    celestial_buffer: wgpu::Buffer,
    end_sky: end_sky::EndSky,
    stars: stars::Stars,
    /// The glowing entities' outline (`LevelRenderer.entityOutlineTarget`).
    entity_outline: entity_outline::EntityOutline,
    panorama: panorama::Panorama,
    /// `RenderPipelines.WORLD_BORDER` and its buffers.
    border_pipeline: wgpu::RenderPipeline,
    border_group: wgpu::BindGroup,
    border_uniform: wgpu::Buffer,
    border_vertices: wgpu::Buffer,
    /// Screen effects: alpha-blended, then vignette (`dst * (1 - src)`)
    /// pipelines, each for every sampling (index `blend * 4 + sampling`).
    screen_pipelines: [wgpu::RenderPipeline; 8],
    screen_buffer: wgpu::Buffer,
    screen_capacity: u64,
    entity_group: wgpu::BindGroup,
    /// The layout of `entity_group`, for the native shadow pass.
    entity_bindings: wgpu::BindGroupLayout,
    /// The entity resources with the hand's projection (`hand_globals`).
    hand_group: wgpu::BindGroup,
    hand_globals: wgpu::Buffer,
    entity_buffer: wgpu::Buffer,
    entity_capacity: u64,
    entity_batch: EntityBatch,
    group: wgpu::BindGroup,
    globals: wgpu::Buffer,
    /// The resource packs' LabPBR maps (normals, specular), for native shader packs.
    pbr_maps: Option<[wgpu::Texture; 2]>,
    lightmap: wgpu::Texture,
    /// The block sprites, `sprite_split` layers per array (the first is
    /// `sprites` in terrain.wgsl, the others `sprites_1`...).
    sprite_textures: Vec<wgpu::Texture>,
    /// Block sprite layers per array on this device ([`layer_split`]).
    sprite_split: u32,
    /// A 1-layer array bound where a pack needs fewer arrays.
    sprite_unused: wgpu::TextureView,
    mip_levels: u32,
    /// The mipmap levels sampled (the Mipmap Levels option), at most `mip_levels - 1`.
    mipmaps: u32,
    terrain_layout: wgpu::BindGroupLayout,
    /// terrain.wgsl's `SPRITE_ARRAYS` and `SPRITE_SPLIT`, for a shader pack's terrain.
    terrain_sprites: [f64; 2],
    sprite_sampler: wgpu::Sampler,
    /// `Options.textureFiltering`: 0 none, 1 RGSS, 2 anisotropic.
    texture_filtering: u32,
    /// The anisotropic sampler's clamp (`Options.maxAnisotropyValue`); 1 unless anisotropic.
    max_anisotropy: u16,
    lightmap_view: wgpu::TextureView,
    lightmap_sampler: wgpu::Sampler,
    animations: animate::SpriteAnimator,
    active_animated_layers: Vec<u64>,
    uploads: upload::Uploads,
    /// Section meshes are staged through their own belt into
    /// `section_copies`, which the next frame records its commands after:
    /// `Queue::write_buffer` would make a staging buffer per write.
    section_uploads: upload::Uploads,
    section_copies: Option<wgpu::CommandEncoder>,
    /// Bytes staged in `section_copies`.
    section_copy_bytes: u64,
    /// Whether `lightmap` holds `lightmap_pixels` yet.
    lightmap_uploaded: bool,
    /// A resource pack's `lightmap.fsh`, drawing the lightmap instead of the CPU.
    pack_lightmap: Option<crate::pack_lightmap::PackLightmap>,
    sprite_minimum_size: u32,
    indices: wgpu::Buffer,
    index_quads: u32,
    instances: wgpu::Buffer,
    instance_capacity: u64,
    outline: wgpu::Buffer,
    depth: wgpu::TextureView,
    sections: resident::Resident<SectionGpu>,
    lods: HashMap<crate::lod::TileKey, lod::Tile>,
    /// The chunk columns the resident tiles leave out (`Lod::take_cutout`):
    /// their sections are drawn even past the render distance, so terrain
    /// leaving it never opens a hole before the tiles fill it in.
    lod_cutout: crate::fast_hash::FxHashSet<(i32, i32)>,
    /// Removed sections of `lod_cutout` columns, released once tiles cover them.
    lod_retiring: crate::fast_hash::FxHashSet<SectionKey>,
    /// Removed sections fading out over far terrain (`leave_section`).
    lod_leaving: Vec<(SectionKey, std::time::Instant)>,
    /// Finished tile meshes `upload_lods` has yet to upload.
    lod_pending: Option<lod::Pending>,
    detail_columns: crate::fast_hash::FxHashMap<(i32, i32), SectionMask>,
    /// Bumped whenever a column becomes or stops being complete.
    detail_revision: u64,
    arena: arena::Arena,
    sorted_indices: arena::Arena,
    translucent_sorter: translucency::Sorter,
    translucency_cursor: usize,
    /// `DrawIndexedIndirectArgs` for this frame's solid then translucent draws.
    indirect: wgpu::Buffer,
    indirect_capacity: u64,
    /// Indirect draws may set `first_instance` (the section origin).
    pub multi_draw: bool,
    /// Per-frame scratch, kept to avoid allocating every frame.
    visible: Vec<resident::Visible>,
    visible_lods: Vec<lod::Visible>,
    /// The sections a shader pack's shadow camera sees (`pack_post::ShadowView`).
    shadow_visible: Vec<resident::Visible>,
    translucent_draws: Vec<(u64, usize, [u32; 5], (u32, Option<u32>))>,
    origins: Vec<[f32; 4]>,
    /// `DrawIndexedIndirectArgs` words: index count, instance count, first
    /// index, base vertex, first instance.
    draws: Vec<[u32; 5]>,
    /// Vertex arena page and optional sorted index arena page of each draw.
    draw_pages: Vec<(u32, Option<u32>)>,
    /// Solid draws left to occlusion culling's phase 2, while the list is
    /// built, and their pages.
    phase2_draws: Vec<[u32; 5]>,
    phase2_pages: Vec<(u32, Option<u32>)>,
    /// Each section's solid draws, to group them by arena page.
    solid_runs: page_runs::PageRuns,
    phase2_runs: page_runs::PageRuns,
    /// The shadow camera's draws by page, in bands of distance from the light.
    shadow_runs: page_runs::PageRuns,
    /// Block-entity blocks per meshed section (world position, state id).
    block_entities: crate::fast_hash::FxHashMap<SectionKey, Vec<([i32; 3], u32)>>,
    /// When each section was first uploaded (`RenderSection.uploadedTime`): kept across meshing
    /// it again, gone with its column. Sections that fade in over far terrain are not in it.
    section_uploaded: crate::fast_hash::FxHashMap<SectionKey, std::time::Instant>,
    /// Changes whenever `block_entities` does (unique across renderers).
    block_entity_revision: u64,
    /// The light sources of each section and their revision, for `block_light`.
    light_blocks: crate::fast_hash::FxHashMap<SectionKey, Vec<([i32; 3], u32)>>,
    light_revision: u64,
    /// VisGraph face connectivity per meshed section (cave culling).
    occlusion: occlusion::Occlusion,
    /// The column `occlusion`, `sections` and `detail_columns` count in: the
    /// level's (`clear_sections`).
    layout: crate::chunk::ColumnLayout,
    /// Resolution scale, FXAA and TAA (Horizon settings).
    world_post: world_post::Post,
    /// Command buffers this frame submits before its own: the world's part, then MetalFX's
    /// (`world_post::Post::finish`), which can't share an encoder with wgpu's commands.
    pending_commands: Vec<wgpu::CommandBuffer>,
    /// The Metal Performance HUD as last set (`set_phone`); `None` before.
    metal_hud: Option<bool>,
    /// Camera Sky (iPhone page): the surface is see-through where the sky would be and the
    /// back camera shows behind it.
    camera_sky: bool,
    /// HDR output (Horizon setting): `Some` while the swapchain is HDR.
    hdr: Option<hdr::Hdr>,
    /// Which pixels of each block sprite may shine in HDR output (terrain.wgsl's
    /// `emission_thresholds`), measured when HDR output turns on.
    emission_stats: hdr_stats::EmissionStats,
    /// The HDR output the window's surface can present.
    hdr_output: Option<hdr::Output>,
    /// The marker file of an HDR output that has not presented a frame yet
    /// (`graphics::HDR_MARKER`).
    hdr_marker: Option<std::path::PathBuf>,
    /// The shader pack's post-processing, and the dimension (legacy id) it was loaded for.
    pack_post: Option<(i32, Option<pack_post::PackPost>)>,
    /// The post passes of one of Horizon's own shader packs; never beside `pack_post`'s.
    native: Option<native_pack::NativePack>,
    /// Time the shader pack's passes on the GPU (F3, or `HORIZON_SHADER_PACK_TIMING`).
    pass_timing: bool,
    /// Times Horizon's own passes on the GPU, as `pass_timing` does (`own_pass_times`).
    own_timing: Option<pack_timing::PassTiming>,
    /// The entity vertices Horizon draws itself while a shader pack draws the others.
    pack_entity_rest: Vec<Vertex>,
    /// Set 1 of the cloud pipeline, for a shader pack's `gbuffers_clouds`.
    cloud_bindings: wgpu::BindGroupLayout,
    /// Rain and snow handed to a shader pack's `gbuffers_weather`, once a pack draws them.
    pack_weather: Option<pack_weather::PackWeather>,
    /// The block sprites as one atlas, while a shader pack is loaded.
    pack_atlas: Option<pack_atlas::PackAtlas>,
    /// The pack's terrain program reads flat draws' vertices (`pack_terrain_inputs`).
    pack_terrain_flat: bool,
    pub hud: HudRenderer,
    /// Vanilla's menu background blur, made on first use.
    menu_blur: Option<crate::menu_blur::MenuBlur>,
    /// `post_effect` chains, made on first use.
    post_effects: Option<crate::post_chain::PostEffects>,
    /// Where a screenshot's frame is drawn when the swapchain cannot be read back.
    readback: readback::Readback,
    pub info: wgpu::AdapterInfo,
    /// enchanted_glint_item and enchanted_glint_armor, for a shader pack's
    /// `gbuffers_armor_glint`.
    glint_views: [wgpu::TextureView; 2],
    pub suspended: bool,
    /// Consecutive frames whose surface acquisition failed validation. The
    /// first gets the swapchain a fresh configuration; later ones reattach
    /// the window, as a lost surface does.
    acquire_validation_failures: u32,
    /// A surface from `recreate_surface` whose configuration failed. wgpu
    /// panics when such a surface is acquired from (it never had one that
    /// worked), so frames configure it again first and skip until it takes.
    surface_unconfigured: bool,
    pub drawn_sections: usize,
    /// Last frame's section draws (face ranges and translucent sections),
    /// and the draw calls the backend issued for them.
    pub section_draws: usize,
    pub section_draw_calls: usize,
    pub uploaded_bytes: u64,
    started: Instant,
    /// The next frame to write to a PNG path (control socket, F2, world icon).
    pub screenshot: Option<ScreenshotRequest>,
    /// Outcome of the last screenshot: frame size, or the error.
    pub screenshot_result: Option<std::result::Result<[u32; 2], String>>,
    /// Screenshot Quality (Horizon setting): a `scaled` screenshot's frame is this many
    /// times the game's resolution (1, 2, 4 or 8).
    pub screenshot_quality: u32,
    /// How many times the pending scaled screenshot ran out of video memory: each
    /// halves its size, down to the window's.
    screenshot_halvings: u32,
    /// Brightness option (lightmap gamma), 0..1.
    pub gamma: f32,
    /// Optional full-light lightmap (Horizon Extras).
    pub fullbright: bool,
    /// The Improved transparency option (`GameRenderer.useImprovedTransparency`).
    pub improved_transparency: bool,
    /// Its passes and targets, made when first drawn with.
    oit: Option<oit::Oit>,
    /// Advance animated block textures (Horizon setting; vanilla always does).
    pub animated_textures: bool,
    present_modes: Vec<wgpu::PresentMode>,
}
/// Every layer's mip levels, layer major (`first` is the first layer's
/// index into `settings`), made by `MipmapGenerator`.
/// Block sprite layers per texture array at most: the
/// `max_texture_array_layers` of most GPUs. Mods add sprites past it into more
/// arrays (terrain.wgsl's `sprite`); a GPU with fewer layers per array gets a
/// smaller split ([`layer_split`]).
pub(crate) const SPRITE_SPLIT: u32 = 2048;
/// A smaller split from `HORIZON_SPRITE_SPLIT` (dev only: vanilla's sprites
/// drawn from several arrays must look the same).
fn requested_split() -> Option<u32> {
    std::env::var("HORIZON_SPRITE_SPLIT")
        .ok()
        .and_then(|v| v.parse().ok())
        .filter(|&n| (1..=SPRITE_SPLIT).contains(&n))
}
/// The split the CPU mip chains are cut by before the adapter is known.
fn sprite_split() -> u32 {
    requested_split().unwrap_or(SPRITE_SPLIT)
}
/// The block sprite layers per texture array on an adapter that holds
/// `max_layers` layers per array: [`SPRITE_SPLIT`], `requested`
/// (`HORIZON_SPRITE_SPLIT`) or `max_layers`, whichever is smallest, with a full
/// array still fitting once [`array_layers`] pads it for OpenGL. Errors when
/// `layers` sprites need more than the [`SPRITE_ARRAYS`] arrays terrain.wgsl binds.
fn layer_split(
    max_layers: u32,
    gl: bool,
    requested: Option<u32>,
    layers: u32,
) -> std::result::Result<u32, String> {
    let mut split = requested.unwrap_or(SPRITE_SPLIT).min(max_layers).max(1);
    if split > 1 && array_layers(split, gl) > max_layers {
        split -= 1;
    }
    if layers > split * SPRITE_ARRAYS {
        return Err(
            format!(
                "GPU supports {max_layers} texture layers per array; {layers} block textures need \
             more than the {SPRITE_ARRAYS} arrays of {split} Horizon draws from"
            ),
        );
    }
    Ok(split)
}
/// Sprite arrays terrain.wgsl binds (`sprites`, `sprites_1`...).
const SPRITE_ARRAYS: u32 = 8;
/// The layers to give a square texture of `count` layers viewed as a 2D
/// array. wgpu's OpenGL backend picks a texture's target from its layer
/// count when it is created: one layer makes a 2D texture and a multiple of
/// six a cube map, neither of which can be viewed as an array.
fn array_layers(count: u32, gl: bool) -> u32 {
    match count {
        _ if !gl => count,
        0 | 1 => 2,
        n if n % 6 == 0 => n + 1,
        n => n,
    }
}
/// The views of terrain.wgsl's sprite arrays, the unused ones a 1-layer
/// stand-in.
fn sprite_views(
    textures: &[wgpu::Texture],
    unused: &wgpu::TextureView,
    mips: Option<u32>,
) -> Vec<wgpu::TextureView> {
    (0..SPRITE_ARRAYS as usize)
        .map(|i| match textures.get(i) {
            Some(t) => {
                t.create_view(
                    &wgpu::TextureViewDescriptor {
                        dimension: Some(wgpu::TextureViewDimension::D2Array),
                        mip_level_count: mips,
                        ..Default::default()
                    },
                )
            }
            None => unused.clone(),
        })
        .collect()
}
/// The terrain sprites' sampler: LevelRenderer.chunkLayerSampler's linear one (clamped to the
/// edge) in every Texture Filtering mode, with `anisotropy` samples when it is above 1 (wgpu
/// then needs a linear mipmap filter too).
fn sprite_sampler_descriptor(anisotropy: u16) -> wgpu::SamplerDescriptor<'static> {
    wgpu::SamplerDescriptor {
        label: Some("Block sprites (filtered)"),
        address_mode_u: wgpu::AddressMode::ClampToEdge,
        address_mode_v: wgpu::AddressMode::ClampToEdge,
        mag_filter: wgpu::FilterMode::Linear,
        min_filter: wgpu::FilterMode::Linear,
        mipmap_filter: wgpu::MipmapFilterMode::Linear,
        anisotropy_clamp: anisotropy,
        ..Default::default()
    }
}
/// `Options.maxAnisotropyValue` for a `maxAnisotropyBit`: `1 << bit`, at most wgpu's 16.
fn sampler_anisotropy(bit: i32) -> u16 {
    1u16 << bit.clamp(0, 4)
}
/// terrain.wgsl's group 0.
#[allow(clippy::too_many_arguments)]
fn terrain_group(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    sprites: &[wgpu::TextureView],
    sprite_sampler: &wgpu::Sampler,
    lightmap: &wgpu::TextureView,
    lightmap_sampler: &wgpu::Sampler,
    emission_thresholds: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let view = |binding, view| wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    };
    device
        .create_bind_group(
            &wgpu::BindGroupDescriptor {
                label: Some(label),
                layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: globals.as_entire_binding(),
                    },
                    view(1, &sprites[0]),
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sprite_sampler),
                    },
                    view(3, lightmap),
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(lightmap_sampler),
                    },
                    view(5, &sprites[1]),
                    view(6, &sprites[2]),
                    view(7, &sprites[3]),
                    view(8, &sprites[4]),
                    view(9, &sprites[5]),
                    view(10, &sprites[6]),
                    view(11, &sprites[7]),
                    view(12, emission_thresholds),
                ],
            },
        )
}
/// CPU texture uploads prepared by the resource worker. Consumed by renderer
/// construction so the temporary mip chains are released after GPU upload.
pub struct PreparedTextures {
    sprites: Vec<(Vec<u8>, u32)>,
    /// The sprite layers per array `sprites` is cut by.
    split: u32,
    forcefield: (Vec<u8>, u32),
    /// The LabPBR maps' mip chains (normals, specular), their levels, layers and size.
    pbr: Option<(Vec<u8>, Vec<u8>, u32, u32, u32)>,
}
/// Every level of `layers` square RGBA layers of `size`, each the mean of four texels of the
/// one above, layer major: the LabPBR maps' mips (their channels are data, not colour).
fn box_mip_chain(pixels: &[u8], size: u32, layers: u32) -> Vec<u8> {
    let layer_bytes = (size * size * 4) as usize;
    let mut out = Vec::new();
    for layer in pixels.chunks_exact(layer_bytes).take(layers as usize) {
        let mut level = layer.to_vec();
        let mut side = size as usize;
        out.extend_from_slice(&level);
        while side > 1 {
            let half = side / 2;
            let mut next = Vec::with_capacity(half * half * 4);
            for y in 0..half {
                for x in 0..half {
                    for c in 0..4 {
                        let at = |dx: usize, dy: usize| {
                            u32::from(level[((2 * y + dy) * side + 2 * x + dx) * 4 + c])
                        };
                        next.push(
                            ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8,
                        );
                    }
                }
            }
            out.extend_from_slice(&next);
            level = next;
            side = half;
        }
    }
    out
}
impl PreparedTextures {
    pub fn new(
        pixels: &[u8],
        size: u32,
        layers: u32,
        settings: &[crate::mipmap::Settings],
        forcefield: (&[u8], u32),
    ) -> Self {
        Self::with_split(pixels, size, layers, settings, forcefield, sprite_split())
    }
    fn with_split(
        pixels: &[u8],
        size: u32,
        layers: u32,
        settings: &[crate::mipmap::Settings],
        forcefield: (&[u8], u32),
        split: u32,
    ) -> Self {
        let layer_bytes = (size * size * 4) as usize;
        Self {
            sprites: (0..layers.div_ceil(split).max(1))
                .map(|array| {
                    let first = array * split;
                    let count = layers.saturating_sub(first).clamp(1, split);
                    let start = (first as usize * layer_bytes).min(pixels.len());
                    mip_chain(&pixels[start..], size, settings, first, count)
                })
                .collect(),
            split,
            forcefield: mip_chain(forcefield.0, forcefield.1, &[], 0, 1),
            pbr: None,
        }
    }
    /// With the resource packs' LabPBR `normals` and `specular` maps (`layers` layers of
    /// `size`, as `RenderAssets` holds them; nothing when empty).
    pub fn with_pbr(
        mut self,
        normals: &[u8],
        specular: &[u8],
        size: u32,
        layers: u32,
    ) -> Self {
        if !normals.is_empty() {
            self.pbr = Some((
                box_mip_chain(normals, size, layers),
                box_mip_chain(specular, size, layers),
                size.trailing_zeros() + 1,
                layers,
                size,
            ));
        }
        self
    }
    /// The same mip chains cut by `split` layers per array: chains made before
    /// the adapter was known, for a GPU with fewer layers per array.
    fn resplit(mut self, layers: u32, split: u32) -> Self {
        if self.split == split || layers <= split.min(self.split) {
            self.split = split;
            return self;
        }
        let levels = self.sprites[0].1;
        let all: Vec<u8> = self.sprites.drain(..).flat_map(|(bytes, _)| bytes).collect();
        let layer_bytes = all.len() / layers as usize;
        self.sprites = all
            .chunks(layer_bytes * split as usize)
            .map(|chunk| (chunk.to_vec(), levels))
            .collect();
        self.split = split;
        self
    }
}
fn mip_chain(
    pixels: &[u8],
    size: u32,
    settings: &[crate::mipmap::Settings],
    first: u32,
    layers: u32,
) -> (Vec<u8>, u32) {
    let levels = size.trailing_zeros() + 1;
    let layer_bytes = (size * size * 4) as usize;
    let chain_bytes: usize = (0..levels).map(|l| layer_bytes >> (2 * l)).sum();
    let mut out = Vec::with_capacity(chain_bytes * layers as usize);
    for layer in 0..layers as usize {
        let base = crate::mipmap::Image {
            width: size,
            height: size,
            pixels: pixels[layer * layer_bytes..(layer + 1) * layer_bytes]
                .as_chunks::<4>()
                .0
                .to_vec(),
        };
        let s = settings.get(first as usize + layer).copied().unwrap_or_default();
        let has_transparent = s.has_transparent || base.pixels.iter().any(|p| p[3] == 0);
        for image in crate::mipmap::generate(
            base,
            levels - 1,
            crate::mipmap::Settings {
                has_transparent,
                ..s
            },
        ) {
            out.extend(image.pixels.iter().flatten());
        }
    }
    debug_assert_eq!(out.len(), chain_bytes * layers as usize);
    (out, levels)
}
/// The wgpu instance options, without wgpu's validation of indirect draws
/// in release builds. That validation (meant for untrusted WebGPU content)
/// copies every indirect draw through a compute pass before the render pass
/// and costs about a tenth of `render`'s CPU time on Metal. The only indirect
/// draws are the section draws `render` writes from resident sections, in
/// bounds by construction: index counts within `indices`, vertices within
/// the section's arena range, first instances below the origins written that
/// frame. Debug builds keep validating them; `WGPU_VALIDATION_INDIRECT_CALL=1`
/// turns it back on. DirectX 12 keeps it too: there wgpu-core's validation
/// pass is also what passes each draw's first instance to shaders reading
/// `instance_index`, and DirectX 12 is the fallback, where working matters
/// more than CPU time.
/// `allow_nonconformant` offers the adapters wgpu hides for reporting no Vulkan
/// conformance version: Mesa's hasvk, which drives Ivy Bridge and Haswell,
/// reports 0.0.0.0 while it works. `open_device` asks for them only on a second
/// try at a backend that had no adapter at all.
fn instance_descriptor(
    backends: wgpu::Backends,
    window: Option<&Arc<Window>>,
    allow_nonconformant: bool,
) -> wgpu::InstanceDescriptor {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    if let Some(window) = window {
        descriptor = descriptor
            .with_display_handle(Box::new(WindowDisplay(window.clone())));
    }
    descriptor.backends = backends.with_env();
    let dx12 = cfg!(windows) && descriptor.backends.contains(wgpu::Backends::DX12);
    if !cfg!(debug_assertions) && !dx12 {
        descriptor.flags.remove(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL);
    }
    let mut descriptor = descriptor.with_env();
    if allow_nonconformant {
        descriptor
            .flags
            .insert(wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER);
    }
    descriptor
}
/// The window's display connection, so the OpenGL backend creates its EGL
/// display from the X11 or Wayland connection the window lives on. Without
/// one, wgpu-hal falls back to `EGL_MESA_platform_surfaceless`, whose configs
/// cannot present to a window; the backend then reports the surface as
/// incompatible and the game has no OpenGL to fall back to (`gl not
/// compatible with provided surface`).
#[derive(Debug, Clone)]
struct WindowDisplay(Arc<Window>);
impl wgpu::rwh::HasDisplayHandle for WindowDisplay {
    fn display_handle(
        &self,
    ) -> std::result::Result<wgpu::rwh::DisplayHandle<'_>, wgpu::rwh::HandleError> {
        wgpu::rwh::HasDisplayHandle::display_handle(&*self.0)
    }
}
/// The backends to open a device on, each tried in turn until one gives a
/// device. `api` is the player's choice (`GraphicsApi::with_env` applied);
/// `os` is `std::env::consts::OS`; `wgpu_backend`: whether `WGPU_BACKEND` is set,
/// which picks the backends itself. Auto tries Vulkan, then DirectX 12 on Windows,
/// then OpenGL (Windows and Linux) for GPUs with neither driver, each when the one
/// before has no surface, adapter or device. A native crash in the driver can't be
/// caught in the game; the launcher switches the setting to DirectX 12 after one at
/// the renderer's start (#746). macOS, iOS and iPadOS have Metal only.
fn backend_order(api: GraphicsApi, os: &str, wgpu_backend: bool) -> Vec<wgpu::Backends> {
    use wgpu::Backends;
    if os == "macos" || os == "ios" || wgpu_backend {
        return vec![Backends::default()];
    }
    let windows = os == "windows";
    match api {
        GraphicsApi::Auto if windows => {
            vec![Backends::VULKAN, Backends::DX12, Backends::GL]
        }
        GraphicsApi::Auto => vec![Backends::VULKAN, Backends::GL],
        GraphicsApi::Dx12 if windows => vec![Backends::DX12],
        GraphicsApi::Vulkan | GraphicsApi::Dx12 => vec![Backends::VULKAN],
        GraphicsApi::OpenGl => vec![Backends::GL],
    }
}
fn backends_name(backends: wgpu::Backends) -> &'static str {
    match backends {
        wgpu::Backends::VULKAN => "Vulkan",
        wgpu::Backends::DX12 => "DirectX 12",
        wgpu::Backends::GL => "OpenGL",
        _ => "graphics",
    }
}
/// Whether an adapter renders on the CPU (WARP, llvmpipe).
fn is_software(kind: wgpu::DeviceType) -> bool {
    kind == wgpu::DeviceType::Cpu
}
/// A device and what it came from.
struct Opened {
    instance: wgpu::Instance,
    surface: Option<wgpu::Surface<'static>>,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    device_lost: Arc<std::sync::atomic::AtomicBool>,
}
/// Logs the adapter and records it for telemetry and crash reports.
fn describe_adapter(adapter: &wgpu::Adapter) {
    let info = adapter.get_info();
    log::info!(
        "Horizon renderer: {} ({:?}, {:?})", info.name, info.backend, info.device_type
    );
    crate::telemetry::set_gpu(crate::telemetry::Gpu {
        name: info.name.clone(),
        vendor: horizon_telemetry::system::gpu_vendor(&info.name, info.vendor)
            .to_owned(),
        kind: crate::telemetry::gpu_kind(&format!("{:?}", info.device_type)).to_owned(),
        driver: format!("{} {}", info.driver, info.driver_info).trim().to_owned(),
        backend: format!("{:?}", info.backend),
    });
    crate::crash::set_detail(
        "Graphics Adapter",
        format!(
            "{} ({:?}, {:?}), driver {} {}", info.name, info.backend, info.device_type,
            info.driver, info.driver_info
        ),
    );
}
/// Whether an adapter's texture arrays hold the block textures Horizon puts
/// in one array.
fn check_layers(adapter: &wgpu::Adapter, layers: u32) -> Result<u32> {
    Ok(
        layer_split(
            adapter.limits().max_texture_array_layers,
            adapter.get_info().backend == wgpu::Backend::Gl,
            requested_split(),
            layers,
        )?,
    )
}
/// Whether the swapchain can take a window of `width` x `height`: each side from 1 to the
/// device's `max_texture_dimension_2d` (`max`), else `Surface::configure` panics. 0 is a
/// minimized window. Past `max`: Windows lets a program size a window up to 65535 pixels
/// (`SetWindowPos`), a 984x65496 client area, when an RTX 5080 takes 32768. Vanilla's
/// `Window.onFramebufferResize` likewise keeps the last size for one that is not positive.
fn drawable_size(width: u32, height: u32, max: u32) -> bool {
    (1..=max).contains(&width) && (1..=max).contains(&height)
}
/// The swapchain format: a non-sRGB target, because vanilla blends and tints in gamma
/// space, and 8-bit, because wgpu gives `Rgba16Float` the linear `ExtendedSrgb` color
/// space: the compositor would read these gamma-encoded values as linear light and wash
/// every colour out.
fn surface_format(
    formats: &[wgpu::TextureFormat],
    default: wgpu::TextureFormat,
) -> wgpu::TextureFormat {
    [wgpu::TextureFormat::Bgra8Unorm, wgpu::TextureFormat::Rgba8Unorm]
        .into_iter()
        .find(|f| formats.contains(f))
        .or_else(|| formats.iter().copied().find(|f| !f.is_srgb()))
        .unwrap_or(default)
}
/// Opens a device on the first of `backend_order`'s backends that gives one.
/// Offscreen rendering needs no surface, so it can use a GPU the window's
/// display cannot present from (a headless compositor).
async fn open_device(
    window: &Arc<Window>,
    offscreen: bool,
    api: GraphicsApi,
    layers: u32,
) -> Result<Opened> {
    match open_device_with(window, offscreen, api, layers, false).await {
        Ok(opened) => Ok(opened),
        Err(first) => {
            match open_device_with(window, offscreen, api, layers, true).await {
                Ok(opened) => {
                    log::warn!(
                        "Horizon renderer: no GPU adapter could be used ({first}); \
                     rendering on the CPU, which is slow"
                    );
                    Ok(opened)
                }
                Err(_) => Err(first),
            }
        }
    }
}
/// `open_device`, taking an adapter of the CPU type (software rendering) only
/// when `allow_cpu`.
async fn open_device_with(
    window: &Arc<Window>,
    offscreen: bool,
    api: GraphicsApi,
    layers: u32,
    allow_cpu: bool,
) -> Result<Opened> {
    let order = backend_order(
        api.with_env(),
        std::env::consts::OS,
        std::env::var_os("WGPU_BACKEND").is_some(),
    );
    let mut failures = Vec::new();
    for (attempt, backends) in order.iter().copied().enumerate() {
        let name = backends_name(backends);
        if attempt > 0 {
            log::warn!("Horizon renderer: trying {name} ({})", failures.join("; "));
        }
        match open_with_retry(backends, window, offscreen, layers, allow_cpu).await {
            Ok(opened) => return Ok(opened),
            Err(e) => failures.push(e),
        }
    }
    Err(format!("{NO_GPU_DRIVER} ({})", failures.join("; ")).into())
}
/// Why a backend gave no device: no adapter at all, which a second try with the
/// adapters wgpu hides can still find, or a failure after an adapter.
enum NoDevice {
    NoAdapter(String),
    Failed(String),
}
/// Opens a device on one backend, and on a backend whose adapters wgpu all hid
/// for reporting no Vulkan conformance version tries it again with them shown:
/// Mesa's hasvk drives Ivy Bridge and Haswell, works, and reports 0.0.0.0, so
/// without this the player is told they have no graphics driver while Vulkan
/// runs (a `gl not compatible with provided surface` fallback, or nothing, is
/// all they get). Returns why the backend gave no device.
async fn open_with_retry(
    backends: wgpu::Backends,
    window: &Arc<Window>,
    offscreen: bool,
    layers: u32,
    allow_cpu: bool,
) -> std::result::Result<Opened, String> {
    match open_backend(backends, window, offscreen, false, layers, allow_cpu).await {
        Err(NoDevice::NoAdapter(hidden)) => {
            log::warn!(
                "Horizon renderer: {} has no conformant adapter ({hidden}); asking again for the \
                 ones wgpu hides as non-conformant",
                backends_name(backends)
            );
            match open_backend(backends, window, offscreen, true, layers, allow_cpu)
                .await
            {
                Ok(opened) => {
                    log::warn!(
                        "Horizon renderer: using {} although its driver reports no Vulkan \
                         conformance version",
                        opened.adapter.get_info().name
                    );
                    Ok(opened)
                }
                Err(NoDevice::NoAdapter(e)) | Err(NoDevice::Failed(e)) => Err(e),
            }
        }
        Err(NoDevice::Failed(e)) => Err(e),
        Ok(opened) => Ok(opened),
    }
}
/// Opens a device on `backends` alone: its surface, adapter and device, or what
/// stopped it. `allow_nonconformant` is `open_with_retry`'s second try; a
/// software adapter is taken only when `allow_cpu`.
async fn open_backend(
    backends: wgpu::Backends,
    window: &Arc<Window>,
    offscreen: bool,
    allow_nonconformant: bool,
    layers: u32,
    allow_cpu: bool,
) -> std::result::Result<Opened, NoDevice> {
    let name = backends_name(backends);
    let instance = wgpu::Instance::new(
        instance_descriptor(backends, Some(window), allow_nonconformant),
    );
    let surface = if offscreen {
        None
    } else {
        match instance.create_surface(window.clone()) {
            Ok(surface) => Some(surface),
            Err(e) => return Err(NoDevice::Failed(format!("{name} surface: {e}"))),
        }
    };
    let adapter = match instance
        .request_adapter(
            &wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: surface.as_ref(),
                force_fallback_adapter: false,
                ..Default::default()
            },
        )
        .await
    {
        Ok(adapter) => adapter,
        Err(e) => return Err(NoDevice::NoAdapter(format!("{name}: {e}"))),
    };
    if !allow_cpu && is_software(adapter.get_info().device_type) {
        return Err(
            NoDevice::NoAdapter(
                format!("{name}: only a software adapter ({})", adapter.get_info().name),
            ),
        );
    }
    describe_adapter(&adapter);
    let info = adapter.get_info();
    let limits = adapter.limits();
    if let Err(e) = check_layers(&adapter, layers) {
        return Err(NoDevice::Failed(format!("{name}: {e}")));
    }
    let features = timing::GpuTimer::features(&adapter) | cull::Cull::features(&adapter)
        | oit::features(&adapter)
        | (adapter.features()
            & (wgpu::Features::INDIRECT_FIRST_INSTANCE
                | wgpu::Features::MAPPABLE_PRIMARY_BUFFERS
                | wgpu::Features::TEXTURE_FORMAT_16BIT_NORM
                | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES
                | wgpu::Features::RG11B10UFLOAT_RENDERABLE | wgpu::Features::SUBGROUP
                | wgpu::Features::VERTEX_WRITABLE_STORAGE | wgpu::Features::CLEAR_TEXTURE
                | wgpu::Features::TEXTURE_ATOMIC));
    let driver = format!("{} {}", info.driver, info.driver_info);
    startup_step(
        format_args!(
            "requesting the device (driver {}) with features [{features}] and the adapter's \
         limits (buffers up to {} bytes, storage bindings up to {} bytes, {} texture layers)",
            match driver.trim() { "" => "unnamed", driver => driver, }, limits
            .max_buffer_size, limits.max_storage_buffer_binding_size, limits
            .max_texture_array_layers,
        ),
    );
    let desc = wgpu::DeviceDescriptor {
        label: Some("Horizon device"),
        required_features: features,
        required_limits: limits,
        ..Default::default()
    };
    #[cfg(not(target_vendor = "apple"))]
    let opened = match info.backend {
        wgpu::Backend::Vulkan => horizon_hdr::open_vulkan_device(&adapter, &desc),
        _ => None,
    };
    #[cfg(target_vendor = "apple")]
    let opened = None;
    let opened = match opened {
        Some(opened) => opened,
        None => adapter.request_device(&desc).await,
    };
    match opened {
        Ok((device, queue)) => {
            let device_lost = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let lost = device_lost.clone();
            device
                .set_device_lost_callback(move |reason, message| {
                    if reason == wgpu::DeviceLostReason::Destroyed {
                        return;
                    }
                    log::warn!(
                        "Horizon renderer: the graphics device was lost ({reason:?}: {message})"
                    );
                    lost.store(true, std::sync::atomic::Ordering::Relaxed);
                });
            Ok(Opened {
                instance,
                surface,
                adapter,
                device,
                queue,
                device_lost,
            })
        }
        Err(e) => Err(NoDevice::Failed(format!("{name} device: {e}"))),
    }
}
/// What to tell a player whose system offers no usable graphics adapter.
/// Vulkan is loaded at run time (the game links no graphics library), so a
/// missing driver shows here rather than as a missing-DLL dialog.
#[cfg(target_os = "windows")]
const NO_GPU_DRIVER: &str = "No graphics driver with Vulkan, DirectX 12 or OpenGL found: Horizon needs \
     a GPU driver with one of them. Install the latest driver for your NVIDIA, AMD or Intel GPU and \
     start the game again";
#[cfg(target_vendor = "apple")]
const NO_GPU_DRIVER: &str = "No Metal graphics device found";
#[cfg(not(any(target_os = "windows", target_vendor = "apple")))]
const NO_GPU_DRIVER: &str = "No Vulkan or OpenGL graphics driver found: Horizon needs the Vulkan loader \
     (libvulkan.so.1) and a Vulkan driver for your GPU (Mesa's, or NVIDIA's), or OpenGL through EGL";
/// Logs a step of the renderer's start, for a native crash in the graphics
/// driver: it leaves no panic or crash report, so the log's last line is the
/// only sign of where the game stopped. The log file is written unbuffered;
/// the flush is for loggers that buffer.
fn startup_step(step: std::fmt::Arguments) {
    log::info!("Horizon renderer: {step}");
    log::logger().flush();
}
/// How far the first frame on a new device got, for `startup_step`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FirstFrame {
    Acquire,
    Submit,
    Drawn,
}
fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}
impl Renderer {
    /// Sections with GPU buffers, for soak tests watching residency.
    pub fn resident_sections(&self) -> usize {
        self.sections.len()
    }
    /// Quads of the far terrain tiles with GPU buffers.
    pub fn lod_quads(&self) -> u64 {
        self.lods
            .values()
            .map(|tile| u64::from(tile.mesh.solid + tile.mesh.translucent))
            .sum()
    }
    /// Tiles and quads of the far terrain tiles with GPU buffers, by level.
    pub fn lod_levels(&self) -> Vec<[u64; 2]> {
        let mut levels = Vec::new();
        for (key, tile) in &self.lods {
            let level = usize::from(key.level);
            if levels.len() <= level {
                levels.resize(level + 1, [0, 0]);
            }
            levels[level][0] += 1;
            levels[level][1] += u64::from(tile.mesh.solid + tile.mesh.translucent);
        }
        levels
    }
    /// Bytes of the section vertex arena's buffers, and of the vertices
    /// resident sections hold in them.
    pub fn section_vertex_bytes(&self) -> [u64; 2] {
        let stride = std::mem::size_of::<TerrainVertex>() as u64;
        let vertices: u64 = self
            .sections
            .values()
            .chain(self.lods.values().map(|tile| &tile.mesh))
            .map(|s| u64::from(s.solid + s.translucent) * 4)
            .sum();
        [self.arena.bytes(), vertices * stride]
    }
}
impl Renderer {
    pub async fn new(
        window: Arc<Window>,
        offscreen: bool,
        sprite_pixels: &[u8],
        sprite_size: u32,
        sprite_minimum_size: u32,
        layers: u32,
        sprite_mips: &[crate::mipmap::Settings],
        animations: &[SpriteAnimation],
        hud_atlas: (&[u8], u32, u32),
        glint: (&[u8], u32, u32),
        glint_armor: (&[u8], u32, u32),
        forcefield: (&[u8], u32),
        panorama_faces: &panorama::Faces,
        prepared: Option<PreparedTextures>,
        previous: Option<&Self>,
        api: GraphicsApi,
    ) -> Result<Self> {
        let Opened { instance, surface, adapter, device, queue, device_lost } = match previous {
            Some(renderer) => {
                describe_adapter(&renderer.adapter);
                check_layers(&renderer.adapter, layers)?;
                Opened {
                    surface: if offscreen {
                        None
                    } else {
                        let spare = renderer
                            .spare_surface
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .take();
                        Some(
                            match spare {
                                Some(surface) => surface,
                                None => renderer.instance.create_surface(window.clone())?,
                            },
                        )
                    },
                    instance: renderer.instance.clone(),
                    adapter: renderer.adapter.clone(),
                    device: renderer.device.clone(),
                    queue: renderer.queue.clone(),
                    device_lost: renderer.device_lost.clone(),
                }
            }
            None => open_device(&window, offscreen, api, layers).await?,
        };
        let split = check_layers(&adapter, layers)?;
        if split < sprite_split() {
            log::info!("Horizon: {split} block textures per array (the GPU's limit)");
        }
        let info = adapter.get_info();
        crate::graphics::suggest_reduced_far_detail(crate::graphics::lod_capped(&info));
        let size = crate::window::surface_size(&window);
        let max_side = device.limits().max_texture_dimension_2d;
        let (config, present_modes, hdr_output) = if let Some(surface) = &surface {
            let mut config = surface
                .get_default_config(
                    &adapter,
                    size.width.clamp(1, max_side),
                    size.height.clamp(1, max_side),
                )
                .ok_or("surface has no supported configuration")?;
            let caps = surface.get_capabilities(&adapter);
            config.format = surface_format(&caps.formats, config.format);
            config.view_formats = vec![config.format.remove_srgb_suffix()];
            if caps.usages.contains(wgpu::TextureUsages::COPY_SRC) {
                config.usage |= wgpu::TextureUsages::COPY_SRC;
            }
            config.present_mode = previous
                .map(|renderer| renderer.config.present_mode)
                .filter(|mode| caps.present_modes.contains(mode))
                .unwrap_or_else(|| {
                    if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
                        wgpu::PresentMode::Mailbox
                    } else {
                        wgpu::PresentMode::Fifo
                    }
                });
            if previous.is_none() {
                startup_step(
                    format_args!(
                        "device ready; configuring the surface ({}x{} {:?}, {:?})",
                        config.width, config.height, config.format, config.present_mode
                    ),
                );
            }
            surface.configure(&device, &config);
            let hdr_output = hdr::output(&caps);
            crate::graphics::offer_hdr(hdr_output.is_some());
            if previous.is_none() {
                log::info!(
                    "Horizon renderer: HDR output {}", hdr_output
                    .map_or("not offered by this display", hdr::Output::name)
                );
            }
            (config, caps.present_modes.clone(), hdr_output)
        } else {
            let format = wgpu::TextureFormat::Bgra8Unorm;
            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::COPY_SRC,
                format,
                width: size.width.clamp(1, max_side),
                height: size.height.clamp(1, max_side),
                present_mode: wgpu::PresentMode::Immediate,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Opaque,
                view_formats: vec![format],
                color_space: wgpu::SurfaceColorSpace::default(),
            };
            (config, Vec::new(), None)
        };
        let offscreen = surface
            .is_none()
            .then(|| Self::offscreen_target(&device, &config));
        if previous.is_none() {
            startup_step(format_args!("creating the pipelines"));
        }
        let gpu_timer = timing::GpuTimer::new(&device, &queue);
        let shader = device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Horizon terrain"),
                source: wgpu::ShaderSource::Wgsl(include_str!("terrain.wgsl").into()),
            });
        let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty,
            count: None,
        };
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let sprite_array = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float {
                filterable: true,
            },
            view_dimension: wgpu::TextureViewDimension::D2Array,
            multisampled: false,
        };
        let sprite_arrays = layers.div_ceil(split).max(1);
        if sprite_arrays > 1 {
            log::info!("Horizon: {layers} block textures in {sprite_arrays} arrays");
        }
        let sprite_constants = [
            ("SPRITE_ARRAYS", f64::from(sprite_arrays)),
            ("SPRITE_SPLIT", f64::from(split)),
        ];
        let bindings = device
            .create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("Horizon terrain bindings"),
                    entries: &[
                        entry(
                            0,
                            vf,
                            wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                        ),
                        entry(
                            1,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2Array,
                                multisampled: false,
                            },
                        ),
                        entry(
                            1 + 1,
                            vf,
                            wgpu::BindingType::Sampler(
                                wgpu::SamplerBindingType::Filtering,
                            ),
                        ),
                        entry(
                            3,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                        entry(
                            4,
                            vf,
                            wgpu::BindingType::Sampler(
                                wgpu::SamplerBindingType::Filtering,
                            ),
                        ),
                        entry(5, vf, sprite_array),
                        entry(6, vf, sprite_array),
                        entry(7, vf, sprite_array),
                        entry(8, vf, sprite_array),
                        entry(9, vf, sprite_array),
                        entry(10, vf, sprite_array),
                        entry(11, vf, sprite_array),
                        entry(
                            12,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                    ],
                },
            );
        let layout = device
            .create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("Horizon terrain layout"),
                    bind_group_layouts: &[Some(&bindings)],
                    ..Default::default()
                },
            );
        let instance_attributes = wgpu::vertex_attr_array![5 => Float32x4];
        let terrain_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<TerrainVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &TERRAIN_ATTRIBUTES,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: 16,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &instance_attributes,
            }),
        ];
        let alpha_blend = wgpu::BlendState::ALPHA_BLENDING;
        let debug_line_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Unorm8x4, 3 => Float32
        ];
        let debug_line_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: 32,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &debug_line_attributes,
            }),
        ];
        let pipeline_in = |
            layout: &wgpu::PipelineLayout,
            label: &str,
            vertex: &str,
            fragment: &str,
            buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
            topology: wgpu::PrimitiveTopology,
            cull: Option<wgpu::Face>,
            depth_write: bool,
            depth_test: bool,
            blend: Option<wgpu::BlendState>|
        {
            device
                .create_render_pipeline(
                    &wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(layout),
                        vertex: wgpu::VertexState {
                            module: &shader,
                            entry_point: Some(vertex),
                            compilation_options: Default::default(),
                            buffers,
                        },
                        primitive: wgpu::PrimitiveState {
                            topology,
                            cull_mode: cull,
                            ..Default::default()
                        },
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: wgpu::TextureFormat::Depth32Float,
                            depth_write_enabled: Some(depth_write),
                            depth_compare: Some(
                                if depth_test {
                                    wgpu::CompareFunction::GreaterEqual
                                } else {
                                    wgpu::CompareFunction::Always
                                },
                            ),
                            stencil: Default::default(),
                            bias: Default::default(),
                        }),
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &shader,
                            entry_point: Some(fragment),
                            compilation_options: wgpu::PipelineCompilationOptions {
                                constants: &sprite_constants,
                                ..Default::default()
                            },
                            targets: &[
                                Some(wgpu::ColorTargetState {
                                    format: config.format.remove_srgb_suffix(),
                                    blend,
                                    write_mask: wgpu::ColorWrites::ALL,
                                }),
                            ],
                        }),
                        multiview_mask: None,
                        cache: None,
                    },
                )
        };
        let pipeline = |
            label: &str,
            vertex: &str,
            fragment: &str,
            buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
            topology: wgpu::PrimitiveTopology,
            cull: Option<wgpu::Face>,
            depth_write: bool,
            depth_test: bool,
            blend: Option<wgpu::BlendState>|
        {
            pipeline_in(
                &layout,
                label,
                vertex,
                fragment,
                buffers,
                topology,
                cull,
                depth_write,
                depth_test,
                blend,
            )
        };
        let tri = wgpu::PrimitiveTopology::TriangleList;
        let solid = pipeline(
            "Terrain solid",
            "vs_terrain",
            "fs_solid",
            &terrain_buffers,
            tri,
            Some(wgpu::Face::Back),
            true,
            true,
            None,
        );
        let solid_mirror = pipeline(
            "Terrain solid (mirrored)",
            "vs_terrain",
            "fs_solid_mirror",
            &terrain_buffers,
            tri,
            Some(wgpu::Face::Front),
            true,
            true,
            None,
        );
        let translucent = pipeline(
            "Terrain translucent",
            "vs_terrain",
            "fs_translucent",
            &terrain_buffers,
            tri,
            Some(wgpu::Face::Back),
            true,
            true,
            Some(alpha_blend),
        );
        let sky = pipeline(
            "Sky",
            "vs_sky",
            "fs_sky",
            &[],
            tri,
            None,
            false,
            false,
            None,
        );
        let dark_disc = pipeline(
            "Dark disc",
            "vs_sky",
            "fs_dark_disc",
            &[],
            tri,
            None,
            false,
            false,
            Some(alpha_blend),
        );
        let lines = pipeline(
            "Block outline",
            "vs_line",
            "fs_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            true,
            true,
            Some(alpha_blend),
        );
        let lines_secondary = pipeline(
            "Block outline secondary",
            "vs_line",
            "fs_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            false,
            true,
            Some(alpha_blend),
        );
        let debug_lines = pipeline(
            "Debug lines",
            "vs_debug_line",
            "fs_debug_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            false,
            true,
            Some(alpha_blend),
        );
        let debug_lines_on_top = pipeline(
            "Debug lines on top",
            "vs_debug_line",
            "fs_debug_line",
            &debug_line_buffers,
            wgpu::PrimitiveTopology::TriangleStrip,
            None,
            false,
            false,
            Some(alpha_blend),
        );
        let globals = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Horizon globals"),
                    size: std::mem::size_of::<Globals>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let hand_globals = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("First-person hand globals"),
                    size: std::mem::size_of::<Globals>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let crosshair_globals = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Debug crosshair globals"),
                    size: std::mem::size_of::<Globals>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let mirror_globals = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Water mirror globals"),
                    size: std::mem::size_of::<Globals>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let prepared = match prepared {
            Some(prepared) => prepared.resplit(layers, split),
            None => {
                PreparedTextures::with_split(
                    sprite_pixels,
                    sprite_size,
                    layers,
                    sprite_mips,
                    forcefield,
                    split,
                )
            }
        };
        let mut mip_levels = 1;
        let gl = adapter.get_info().backend == wgpu::Backend::Gl;
        let pbr_maps = prepared
            .pbr
            .map(|(normals, specular, levels, layers, size)| {
                let kept = layers.min(device.limits().max_texture_array_layers);
                let count = array_layers(kept, gl);
                [("LabPBR normals", normals), ("LabPBR specular", specular)]
                    .map(|(label, mut data)| {
                        let layer_bytes = data.len() / layers as usize;
                        data.resize(layer_bytes * count as usize, 0);
                        device
                            .create_texture_with_data(
                                &queue,
                                &wgpu::TextureDescriptor {
                                    label: Some(label),
                                    size: wgpu::Extent3d {
                                        width: size,
                                        height: size,
                                        depth_or_array_layers: count,
                                    },
                                    mip_level_count: levels,
                                    sample_count: 1,
                                    dimension: wgpu::TextureDimension::D2,
                                    format: wgpu::TextureFormat::Rgba8Unorm,
                                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                                    view_formats: &[],
                                },
                                wgpu::util::TextureDataOrder::LayerMajor,
                                &data,
                            )
                    })
            });
        let sprite_textures: Vec<wgpu::Texture> = prepared
            .sprites
            .into_iter()
            .enumerate()
            .map(|(array, (mut mips, levels))| {
                let first = array as u32 * split;
                let used = layers.saturating_sub(first).clamp(1, split);
                let count = array_layers(used, gl);
                mips.resize(mips.len() / used as usize * count as usize, 0);
                mip_levels = levels;
                device
                    .create_texture_with_data(
                        &queue,
                        &wgpu::TextureDescriptor {
                            label: Some("Block sprites"),
                            size: wgpu::Extent3d {
                                width: sprite_size,
                                height: sprite_size,
                                depth_or_array_layers: count,
                            },
                            mip_level_count: levels,
                            sample_count: 1,
                            dimension: wgpu::TextureDimension::D2,
                            format: wgpu::TextureFormat::Rgba8Unorm,
                            usage: wgpu::TextureUsages::TEXTURE_BINDING
                                | wgpu::TextureUsages::COPY_DST
                                | wgpu::TextureUsages::COPY_SRC
                                | wgpu::TextureUsages::STORAGE_BINDING,
                            view_formats: &[],
                        },
                        wgpu::util::TextureDataOrder::LayerMajor,
                        &mips,
                    )
            })
            .collect();
        let animations = animate::SpriteAnimator::new(
            &device,
            animations,
            sprite_size,
            sprite_mips,
            &sprite_textures,
            split,
            animate::SpriteAnimator::compute(&adapter, &device),
        );
        let active_layer_words = animations.active_layer_words();
        let sprite_unused = device
            .create_texture(
                &wgpu::TextureDescriptor {
                    label: Some("Block sprites (unused)"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: array_layers(1, gl),
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
            )
            .create_view(
                &wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2Array),
                    ..Default::default()
                },
            );
        let sprite_views = sprite_views(&sprite_textures, &sprite_unused, None);
        let sprite_sampler = device.create_sampler(&sprite_sampler_descriptor(1));
        let lightmap = device
            .create_texture(
                &wgpu::TextureDescriptor {
                    label: Some("Lightmap"),
                    size: wgpu::Extent3d {
                        width: 16,
                        height: 16,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_DST
                        | wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                },
            );
        let lightmap_view = lightmap.create_view(&Default::default());
        let lightmap_sampler = device
            .create_sampler(
                &wgpu::SamplerDescriptor {
                    label: Some("Lightmap"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                },
            );
        let emission_stats = hdr_stats::EmissionStats::new(
            &device,
            split,
            sprite_textures.len() as u32,
        );
        let group = terrain_group(
            &device,
            "Horizon terrain resources",
            &bindings,
            &globals,
            &sprite_views,
            &sprite_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let crosshair_group = terrain_group(
            &device,
            "Debug crosshair resources",
            &bindings,
            &crosshair_globals,
            &sprite_views,
            &sprite_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let mirror_group = terrain_group(
            &device,
            "Water mirror resources",
            &bindings,
            &mirror_globals,
            &sprite_views,
            &sprite_sampler,
            &lightmap_view,
            &lightmap_sampler,
            &emission_stats.view,
        );
        let index_quads = 1 << 16;
        let indices = Self::quad_indices(&device, index_quads);
        let instance_capacity = 4096;
        let instances = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Section origins"),
                    size: instance_capacity * 16,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST
                        | wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                },
            );
        let outline = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Outline"),
                    size: 32 * 2 * MAX_OUTLINE_EDGES,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let debug_line_buffer = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Debug lines"),
                    size: 32 * 4096,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let (atlas_pixels, atlas_width, atlas_height) = hud_atlas;
        let limit = device.limits().max_texture_dimension_2d;
        if atlas_width.max(atlas_height) > limit {
            return Err(
                format!(
                    "the shared atlas is {atlas_width}x{atlas_height}; this GPU allows {limit}x{limit}"
                )
                    .into(),
            );
        }
        let atlas = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("Shared atlas"),
                    size: wgpu::Extent3d {
                        width: atlas_width,
                        height: atlas_height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_DST | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                atlas_pixels,
            );
        let atlas_view = atlas.create_view(&Default::default());
        let (glint_pixels, glint_width, glint_height) = glint;
        let glint_texture = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("Enchanted glint"),
                    size: wgpu::Extent3d {
                        width: glint_width,
                        height: glint_height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                glint_pixels,
            );
        let glint_view = glint_texture.create_view(&Default::default());
        let glint_sampler = device
            .create_sampler(
                &wgpu::SamplerDescriptor {
                    label: Some("Glint"),
                    address_mode_u: wgpu::AddressMode::Repeat,
                    address_mode_v: wgpu::AddressMode::Repeat,
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                },
            );
        let (glint_armor_pixels, glint_armor_width, glint_armor_height) = glint_armor;
        let glint_armor_texture = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("Enchanted armor glint"),
                    size: wgpu::Extent3d {
                        width: glint_armor_width,
                        height: glint_armor_height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                glint_armor_pixels,
            );
        let glint_armor_view = glint_armor_texture.create_view(&Default::default());
        let glint_views = [glint_view.clone(), glint_armor_view.clone()];
        let mut hud = HudRenderer::new(
            &device,
            config.format.remove_srgb_suffix(),
            &atlas_view,
            &glint_view,
            &glint_sampler,
        )?;
        hud.atlas_texture = Some(atlas.clone());
        let entity_shader = device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Horizon entities"),
                source: wgpu::ShaderSource::Wgsl(entity_shader().into()),
            });
        let entity_bindings = device
            .create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("Entity bindings"),
                    entries: &[
                        entry(
                            0,
                            vf,
                            wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                        ),
                        entry(
                            1,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                        entry(
                            2,
                            vf,
                            wgpu::BindingType::Sampler(
                                wgpu::SamplerBindingType::Filtering,
                            ),
                        ),
                        entry(
                            3,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                        entry(
                            4,
                            vf,
                            wgpu::BindingType::Sampler(
                                wgpu::SamplerBindingType::Filtering,
                            ),
                        ),
                        entry(
                            5,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                        entry(
                            6,
                            vf,
                            wgpu::BindingType::Sampler(
                                wgpu::SamplerBindingType::Filtering,
                            ),
                        ),
                        entry(
                            7,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                    ],
                },
            );
        let weather = weather::Weather::new(
            &device,
            config.format.remove_srgb_suffix(),
            &entity_bindings,
            &entity_shader,
        );
        let atlas_sampler = device
            .create_sampler(
                &wgpu::SamplerDescriptor {
                    label: Some("Atlas"),
                    ..Default::default()
                },
            );
        let entity_group = device
            .create_bind_group(
                &wgpu::BindGroupDescriptor {
                    label: Some("Entity resources"),
                    layout: &entity_bindings,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: globals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&atlas_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(&lightmap_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&glint_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::Sampler(&glint_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: wgpu::BindingResource::TextureView(
                                &glint_armor_view,
                            ),
                        },
                    ],
                },
            );
        let hand_group = device
            .create_bind_group(
                &wgpu::BindGroupDescriptor {
                    label: Some("First-person hand resources"),
                    layout: &entity_bindings,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: hand_globals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&atlas_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&atlas_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(&lightmap_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::Sampler(&lightmap_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: wgpu::BindingResource::TextureView(&glint_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: wgpu::BindingResource::Sampler(&glint_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: wgpu::BindingResource::TextureView(
                                &glint_armor_view,
                            ),
                        },
                    ],
                },
            );
        let entity_layout = device
            .create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("Entity layout"),
                    bind_group_layouts: &[Some(&entity_bindings)],
                    ..Default::default()
                },
            );
        let cloud_bindings = device
            .create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("Cloud bindings"),
                    entries: &[
                        entry(
                            0,
                            wgpu::ShaderStages::VERTEX,
                            wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                        ),
                    ],
                },
            );
        let cloud_uniform = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Cloud transforms and colors"),
                    size: std::mem::size_of::<crate::clouds::Uniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let cloud_group = device
            .create_bind_group(
                &wgpu::BindGroupDescriptor {
                    label: Some("Cloud resources"),
                    layout: &cloud_bindings,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: cloud_uniform.as_entire_binding(),
                        },
                    ],
                },
            );
        let cloud_layout = device
            .create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("Cloud layout"),
                    bind_group_layouts: &[Some(&entity_bindings), Some(&cloud_bindings)],
                    ..Default::default()
                },
            );
        let cloud_buffer = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Cloud vertices"),
                    size: 4 * std::mem::size_of::<Vertex>() as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let entity_attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Uint32, 3 => Unorm8x4, 4 => Uint8x4, 5
            => Snorm8x4, 6 => Float32x2
        ];
        let entity_vertex = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &entity_attributes,
            }),
        ];
        #[allow(clippy::too_many_arguments)]
        let entity_pipeline_with = |
            label,
            cull_mode,
            depth_write,
            compare,
            bias,
            blend,
            clouds,
            fragment: &str,
            write_mask|
        {
            device
                .create_render_pipeline(
                    &wgpu::RenderPipelineDescriptor {
                        label: Some(label),
                        layout: Some(
                            if clouds { &cloud_layout } else { &entity_layout },
                        ),
                        vertex: wgpu::VertexState {
                            module: &entity_shader,
                            entry_point: Some(
                                if clouds { "vs_cloud" } else { "vs_entity" },
                            ),
                            compilation_options: Default::default(),
                            buffers: &entity_vertex,
                        },
                        primitive: wgpu::PrimitiveState {
                            cull_mode,
                            ..Default::default()
                        },
                        depth_stencil: Some(wgpu::DepthStencilState {
                            format: wgpu::TextureFormat::Depth32Float,
                            depth_write_enabled: Some(depth_write),
                            depth_compare: Some(compare),
                            stencil: Default::default(),
                            bias,
                        }),
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &entity_shader,
                            entry_point: Some(fragment),
                            compilation_options: Default::default(),
                            targets: &[
                                Some(wgpu::ColorTargetState {
                                    format: config.format.remove_srgb_suffix(),
                                    blend: Some(blend),
                                    write_mask,
                                }),
                            ],
                        }),
                        multiview_mask: None,
                        cache: None,
                    },
                )
        };
        let entity_pipeline = |
            label,
            cull_mode,
            depth_write,
            compare,
            bias,
            blend,
            clouds|
        {
            entity_pipeline_with(
                label,
                cull_mode,
                depth_write,
                compare,
                bias,
                blend,
                clouds,
                "fs_entity",
                wgpu::ColorWrites::ALL,
            )
        };
        let water_mask_pipeline = entity_pipeline_with(
            "Water mask",
            None,
            true,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            alpha_blend,
            false,
            "fs_water_mask",
            wgpu::ColorWrites::empty(),
        );
        let crumbling_pipeline = entity_pipeline(
            "Breaking cracks",
            Some(wgpu::Face::Back),
            false,
            wgpu::CompareFunction::GreaterEqual,
            wgpu::DepthBiasState {
                constant: 10,
                slope_scale: 1.0,
                clamp: 0.0,
            },
            CRUMBLING_BLEND,
            false,
        );
        let shadow_blob_pipeline = entity_pipeline_with(
            "Entity shadows",
            Some(wgpu::Face::Back),
            false,
            wgpu::CompareFunction::GreaterEqual,
            wgpu::DepthBiasState {
                constant: 128,
                slope_scale: 0.015,
                clamp: 0.0,
            },
            alpha_blend,
            false,
            "fs_entity_shadow",
            wgpu::ColorWrites::ALL,
        );
        let translucent_item_pipeline = entity_pipeline(
            "Translucent items",
            None,
            false,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            alpha_blend,
            false,
        );
        let cloud_pipeline = entity_pipeline(
            "Clouds",
            Some(wgpu::Face::Back),
            true,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            alpha_blend,
            true,
        );
        let see_through_pipeline = entity_pipeline(
            "See-through text",
            Some(wgpu::Face::Back),
            false,
            wgpu::CompareFunction::Always,
            Default::default(),
            alpha_blend,
            false,
        );
        let text_polygon_offset_pipeline = entity_pipeline(
            "Polygon offset text",
            Some(wgpu::Face::Back),
            true,
            wgpu::CompareFunction::GreaterEqual,
            wgpu::DepthBiasState {
                constant: 10,
                slope_scale: 1.0,
                clamp: 0.0,
            },
            alpha_blend,
            false,
        );
        let entity_pipeline = entity_pipeline(
            "Entities",
            None,
            true,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            alpha_blend,
            false,
        );
        let one_one = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let energy_swirl_pipeline = entity_pipeline_with(
            "Energy swirls",
            None,
            false,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            wgpu::BlendState {
                color: one_one,
                alpha: one_one,
            },
            false,
            "fs_energy_swirl",
            wgpu::ColorWrites::ALL,
        );
        let hdr_mark_pipeline = entity_pipeline_with(
            "HDR particle mark",
            None,
            false,
            wgpu::CompareFunction::GreaterEqual,
            Default::default(),
            wgpu::BlendState::REPLACE,
            false,
            "fs_hdr_mark",
            wgpu::ColorWrites::ALPHA,
        );
        let lightning_attributes = wgpu::vertex_attr_array![7 => Float32x3];
        let lightning_vertex = [
            entity_vertex[0].clone(),
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<[f32; 3]>() as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &lightning_attributes,
            }),
        ];
        let additive_descriptor = wgpu::RenderPipelineDescriptor {
            label: Some("Additive entities"),
            layout: Some(&entity_layout),
            vertex: wgpu::VertexState {
                module: &entity_shader,
                entry_point: Some("vs_entity"),
                compilation_options: Default::default(),
                buffers: &entity_vertex,
            },
            primitive: wgpu::PrimitiveState {
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &entity_shader,
                entry_point: Some("fs_celestial"),
                compilation_options: Default::default(),
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: config.format.remove_srgb_suffix(),
                        blend: Some(wgpu::BlendState {
                            color: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::SrcAlpha,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                            alpha: wgpu::BlendComponent {
                                src_factor: wgpu::BlendFactor::SrcAlpha,
                                dst_factor: wgpu::BlendFactor::One,
                                operation: wgpu::BlendOperation::Add,
                            },
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ],
            }),
            multiview_mask: None,
            cache: None,
        };
        let additive_pipeline = device.create_render_pipeline(&additive_descriptor);
        let dragon_rays_pipeline = device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("Dragon death rays"),
                    primitive: wgpu::PrimitiveState {
                        cull_mode: Some(wgpu::Face::Back),
                        ..additive_descriptor.primitive
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        depth_write_enabled: Some(true),
                        ..additive_descriptor.depth_stencil.clone().unwrap()
                    }),
                    ..additive_descriptor.clone()
                },
            );
        let mark_targets = [
            Some(wgpu::ColorTargetState {
                format: config.format.remove_srgb_suffix(),
                blend: Some(wgpu::BlendState::REPLACE),
                write_mask: wgpu::ColorWrites::ALPHA,
            }),
        ];
        let hdr_mark_lightning_pipeline = device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("HDR lightning mark"),
                    vertex: wgpu::VertexState {
                        entry_point: Some("vs_lightning"),
                        buffers: &lightning_vertex,
                        ..additive_descriptor.vertex.clone()
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &entity_shader,
                        entry_point: Some("fs_hdr_mark"),
                        compilation_options: Default::default(),
                        targets: &mark_targets,
                    }),
                    ..additive_descriptor.clone()
                },
            );
        let lightning_pipeline = device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("Lightning"),
                    vertex: wgpu::VertexState {
                        entry_point: Some("vs_lightning"),
                        buffers: &lightning_vertex,
                        ..additive_descriptor.vertex.clone()
                    },
                    ..additive_descriptor
                },
            );
        let celestial_pipeline = device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("Celestial bodies"),
                    layout: Some(&entity_layout),
                    vertex: wgpu::VertexState {
                        module: &entity_shader,
                        entry_point: Some("vs_entity"),
                        compilation_options: Default::default(),
                        buffers: &entity_vertex,
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::Always),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &entity_shader,
                        entry_point: Some("fs_sky_celestial"),
                        compilation_options: Default::default(),
                        targets: &[
                            Some(wgpu::ColorTargetState {
                                format: config.format.remove_srgb_suffix(),
                                blend: Some(wgpu::BlendState {
                                    color: wgpu::BlendComponent {
                                        src_factor: wgpu::BlendFactor::One,
                                        dst_factor: wgpu::BlendFactor::One,
                                        operation: wgpu::BlendOperation::Add,
                                    },
                                    alpha: wgpu::BlendComponent {
                                        src_factor: wgpu::BlendFactor::Zero,
                                        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                                        operation: wgpu::BlendOperation::Add,
                                    },
                                }),
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                        ],
                    }),
                    multiview_mask: None,
                    cache: None,
                },
            );
        let forcefield_size = forcefield.1;
        let (forcefield_mips, forcefield_levels) = prepared.forcefield;
        let forcefield_texture = device
            .create_texture_with_data(
                &queue,
                &wgpu::TextureDescriptor {
                    label: Some("Forcefield"),
                    size: wgpu::Extent3d {
                        width: forcefield_size,
                        height: forcefield_size,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: forcefield_levels,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                &forcefield_mips,
            );
        let forcefield_view = forcefield_texture.create_view(&Default::default());
        let forcefield_sampler = device
            .create_sampler(
                &wgpu::SamplerDescriptor {
                    label: Some("Forcefield"),
                    address_mode_u: wgpu::AddressMode::Repeat,
                    address_mode_v: wgpu::AddressMode::Repeat,
                    min_filter: wgpu::FilterMode::Linear,
                    mag_filter: wgpu::FilterMode::Nearest,
                    mipmap_filter: wgpu::MipmapFilterMode::Linear,
                    ..Default::default()
                },
            );
        let border_uniform = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("World border"),
                    size: std::mem::size_of::<BorderUniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let border_vertices = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("World border vertices"),
                    size: 16
                        * std::mem::size_of::<crate::border_render::BorderVertex>()
                            as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let border_bindings = device
            .create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("World border bindings"),
                    entries: &[
                        entry(
                            0,
                            vf,
                            wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                        ),
                        entry(
                            1,
                            vf,
                            wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                        ),
                        entry(
                            2,
                            vf,
                            wgpu::BindingType::Sampler(
                                wgpu::SamplerBindingType::Filtering,
                            ),
                        ),
                        entry(
                            3,
                            vf,
                            wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                        ),
                    ],
                },
            );
        let border_group = device
            .create_bind_group(
                &wgpu::BindGroupDescriptor {
                    label: Some("World border resources"),
                    layout: &border_bindings,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: globals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(
                                &forcefield_view,
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&forcefield_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: border_uniform.as_entire_binding(),
                        },
                    ],
                },
            );
        let border_layout = device
            .create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("World border layout"),
                    bind_group_layouts: &[Some(&border_bindings)],
                    ..Default::default()
                },
            );
        let border_shader = device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Horizon world border"),
                source: wgpu::ShaderSource::Wgsl(include_str!("border.wgsl").into()),
            });
        let border_attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        let border_pipeline = device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("World border"),
                    layout: Some(&border_layout),
                    vertex: wgpu::VertexState {
                        module: &border_shader,
                        entry_point: Some("vs_border"),
                        compilation_options: Default::default(),
                        buffers: &[
                            Some(wgpu::VertexBufferLayout {
                                array_stride: std::mem::size_of::<
                                    crate::border_render::BorderVertex,
                                >() as u64,
                                step_mode: wgpu::VertexStepMode::Vertex,
                                attributes: &border_attributes,
                            }),
                        ],
                    },
                    primitive: wgpu::PrimitiveState {
                        cull_mode: None,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                        stencil: Default::default(),
                        bias: wgpu::DepthBiasState {
                            constant: 3,
                            slope_scale: 3.0,
                            clamp: 0.0,
                        },
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &border_shader,
                        entry_point: Some("fs_border"),
                        compilation_options: Default::default(),
                        targets: &[
                            Some(wgpu::ColorTargetState {
                                format: config.format.remove_srgb_suffix(),
                                blend: Some(wgpu::BlendState {
                                    color: wgpu::BlendComponent {
                                        src_factor: wgpu::BlendFactor::SrcAlpha,
                                        dst_factor: wgpu::BlendFactor::One,
                                        operation: wgpu::BlendOperation::Add,
                                    },
                                    alpha: wgpu::BlendComponent {
                                        src_factor: wgpu::BlendFactor::One,
                                        dst_factor: wgpu::BlendFactor::Zero,
                                        operation: wgpu::BlendOperation::Add,
                                    },
                                }),
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                        ],
                    }),
                    multiview_mask: None,
                    cache: None,
                },
            );
        let screen_shader = device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Horizon screen effects"),
                source: wgpu::ShaderSource::Wgsl(include_str!("screen.wgsl").into()),
            });
        let screen_attributes = wgpu::vertex_attr_array![
            0 => Float32x2, 1 => Float32x2, 2 => Float32x4, 3 => Float32x4
        ];
        let screen_vertex = [
            Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<crate::screen_effects::ScreenVertex>()
                    as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &screen_attributes,
            }),
        ];
        let vignette_blend = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::OneMinusSrc,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let screen_pipelines: [wgpu::RenderPipeline; 8] = std::array::from_fn(|i| {
            let blur = i as u32 & crate::screen_effects::SAMPLE_BLUR != 0;
            let (entry, blend) = match (i & 4 == 0, blur) {
                (true, false) => ("fs_screen", alpha_blend),
                (true, true) => ("fs_screen_blur", alpha_blend),
                (false, false) => ("fs_vignette", vignette_blend),
                (false, true) => ("fs_vignette_blur", vignette_blend),
            };
            let clamp = i as u32 & crate::screen_effects::SAMPLE_CLAMP != 0;
            let constants = [("CLAMP", f64::from(u8::from(clamp)))];
            let compilation_options = wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            };
            device
                .create_render_pipeline(
                    &wgpu::RenderPipelineDescriptor {
                        label: Some("Screen effects"),
                        layout: Some(&entity_layout),
                        vertex: wgpu::VertexState {
                            module: &screen_shader,
                            entry_point: Some("vs_screen"),
                            compilation_options: compilation_options.clone(),
                            buffers: &screen_vertex,
                        },
                        primitive: wgpu::PrimitiveState {
                            cull_mode: None,
                            ..Default::default()
                        },
                        depth_stencil: None,
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &screen_shader,
                            entry_point: Some(entry),
                            compilation_options,
                            targets: &[
                                Some(wgpu::ColorTargetState {
                                    format: config.format.remove_srgb_suffix(),
                                    blend: Some(blend),
                                    write_mask: wgpu::ColorWrites::ALL,
                                }),
                            ],
                        }),
                        multiview_mask: None,
                        cache: None,
                    },
                )
        });
        let screen_capacity = 64;
        let screen_buffer = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Screen effect vertices"),
                    size: screen_capacity
                        * std::mem::size_of::<crate::screen_effects::ScreenVertex>()
                            as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let celestial_buffer = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Celestial vertices"),
                    size: 2048 * 4 * std::mem::size_of::<Vertex>() as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let entity_capacity = 1 << 14;
        let entity_buffer = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Entity vertices"),
                    size: entity_capacity * std::mem::size_of::<Vertex>() as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let flat_wanted = flat::wanted(&adapter, &device);
        let arena = arena::Arena::new(
            &device,
            std::mem::size_of::<TerrainVertex>() as u64,
            1 << 20,
            flat_wanted,
        );
        let flat = flat_wanted
            .then(|| {
                let buffers = [
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<TerrainVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &TERRAIN_ATTRIBUTES,
                    }),
                ];
                let info = adapter.get_info();
                let min_sections = if flat::is_broken_intel_vulkan(&info)
                    || std::env::var("HORIZON_FLAT_DRAWS").as_deref() == Ok("1")
                {
                    0
                } else if flat::for_vanilla(&info) {
                    flat::MIN_SECTIONS
                } else {
                    usize::MAX
                };
                flat::Flat::new(
                    &device,
                    &bindings,
                    arena.page_vertices(),
                    min_sections,
                    |layout, label, fragment, blend, cull| {
                        pipeline_in(
                            layout,
                            label,
                            "vs_terrain_flat",
                            fragment,
                            &buffers,
                            tri,
                            cull,
                            true,
                            true,
                            blend,
                        )
                    },
                )
            });
        let sorted_indices = arena::Arena::indices(&device, 1 << 16, flat.is_some());
        let multi_draw = device
            .features()
            .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
            && adapter
                .get_downlevel_capabilities()
                .flags
                .contains(wgpu::DownlevelFlags::INDIRECT_EXECUTION);
        let indirect = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Section draws"),
                    size: 1024 * 20,
                    usage: if multi_draw {
                        wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST
                    } else {
                        wgpu::BufferUsages::COPY_DST
                    },
                    mapped_at_creation: false,
                },
            );
        let cull_env = std::env::var("HORIZON_GPU_CULL");
        let adapter_info = adapter.get_info();
        let cull = cull::Cull::supported(&adapter, &device)
            .filter(|_| gpu_culling_requested(&adapter_info, cull_env.as_deref().ok()))
            .map(|depth_test| match cull_env.as_deref() {
                Ok("shader") => cull::DepthTest::InShader,
                _ => depth_test,
            })
            .map(|depth_test| {
                let mut cull = cull::Cull::new(
                    &device,
                    config.format.remove_srgb_suffix(),
                    depth_test,
                );
                cull.always = cull_env.as_deref() == Ok("all");
                if !cull.always && adapter_info.backend == wgpu::Backend::Metal {
                    cull.min_sections = cull::TILED_MIN_SECTIONS;
                }
                cull
            });
        let depth = Self::depth(&device, &config);
        let world_post = world_post::Post::new(
            &device,
            config.format.remove_srgb_suffix(),
        );
        let uploads = upload::Uploads::new(&device);
        let section_uploads = upload::Uploads::with_chunk(&device, SECTION_UPLOAD_CHUNK);
        let stars = stars::Stars::new(&device, config.format.remove_srgb_suffix());
        let entity_outline = entity_outline::EntityOutline::new(
            &device,
            (&entity_shader, &entity_layout, &entity_vertex),
            config.format.remove_srgb_suffix(),
        );
        let panorama = panorama::Panorama::new(
            &device,
            &queue,
            config.format.remove_srgb_suffix(),
            panorama_faces,
        );
        if previous.is_none() {
            startup_step(
                format_args!(
                    "pipelines ready (multi-draw {}, occlusion culling {}, GPU timer {})",
                    on_off(multi_draw), on_off(cull.is_some()), on_off(gpu_timer
                    .is_some()),
                ),
            );
        }
        Ok(Self {
            display: DisplayWatch::default(),
            display_fresh: false,
            instance,
            adapter,
            surface,
            spare_surface: std::sync::Mutex::new(None),
            offscreen,
            in_flight: std::collections::VecDeque::new(),
            paced_elsewhere: false,
            first_frame: if previous.is_none() {
                FirstFrame::Acquire
            } else {
                FirstFrame::Drawn
            },
            gpu_timer,
            gpu_times: Vec::new(),
            lightmap_pixels: [0; 16 * 16 * 4],
            last_wait: std::time::Duration::ZERO,
            last_encode: std::time::Duration::ZERO,
            window,
            device,
            queue,
            device_lost,
            config,
            solid,
            translucent,
            flat_on: flat.is_some(),
            cull_on: cull.is_some(),
            sides_on: true,
            cull,
            flat,
            sky,
            dark_disc,
            lines,
            lines_secondary,
            debug_lines,
            debug_lines_on_top,
            debug_line_buffer,
            debug_line_capacity: 4096,
            crosshair_group,
            crosshair_globals,
            solid_mirror,
            mirror_globals,
            mirror_group,
            mirror: None,
            entity_pipeline,
            hdr_mark_pipeline,
            hdr_mark_lightning_pipeline,
            weather,
            crumbling_pipeline,
            shadow_blob_pipeline,
            translucent_item_pipeline,
            water_mask_pipeline,
            cloud_pipeline,
            cloud_mesh: Default::default(),
            cloud_buffer,
            cloud_capacity: 4,
            cloud_uniform,
            cloud_group,
            additive_pipeline,
            dragon_rays_pipeline,
            energy_swirl_pipeline,
            lightning_pipeline,
            lightning: lightning::Renderer::new(),
            see_through_pipeline,
            text_polygon_offset_pipeline,
            celestial_pipeline,
            celestial_buffer,
            end_sky: end_sky::EndSky::default(),
            stars,
            entity_outline,
            panorama,
            border_pipeline,
            border_group,
            border_uniform,
            border_vertices,
            screen_pipelines,
            screen_buffer,
            screen_capacity,
            entity_group,
            entity_bindings,
            hand_group,
            hand_globals,
            entity_buffer,
            entity_capacity,
            entity_batch: EntityBatch::default(),
            group,
            globals,
            pbr_maps,
            lightmap,
            sprite_textures,
            sprite_unused,
            mip_levels,
            mipmaps: mip_levels - 1,
            terrain_layout: bindings,
            terrain_sprites: sprite_constants.map(|(_, v)| v),
            sprite_split: split,
            sprite_sampler,
            texture_filtering: 0,
            max_anisotropy: 1,
            lightmap_view,
            lightmap_sampler,
            animations,
            active_animated_layers: vec![0; active_layer_words],
            uploads,
            section_uploads,
            section_copies: None,
            section_copy_bytes: 0,
            lightmap_uploaded: false,
            pack_lightmap: None,
            sprite_minimum_size,
            indices,
            index_quads,
            instances,
            instance_capacity,
            outline,
            depth,
            sections: resident::Resident::default(),
            lods: HashMap::new(),
            lod_cutout: Default::default(),
            lod_retiring: Default::default(),
            lod_leaving: Vec::new(),
            lod_pending: None,
            detail_columns: Default::default(),
            detail_revision: 0,
            arena,
            sorted_indices,
            translucent_sorter: translucency::Sorter::default(),
            translucency_cursor: 0,
            indirect,
            indirect_capacity: 1024,
            multi_draw,
            visible: Vec::new(),
            visible_lods: Vec::new(),
            shadow_visible: Vec::new(),
            translucent_draws: Vec::new(),
            origins: Vec::new(),
            draws: Vec::new(),
            draw_pages: Vec::new(),
            phase2_draws: Vec::new(),
            phase2_pages: Vec::new(),
            solid_runs: page_runs::PageRuns::default(),
            phase2_runs: page_runs::PageRuns::default(),
            shadow_runs: page_runs::PageRuns::default(),
            block_entities: Default::default(),
            section_uploaded: Default::default(),
            block_entity_revision: next_block_entity_revision(),
            light_blocks: Default::default(),
            light_revision: 0,
            occlusion: occlusion::Occlusion::new(
                crate::chunk::MIN_Y,
                crate::chunk::HEIGHT / 16,
            ),
            layout: crate::chunk::ColumnLayout::VANILLA,
            world_post,
            pending_commands: Vec::new(),
            metal_hud: None,
            camera_sky: false,
            hdr: None,
            emission_stats,
            hdr_output,
            hdr_marker: None,
            pack_post: None,
            native: None,
            pass_timing: pack_timing::PassTiming::logging(),
            own_timing: None,
            pack_entity_rest: Vec::new(),
            cloud_bindings,
            pack_weather: None,
            pack_atlas: None,
            pack_terrain_flat: false,
            hud,
            menu_blur: None,
            post_effects: None,
            readback: readback::Readback::default(),
            info,
            glint_views,
            suspended: !drawable_size(size.width, size.height, max_side),
            acquire_validation_failures: 0,
            surface_unconfigured: false,
            drawn_sections: 0,
            section_draws: 0,
            section_draw_calls: 0,
            uploaded_bytes: 0,
            started: Instant::now(),
            screenshot: None,
            screenshot_result: None,
            screenshot_quality: 1,
            screenshot_halvings: 0,
            gamma: 0.5,
            improved_transparency: false,
            oit: None,
            fullbright: false,
            animated_textures: true,
            present_modes,
        })
    }
    /// LevelRenderer.submitBlockOutline: the buffer holds `edges` per stroke, the black
    /// secondary stroke first when high contrast is on.
    fn draw_outline(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        edges: u32,
        high_contrast: bool,
    ) {
        pass.set_vertex_buffer(0, self.outline.slice(..));
        if high_contrast {
            pass.set_pipeline(&self.lines_secondary);
            pass.draw(0..4, 0..edges);
        }
        pass.set_pipeline(&self.lines);
        let first = if high_contrast { edges } else { 0 };
        pass.draw(0..4, first..first + edges);
    }
    fn quad_indices(device: &wgpu::Device, quads: u32) -> wgpu::Buffer {
        let indices: Vec<u32> = (0..quads)
            .flat_map(|q| {
                let b = q * 4;
                [b, b + 1, b + 2, b, b + 2, b + 3]
            })
            .collect();
        device
            .create_buffer_init(
                &wgpu::util::BufferInitDescriptor {
                    label: Some("Quad indices"),
                    contents: bytemuck::cast_slice(&indices),
                    usage: wgpu::BufferUsages::INDEX,
                },
            )
    }
    fn offscreen_target(
        device: &wgpu::Device,
        config: &wgpu::SurfaceConfiguration,
    ) -> wgpu::Texture {
        device
            .create_texture(
                &wgpu::TextureDescriptor {
                    label: Some("Offscreen frame"),
                    size: wgpu::Extent3d {
                        width: config.width,
                        height: config.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: config.format,
                    usage: config.usage,
                    view_formats: &config.view_formats,
                },
            )
    }
    /// Hand the window surface over to the renderer that replaces this one on
    /// the same device (it takes `spare_surface`).
    pub fn release_surface(&mut self) {
        *self
            .spare_surface
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self.surface.take();
    }
    /// Reattach a window after surface loss or a failed renderer replacement.
    pub fn recreate_surface(&mut self) -> Result<()> {
        if self.offscreen.is_some() {
            return Ok(());
        }
        let spare = self
            .spare_surface
            .get_mut()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        self.surface = None;
        let surface = match spare {
            Some(surface) => surface,
            None => self.instance.create_surface(self.window.clone())?,
        };
        let configured = Self::configure(
            &self.device,
            &surface,
            &self.surface_config(),
            self.hdr.as_ref(),
            &self.device_lost,
        );
        if let Err(e) = &configured {
            log::warn!(
                "Horizon renderer: the new window surface did not configure ({e}); retrying"
            );
        }
        self.surface_unconfigured = configured.is_err();
        self.surface = Some(surface);
        Ok(())
    }
    /// The world's depth, which occlusion culling's test and post effects may read.
    fn depth(
        device: &wgpu::Device,
        config: &wgpu::SurfaceConfiguration,
    ) -> wgpu::TextureView {
        device
            .create_texture(
                &wgpu::TextureDescriptor {
                    label: Some("Horizon depth"),
                    size: wgpu::Extent3d {
                        width: config.width,
                        height: config.height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Depth32Float,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                },
            )
            .create_view(&Default::default())
    }
    /// VSync on presents with Fifo, capped to the display's refresh rate in a
    /// window and in fullscreen alike; Horizon's present-mode setting applies
    /// only with VSync off (`window::chosen_present_mode`).
    pub fn set_present_mode(&mut self, vsync: bool, mode: crate::graphics::PresentMode) {
        use crate::graphics::PresentMode as P;
        use crate::window::{PresentMode, chosen_present_mode};
        let supported: Vec<PresentMode> = self
            .present_modes
            .iter()
            .filter_map(|m| match m {
                wgpu::PresentMode::Fifo => Some(PresentMode::Fifo),
                wgpu::PresentMode::Mailbox => Some(PresentMode::Mailbox),
                wgpu::PresentMode::Immediate => Some(PresentMode::Immediate),
                _ => None,
            })
            .collect();
        let setting = match mode {
            P::Auto => None,
            P::Fifo => Some(PresentMode::Fifo),
            P::Mailbox => Some(PresentMode::Mailbox),
            P::Immediate => Some(PresentMode::Immediate),
        };
        let mode = match chosen_present_mode(&supported, vsync, setting) {
            Some(PresentMode::Mailbox) => wgpu::PresentMode::Mailbox,
            Some(PresentMode::Immediate) => wgpu::PresentMode::Immediate,
            _ => wgpu::PresentMode::Fifo,
        };
        if self.config.present_mode != mode && self.surface.is_some() {
            self.config.present_mode = mode;
            self.configure_surface();
        }
    }
    /// Follows the window to `width` x `height`. A size the swapchain can't take
    /// ([`drawable_size`]) keeps the last one and draws nothing until the next.
    pub fn resize(&mut self, width: u32, height: u32) {
        let max = self.device.limits().max_texture_dimension_2d;
        self.suspended = !drawable_size(width, height, max);
        if self.suspended {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        if let Some(surface) = &self.surface {
            if self.camera_sky {
                horizon_ios::set_camera_background(surface, true);
            }
            self.configure_surface();
        } else {
            self.offscreen = Some(Self::offscreen_target(&self.device, &self.config));
        }
        self.depth = Self::depth(&self.device, &self.config);
    }
    /// Whether sections are drawn as one index list per frame (`flat`).
    pub fn flat_draws(&self) -> bool {
        self.flat_on
    }
    /// Switches between flat and per-section draws, for A/B checks.
    pub fn set_flat_draws(&mut self, on: bool) -> Result<()> {
        if on && self.flat.is_none() {
            return Err("flat section draws are off on this device".into());
        }
        self.flat_on = on;
        Ok(())
    }
    /// Whether one of Horizon's own packs reads the water mirror, which needs the frame's
    /// `water_plane`.
    pub fn wants_water_plane(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.frame.reflects)
    }
    /// Whether solid quads facing away from the eye are left out.
    pub fn section_sides(&self) -> bool {
        self.sides_on
    }
    /// Switches leaving out solid quads facing away, for A/B checks.
    pub fn set_section_sides(&mut self, on: bool) {
        self.sides_on = on;
    }
    /// Whether solid sections are occlusion culled (`cull`).
    pub fn section_cull(&self) -> bool {
        self.cull_on
    }
    /// Switches occlusion culling, for A/B checks.
    pub fn set_section_cull(&mut self, on: bool) -> Result<()> {
        if on && self.cull.is_none() {
            return Err("occlusion culling is off on this device".into());
        }
        self.cull_on = on;
        Ok(())
    }
    /// Of the boxes occlusion culling's last test read back drew, how many
    /// it did not see and how many it drew, and the share of solid indices
    /// it hid.
    pub fn culled_sections(&self) -> Option<([usize; 2], f32)> {
        self.cull.as_ref().filter(|_| self.cull_on).map(|c| c.hidden)
    }
    pub fn section_count(&self) -> usize {
        self.sections.len()
    }
    /// Whether one of Horizon's own packs with `[shadow]` draws, whose shadow pass takes the
    /// frame's `shadow_only` quads.
    pub fn native_shadow(&self) -> bool {
        self.native.as_ref().is_some_and(|n| n.shadow.is_some())
    }
    /// What a shader pack's shadow pass draws of the entities this frame: (entities or block
    /// entities other than the player, so those Horizon's culling hides from the camera are
    /// kept for it; the local player, so its model is built in first person too). (false,
    /// false) without a pack or its shadow pass.
    pub fn pack_shadow_casters(&self) -> (bool, bool) {
        let Some((_, Some(post))) = &self.pack_post else {
            return (false, false);
        };
        let c = post.shadow_casters();
        ((c.entities && !c.only_player) || c.blocks, c.entities)
    }
    pub fn has_section(&self, key: SectionKey) -> bool {
        self.sections.contains(key)
    }
    /// Bring the cave culling graph up to date for `camera` without waiting:
    /// a search this starts runs on its worker while the frame is prepared,
    /// and `render` takes it if it has finished.
    pub fn start_occlusion(&mut self, camera: DVec3, distance: f32) {
        self.occlusion.update(camera, (distance / 16.0) as i32 + 2);
    }
    pub fn upload(&mut self, key: SectionKey, mesh: &SectionMesh) {
        self.occlusion.set(key, mesh.visibility);
        let changed = if mesh.block_entities.is_empty() {
            self.block_entities.remove(&key).is_some()
        } else {
            let old = self.block_entities.insert(key, mesh.block_entities.clone());
            old.as_deref() != Some(&mesh.block_entities[..])
        };
        if changed {
            self.block_entity_revision = next_block_entity_revision();
        }
        let lights_changed = if mesh.lights.is_empty() {
            self.light_blocks.remove(&key).is_some()
        } else {
            let old = self.light_blocks.insert(key, mesh.lights.clone());
            old.as_deref() != Some(&mesh.lights[..])
        };
        if lights_changed {
            self.light_revision += 1;
        }
        if !self.lod_retiring.is_empty() {
            self.lod_retiring.remove(&key);
        }
        let fading = match self.sections.find(key) {
            Some(old) => old.fading,
            None => (!self.lods.is_empty()).then(std::time::Instant::now),
        };
        if fading.is_none() {
            self.section_uploaded.entry(key).or_insert_with(std::time::Instant::now);
        }
        self.release_section(key);
        let section = self
            .upload_mesh(mesh)
            .map(|section| SectionGpu { fading, ..section });
        self.set_detail(
            key,
            section.is_some() || (mesh.solid.is_empty() && mesh.translucent.is_empty()),
        );
        if let Some(section) = section {
            self.sections.insert_with_bounds(key, section, mesh.bounds);
        }
    }
    fn upload_mesh(&mut self, mesh: &SectionMesh) -> Option<SectionGpu> {
        let solid = (mesh.solid.len() / 4) as u32;
        let translucent = (mesh.translucent.len() / 4) as u32;
        if solid + translucent == 0 {
            return None;
        }
        let max = solid.max(translucent);
        if max > self.index_quads {
            self.index_quads = max.next_power_of_two();
            self.indices = Self::quad_indices(&self.device, self.index_quads);
        }
        let vertices = (mesh.solid.len() + mesh.translucent.len()) as u64;
        let encoder = self
            .section_copies
            .get_or_insert_with(|| {
                self.device
                    .create_command_encoder(
                        &wgpu::CommandEncoderDescriptor {
                            label: Some("Section uploads"),
                        },
                    )
            });
        let (page, start) = self.arena.alloc(&self.device, encoder, vertices)?;
        let sorted_indices = if translucent > 0 {
            let indices = self
                .sorted_indices
                .alloc(&self.device, encoder, u64::from(translucent) * 6);
            if indices.is_none() {
                self.arena.release(page, start, vertices);
                return None;
            }
            indices
        } else {
            None
        };
        let flat_id = self
            .flat
            .as_mut()
            .map(|f| {
                f.add(
                    &self.device,
                    encoder,
                    &mut self.section_uploads,
                    page,
                    start,
                    vertices,
                )
            });
        let stride = std::mem::size_of::<TerrainVertex>() as u64;
        for (offset, part) in [(0, &mesh.solid), (mesh.solid.len(), &mesh.translucent)] {
            if !part.is_empty() {
                let bytes: &[u8] = bytemuck::cast_slice(part);
                self.uploaded_bytes += bytes.len() as u64;
                self.section_copy_bytes += bytes.len() as u64;
                self.section_uploads
                    .buffer(
                        encoder,
                        self.arena.buffer(page),
                        (start + offset as u64) * stride,
                        bytes,
                    );
            }
        }
        if self.section_copy_bytes >= SECTION_COPY_LIMIT
            && let Some(copies) = self.take_section_copies()
        {
            self.queue.submit([copies]);
        }
        let animated_layers = collect_animated_layers(
            mesh,
            |layer| self.animations.is_animated(layer),
        );
        Some(SectionGpu {
            page,
            start,
            solid,
            sides: if mesh.sides.quads() == solid {
                mesh.sides
            } else {
                Sides::unsorted(solid)
            },
            translucent,
            sort: translucency::SortState::new(
                mesh
                    .translucent
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|q| translucency::quad_center(q[0].pos, q[2].pos))
                    .collect(),
            ),
            sorted_indices,
            flat_id,
            fading: None,
            leaving: None,
            animated_layers,
        })
    }
    /// The section copies recorded since the last submission, closed.
    fn take_section_copies(&mut self) -> Option<wgpu::CommandBuffer> {
        let encoder = self.section_copies.take()?;
        self.section_copy_bytes = 0;
        self.section_uploads.finish(&encoder);
        Some(encoder.finish())
    }
    /// Draws `count` section draws from `first` with the arena and section
    /// origins bound: one indirect multi-draw, or a loop without it.
    /// Consecutive draws in one arena page share a vertex buffer binding,
    /// keeping the list's order (translucent sections go back to front).
    /// `indirect` holds the list's draws from `base`. Leaves the quad
    /// indices bound, as the draws after it expect.
    fn draw_sections(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        indirect: &wgpu::Buffer,
        base: u32,
        first: u32,
        count: u32,
    ) {
        let (draws, pages) = (&self.draws[..], &self.draw_pages[..]);
        let (mut i, end) = (first as usize, (first + count) as usize);
        while i < end {
            let (page, index_page) = pages[i];
            let run = pages[i..end]
                .iter()
                .take_while(|&&p| p == (page, index_page))
                .count();
            pass.set_vertex_buffer(0, self.arena.buffer(page).slice(..));
            let indices = index_page
                .map_or(&self.indices, |p| self.sorted_indices.buffer(p));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            if self.multi_draw {
                let offset = (i - base as usize) as u64 * 20;
                pass.multi_draw_indexed_indirect(indirect, offset, run as u32);
            } else {
                for d in &draws[i..i + run] {
                    pass.draw_indexed(d[2]..d[2] + d[0], d[3] as i32, d[4]..d[4] + 1);
                }
            }
            i += run;
        }
        if pages[first as usize..end].iter().any(|(_, sorted)| sorted.is_some()) {
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        }
    }
    fn release_section(&mut self, key: SectionKey) {
        if let Some(s) = self.sections.remove(key) {
            self.release_mesh(s);
        }
    }
    fn release_mesh(&mut self, s: SectionGpu) {
        if let (Some(flat), Some(id)) = (&mut self.flat, s.flat_id) {
            flat.remove(id);
        }
        if let Some((page, start)) = s.sorted_indices {
            self.sorted_indices.release(page, start, u64::from(s.translucent) * 6);
        }
        self.arena.release(s.page, s.start, u64::from(s.solid + s.translucent) * 4);
    }
    /// Video memory the arena keeps because fragmentation holds its pages
    /// partly used (a render distance that went down, far tiles that were
    /// replaced): moves the meshes off the sparsest page, a few MiB a frame,
    /// and `Arena::trim` returns the page once it is empty. Frames with the
    /// arena in system memory (video memory full) are slow, so this is what
    /// keeps the terrain in video memory.
    fn compact_arena(&mut self) {
        const BUDGET: u64 = 32 << 20;
        if self.arena.closing().is_none() && let Some(page) = self.arena.sparsest() {
            self.arena.close(page);
        }
        let Some(page) = self.arena.closing() else {
            return;
        };
        let stride = std::mem::size_of::<TerrainVertex>() as u64;
        let mut budget = BUDGET;
        let encoder = self
            .section_copies
            .get_or_insert_with(|| {
                self.device
                    .create_command_encoder(
                        &wgpu::CommandEncoderDescriptor {
                            label: Some("Section uploads"),
                        },
                    )
            });
        let meshes = self
            .sections
            .values_mut()
            .chain(self.lods.values_mut().flat_map(|tile| tile.meshes_mut()));
        for s in meshes.filter(|s| s.page == page) {
            let vertices = u64::from(s.solid + s.translucent) * 4;
            if vertices * stride > budget {
                break;
            }
            let Some(to) = self.arena.alloc_moved(vertices) else {
                self.arena.reopen();
                return;
            };
            self.arena.copy(encoder, (s.page, s.start), to, vertices);
            self.arena.release(s.page, s.start, vertices);
            if let (Some(flat), Some(id)) = (&mut self.flat, s.flat_id) {
                flat.remove(id);
                s.flat_id = Some(
                    flat
                        .add(
                            &self.device,
                            encoder,
                            &mut self.section_uploads,
                            to.0,
                            to.1,
                            vertices,
                        ),
                );
            }
            (s.page, s.start) = to;
            budget -= vertices * stride;
        }
    }
    /// Block-entity blocks of every meshed section (see `SectionMesh::block_entities`).
    pub fn block_entities(&self) -> impl Iterator<Item = &([i32; 3], u32)> {
        self.block_entities.values().flatten()
    }
    /// `block_entities` of the sections far enough into their fade-in to draw them
    /// (`LevelExtractor.extractVisibleBlockEntities`: `getVisibility(now, fade) >= 0.3`).
    pub fn visible_block_entities(
        &self,
        fade_seconds: f32,
    ) -> impl Iterator<Item = &([i32; 3], u32)> {
        let fade = fade_millis(fade_seconds);
        let now = std::time::Instant::now();
        self.block_entities
            .iter()
            .filter(move |(key, _)| {
                chunk_visibility(self.section_elapsed_ms(**key, now), fade)
                    >= CHUNK_VISIBILITY_THRESHOLD
            })
            .flat_map(|(_, blocks)| blocks)
    }
    /// Milliseconds since `key` was uploaded; a section not in `section_uploaded` is old.
    fn section_elapsed_ms(&self, key: SectionKey, now: std::time::Instant) -> u64 {
        self.section_uploaded
            .get(&key)
            .map_or(
                u64::MAX,
                |t| { now.saturating_duration_since(*t).as_millis() as u64 },
            )
    }
    /// A value that changes whenever `block_entities` gives something else.
    pub fn block_entity_revision(&self) -> u64 {
        self.block_entity_revision
    }
    /// Drops every section, for a level whose chunks hold `layout`.
    pub fn clear_sections(&mut self, layout: crate::chunk::ColumnLayout) {
        self.block_entities.clear();
        self.section_uploaded.clear();
        self.block_entity_revision = next_block_entity_revision();
        self.sections.clear();
        self.lods.clear();
        self.lod_cutout.clear();
        self.lod_retiring.clear();
        self.lod_leaving.clear();
        self.lod_pending = None;
        self.detail_columns.clear();
        self.detail_revision += 1;
        self.arena.clear();
        if let Some(flat) = &mut self.flat {
            flat.clear();
        }
        self.sorted_indices.clear();
        self.translucency_cursor = 0;
        if layout == self.layout {
            self.occlusion.clear();
        } else {
            self.layout = layout;
            self.occlusion = occlusion::Occlusion::new(
                layout.min_y(),
                layout.sections() as i32,
            );
            self.sections.set_min_y(layout.min_y());
        }
    }
    /// A column whose every section has its mesh (`lod_detail_columns`).
    fn complete_column(&self) -> SectionMask {
        SectionMask::below(self.layout.sections())
    }
    pub fn lod_detail_columns(&self) -> impl Iterator<Item = (i32, i32)> + '_ {
        let complete = self.complete_column();
        self.detail_columns
            .iter()
            .filter_map(move |(&column, &mask)| (mask == complete).then_some(column))
    }
    /// Changes whenever `lod_detail_columns` does.
    pub fn lod_detail_revision(&self) -> u64 {
        self.detail_revision
    }
    /// Whether the section at `key` has its mesh, for `lod_detail_columns`.
    fn set_detail(&mut self, key: SectionKey, meshed: bool) {
        let column = (key.0, key.2);
        let mask = self.detail_columns.get(&column).copied().unwrap_or_default();
        let mut next = mask;
        if meshed {
            next.insert(key.1 as usize);
        } else {
            next.remove(key.1 as usize);
        }
        let complete = self.complete_column();
        if (mask == complete) != (next == complete) {
            self.detail_revision += 1;
        }
        if next.is_empty() {
            self.detail_columns.remove(&column);
        } else {
            self.detail_columns.insert(column, next);
        }
    }
    /// Every section of these columns goes: one lookup per column where the
    /// tables are by column, and the meshes' ranges freed in one batch. A
    /// teleport removes a few thousand columns in one frame.
    /// A section whose column far terrain now draws fades out over it, chunk by
    /// chunk as it came, and is released once it has (`release_left`): taken
    /// away at once, the column's detail dropped to the far terrain's in one
    /// frame.
    fn leave_section(&mut self, key: SectionKey) {
        let now = std::time::Instant::now();
        if let Some(section) = self.sections.find_mut(key) && section.leaving.is_none() {
            section.leaving = Some(now);
            self.lod_leaving.push((key, now));
        }
    }
    /// Releases the sections that have faded out (`leave_section`).
    fn release_left(&mut self, now: std::time::Instant) {
        let mut done = Vec::new();
        self.lod_leaving
            .retain(|&(key, since)| {
                let left = now.saturating_duration_since(since) >= lod::FADE;
                if left {
                    done.push((key, since));
                }
                !left
            });
        for (key, since) in done {
            if self.sections.find(key).is_some_and(|s| s.leaving == Some(since)) {
                self.release_section(key);
            }
        }
    }
    pub fn remove_columns(&mut self, columns: impl IntoIterator<Item = (i32, i32)>) {
        let mut released = Vec::new();
        let mut block_entities = false;
        for (x, z) in columns {
            if self.detail_columns.remove(&(x, z)) == Some(self.complete_column()) {
                self.detail_revision += 1;
            }
            self.occlusion.remove_column(x, z);
            let retiring = !self.lod_cutout.is_empty()
                && self.lod_cutout.contains(&(x, z));
            for sy in 0..self.layout.sections() as i32 {
                let key = (x, sy, z);
                block_entities |= self.block_entities.remove(&key).is_some();
                if self.light_blocks.remove(&key).is_some() {
                    self.light_revision += 1;
                }
                self.section_uploaded.remove(&key);
                if retiring {
                    self.lod_retiring.insert(key);
                } else if !self.lods.is_empty() && self.sections.contains(key) {
                    self.leave_section(key);
                } else if let Some(section) = self.sections.remove(key) {
                    released.push(section);
                }
            }
        }
        if block_entities {
            self.block_entity_revision = next_block_entity_revision();
        }
        if let Some(flat) = &mut self.flat {
            for id in released.iter().filter_map(|s| s.flat_id) {
                flat.remove(id);
            }
        }
        self.sorted_indices
            .release_all(
                released
                    .iter()
                    .filter_map(|s| {
                        let (page, start) = s.sorted_indices?;
                        Some((page, start, u64::from(s.translucent) * 6))
                    }),
            );
        self.arena
            .release_all(
                released
                    .iter()
                    .map(|s| (s.page, s.start, u64::from(s.solid + s.translucent) * 4)),
            );
    }
    /// Horizon's resolution scale (world pixels per window pixel) and FXAA.
    /// Configures `surface` and, while HDR output is on, sends its HDR metadata
    /// again: a new swapchain starts without it. Errs when `surface` was left
    /// unconfigured (a validation error, or a lost device, which wgpu reports
    /// to no error scope).
    fn configure(
        device: &wgpu::Device,
        surface: &wgpu::Surface<'_>,
        config: &wgpu::SurfaceConfiguration,
        hdr: Option<&hdr::Hdr>,
        device_lost: &std::sync::atomic::AtomicBool,
    ) -> std::result::Result<(), String> {
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        surface.configure(device, config);
        let memory = pollster::block_on(memory.pop());
        if let Some(e) = memory.or(pollster::block_on(validation.pop())) {
            return Err(e.to_string());
        }
        if device_lost.load(std::sync::atomic::Ordering::Relaxed) {
            return Err("the graphics device was lost".into());
        }
        if let Some(hdr) = hdr {
            horizon_hdr::set_metadata(
                device,
                surface,
                hdr.paper_white,
                hdr.declared_peak(),
                hdr.black,
            );
        }
        Ok(())
    }
    /// Configures the window surface again. One that fails is still the one
    /// wgpu configured before, which acquisition reports as a validation error.
    fn configure_surface(&self) {
        if let Some(surface) = &self.surface
            && let Err(e) = Self::configure(
                &self.device,
                surface,
                &self.surface_config(),
                self.hdr.as_ref(),
                &self.device_lost,
            )
        {
            log::warn!("Horizon renderer: the window surface did not configure ({e})");
        }
    }
    /// HDR calibration's test picture (`crate::hdr_calibration`) while it runs, else None.
    pub fn set_hdr_calibration(&mut self, calibration: Option<HdrCalibration>) {
        let Some(hdr) = &mut self.hdr else {
            return;
        };
        if hdr.calibration == calibration {
            return;
        }
        let declared = hdr.declared_peak();
        hdr.calibration = calibration;
        if hdr.declared_peak() != declared {
            self.send_hdr_metadata();
        }
    }
    fn send_hdr_metadata(&self) {
        if let (Some(surface), Some(hdr)) = (&self.surface, &self.hdr) {
            horizon_hdr::set_metadata(
                &self.device,
                surface,
                hdr.paper_white,
                hdr.declared_peak(),
                hdr.black,
            );
        }
    }
    /// The swapchain's configuration: `config` (what every pipeline draws in), or
    /// HDR10 or scRGB while HDR output is on.
    fn surface_config(&self) -> wgpu::SurfaceConfiguration {
        let mut config = self.config.clone();
        if let Some(hdr) = &self.hdr {
            config.format = hdr.output.format();
            config.view_formats = vec![hdr.output.format()];
            config.color_space = hdr.output.color_space();
            config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        }
        config
    }
    /// The F3 screen's HDR line while the setting is on: the swapchain HDR presents to with
    /// its paper white and peak, or that the surface offers none.
    pub fn hdr_line(&self) -> String {
        match &self.hdr {
            Some(hdr) => {
                format!(
                    "HDR: {}, {}/{} nits", hdr.output.name(), hdr.paper_white.round(),
                    hdr.peak.round()
                )
            }
            None => "HDR: not offered by this display".into(),
        }
    }
    /// HDR output (Horizon setting): HDR10 or scRGB at `paper_white` nits, the world's
    /// highlights expanded up to `peak` nits. Off where the surface can't present it.
    pub fn set_hdr(
        &mut self,
        on: bool,
        paper_white: f32,
        peak: f32,
        black: f32,
        ui: f32,
        marker: &std::path::Path,
    ) {
        let output = self.hdr_output.filter(|_| on && self.surface.is_some());
        if output.is_some() != self.hdr.is_some() {
            if output.is_some() {
                let _ = std::fs::write(marker, "HDR output was being switched on\n");
                self.hdr_marker = Some(marker.to_owned());
            } else if let Some(marker) = self.hdr_marker.take() {
                let _ = std::fs::remove_file(marker);
            }
            self.display = if output.is_some() {
                let (watch, now) = DisplayWatch::new(
                    &self.window,
                    self.surface.as_ref(),
                    &self.adapter,
                );
                crate::graphics::report(now);
                self.display_fresh = true;
                watch
            } else {
                DisplayWatch::default()
            };
            let format = self.config.format.remove_srgb_suffix();
            self.hdr = output
                .map(|output| hdr::Hdr::new(&self.device, &self.queue, format, output));
            self.configure_surface();
            match output {
                Some(output) => {
                    log::info!(
                        "Horizon renderer: HDR on: {} ({:?}), {paper_white}/{peak} nits",
                        output.name(), output.format()
                    )
                }
                None => log::info!("Horizon renderer: HDR off"),
            }
            self.measure_emission();
        }
        if let Some(hdr) = &mut self.hdr {
            hdr.ui = ui;
        }
        if let Some(hdr) = &mut self.hdr
            && (hdr.paper_white, hdr.peak, hdr.black) != (paper_white, peak, black)
        {
            hdr.paper_white = paper_white;
            hdr.peak = peak;
            hdr.black = black;
            self.send_hdr_metadata();
        }
    }
    /// Measures which pixels of each block sprite may shine (`hdr_stats`), at the current
    /// masks. Only with HDR output on: without it the frame's alpha is never read.
    pub fn measure_emission(&mut self) {
        if let Some(hdr) = &self.hdr {
            let views = sprite_views(&self.sprite_textures, &self.sprite_unused, None);
            self.emission_stats.measure(&self.device, &self.queue, &views, hdr.masks);
        }
    }
    /// Whether what the system reports for the display changed (another output, the
    /// player recalibrating the desktop): the settings' Auto values follow it then, so
    /// apply them again.
    pub fn display_changed(&mut self) -> bool {
        flush_display_log();
        if std::mem::take(&mut self.display_fresh) {
            return true;
        }
        let Some(now) = self.display.changed(self.surface.as_ref(), &self.adapter) else {
            return false;
        };
        crate::graphics::report(now);
        true
    }
    /// `upscale`: output pixels per rendered pixel, for TAA to rebuild (1: native).
    pub fn set_world_post(
        &mut self,
        scale: f32,
        antialias: bool,
        taa: bool,
        upscale: f32,
    ) {
        let taa = taa && self.world_post.supports_taa();
        self.world_post.scale = scale.clamp(0.25, 2.0);
        self.world_post.antialias = antialias && !taa;
        self.world_post.taa = taa;
        self.world_post.upscale = if taa { upscale.clamp(1.0, 4.0) } else { 1.0 };
    }
    /// The iPhone page's renderer settings: MetalFX upscaling (where the device runs it) and
    /// Apple's Metal Performance HUD.
    pub fn set_phone(&mut self, metalfx: bool, metal_hud: bool, camera_sky: bool) {
        if camera_sky != self.camera_sky && let Some(surface) = &self.surface {
            let on = camera_sky && horizon_ios::set_camera_background(surface, true);
            if !on {
                horizon_ios::set_camera_background(surface, false);
            }
            self.camera_sky = camera_sky;
            self.config.alpha_mode = if on {
                wgpu::CompositeAlphaMode::PostMultiplied
            } else {
                wgpu::CompositeAlphaMode::Opaque
            };
            self.configure_surface();
        }
        let supported = self.world_post.metalfx_supported(&self.device);
        crate::phone::set_metalfx_supported(supported);
        self.world_post.metalfx = metalfx && supported;
        if self.metal_hud != Some(metal_hud) && let Some(surface) = &self.surface {
            if metal_hud || self.metal_hud.is_some() {
                horizon_ios::set_metal_hud(surface, metal_hud);
            }
            self.metal_hud = Some(metal_hud);
        }
    }
    /// Runs `post` over the world from now on (`None`: no pack), for the dimension `dimension`;
    /// `block_ids` gives each block sprite layer's `mc_Entity` (id, fluid) pair.
    /// Returns the programs that run and the notes of loading them.
    pub fn set_shader_pack(
        &mut self,
        dimension: i32,
        pack: Option<horizon_shaders::Post>,
        block_ids: &[i32],
    ) -> Option<(Vec<String>, Vec<String>)> {
        if pack.is_none() {
            self.pack_atlas = None;
        }
        let instance = wgpu::vertex_attr_array![5 => Float32x4];
        let vertex = wgpu::VertexBufferLayout {
            array_stride: std::mem::size_of::<TerrainVertex>() as u64,
            step_mode: wgpu::VertexStepMode::Vertex,
            attributes: &TERRAIN_ATTRIBUTES,
        };
        let instances = wgpu::VertexBufferLayout {
            array_stride: 16,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance,
        };
        let buffers = [Some(vertex), Some(instances)];
        let flat = self.pack_terrain_flat;
        let post = pack
            .map(|post| {
                let world = pack_post::World {
                    atlas: self.pack_atlas.as_ref().map(|a| (a.view.clone(), a.size())),
                    lightmap: self.lightmap_view.clone(),
                    terrain: self
                        .pack_atlas
                        .as_ref()
                        .map(|_| pack_post::Geometry {
                            buffers: if flat { &buffers[..1] } else { &buffers },
                            table: self
                                .flat
                                .as_ref()
                                .filter(|_| flat)
                                .map(|f| &f.draw_layout),
                            depth_write: true,
                            depth_bias: false,
                            atlas_linear: false,
                            atlas: None,
                            ids: None,
                            cull: true,
                        }),
                    block_ids,
                    celestial: self
                        .hud
                        .atlas_texture
                        .as_ref()
                        .map(|t| t.create_view(&Default::default())),
                    glint: Some(self.glint_views.clone()),
                    clouds: Some(&self.cloud_bindings),
                    weather: true,
                    hand: true,
                };
                pack_post::PackPost::new(
                    &self.device,
                    &self.queue,
                    &self.adapter,
                    post,
                    self.config.format.remove_srgb_suffix(),
                    world,
                )
            });
        let report = post
            .as_ref()
            .map(|p| {
                let programs = p.programs().into_iter().map(str::to_owned).collect();
                (programs, p.notes.clone())
            });
        self.pack_post = Some((dimension, post));
        if self.pack_post.as_ref().is_some_and(|p| p.1.is_some()) {
            self.native = None;
        }
        report
    }
    /// Drops the running shader pack, of either kind.
    pub fn drop_shader_packs(&mut self) {
        self.pack_post = None;
        self.native = None;
        self.pack_atlas = None;
    }
    /// Runs the sky, material and post stages of one of Horizon's own shader packs from now
    /// on (`None`: no pack), with its options' values; replaces a `shaders/` pack. Returns the
    /// stages' labels; on an error the pack that ran keeps running.
    pub fn set_native_shader_pack(
        &mut self,
        pack: Option<
            (
                horizon_shader_api::Report,
                Vec<(String, f64)>,
                Vec<(u32, u32)>,
                Vec<(u32, u32)>,
                block_light::LightTable,
            ),
        >,
    ) -> std::result::Result<Vec<String>, String> {
        let Some((report, constants, sprite_tags, sprite_materials, lights)) = pack else {
            self.native = None;
            return Ok(Vec::new());
        };
        let terrain = native_material::TerrainShape {
            globals: &self.terrain_layout,
            flat: self.flat.as_ref().map(|f| &f.draw_layout),
            sprites: self.terrain_sprites,
            format: self.config.format.remove_srgb_suffix(),
            sprite_tags: &sprite_tags,
            sprite_materials: &sprite_materials,
            entities: &self.entity_bindings,
            weather_groups: [&self.weather.entity_layout, &self.weather.time_layout],
            pbr: self.pbr_maps.as_ref(),
        };
        let (pack, labels) = native_pack::NativePack::new(
            &self.device,
            &self.queue,
            &terrain,
            report,
            &constants,
            lights,
        )?;
        self.native = pack.draws().then_some(pack);
        if self.native.is_some() {
            self.pack_post = None;
            self.pack_atlas = None;
        }
        Ok(labels)
    }
    /// What a shader pack's gbuffers programs read from Horizon's geometry: the sky's, and
    /// terrain's in the pack's block atlas (made here when missing; none when it does not fit).
    /// `separate_ao`: the pack's `separateAo` (terrain colours carry smooth lighting in alpha).
    pub fn pack_inputs(&mut self, separate_ao: bool) -> horizon_shaders::GameInputs {
        let terrain = self.pack_terrain_inputs(separate_ao);
        let terrain_geometry = terrain
            .clone()
            .filter(|_| self.pack_terrain_flat)
            .map(|mut inputs| {
                inputs
                    .declarations
                    .push_str(
                        "layout(set = 5, binding = 0) readonly buffer HzIndices { uint hz_indices[]; };\n",
                    );
                horizon_shaders::GeometryInputs {
                    inputs,
                    pull: pack_atlas::PULL.to_owned(),
                    index: "hz_indices[@]".to_owned(),
                }
            });
        horizon_shaders::GameInputs {
            terrain,
            terrain_geometry,
            sky: Some(pack_sky::inputs()),
            celestial: Some(pack_sky::celestial_inputs()),
            entities: Some(pack_entities::inputs()),
            clouds: Some(pack_entities::cloud_inputs()),
            weather: Some(pack_weather::inputs()),
            hand: Some(pack_hand::inputs()),
        }
    }
    fn pack_terrain_inputs(
        &mut self,
        separate_ao: bool,
    ) -> Option<horizon_shaders::GbuffersInputs> {
        if self.pack_atlas.is_none() {
            let mut encoder = self.device.create_command_encoder(&Default::default());
            let layers = self
                .sprite_textures
                .iter()
                .map(|t| t.depth_or_array_layers())
                .sum();
            self.pack_atlas = pack_atlas::PackAtlas::new(
                &self.device,
                &mut encoder,
                &self.sprite_textures,
                self.sprite_split,
                layers,
                self.sprite_textures[0].width(),
            );
            self.queue.submit([encoder.finish()]);
        }
        self.pack_terrain_flat = self.flat.is_some() && self.flat_on;
        Some(
            self.pack_atlas.as_ref()?.terrain_inputs(self.pack_terrain_flat, separate_ao),
        )
    }
    /// Times the shader pack's passes on the GPU while `on` (the F3 overlay is open), or always
    /// with `HORIZON_SHADER_PACK_TIMING`.
    pub fn set_pass_timing(&mut self, on: bool) {
        self.pass_timing = on || pack_timing::PassTiming::logging();
    }
    /// The running shader pack's timer, of either kind.
    fn pass_timer<'a>(
        pack: &'a mut Option<(i32, Option<pack_post::PackPost>)>,
        native: &'a mut Option<native_pack::NativePack>,
    ) -> Option<&'a mut Option<pack_timing::PassTiming>> {
        match (pack, native) {
            (Some((_, Some(post))), _) => Some(&mut post.timing),
            (_, Some(native)) => Some(&mut native.timing),
            _ => None,
        }
    }
    /// Each pass of the running shader pack with its median GPU time in milliseconds, while
    /// they are timed (`set_pass_timing`).
    pub fn shader_pass_times(&self) -> Vec<(String, f32)> {
        let timer = match (&self.pack_post, &self.native) {
            (Some((_, Some(post))), _) => post.timing.as_ref(),
            (_, Some(native)) => native.timing.as_ref(),
            _ => None,
        };
        timer.map(pack_timing::PassTiming::medians).unwrap_or_default()
    }
    /// Each of Horizon's own passes with its median GPU time in milliseconds, while they are
    /// timed (`set_pass_timing`).
    pub fn own_pass_times(&self) -> Vec<(String, f32)> {
        self.own_timing
            .as_ref()
            .map(pack_timing::PassTiming::medians)
            .unwrap_or_default()
    }
    /// The macros of this device for shader packs: its vendor and renderer (`MC_GL_VENDOR_*`,
    /// `MC_GL_RENDERER_*`) and the GL extensions it gives them: subgroups, when it has them.
    pub fn define_pack_macros(&self, macros: &mut horizon_shaders::Macros) {
        macros.define_gpu(self.info.vendor, &self.info.name);
        if self.device.features().contains(wgpu::Features::SUBGROUP) {
            for ext in [
                "basic",
                "vote",
                "arithmetic",
                "ballot",
                "shuffle",
                "shuffle_relative",
            ] {
                macros.define(format!("MC_GL_KHR_shader_subgroup_{ext}"), "");
            }
        }
    }
    /// The dimension the shader pack was last set for.
    pub fn shader_pack_dimension(&self) -> Option<i32> {
        self.pack_post.as_ref().map(|p| p.0)
    }
    /// The Texture Filtering and Max Anisotropy options (`filtering`: 0 none, 1 RGSS, 2
    /// anisotropic; `bit`: `maxAnisotropyBit`). All take LevelRenderer's chunk layer sampler
    /// (linear, clamped, `bit` anisotropy when anisotropic) and terrain.wgsl's sampleNearest,
    /// or sampleRGSS for RGSS.
    pub fn set_texture_filtering(&mut self, filtering: i32, bit: i32) {
        let filtering = filtering.clamp(0, 2) as u32;
        let anisotropy = if filtering == 2 { sampler_anisotropy(bit) } else { 1 };
        if filtering == self.texture_filtering && anisotropy == self.max_anisotropy {
            return;
        }
        self.texture_filtering = filtering;
        self.max_anisotropy = anisotropy;
        self.sprite_sampler = self
            .device
            .create_sampler(&sprite_sampler_descriptor(anisotropy));
        self.rebuild_terrain_group();
    }
    fn rebuild_terrain_group(&mut self) {
        let views = sprite_views(
            &self.sprite_textures,
            &self.sprite_unused,
            Some(self.mipmaps + 1),
        );
        self.group = terrain_group(
            &self.device,
            "Horizon terrain resources",
            &self.terrain_layout,
            &self.globals,
            &views,
            &self.sprite_sampler,
            &self.lightmap_view,
            &self.lightmap_sampler,
            &self.emission_stats.view,
        );
    }
    /// The Mipmap Levels option: block textures sample at most `levels`
    /// reduced copies (0: none).
    pub fn set_mipmap_levels(&mut self, levels: u32) {
        let levels = crate::sprites::sprite_mipmap_limit(
            levels,
            self.sprite_textures[0].width(),
            self.sprite_minimum_size,
            self.mip_levels,
        );
        if levels == self.mipmaps {
            return;
        }
        self.mipmaps = levels;
        self.rebuild_terrain_group();
    }
    /// The views `render` draws `frame` from.
    pub fn views(&self, frame: &Frame) -> ViewSet {
        ViewSet::single(
            self.screen_view(frame.fov_degrees, frame.yaw, frame.pitch, frame.depth_far),
        )
    }
    /// The view frustum `render` will cull with, for culling geometry built
    /// before the frame (entities, block entities) the same way.
    pub fn camera_frustum(
        &self,
        fov_degrees: f32,
        yaw: f32,
        pitch: f32,
        bob: Mat4,
        depth_far: f32,
    ) -> Frustum {
        let views = ViewSet::single(
            self.screen_view(fov_degrees, yaw, pitch, depth_far),
        );
        Frustum {
            planes: frustum(views.cull().view_proj(bob)),
        }
    }
    fn screen_view(&self, fov_degrees: f32, yaw: f32, pitch: f32, far: f32) -> View {
        let aspect = self.config.width as f32 / self.config.height.max(1) as f32;
        ({
            fn astral_oblique_view(value: View) -> View {
                if !crate::mod_list::native_gate("astral_cruiser") {
                    return value;
                }
                crate::gfx::astral_portal::oblique(value)
            }
            astral_oblique_view
        })(View::screen(yaw, pitch, fov_degrees, aspect, far))
    }
    /// Light the world with a resource pack's `lightmap.fsh` (`HudAtlas::lightmap_shader`), or
    /// vanilla's lightmap computed here.
    pub fn set_lightmap_shader(
        &mut self,
        shader: Option<&horizon_shaders::CoreProgram>,
    ) {
        self.pack_lightmap = shader
            .and_then(|s| crate::pack_lightmap::PackLightmap::new(&self.device, s));
        self.lightmap_uploaded = false;
    }
    fn update_lightmap(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        sky: &Sky,
        darkness: f32,
        gamma: f32,
        night_vision: f32,
        flicker: f32,
        boss_darken: f32,
    ) {
        if !self.fullbright && let Some(pack) = self.pack_lightmap.as_mut() {
            let info = crate::pack_lightmap::LightmapInfo {
                sky_factor: sky.sky_light_factor,
                block_factor: 1.4 + flicker,
                night_vision,
                darkness,
                boss_darken,
                brightness: gamma,
                block_light_tint: sky.block_light_tint,
                sky_light_color: sky.sky_light_color,
                ambient_color: sky.ambient_light_color,
            };
            pack.draw(&mut self.uploads, encoder, &self.lightmap_view, &info);
            self.lightmap_uploaded = false;
            return;
        }
        if let Some(pack) = self.pack_lightmap.as_mut() {
            pack.last = None;
        }
        let brightness = |level: f32| level / (4.0 - 3.0 * level);
        let mut pixels = [0u8; 16 * 16 * 4];
        for s in 0..16 {
            for b in 0..16 {
                let block_level = b as f32 / 15.0;
                let sky_level = s as f32 / 15.0;
                let block_brightness = brightness(block_level) * (1.4 + flicker);
                let sky_brightness = brightness(sky_level) * sky.sky_light_factor;
                let mut color = Vec3::from(sky.ambient_light_color)
                    .max(Vec3::splat(0.6 * night_vision));
                color += Vec3::from(sky.sky_light_color) * sky_brightness;
                let parabolic = (2.0 * block_level - 1.0).powi(2);
                let block_color = Vec3::from(sky.block_light_tint)
                    .lerp(Vec3::ONE, 0.9 * parabolic);
                color += block_color * block_brightness;
                color = color.lerp(color * Vec3::new(0.7, 0.6, 0.6), boss_darken);
                color -= Vec3::splat(darkness);
                color = color.clamp(Vec3::ZERO, Vec3::ONE);
                let max = color.max_element().max(1e-6);
                let inverted = 1.0 - max;
                let scaled = 1.0 - inverted.powi(4);
                let not_gamma = color * (scaled / max);
                color = color.lerp(not_gamma, gamma);
                let i = (s * 16 + b) * 4;
                pixels[i] = (color.x * 255.0) as u8;
                pixels[i + 1] = (color.y * 255.0) as u8;
                pixels[i + 2] = (color.z * 255.0) as u8;
                pixels[i + 3] = 255;
            }
        }
        if self.fullbright {
            pixels.fill(255);
        }
        if pixels == self.lightmap_pixels && self.lightmap_uploaded {
            return;
        }
        self.uploads
            .texture(
                encoder,
                wgpu::TexelCopyTextureInfo {
                    texture: &self.lightmap,
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                16,
                16,
                &pixels,
            );
        self.lightmap_pixels = pixels;
        self.lightmap_uploaded = true;
    }
    fn animate(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        tick: u64,
        cull_inactive: bool,
    ) {
        let active = cull_inactive.then_some(&self.active_animated_layers[..]);
        self.animations
            .animate(encoder, &mut self.uploads, tick, active, self.own_timing.as_mut());
        if let Some(atlas) = &self.pack_atlas {
            atlas
                .copy(
                    encoder,
                    &self.sprite_textures,
                    self.animations.changed().iter().copied(),
                );
        }
    }
    pub fn render(&mut self, frame: &Frame) -> Result<bool> {
        {
            fn astral_main_frame(
                renderer: &mut crate::gfx::Renderer,
                frame: &crate::gfx::Frame<'_>,
            ) {
                if !crate::mod_list::native_gate("astral_cruiser") {
                    return;
                }
                crate::gfx::astral_portal::before_main(renderer, frame);
                crate::gfx::astral_ship::before_main(renderer, frame);
            }
            astral_main_frame(&mut *self, frame)
        };
        let scaled = self.screenshot_size();
        let rendered = match scaled {
            Some(size) => self.draw_scaled_frame(frame, size),
            None => self.draw_frame(frame, None),
        };
        if !matches!(rendered, Ok(true)) && !frame.hud.patches.is_empty() {
            let section_copies = self.section_copies.take();
            let has_section_copies = section_copies.is_some();
            let mut encoder = section_copies
                .unwrap_or_else(|| {
                    self.device
                        .create_command_encoder(
                            &wgpu::CommandEncoderDescriptor {
                                label: Some("Horizon atlas patches"),
                            },
                        )
                });
            self.hud.upload_patches(&mut self.uploads, &mut encoder, &frame.hud.patches);
            self.uploads.finish(&encoder);
            if has_section_copies {
                self.section_copy_bytes = 0;
                self.section_uploads.finish(&encoder);
            }
            self.queue.submit([encoder.finish()]);
        } else if let Some(copies) = self.take_section_copies() {
            self.queue.submit([copies]);
        }
        rendered.map(|drawn| drawn && scaled.is_none())
    }
    /// The frame size of the pending `scaled` screenshot when it is larger than the
    /// window: the window's times the Resolution Scale (when above 100%) and
    /// `screenshot_quality`, cut down to what one texture and one readback buffer hold,
    /// and halved for each time it ran out of video memory.
    fn screenshot_size(&self) -> Option<[u32; 2]> {
        let request = self.screenshot.as_ref()?;
        if !request.scaled || request.size.is_some() || self.suspended {
            return None;
        }
        let window = [self.config.width, self.config.height];
        let limits = self.device.limits();
        let factor = scaled_screenshot_factor(
            window,
            self.world_post.scale,
            self.screenshot_quality,
            limits.max_texture_dimension_2d,
            limits.max_buffer_size,
        ) / 2f32.powi(self.screenshot_halvings as i32);
        (factor > 1.0).then(|| window.map(|side| (side as f32 * factor) as u32))
    }
    /// Draws one frame at `size` into a texture of its own, for the pending screenshot:
    /// every pass sizes itself by `config`, which says `size` for this frame, the HUD
    /// keeps its layout at a larger scale, and the world is drawn at `size` (a Resolution
    /// Scale below 100% stays as low). The window keeps its last frame.
    fn draw_scaled_frame(&mut self, frame: &Frame, size: [u32; 2]) -> Result<bool> {
        let window = [self.config.width, self.config.height];
        let mut config = self.config.clone();
        [config.width, config.height] = size;
        config.usage
            |= wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC;
        let checks = GpuChecks::push(&self.device);
        let target = Self::offscreen_target(&self.device, &config);
        let depth = Self::depth(&self.device, &config);
        if let Some(e) = checks.pop() {
            log::warn!(
                "Horizon renderer: no memory for a {}x{} screenshot ({e}); trying half the size",
                size[0], size[1]
            );
            self.screenshot_halvings += 1;
            return Ok(false);
        }
        let scale = self.world_post.scale;
        self.world_post.scale = scale / scale.max(1.0);
        self.hud.zoom = size[0] as f32 / window[0] as f32;
        [self.config.width, self.config.height] = size;
        let surface = self.surface.take();
        let hdr = self.hdr.take();
        let offscreen = self.offscreen.replace(target);
        let window_depth = std::mem::replace(&mut self.depth, depth);
        let drawn = self.draw_frame(frame, Some(GpuChecks::push(&self.device)));
        self.depth = window_depth;
        self.offscreen = offscreen;
        self.hdr = hdr;
        self.surface = surface;
        [self.config.width, self.config.height] = window;
        self.hud.zoom = 1.0;
        self.world_post.scale = scale;
        drawn
    }
    /// `checks`: the error scopes of a scaled screenshot's frame, checked before its PNG is written.
    fn draw_frame(&mut self, frame: &Frame, checks: Option<GpuChecks>) -> Result<bool> {
        self.pending_commands.clear();
        self.arena.trim();
        self.compact_arena();
        self.sorted_indices.trim();
        if let Some(flat) = &mut self.flat {
            flat.trim(|page| self.arena.has_page(page));
        }
        if self.suspended {
            return Ok(false);
        }
        let started = Instant::now();
        if self.first_frame == FirstFrame::Acquire {
            startup_step(format_args!("acquiring the first frame"));
            self.first_frame = FirstFrame::Submit;
        }
        if self.surface_unconfigured && let Some(surface) = &self.surface {
            if self.device_lost.load(std::sync::atomic::Ordering::Relaxed) {
                return Err("the graphics device was lost".into());
            }
            if Self::configure(
                    &self.device,
                    surface,
                    &self.surface_config(),
                    self.hdr.as_ref(),
                    &self.device_lost,
                )
                .is_err()
            {
                return Ok(false);
            }
            self.surface_unconfigured = false;
        }
        let acquire = Instant::now();
        let acquired = self.surface.as_ref().map(|s| s.get_current_texture());
        self.last_wait = acquire.elapsed();
        let (surface_frame, reconfigure) = match acquired {
            None => (None, false),
            Some(wgpu::CurrentSurfaceTexture::Success(f)) => (Some(f), false),
            Some(wgpu::CurrentSurfaceTexture::Suboptimal(f)) => (Some(f), true),
            Some(
                wgpu::CurrentSurfaceTexture::Timeout
                | wgpu::CurrentSurfaceTexture::Occluded,
            ) => {
                return Ok(false);
            }
            Some(wgpu::CurrentSurfaceTexture::Outdated) => {
                self.configure_surface();
                return Ok(false);
            }
            Some(wgpu::CurrentSurfaceTexture::Lost) => {
                self.recreate_surface()?;
                return Ok(false);
            }
            Some(wgpu::CurrentSurfaceTexture::Validation) => {
                if self.acquire_validation_failures == 0 {
                    self.configure_surface();
                } else {
                    self.recreate_surface()?;
                }
                self.acquire_validation_failures = self
                    .acquire_validation_failures
                    .saturating_add(1);
                return Ok(false);
            }
        };
        if surface_frame.is_some() {
            self.acquire_validation_failures = 0;
        }
        let size = [self.config.width, self.config.height];
        let target_texture = match (&surface_frame, &mut self.hdr) {
            (Some(_), Some(hdr)) => hdr.frame(&self.device, size),
            (Some(f), None) => {
                self.readback
                    .target(&self.device, &f.texture, self.screenshot.is_some())
                    .unwrap_or_else(|| f.texture.clone())
            }
            (None, _) => self.offscreen.clone().ok_or("no offscreen target")?,
        };
        let section_copies = self.section_copies.take();
        let has_section_copies = section_copies.is_some();
        let mut encoder = section_copies
            .unwrap_or_else(|| {
                self.device
                    .create_command_encoder(
                        &wgpu::CommandEncoderDescriptor {
                            label: Some("Horizon frame"),
                        },
                    )
            });
        if self.own_timing.is_some() != self.pass_timing {
            self.own_timing = self
                .pass_timing
                .then(|| pack_timing::PassTiming::new(&self.device, &self.queue))
                .flatten();
        }
        if let Some(t) = &mut self.own_timing {
            t.begin(&self.device, &self.queue);
        }
        if self.animated_textures {
            self.hud.animate_sprites(&mut self.uploads, &mut encoder, frame.ticks);
        }
        self.update_lightmap(
            &mut encoder,
            &frame.sky,
            frame.darkness.1,
            (self.gamma - frame.darkness.0).max(0.0),
            frame.night_vision,
            frame.block_flicker,
            frame.boss_darken,
        );
        let views = self.views(frame);
        let pose = frame.bob * frame.spin;
        let view_proj = views.primary().view_proj(pose);
        let taa = !frame.title && self.pack_post.as_ref().is_none_or(|p| p.1.is_none())
            && self.native.as_ref().is_none_or(|n| n.post.is_none());
        let jittered = self
            .world_post
            .jitter(
                [self.config.width, self.config.height],
                taa,
                view_proj,
                frame.camera,
            ) * view_proj;
        if frame.title {
            self.panorama
                .prepare(
                    &self.queue,
                    self.config.width,
                    self.config.height,
                    frame.yaw,
                    frame.pitch,
                );
        }
        let view = views.primary().view;
        let sun_angle = frame.sky.sun_angle.to_radians();
        let sun = Vec3::new(0.0, sun_angle.cos(), -sun_angle.sin());
        let (fog_color, fog) = if let Some(f) = frame.fog {
            (
                f.color,
                [
                    f.environmental_start,
                    f.environmental_end,
                    f.render_distance_start,
                    f.render_distance_end,
                ],
            )
        } else if frame.underwater {
            (
                [frame.water_fog[0], frame.water_fog[1], frame.water_fog[2], 1.0],
                [-8.0, 96.0, -8.0, 96.0],
            )
        } else {
            let d = frame.distance;
            (
                [
                    frame.sky.fog_color[0],
                    frame.sky.fog_color[1],
                    frame.sky.fog_color[2],
                    1.0,
                ],
                {
                    let (start, end) = frame
                        .environment_fog
                        .unwrap_or((f32::MAX, f32::MAX));
                    [start, end, (d - d.min(64.0) * 0.25).max(0.0), d]
                },
            )
        };
        let globals = Globals {
            view_proj: jittered.to_cols_array_2d(),
            fog_color,
            fog,
            sky_color: [
                frame.sky.sky_color[0],
                frame.sky.sky_color[1],
                frame.sky.sky_color[2],
                1.0,
            ],
            misc: [
                1.0 - frame.sky.sky_light_factor,
                frame.game_time,
                views.primary().aspect,
                views.primary().tan_half_fov,
            ],
            inverse_view: view.inverse().to_cols_array_2d(),
            sunrise: frame.sky.sunrise_color,
            sun: [sun.x, sun.y, sun.z, frame.sky.star_brightness],
            fog_ends: [
                frame.fog.map_or(frame.distance.min(512.0), |f| f.sky_end),
                frame.fog.map_or(2048.0, |f| f.cloud_end),
                if frame.dark_disc { 1.0 } else { 0.0 },
                frame.glint_alpha,
            ],
            end_portal_sprites: frame.end_portal_sprites,
            crumbling_sprite: frame.crumbling_sprite,
            time: [
                frame.shader_game_time,
                f32::from(frame.nether_lighting),
                frame.dynamic_lights.len().min(crate::dynamic_light::MAX) as f32,
                frame.glint_ticks,
            ],
            outline_params: outline_params(self.config.width, self.config.height),
            dynamic_lights: {
                let mut lights = [[0.0; 4]; crate::dynamic_light::MAX];
                for (to, from) in lights.iter_mut().zip(frame.dynamic_lights) {
                    *to = *from;
                }
                lights
            },
            colored_lights: {
                let mut lights = [[[0.0; 4]; 2]; crate::dynamic_light::MAX];
                for (to, from) in lights.iter_mut().zip(frame.colored_lights) {
                    *to = *from;
                }
                lights
            },
            colored_count: [
                frame.colored_lights.len().min(crate::dynamic_light::MAX) as u32,
                0,
                0,
                0,
            ],
            emissive_layers: {
                let mut layers = [[0; 4]; crate::native_emissive::MAX];
                for (to, from) in layers.iter_mut().zip(frame.emissive_layers) {
                    *to = *from;
                }
                layers
            },
            emissive_count: [
                frame.emissive_layers.len().min(crate::native_emissive::MAX) as u32,
                0,
                0,
                0,
            ],
            sunrise_fan: sunrise_fan::normals(frame.sky.sunrise_color[3], sun),
            filtering: [
                self.texture_filtering as f32,
                self.sprite_textures[0].width() as f32,
                0.0,
                0.0,
            ],
        };
        self.uploads
            .buffer(&mut encoder, &self.globals, 0, bytemuck::bytes_of(&globals));
        let hand_projection = Mat4::from_cols_array(
            &crate::camera::hand_projection(
                frame.hand_fov_degrees,
                self.config.width as f32,
                self.config.height.max(1) as f32,
                frame.depth_far,
            ),
        );
        let hand_globals = Globals {
            view_proj: (hand_projection * frame.bob * view).to_cols_array_2d(),
            ..globals
        };
        self.uploads
            .buffer(
                &mut encoder,
                &self.hand_globals,
                0,
                bytemuck::bytes_of(&hand_globals),
            );
        let crosshair_globals = Globals {
            view_proj: (hand_projection * view).to_cols_array_2d(),
            fog_color: [0.0; 4],
            ..globals
        };
        self.uploads
            .buffer(
                &mut encoder,
                &self.crosshair_globals,
                0,
                bytemuck::bytes_of(&crosshair_globals),
            );
        let cull_proj = views.cull().view_proj(pose);
        let view = Frustum {
            planes: frustum(cull_proj),
        };
        let camera = frame.camera;
        let camera_section = camera_section(camera, self.layout.min_y());
        let mirror_plane = frame
            .water_plane
            .filter(|_| !frame.title && self.wants_water_plane());
        let mirror = mirror_plane
            .map(|plane| Frustum {
                planes: frustum(
                    mirror_view_projection(cull_proj, plane - frame.camera.y as f32),
                ),
            });
        let eye = projection_center(cull_proj).filter(|_| self.sides_on);
        let mirror_low = mirror_plane
            .zip(eye)
            .map(|(plane, eye)| 2.0 * (plane - frame.camera.y as f32) - eye.y);
        let culling = !frame.title && frame.cave_culling;
        if culling {
            crate::spans::time(
                "occlusion",
                || { self.start_occlusion(camera, frame.detail_distance) },
            );
        }
        let reachable = &self.occlusion;
        let cutout = &self.lod_cutout;
        let leaving: crate::fast_hash::FxHashSet<(i32, i32)> = self
            .lod_leaving
            .iter()
            .map(|&((x, _, z), _)| (x, z))
            .collect();
        let mut visible = std::mem::take(&mut self.visible);
        visible.clear();
        crate::spans::time(
            "visibility",
            || {
                self.sections
                    .visible(
                        camera,
                        (frame.detail_distance / 16.0) as i32,
                        &Frusta(view, mirror),
                        |k| !culling || reachable.contains(k),
                        |x, z| {
                            (!cutout.is_empty() && cutout.contains(&(x, z)))
                                || (!leaving.is_empty() && leaving.contains(&(x, z)))
                        },
                        &mut visible,
                    )
            },
        );
        let now = std::time::Instant::now();
        let mut visible_lods = std::mem::take(&mut self.visible_lods);
        visible_lods.clear();
        if frame.title {
            visible.clear();
        } else {
            visible_lods
                .extend(
                    self
                        .lods
                        .iter()
                        .filter_map(|(&key, tile)| tile.visible(key, camera, &view, now)),
                );
            visible_lods.sort_unstable_by_key(|v| (v.distance, v.key));
        }
        let shadow_view = self
            .pack_post
            .as_ref()
            .and_then(|p| p.1.as_ref())
            .filter(|_| !frame.title)
            .and_then(|p| p.shadow_view(frame))
            .or_else(|| {
                let native = self.native.as_ref().filter(|_| !frame.title)?;
                native.shadow.as_ref()?;
                native.frame.shadow_view(frame)
            });
        let mut shadow_visible = std::mem::take(&mut self.shadow_visible);
        shadow_visible.clear();
        if let Some(v) = &shadow_view {
            let radius = (frame.detail_distance / 16.0) as i32;
            let radius = v
                .distance
                .map_or(radius, |d| radius.min((d / 16.0).ceil() as i32));
            let light = Frustum { planes: frustum(v.cull) };
            crate::spans::time(
                "shadow visibility",
                || {
                    if let Some(d) = v.unculled {
                        let all = Frustum {
                            planes: [glam::Vec4::W; 6],
                        };
                        let near = radius.min((d / 16.0).ceil() as i32);
                        self.sections
                            .visible(
                                camera,
                                near,
                                &all,
                                |_| true,
                                |_, _| false,
                                &mut shadow_visible,
                            );
                    }
                    let mut boxed = Vec::new();
                    if v.advanced {
                        let casters = ShadowCasters::new(light, &view, v.light);
                        self.sections
                            .visible(
                                camera,
                                radius,
                                &casters,
                                |_| true,
                                |_, _| false,
                                &mut boxed,
                            );
                    } else {
                        self.sections
                            .visible(
                                camera,
                                radius,
                                &light,
                                |_| true,
                                |_, _| false,
                                &mut boxed,
                            );
                    }
                    let seen: std::collections::HashSet<_> = shadow_visible
                        .iter()
                        .map(|s| s.key)
                        .collect();
                    shadow_visible
                        .extend(boxed.into_iter().filter(|s| !seen.contains(&s.key)));
                },
            );
            let light = v.light;
            shadow_visible
                .sort_unstable_by(|a, b| {
                    let height = |s: &resident::Visible| {
                        glam::Vec3::from(s.origin).dot(light)
                    };
                    height(b).total_cmp(&height(a))
                });
        }
        if self.animated_textures {
            self.active_animated_layers.fill(0);
            for v in &visible {
                let s = self.sections.get(v.slot);
                for &layer in &*s.animated_layers {
                    let layer = layer as usize;
                    self.active_animated_layers[layer / u64::BITS as usize]
                        |= 1_u64 << (layer % u64::BITS as usize);
                }
            }
            for v in &visible_lods {
                if let Some(tile) = self.lods.get(&v.key) {
                    for &layer in &*tile.drawn().animated_layers {
                        let layer = layer as usize;
                        self.active_animated_layers[layer / u64::BITS as usize]
                            |= 1_u64 << (layer % u64::BITS as usize);
                    }
                    for &layer in &*tile.mesh.animated_layers {
                        let layer = layer as usize;
                        self.active_animated_layers[layer / u64::BITS as usize]
                            |= 1_u64 << (layer % u64::BITS as usize);
                    }
                }
            }
            for v in &shadow_visible {
                let s = self.sections.get(v.slot);
                for &layer in &*s.animated_layers {
                    let layer = layer as usize;
                    self.active_animated_layers[layer / u64::BITS as usize]
                        |= 1_u64 << (layer % u64::BITS as usize);
                }
            }
            self.animate(&mut encoder, frame.ticks, !frame.title);
        }
        self.drawn_sections = visible.len() + visible_lods.len();
        let instances = self.drawn_sections + shadow_visible.len();
        if instances as u64 > self.instance_capacity {
            self.instance_capacity = (instances as u64).next_power_of_two();
            self.instances = self
                .device
                .create_buffer(
                    &wgpu::BufferDescriptor {
                        label: Some("Section origins"),
                        size: self.instance_capacity * 16,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST
                            | wgpu::BufferUsages::STORAGE,
                        mapped_at_creation: false,
                    },
                );
        }
        self.origins.clear();
        let (sections, retiring) = (&self.sections, &self.lod_retiring);
        let fade_ms = fade_millis(frame.chunk_fade);
        let uploaded = &self.section_uploaded;
        let visibility = |key: SectionKey| {
            if fade_ms == 0 {
                return 1.0;
            }
            uploaded
                .get(&key)
                .map_or(
                    1.0,
                    |t| {
                        chunk_visibility(
                            now.saturating_duration_since(*t).as_millis() as u64,
                            fade_ms,
                        )
                    },
                )
        };
        self.origins
            .extend(
                visible
                    .iter()
                    .map(|v| {
                        let code = sections
                            .get(v.slot)
                            .fade(now, retiring.contains(&v.key));
                        section_instance(v.origin, code, visibility(v.key))
                    })
                    .chain(visible_lods.iter().map(|v| lod::instance(v.origin, v.fade)))
                    .chain(
                        shadow_visible
                            .iter()
                            .map(|v| section_instance(v.origin, 0, visibility(v.key))),
                    ),
            );
        if !self.origins.is_empty() {
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.instances,
                    0,
                    bytemuck::cast_slice(&self.origins),
                );
        }
        self.draws.clear();
        self.draw_pages.clear();
        let pack_terrain = !frame.title
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_terrain());
        let mut cull = self
            .cull
            .as_mut()
            .filter(|c| {
                self.cull_on && !frame.title && !pack_terrain && self.multi_draw
                    && mirror.is_none() && visible.len() >= c.min_sections
            })
            .and_then(|cull| cull.begin(&self.device).then_some(cull));
        self.phase2_draws.clear();
        self.phase2_pages.clear();
        self.solid_runs.clear();
        self.phase2_runs.clear();
        for (i, v) in visible.iter().enumerate() {
            let s = self.sections.get(v.slot);
            let first_phase = cull.as_ref().is_none_or(|c| c.first(v.slot));
            let (draws, pages) = if first_phase {
                (&mut self.draws, &mut self.draw_pages)
            } else {
                (&mut self.phase2_draws, &mut self.phase2_pages)
            };
            let start = draws.len();
            let instances = u32::from(first_phase);
            let mut indices = 0;
            facing_runs_from(
                &s.sides,
                eye,
                mirror_low,
                v.origin,
                |first, quads| {
                    indices += quads * 6;
                    let base = s.start as u32 + first * 4;
                    draws.push([quads * 6, instances, 0, base, i as u32]);
                    pages.push((s.page, None));
                },
            );
            let runs = if first_phase {
                &mut self.solid_runs
            } else {
                &mut self.phase2_runs
            };
            runs.push(
                v.distance,
                s.page,
                start,
                draws.len() - start,
                [i as u32, v.slot, indices],
            );
            if let Some(c) = &mut cull && first_phase {
                c.drawn(i, v.slot, indices);
            }
        }
        self.solid_runs.regroup(&mut self.draws, &mut self.draw_pages, 0);
        let runs = self
            .phase2_runs
            .regroup(&mut self.phase2_draws, &mut self.phase2_pages, 0);
        if let Some(c) = &mut cull {
            for r in runs {
                let [i, slot, indices] = r.tag;
                c.deferred(i as usize, slot, r.start as usize, r.len as usize, indices);
            }
        }
        let tiles = self.draws.len();
        self.solid_runs.clear();
        for (i, v) in visible_lods.iter().enumerate() {
            let s = self.lods[&v.key].drawn();
            let start = self.draws.len();
            let instance = (visible.len() + i) as u32;
            facing_runs_from(
                &s.sides,
                eye,
                mirror_low,
                v.origin,
                |first, quads| {
                    let base = s.start as u32 + first * 4;
                    self.draws.push([quads * 6, 1, 0, base, instance]);
                    self.draw_pages.push((s.page, None));
                },
            );
            self.solid_runs
                .push(v.distance, s.page, start, self.draws.len() - start, [0; 3]);
        }
        self.solid_runs.regroup(&mut self.draws, &mut self.draw_pages, tiles);
        let phase1_draws = self.draws.len() as u32;
        self.draws.extend_from_slice(&self.phase2_draws);
        self.draw_pages.extend_from_slice(&self.phase2_pages);
        let culling = cull.is_some();
        let solid_draws = self.draws.len() as u32;
        self.translucent_draws.clear();
        let count = visible.len() + visible_lods.len();
        let budget = (count / 8).max(15).min(count);
        self.translucency_cursor %= count.max(1);
        for (i, v) in visible.iter().enumerate().rev() {
            let s = self.sections.get_mut(v.slot);
            if let Some((index_page, index_start)) = s.sorted_indices {
                let nearby = (v.key.0 - camera_section.0).abs() <= 2
                    && (v.key.1 - camera_section.1).abs() <= 2
                    && (v.key.2 - camera_section.2).abs() <= 2;
                let scheduled = (i + count - self.translucency_cursor) % count < budget;
                let origin = [
                    v.key.0 * 16,
                    self.layout.min_y() + v.key.1 * 16,
                    v.key.2 * 16,
                ];
                if (!s.sort.is_sorted() || nearby || scheduled)
                    && let Some(indices) = s
                        .sort
                        .update(camera.to_array(), origin, &mut self.translucent_sorter)
                {
                    self.uploads
                        .buffer(
                            &mut encoder,
                            self.sorted_indices.buffer(index_page),
                            index_start * 4,
                            bytemuck::cast_slice(indices),
                        );
                }
                let first = s.start + u64::from(s.solid) * 4;
                self.translucent_draws
                    .push((
                        v.distance,
                        i,
                        [
                            s.translucent * 6,
                            1,
                            index_start as u32,
                            first as u32,
                            i as u32,
                        ],
                        (s.page, Some(index_page)),
                    ));
            }
        }
        let section_translucent = self.translucent_draws.len();
        for (i, v) in visible_lods.iter().enumerate() {
            let instance = visible.len() + i;
            let tile = self.lods.get_mut(&v.key).expect("visible resident tile");
            let s = tile.drawn_mut();
            if let Some((index_page, index_start)) = s.sorted_indices {
                let scheduled = (instance + count - self.translucency_cursor) % count
                    < budget;
                if (!s.sort.is_sorted() || scheduled)
                    && let Some(indices) = s
                        .sort
                        .update_lod(
                            camera.to_array(),
                            v.key.origin(),
                            &mut self.translucent_sorter,
                        )
                {
                    self.uploads
                        .buffer(
                            &mut encoder,
                            self.sorted_indices.buffer(index_page),
                            index_start * 4,
                            bytemuck::cast_slice(indices),
                        );
                }
                let first = s.start + u64::from(s.solid) * 4;
                self.translucent_draws
                    .push((
                        v.distance,
                        instance,
                        [
                            s.translucent * 6,
                            1,
                            index_start as u32,
                            first as u32,
                            instance as u32,
                        ],
                        (s.page, Some(index_page)),
                    ));
            }
        }
        if self.translucent_draws.len() > section_translucent {
            let tier = |instance: usize| match instance.checked_sub(visible.len()) {
                None => 0,
                Some(tile) if visible_lods[tile].old => 2,
                Some(_) => 1,
            };
            self.translucent_draws
                .sort_unstable_by_key(|&(distance, instance, ..)| {
                    (
                        tier(instance),
                        std::cmp::Reverse(distance),
                        std::cmp::Reverse(instance),
                    )
                });
        }
        for &(_, _, draw, pages) in &self.translucent_draws {
            self.draws.push(draw);
            self.draw_pages.push(pages);
        }
        self.translucency_cursor += budget;
        let translucent_draws = self.draws.len() as u32 - solid_draws;
        self.section_draws = self.draws.len();
        let shadow_first = self.draws.len() as u32;
        let mut shadow_translucent = Vec::new();
        self.shadow_runs.clear();
        if let Some(view) = &shadow_view {
            let base = self.drawn_sections;
            let toward = view.light * 1.0e5;
            let height = |v: &resident::Visible| {
                glam::Vec3::from(v.origin).dot(view.light)
            };
            let top = shadow_visible.first().map_or(0.0, height);
            for (k, v) in shadow_visible.iter().enumerate() {
                let s = self.sections.get_mut(v.slot);
                let instance = (base + k) as u32;
                let depth = f64::from(top - height(v)).max(0.0);
                let distance = (depth * depth).to_bits();
                if let Some((index_page, index_start)) = s.sorted_indices
                    && !s.sort.is_sorted()
                {
                    let origin = [
                        v.key.0 * 16,
                        self.layout.min_y() + v.key.1 * 16,
                        v.key.2 * 16,
                    ];
                    if let Some(indices) = s
                        .sort
                        .update(camera.to_array(), origin, &mut self.translucent_sorter)
                    {
                        self.uploads
                            .buffer(
                                &mut encoder,
                                self.sorted_indices.buffer(index_page),
                                index_start * 4,
                                bytemuck::cast_slice(indices),
                            );
                    }
                }
                let before = self.draws.len();
                let unculled = view
                    .unculled
                    .is_some_and(|d| {
                        let o = glam::Vec3::from(v.origin) + 8.0;
                        o.x.abs().max(o.z.abs()) <= d + 8.0
                    });
                let toward = (!unculled).then_some(toward);
                facing_runs(
                    &s.sides,
                    toward,
                    v.origin,
                    |first, quads| {
                        let start = s.start as u32 + first * 4;
                        self.draws.push([quads * 6, 1, 0, start, instance]);
                        self.draw_pages.push((s.page, None));
                    },
                );
                let len = self.draws.len() - before;
                self.shadow_runs.push(distance, s.page, before, len, [0; 3]);
                if let Some((index_page, index_start)) = s.sorted_indices {
                    let start = s.start + u64::from(s.solid) * 4;
                    shadow_translucent
                        .push((
                            distance,
                            [
                                s.translucent * 6,
                                1,
                                index_start as u32,
                                start as u32,
                                instance,
                            ],
                            (s.page, Some(index_page)),
                        ));
                }
            }
        }
        let shadow_solid = self.draws.len() as u32 - shadow_first;
        self.shadow_runs
            .regroup(&mut self.draws, &mut self.draw_pages, shadow_first as usize);
        self.shadow_runs.clear();
        for (distance, draw, pages) in shadow_translucent {
            self.shadow_runs.push(distance, pages.0, self.draws.len(), 1, [0; 3]);
            self.draws.push(draw);
            self.draw_pages.push(pages);
        }
        self.shadow_runs
            .regroup(
                &mut self.draws,
                &mut self.draw_pages,
                (shadow_first + shadow_solid) as usize,
            );
        let shadow_translucent = self.draws.len() as u32 - shadow_first - shadow_solid;
        self.section_draw_calls = if self.multi_draw
            && self.info.backend != wgpu::Backend::Metal
        {
            (0..self.section_draws)
                .filter(|&i| {
                    i == 0 || i == phase1_draws as usize || i == solid_draws as usize
                        || self.draw_pages[i] != self.draw_pages[i - 1]
                })
                .count()
        } else {
            self.section_draws
        };
        let debug_depth = frame.debug_lines.len() as u32;
        let debug_top = frame.debug_lines_on_top.len() as u32;
        let crosshair = frame.debug_crosshair.len() as u32;
        if debug_depth + debug_top + crosshair > 0 {
            let needed = u64::from(debug_depth + debug_top + crosshair);
            if needed > self.debug_line_capacity {
                self.debug_line_capacity = needed.next_power_of_two();
                self.debug_line_buffer = self
                    .device
                    .create_buffer(
                        &wgpu::BufferDescriptor {
                            label: Some("Debug lines"),
                            size: 32 * self.debug_line_capacity,
                            usage: wgpu::BufferUsages::VERTEX
                                | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        },
                    );
            }
            let all: Vec<[f32; 8]> = frame
                .debug_lines
                .iter()
                .chain(frame.debug_lines_on_top)
                .chain(frame.debug_crosshair)
                .copied()
                .collect();
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.debug_line_buffer,
                    0,
                    bytemuck::cast_slice(&all),
                );
        }
        self.weather
            .prepare(
                &self.device,
                &mut encoder,
                &mut self.uploads,
                frame.weather,
                frame.weather_time,
            );
        let outline_edges = frame.outline.len().min(MAX_OUTLINE_EDGES as usize);
        if outline_edges > 0 {
            let edges = outline_vertices(&frame.outline[..outline_edges], camera);
            let width = outline_width(self.config.width);
            let stroke = |color: u32, width: f32| {
                edges
                    .iter()
                    .map(move |e| {
                        let mut line = [0.0; 8];
                        line[..6].copy_from_slice(e);
                        line[6] = f32::from_bits(color);
                        line[7] = width;
                        line
                    })
            };
            let lines: Vec<[f32; 8]> = if frame.outline_high_contrast {
                stroke(0xff00_0000, 7.0).chain(stroke(0xff57_ffe1, width)).collect()
            } else {
                stroke(0x6600_0000, width).collect()
            };
            self.uploads
                .buffer(&mut encoder, &self.outline, 0, bytemuck::cast_slice(&lines));
        }
        let mut entities = frame.entities;
        if !frame.title && let Some((_, Some(post))) = &mut self.pack_post
            && post.has_entities()
        {
            post.prepare_entities(
                &self.device,
                &self.queue,
                frame.entities,
                frame.entity_spans,
                [frame.crumbling_sprite[2], frame.crumbling_sprite[3]],
                frame.glint_ticks,
                &mut self.pack_entity_rest,
            );
            entities = &self.pack_entity_rest;
        }
        let oit_on = self.improved_transparency && !frame.title
            && self.pack_post.as_ref().is_none_or(|p| p.1.is_none())
            && self.native.is_none() && oit::supported(&self.device);
        let [entity_quads, text_quads, crumbling_quads, translucent_crumbling_quads,
        water_mask_quads, swirl_quads, shadow_quads, translucent_particle_quads,
        translucent_item_quads, oit_entity_quads] = self
            .entity_batch
            .update(entities, frame.additive, frame.hand, frame.see_through, oit_on);
        self.entity_batch.append_shadow_only(frame.shadow_only);
        let weather_quads = frame.weather.len() as u32 / 4;
        let world_quads = entity_quads + text_quads + crumbling_quads
            + translucent_crumbling_quads + water_mask_quads + swirl_quads + shadow_quads
            + translucent_particle_quads + translucent_item_quads + oit_entity_quads;
        let base_quads = world_quads - oit_entity_quads;
        let native_clouds = self.native.as_ref().is_none_or(|n| n.vanilla_clouds);
        let cloud_quads = if let Some(input) = frame
            .clouds
            .as_ref()
            .filter(|_| native_clouds)
        {
            let (rebuilt, uniform) = crate::spans::time(
                "clouds",
                || self.cloud_mesh.prepare(input),
            );
            let vertices = self.cloud_mesh.vertices.len() as u64;
            if rebuilt && vertices > 0 {
                if vertices > self.cloud_capacity {
                    self.cloud_capacity = vertices.next_power_of_two();
                    self.cloud_buffer = self
                        .device
                        .create_buffer(
                            &wgpu::BufferDescriptor {
                                label: Some("Cloud vertices"),
                                size: self.cloud_capacity
                                    * std::mem::size_of::<Vertex>() as u64,
                                usage: wgpu::BufferUsages::VERTEX
                                    | wgpu::BufferUsages::COPY_DST,
                                mapped_at_creation: false,
                            },
                        );
                }
                self.uploads
                    .buffer(
                        &mut encoder,
                        &self.cloud_buffer,
                        0,
                        bytemuck::cast_slice(&self.cloud_mesh.vertices),
                    );
            }
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.cloud_uniform,
                    0,
                    bytemuck::bytes_of(&uniform),
                );
            (vertices / 4) as u32
        } else {
            0
        };
        self.lightning
            .prepare(
                &self.device,
                &mut self.uploads,
                &mut encoder,
                &frame.lightning,
                camera,
            );
        let all_entities = &self.entity_batch.combined;
        let hand_quads = (frame.hand.len() / 4) as u32;
        let additive_quads = (frame.additive.len() / 4) as u32
            - self.entity_batch.moved_additive;
        let see_through_quads = (frame.see_through.len() / 4) as u32;
        let shadow_only_quads = (frame.shadow_only.len() / 4) as u32;
        let entity_vertices = all_entities.len() as u64;
        if entity_vertices > self.entity_capacity {
            self.entity_capacity = entity_vertices.next_power_of_two();
            self.entity_buffer = self
                .device
                .create_buffer(
                    &wgpu::BufferDescriptor {
                        label: Some("Entity vertices"),
                        size: self.entity_capacity
                            * std::mem::size_of::<Vertex>() as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    },
                );
        }
        if entity_vertices > 0 {
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.entity_buffer,
                    0,
                    bytemuck::cast_slice(all_entities),
                );
        }
        self.entity_outline
            .prepare(
                &self.device,
                &mut self.uploads,
                &mut encoder,
                frame.glowing,
                [self.config.width, self.config.height],
            );
        if let Some((rotation, brightness)) = frame.stars {
            self.stars
                .prepare(
                    &mut self.uploads,
                    &mut encoder,
                    jittered * rotation,
                    brightness,
                );
        }
        let celestial_vertices = frame.celestial.len().min(2048 * 4);
        if frame.end_sky && !frame.title {
            self.end_sky.prepare(&self.device, frame.end_sky_sprite);
        }
        if celestial_vertices > 0 {
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.celestial_buffer,
                    0,
                    bytemuck::cast_slice(&frame.celestial[..celestial_vertices]),
                );
        }
        let max_quads = (world_quads + additive_quads + hand_quads + see_through_quads
            + shadow_only_quads)
            .max(cloud_quads)
            .max(if frame.lightning.bolts.is_empty() { 0 } else { lightning::QUADS })
            .max(weather_quads)
            .max(frame.glowing.len() as u32 / 4);
        if max_quads > self.index_quads {
            self.index_quads = max_quads.next_power_of_two();
            self.indices = Self::quad_indices(&self.device, self.index_quads);
        }
        if let Some(b) = &frame.border {
            if b.rebuilt {
                self.uploads
                    .buffer(
                        &mut encoder,
                        &self.border_vertices,
                        0,
                        bytemuck::cast_slice(&b.vertices),
                    );
            }
            let t = &b.transforms;
            let uniform = BorderUniform {
                color: t.color,
                offset: [
                    t.model_offset[0],
                    t.model_offset[1],
                    t.model_offset[2],
                    t.texture_offset,
                ],
            };
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.border_uniform,
                    0,
                    bytemuck::bytes_of(&uniform),
                );
        }
        if !frame.screen.is_empty() {
            let vertices: Vec<crate::screen_effects::ScreenVertex> = frame
                .screen
                .iter()
                .flat_map(|q| q.vertices)
                .collect();
            if vertices.len() as u64 > self.screen_capacity {
                self.screen_capacity = (vertices.len() as u64).next_power_of_two();
                self.screen_buffer = self
                    .device
                    .create_buffer(
                        &wgpu::BufferDescriptor {
                            label: Some("Screen effect vertices"),
                            size: self.screen_capacity
                                * std::mem::size_of::<crate::screen_effects::ScreenVertex>()
                                    as u64,
                            usage: wgpu::BufferUsages::VERTEX
                                | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        },
                    );
            }
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.screen_buffer,
                    0,
                    bytemuck::cast_slice(&vertices),
                );
        }
        self.hud
            .prepare(
                &self.device,
                &mut self.uploads,
                &mut encoder,
                frame.hud,
                [self.config.width, self.config.height],
            );
        if culling && let Some(cull) = &mut self.cull {
            cull.upload(
                &self.device,
                &mut self.uploads,
                &mut encoder,
                &self.draws[phase1_draws as usize..solid_draws as usize],
                &self.instances,
                &self.globals,
            );
        }
        let flat_frame = match &mut self.flat {
            Some(
                flat,
            ) if self.flat_on && !self.draws.is_empty()
                && (self.drawn_sections >= flat.min_sections || pack_terrain
                    || shadow_view.is_some()) => {
                let (sections, retiring) = (&self.sections, &self.lod_retiring);
                let lods = &self.lods;
                let sorted = &self.sorted_indices;
                let phase2 = self.cull.as_ref().filter(|_| culling).map(|c| &c.phase2);
                crate::spans::time(
                    "flatten",
                    || {
                        flat.prepare(
                            &self.device,
                            &mut encoder,
                            &mut self.uploads,
                            &self.draws,
                            &self.draw_pages,
                            phase1_draws as usize,
                            solid_draws as usize,
                            [shadow_first, shadow_first + shadow_solid]
                                .map(|d| d as usize),
                            phase2,
                            visible
                                .iter()
                                .chain(&shadow_visible)
                                .filter_map(|v| {
                                    let section = sections.get(v.slot);
                                    let code = section.fade(now, retiring.contains(&v.key));
                                    Some((
                                        section.flat_id?,
                                        section_instance(v.origin, code, visibility(v.key)),
                                    ))
                                })
                                .chain(
                                    visible_lods
                                        .iter()
                                        .filter_map(|v| {
                                            let id = lods[&v.key].drawn().flat_id?;
                                            Some((id, lod::instance(v.origin, v.fade)))
                                        }),
                                ),
                            |page| sorted.buffer(page).clone(),
                            self.own_timing.as_mut(),
                        )
                    },
                )
            }
            _ => false,
        };
        if flat_frame {
            self.section_draw_calls = self
                .flat
                .as_ref()
                .map_or(0, |f| f.shadow_calls[0]);
        } else if self.multi_draw && !self.draws.is_empty() {
            if self.draws.len() as u64 > self.indirect_capacity {
                self.indirect_capacity = (self.draws.len() as u64).next_power_of_two();
                self.indirect = self
                    .device
                    .create_buffer(
                        &wgpu::BufferDescriptor {
                            label: Some("Section draws"),
                            size: self.indirect_capacity * 20,
                            usage: wgpu::BufferUsages::INDIRECT
                                | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        },
                    );
            }
            self.uploads
                .buffer(
                    &mut encoder,
                    &self.indirect,
                    0,
                    bytemuck::cast_slice(&self.draws),
                );
        }
        let view_target = target_texture
            .create_view(
                &wgpu::TextureViewDescriptor {
                    format: Some(self.config.format.remove_srgb_suffix()),
                    ..Default::default()
                },
            );
        if let Some(timer) = &mut self.gpu_timer {
            timer.begin(&mut encoder);
        }
        let pack_post = !frame.title
            && self.pack_post.as_ref().is_some_and(|p| p.1.is_some());
        let native_post = !frame.title
            && self.native.as_ref().is_some_and(|n| n.post.is_some());
        if let Some(timer) = Self::pass_timer(&mut self.pack_post, &mut self.native)
            && timer.is_some() != self.pass_timing
        {
            *timer = self
                .pass_timing
                .then(|| pack_timing::PassTiming::new(&self.device, &self.queue))
                .flatten();
        }
        let pack_reads_world = pack_post || native_post;
        let keep_depth = pack_reads_world || (taa && self.world_post.taa) || oit_on
            || native_render::render_needs().world_depth;
        let pack_draws_terrain = pack_terrain && flat_frame == self.pack_terrain_flat;
        let pack_draws_shadow = shadow_view.is_some()
            && flat_frame == self.pack_terrain_flat;
        let pack_draws_sky = pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_sky());
        let pack_draws_celestial = pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_celestial());
        let pack_draws_water = pack_draws_terrain
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_water());
        let pack_draws_clouds = pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_clouds());
        let pack_draws_hand = pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_hand());
        let pack_draws_weather = pack_post
            && self
                .pack_post
                .as_ref()
                .and_then(|p| p.1.as_ref())
                .is_some_and(|p| p.has_weather());
        let scaled = self
            .world_post
            .prepare(
                &self.device,
                [self.config.width, self.config.height],
                pack_reads_world,
            );
        let (world_view, world_depth) = match &scaled {
            Some((color, depth)) => (color, depth),
            None => (&view_target, &self.depth),
        };
        if culling && let Some(cull) = &mut self.cull {
            cull.bind_depth(&self.device, world_depth);
        }
        if oit_on {
            let size = self
                .world_post
                .size()
                .filter(|_| scaled.is_some())
                .unwrap_or([self.config.width, self.config.height]);
            let (device, layout, sprites) = (
                &self.device,
                &self.terrain_layout,
                self.terrain_sprites,
            );
            let clouds = [0, 1].map(|i| self.cloud_pipeline.get_bind_group_layout(i));
            let format = self.config.format.remove_srgb_suffix();
            let flat = self
                .flat
                .as_ref()
                .map(|f| f.translucent.get_bind_group_layout(1));
            let features = [
                self.entity_pipeline.get_bind_group_layout(0),
                self.weather.pipeline().get_bind_group_layout(1),
                self.border_pipeline.get_bind_group_layout(0),
            ];
            self.oit
                .get_or_insert_with(|| {
                    oit::Oit::new(
                        device,
                        layout,
                        flat.as_ref(),
                        [&features[0], &features[1], &features[2]],
                        [&clouds[0], &clouds[1]],
                        sprites,
                        format,
                    )
                })
                .prepare(
                    &self.device,
                    &self.queue,
                    size,
                    &views.primary().projection,
                    [water_mask_quads > 0, cloud_quads > 0],
                );
        }
        let oit = self.oit.as_ref().filter(|_| oit_on);
        let cull = self.cull.as_ref().filter(|_| culling && solid_draws > 0);
        let pack_sky_clear = pack_draws_sky
            .then(|| self.pack_post.as_ref().and_then(|p| p.1.as_ref()))
            .flatten()
            .and_then(|p| p.sky_clear());
        let clear = if let Some([r, g, b, a]) = pack_sky_clear {
            wgpu::Color {
                r: f64::from(r),
                g: f64::from(g),
                b: f64::from(b),
                a: f64::from(a),
            }
        } else if frame.title || (frame.end_sky && !frame.underwater && sky_open(frame))
        {
            wgpu::Color::BLACK
        } else {
            wgpu::Color {
                r: f64::from(fog_color[0]),
                g: f64::from(fog_color[1]),
                b: f64::from(fog_color[2]),
                a: 1.0,
            }
        };
        let camera_sky = self.camera_sky && !frame.title && !frame.underwater;
        let clear = if camera_sky { wgpu::Color::TRANSPARENT } else { clear };
        let sky_visible = sky_open(frame) && !camera_sky;
        let mut native_sky_pass = false;
        if !frame.title && let Some(native) = &mut self.native {
            let size = self
                .world_post
                .size()
                .filter(|_| scaled.is_some())
                .unwrap_or([self.config.width, self.config.height]);
            native.frame.write(&self.queue, frame, size);
            native
                .frame
                .block_light
                .update(
                    &self.queue,
                    frame.camera,
                    &self.light_blocks,
                    self.light_revision,
                );
            if let Some(t) = &mut native.timing {
                t.begin(&self.device, &self.queue);
                native_sky_pass = native.sky.is_some() && t.recording() && sky_visible
                    && frame.skybox;
            }
        }
        if !frame.title && let Some(native) = &mut self.native {
            native.frame.shadow_map.clear_blank(&mut encoder);
        }
        if !frame.title && shadow_view.is_some() && let Some(native) = &self.native
            && let Some(shadow) = &native.shadow
        {
            let mut pass = native
                .frame
                .shadow_map
                .begin(
                    &mut encoder,
                    "Native shader pack shadow",
                    self.own_timing.as_mut(),
                );
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_bind_group(horizon_shader_api::stages::GROUP, &shadow.group, &[]);
            if flat_frame && let Some(flat) = &self.flat
                && let Some(pipeline) = &shadow.flat
            {
                pass.set_pipeline(pipeline);
                let [first, translucent] = flat.shadow_calls;
                flat.draw(
                    &mut pass,
                    &flat.calls[first..translucent],
                    |p| { self.arena.buffer(p) },
                );
            } else if !flat_frame {
                pass.set_pipeline(&shadow.solid);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(1, self.instances.slice(..));
                self.draw_sections(
                    &mut pass,
                    &self.indirect,
                    0,
                    shadow_first,
                    shadow_solid,
                );
            }
            drop(pass);
            let mut pass = native
                .frame
                .shadow_map
                .begin_translucent(
                    &mut encoder,
                    "Native shader pack translucent shadow",
                    self.own_timing.as_mut(),
                );
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_bind_group(horizon_shader_api::stages::GROUP, &shadow.group, &[]);
            if flat_frame && let Some(flat) = &self.flat
                && let Some(pipeline) = &shadow.flat_translucent
            {
                pass.set_pipeline(pipeline);
                let [_, translucent] = flat.shadow_calls;
                flat.draw(
                    &mut pass,
                    &flat.calls[translucent..],
                    |p| { self.arena.buffer(p) },
                );
            } else if !flat_frame {
                pass.set_pipeline(&shadow.translucent);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(1, self.instances.slice(..));
                self.draw_sections(
                    &mut pass,
                    &self.indirect,
                    0,
                    shadow_first + shadow_solid,
                    shadow_translucent,
                );
            }
            drop(pass);
            if entity_quads > 0 || shadow_only_quads > 0 {
                let mut pass = native
                    .frame
                    .shadow_map
                    .begin_entities(&mut encoder, "Native shader pack entity shadow");
                pass.set_pipeline(&shadow.entity);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_bind_group(
                    horizon_shader_api::stages::GROUP,
                    &shadow.group,
                    &[],
                );
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..entity_quads * 6, 0, 0..1);
                let first = entity_vertices as u32 - shadow_only_quads * 4;
                pass.draw_indexed(0..shadow_only_quads * 6, first as i32, 0..1);
            }
        }
        if native_sky_pass && let Some(native) = &mut self.native
            && let Some(sky) = &native.sky
        {
            if let Some(t) = &mut native.timing {
                let format = self.config.format.remove_srgb_suffix();
                t.mark(&self.device, &mut encoder, (world_view, format));
            }
            let mut pass = encoder
                .begin_render_pass(
                    &wgpu::RenderPassDescriptor {
                        label: Some(&sky.label),
                        color_attachments: &[
                            Some(wgpu::RenderPassColorAttachment {
                                view: world_view,
                                resolve_target: None,
                                depth_slice: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(clear),
                                    store: wgpu::StoreOp::Store,
                                },
                            }),
                        ],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: world_depth,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(0.0),
                                store: wgpu::StoreOp::Discard,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: native
                            .timing
                            .as_mut()
                            .and_then(|t| t.writes(&sky.label)),
                        ..Default::default()
                    },
                );
            pass.set_bind_group(0, &self.group, &[]);
            sky.draw(&mut pass, &native.frame);
        }
        let mut reflection = None;
        if let Some(plane) = mirror_plane {
            let world = self
                .world_post
                .size()
                .filter(|_| scaled.is_some())
                .unwrap_or([self.config.width, self.config.height]);
            let size = native_post::reflection_size(world);
            if self.mirror.as_ref().is_none_or(|m| m.size != size) {
                let target = |label: &'static str, format, usage| {
                    self.device
                        .create_texture(
                            &wgpu::TextureDescriptor {
                                label: Some(label),
                                size: wgpu::Extent3d {
                                    width: size[0],
                                    height: size[1],
                                    depth_or_array_layers: 1,
                                },
                                mip_level_count: 1,
                                sample_count: 1,
                                dimension: wgpu::TextureDimension::D2,
                                format,
                                usage,
                                view_formats: &[],
                            },
                        )
                        .create_view(&Default::default())
                };
                self.mirror = Some(MirrorTarget {
                    size,
                    color: target(
                        "Water mirror",
                        self.config.format.remove_srgb_suffix(),
                        wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                    ),
                    depth: target(
                        "Water mirror depth",
                        wgpu::TextureFormat::Depth32Float,
                        wgpu::TextureUsages::RENDER_ATTACHMENT,
                    ),
                });
            }
            if let Some(mirror) = &self.mirror {
                let plane = plane - frame.camera.y as f32;
                let inverse_view = mirror_inverse_view(globals.inverse_view, plane);
                let mut fog_ends = globals.fog_ends;
                fog_ends[3] = plane;
                let mirror_globals = Globals {
                    view_proj: mirror_view_projection(view_proj, plane)
                        .to_cols_array_2d(),
                    inverse_view,
                    fog_ends,
                    ..globals
                };
                self.uploads
                    .buffer(
                        &mut encoder,
                        &self.mirror_globals,
                        0,
                        bytemuck::bytes_of(&mirror_globals),
                    );
                let mut pass = encoder
                    .begin_render_pass(
                        &wgpu::RenderPassDescriptor {
                            label: Some("Water mirror"),
                            timestamp_writes: self
                                .own_timing
                                .as_mut()
                                .and_then(|t| t.writes("Water mirror")),
                            color_attachments: &[
                                Some(wgpu::RenderPassColorAttachment {
                                    view: &mirror.color,
                                    resolve_target: None,
                                    depth_slice: None,
                                    ops: wgpu::Operations {
                                        load: wgpu::LoadOp::Clear(clear),
                                        store: wgpu::StoreOp::Store,
                                    },
                                }),
                            ],
                            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                                view: &mirror.depth,
                                depth_ops: Some(wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(0.0),
                                    store: wgpu::StoreOp::Discard,
                                }),
                                stencil_ops: None,
                            }),
                            ..Default::default()
                        },
                    );
                pass.set_bind_group(0, &self.mirror_group, &[]);
                if sky_visible && frame.skybox {
                    pass.set_pipeline(&self.sky);
                    pass.draw(0..3, 0..1);
                }
                if flat_frame && let Some(flat) = &self.flat {
                    pass.set_pipeline(&flat.solid_mirror);
                    let vertices = |p| self.arena.buffer(p);
                    flat.draw(&mut pass, &flat.calls[..flat.solid_calls], vertices);
                } else {
                    pass.set_pipeline(&self.solid_mirror);
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    self.draw_sections(&mut pass, &self.indirect, 0, 0, solid_draws);
                }
                drop(pass);
                reflection = Some(mirror.color.clone());
            }
        }
        if let Some(native) = &mut self.native {
            native.frame.set_reflection(&self.device, reflection.as_ref());
        }
        if let Some(native) = &mut self.native && native.material.is_some()
            && !frame.title
        {
            let color = scaled.as_ref().map(|(c, _)| c.texture());
            native.frame.fit_opaque(&self.device, world_depth.texture(), color);
        }
        let material = self
            .native
            .as_ref()
            .filter(|_| !frame.title)
            .and_then(|n| Some((n.material.as_ref()?, &n.frame.group)));
        let solid_pipeline = material.map_or(&self.solid, |(m, _)| &m.solid);
        let translucent_pipeline = material
            .map_or(&self.translucent, |(m, _)| &m.translucent);
        let pack_flat = material.and_then(|(m, _)| m.flat.as_ref());
        let keep_depth = keep_depth || material.is_some();
        let pack_frame = |pass: &mut wgpu::RenderPass<'_>| {
            if let Some((_, group)) = material {
                pass.set_bind_group(horizon_shader_api::stages::GROUP, group, &[]);
            }
        };
        {
            let attachments = [
                Some(wgpu::RenderPassColorAttachment {
                    view: world_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: if native_sky_pass {
                            wgpu::LoadOp::Load
                        } else {
                            wgpu::LoadOp::Clear(clear)
                        },
                        store: wgpu::StoreOp::Store,
                    },
                }),
            ];
            let mut pass = encoder
                .begin_render_pass(
                    &wgpu::RenderPassDescriptor {
                        label: Some("Horizon world"),
                        timestamp_writes: self
                            .own_timing
                            .as_mut()
                            .and_then(|t| t.writes("World")),
                        color_attachments: &attachments,
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: world_depth,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(0.0),
                                store: if cull.is_some() || keep_depth {
                                    wgpu::StoreOp::Store
                                } else {
                                    wgpu::StoreOp::Discard
                                },
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    },
                );
            pass.set_bind_group(0, &self.group, &[]);
            pack_frame(&mut pass);
            if frame.title || (sky_visible && (frame.skybox || frame.end_sky)) {
                if !frame.title && frame.skybox && !pack_draws_sky && !native_sky_pass {
                    match self
                        .native
                        .as_ref()
                        .and_then(|n| Some((n.sky.as_ref()?, &n.frame)))
                    {
                        Some((sky, native)) => sky.draw(&mut pass, native),
                        None => {
                            pass.set_pipeline(&self.sky);
                            pass.draw(0..3, 0..1);
                        }
                    }
                }
                if frame.title {
                    self.panorama.draw(&mut pass);
                    pass.set_bind_group(0, &self.group, &[]);
                } else if celestial_vertices > 0 || frame.end_sky {
                    pass.set_pipeline(&self.celestial_pipeline);
                    pass.set_bind_group(0, &self.entity_group, &[]);
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    if frame.end_sky {
                        self.end_sky.draw(&mut pass);
                    }
                    if celestial_vertices > 0 && !pack_draws_celestial {
                        let own_sun = !frame.end_sky
                            && self
                                .native
                                .as_ref()
                                .is_some_and(|n| n.sky.is_some() && !n.vanilla_sun);
                        let first = if own_sun { 6 } else { 0 };
                        pass.set_vertex_buffer(0, self.celestial_buffer.slice(..));
                        pass.draw_indexed(
                            first..(celestial_vertices as u32 / 4) * 6,
                            0,
                            0..1,
                        );
                    }
                    pass.set_bind_group(0, &self.group, &[]);
                }
                let own_stars = self
                    .native
                    .as_ref()
                    .is_some_and(|n| n.sky.is_some() && !n.vanilla_stars);
                if !frame.title && frame.stars.is_some() && !pack_draws_sky && !own_stars
                {
                    self.stars.draw(&mut pass);
                    pass.set_bind_group(0, &self.group, &[]);
                }
                if !frame.title && frame.dark_disc && !pack_draws_sky {
                    pass.set_pipeline(&self.dark_disc);
                    pass.draw(0..3, 0..1);
                }
            }
            match self.flat.as_ref().filter(|_| flat_frame && !pack_draws_terrain) {
                _ if pack_draws_terrain => {
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                }
                Some(flat) => {
                    pass.set_pipeline(pack_flat.map_or(&flat.solid, |p| &p.0));
                    let vertices = |p| self.arena.buffer(p);
                    match cull {
                        Some(cull) => {
                            flat.draw(
                                &mut pass,
                                &flat.calls[..flat.phase1_calls],
                                vertices,
                            );
                            cull.test(&mut pass);
                            drop(pass);
                            cull.test_pass(&mut encoder, self.own_timing.as_mut());
                            flat.flatten_phase2(&mut encoder, self.own_timing.as_mut());
                            pass = world_pass_after_culling(
                                &mut encoder,
                                world_view,
                                world_depth,
                                keep_depth,
                                self.own_timing.as_mut(),
                                "World after culling",
                            );
                            pass.set_bind_group(0, &self.group, &[]);
                            pack_frame(&mut pass);
                            pass.set_pipeline(pack_flat.map_or(&flat.solid, |p| &p.0));
                            flat.draw_phase2(&mut pass, vertices);
                        }
                        None => {
                            flat.draw(
                                &mut pass,
                                &flat.calls[..flat.solid_calls],
                                vertices,
                            )
                        }
                    }
                    pass.set_bind_group(0, &self.group, &[]);
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                }
                None => {
                    pass.set_pipeline(solid_pipeline);
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    match cull {
                        Some(cull) => {
                            self.draw_sections(
                                &mut pass,
                                &self.indirect,
                                0,
                                0,
                                phase1_draws,
                            );
                            cull.test(&mut pass);
                            drop(pass);
                            cull.test_pass(&mut encoder, self.own_timing.as_mut());
                            pass = world_pass_after_culling(
                                &mut encoder,
                                world_view,
                                world_depth,
                                keep_depth,
                                self.own_timing.as_mut(),
                                "World after culling",
                            );
                            pass.set_bind_group(0, &self.group, &[]);
                            pack_frame(&mut pass);
                            pass.set_pipeline(solid_pipeline);
                            pass.set_index_buffer(
                                self.indices.slice(..),
                                wgpu::IndexFormat::Uint32,
                            );
                            pass.set_vertex_buffer(1, self.instances.slice(..));
                            self.draw_sections(
                                &mut pass,
                                &cull.phase2,
                                phase1_draws,
                                phase1_draws,
                                solid_draws - phase1_draws,
                            );
                        }
                        None => {
                            self.draw_sections(
                                &mut pass,
                                &self.indirect,
                                0,
                                0,
                                solid_draws,
                            )
                        }
                    }
                }
            }
            if entity_quads > 0 {
                pass.set_pipeline(&self.entity_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(0..entity_quads * 6, 0, 0..1);
                if self.hdr.is_some() {
                    pass.set_pipeline(&self.hdr_mark_pipeline);
                    pass.draw_indexed(0..entity_quads * 6, 0, 0..1);
                }
                pass.set_bind_group(0, &self.group, &[]);
            }
            if text_quads > 0 && !oit_on {
                pass.set_pipeline(&self.text_polygon_offset_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(0..text_quads * 6, (entity_quads * 4) as i32, 0..1);
                pass.set_bind_group(0, &self.group, &[]);
            }
            if translucent_item_quads > 0 && !oit_on {
                pass.set_pipeline(&self.translucent_item_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..translucent_item_quads * 6,
                    ((base_quads - translucent_item_quads) * 4) as i32,
                    0..1,
                );
                pass.set_bind_group(0, &self.group, &[]);
            }
            if crumbling_quads > 0 && !oit_on {
                pass.set_pipeline(&self.crumbling_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..crumbling_quads * 6,
                    ((entity_quads + text_quads) * 4) as i32,
                    0..1,
                );
                pass.set_bind_group(0, &self.group, &[]);
            }
            if shadow_quads > 0 && !oit_on {
                pass.set_pipeline(&self.shadow_blob_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..shadow_quads * 6,
                    ((base_quads - translucent_item_quads - translucent_particle_quads
                        - shadow_quads) * 4) as i32,
                    0..1,
                );
                pass.set_bind_group(0, &self.group, &[]);
            }
            if water_mask_quads > 0 && !oit_on {
                pass.set_pipeline(&self.water_mask_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..water_mask_quads * 6,
                    ((entity_quads + text_quads + crumbling_quads
                        + translucent_crumbling_quads) * 4) as i32,
                    0..1,
                );
                pass.set_bind_group(0, &self.group, &[]);
            }
            if !frame.lightning.bolts.is_empty() && !oit_on {
                pass.set_pipeline(&self.lightning_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                self.lightning.draw(&mut pass, &frame.lightning);
                if self.hdr.is_some() {
                    pass.set_pipeline(&self.hdr_mark_lightning_pipeline);
                    self.lightning.draw(&mut pass, &frame.lightning);
                }
                pass.set_bind_group(0, &self.group, &[]);
            }
            if swirl_quads > 0 && !oit_on {
                pass.set_pipeline(&self.energy_swirl_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..swirl_quads * 6,
                    ((entity_quads + text_quads + crumbling_quads
                        + translucent_crumbling_quads + water_mask_quads) * 4) as i32,
                    0..1,
                );
                pass.set_bind_group(0, &self.group, &[]);
            }
            if additive_quads > 0 && !oit_on {
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                let mut first = 0;
                for run in frame
                    .additive
                    .as_chunks::<4>()
                    .0
                    .chunk_by(|a, b| {
                        (a[0].layer & 0xffff == DRAGON_RAYS_OVERLAY)
                            == (b[0].layer & 0xffff == DRAGON_RAYS_OVERLAY)
                    })
                {
                    let rays = run[0][0].layer & 0xffff == DRAGON_RAYS_OVERLAY;
                    pass.set_pipeline(
                        if rays {
                            &self.dragon_rays_pipeline
                        } else {
                            &self.additive_pipeline
                        },
                    );
                    let end = first + run.len() as u32;
                    pass.draw_indexed(
                        first * 6..end * 6,
                        (world_quads * 4) as i32,
                        0..1,
                    );
                    first = end;
                }
                if self.hdr.is_some() {
                    pass.set_pipeline(&self.hdr_mark_pipeline);
                    pass.draw_indexed(
                        0..additive_quads * 6,
                        (world_quads * 4) as i32,
                        0..1,
                    );
                }
                pass.set_bind_group(0, &self.group, &[]);
            }
            if outline_edges > 0 && !frame.outline_after_terrain {
                self.draw_outline(
                    &mut pass,
                    outline_edges as u32,
                    frame.outline_high_contrast,
                );
            }
            if debug_depth > 0 {
                pass.set_pipeline(&self.debug_lines);
                pass.set_vertex_buffer(0, self.debug_line_buffer.slice(..));
                pass.draw(0..4, 0..debug_depth);
            }
            if debug_top > 0 {
                pass.set_pipeline(&self.debug_lines_on_top);
                pass.set_vertex_buffer(0, self.debug_line_buffer.slice(..));
                pass.draw(0..4, debug_depth..debug_depth + debug_top);
            }
            if material.is_some() && let Some(native) = &self.native {
                drop(pass);
                let depth = world_depth.texture();
                encoder
                    .copy_texture_to_texture(
                        depth.as_image_copy(),
                        native.frame.opaque_depth.as_image_copy(),
                        depth.size(),
                    );
                if let Some((color, _)) = &scaled {
                    let color = color.texture();
                    encoder
                        .copy_texture_to_texture(
                            color.as_image_copy(),
                            native.frame.opaque_color.as_image_copy(),
                            color.size(),
                        );
                }
                pass = world_pass_after_culling(
                    &mut encoder,
                    world_view,
                    world_depth,
                    keep_depth,
                    self.own_timing.as_mut(),
                    "World after copy",
                );
                pass.set_bind_group(0, &self.group, &[]);
                pack_frame(&mut pass);
            }
            match self.flat.as_ref().filter(|_| flat_frame) {
                _ if pack_draws_water => {}
                flat if let Some(oit) = oit => {
                    drop(pass);
                    let mask = |pass: &mut wgpu::RenderPass<'_>| {
                        pass.set_pipeline(&self.water_mask_pipeline);
                        pass.set_bind_group(0, &self.entity_group, &[]);
                        pass.set_index_buffer(
                            self.indices.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                        pass.draw_indexed(
                            0..water_mask_quads * 6,
                            ((entity_quads + text_quads + crumbling_quads
                                + translucent_crumbling_quads) * 4) as i32,
                            0..1,
                        );
                    };
                    let clouds = |
                        pass: &mut wgpu::RenderPass<'_>,
                        pipeline: &wgpu::RenderPipeline|
                    {
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, &self.entity_group, &[]);
                        pass.set_bind_group(1, &self.cloud_group, &[]);
                        pass.set_index_buffer(
                            self.indices.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        pass.set_vertex_buffer(0, self.cloud_buffer.slice(..));
                        pass.draw_indexed(0..cloud_quads * 6, 0, 0..1);
                    };
                    let features = |pass: &mut wgpu::RenderPass<'_>, stage: oit::Stage| {
                        let f = oit.features();
                        let s = stage as usize;
                        pass.set_index_buffer(
                            self.indices.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        pass.set_bind_group(0, &self.entity_group, &[]);
                        pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                        let quads = |
                            pass: &mut wgpu::RenderPass<'_>,
                            pipeline: &wgpu::RenderPipeline,
                            count: u32,
                            first: u32|
                        {
                            if count > 0 {
                                pass.set_pipeline(pipeline);
                                pass.draw_indexed(0..count * 6, (first * 4) as i32, 0..1);
                            }
                        };
                        quads(pass, &f.text[s], text_quads, entity_quads);
                        quads(
                            pass,
                            &f.crumbling[s],
                            crumbling_quads,
                            entity_quads + text_quads,
                        );
                        quads(
                            pass,
                            &f.crumbling[s],
                            translucent_crumbling_quads,
                            entity_quads + text_quads + crumbling_quads,
                        );
                        quads(
                            pass,
                            &f.swirl[s],
                            swirl_quads,
                            entity_quads + text_quads + crumbling_quads
                                + translucent_crumbling_quads + water_mask_quads,
                        );
                        quads(
                            pass,
                            &f.shadow[s],
                            shadow_quads,
                            base_quads - translucent_item_quads
                                - translucent_particle_quads - shadow_quads,
                        );
                        quads(
                            pass,
                            &f.entity[s],
                            translucent_particle_quads,
                            base_quads - translucent_item_quads
                                - translucent_particle_quads,
                        );
                        quads(
                            pass,
                            &f.entity[s],
                            translucent_item_quads,
                            base_quads - translucent_item_quads,
                        );
                        quads(pass, &f.entity[s], oit_entity_quads, base_quads);
                        if !frame.lightning.bolts.is_empty() {
                            pass.set_pipeline(&f.lightning[s]);
                            self.lightning.draw(pass, &frame.lightning);
                            pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                        }
                        quads(pass, &f.additive[s], additive_quads, world_quads);
                        self.weather.draw_with(pass, &f.weather[s], &self.entity_group);
                        if let Some(b) = frame.border.as_ref().filter(|_| !frame.title) {
                            pass.set_pipeline(&f.border[s]);
                            pass.set_bind_group(0, &self.border_group, &[]);
                            pass.set_vertex_buffer(0, self.border_vertices.slice(..));
                            for &side in &b.sides {
                                let first = side as u32 * 6;
                                pass.draw_indexed(first..first + 6, 0, 0..1);
                            }
                        }
                    };
                    let extras = oit::Extras {
                        water_mask: (water_mask_quads > 0).then_some(&mask as _),
                        clouds: (cloud_quads > 0).then_some(&clouds as _),
                        features: Some(&features),
                    };
                    let mut own_timing = self.own_timing.take();
                    oit.run(
                        &mut encoder,
                        world_view,
                        world_depth,
                        &|pass, stage| {
                            pass.set_bind_group(0, &self.group, &[]);
                            if let Some((flat, pipeline)) = flat.zip(oit.flat(stage)) {
                                pass.set_pipeline(pipeline);
                                flat.draw(
                                    pass,
                                    flat.translucent_calls(),
                                    |p| self.arena.buffer(p),
                                );
                                return;
                            }
                            pass.set_pipeline(oit.terrain(stage));
                            pass.set_index_buffer(
                                self.indices.slice(..),
                                wgpu::IndexFormat::Uint32,
                            );
                            pass.set_vertex_buffer(1, self.instances.slice(..));
                            self.draw_sections(
                                pass,
                                &self.indirect,
                                0,
                                solid_draws,
                                translucent_draws,
                            );
                        },
                        &extras,
                        own_timing.as_mut(),
                    );
                    self.own_timing = own_timing;
                    pass = world_pass_after_culling(
                        &mut encoder,
                        world_view,
                        world_depth,
                        true,
                        self.own_timing.as_mut(),
                        "World after OIT",
                    );
                    pass.set_bind_group(0, &self.group, &[]);
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    if self.hdr.is_some() {
                        pass.set_pipeline(&self.hdr_mark_pipeline);
                        pass.set_bind_group(0, &self.entity_group, &[]);
                        pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                        for (quads, first) in [
                            (oit_entity_quads, base_quads),
                            (additive_quads, world_quads),
                            (
                                translucent_particle_quads,
                                base_quads - translucent_item_quads
                                    - translucent_particle_quads,
                            ),
                        ] {
                            if quads > 0 {
                                pass.draw_indexed(0..quads * 6, (first * 4) as i32, 0..1);
                            }
                        }
                        if !frame.lightning.bolts.is_empty() {
                            pass.set_pipeline(&self.hdr_mark_lightning_pipeline);
                            self.lightning.draw(&mut pass, &frame.lightning);
                        }
                        pass.set_bind_group(0, &self.group, &[]);
                    }
                }
                Some(flat) => {
                    pass.set_pipeline(pack_flat.map_or(&flat.translucent, |p| &p.1));
                    flat.draw(
                        &mut pass,
                        flat.translucent_calls(),
                        |p| { self.arena.buffer(p) },
                    );
                    pass.set_bind_group(0, &self.group, &[]);
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                }
                None => {
                    pass.set_pipeline(translucent_pipeline);
                    pass.set_index_buffer(
                        self.indices.slice(..),
                        wgpu::IndexFormat::Uint32,
                    );
                    pass.set_vertex_buffer(1, self.instances.slice(..));
                    self.draw_sections(
                        &mut pass,
                        &self.indirect,
                        0,
                        solid_draws,
                        translucent_draws,
                    );
                }
            }
            if translucent_particle_quads > 0 && !oit_on {
                pass.set_pipeline(&self.entity_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..translucent_particle_quads * 6,
                    ((base_quads - translucent_item_quads - translucent_particle_quads)
                        * 4) as i32,
                    0..1,
                );
                if self.hdr.is_some() {
                    pass.set_pipeline(&self.hdr_mark_pipeline);
                    pass.draw_indexed(
                        0..translucent_particle_quads * 6,
                        ((base_quads - translucent_item_quads
                            - translucent_particle_quads) * 4) as i32,
                        0..1,
                    );
                }
                pass.set_bind_group(0, &self.group, &[]);
            }
            if outline_edges > 0 && frame.outline_after_terrain {
                self.draw_outline(
                    &mut pass,
                    outline_edges as u32,
                    frame.outline_high_contrast,
                );
            }
            if translucent_crumbling_quads > 0 && !oit_on {
                pass.set_pipeline(&self.crumbling_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..translucent_crumbling_quads * 6,
                    ((entity_quads + text_quads + crumbling_quads) * 4) as i32,
                    0..1,
                );
            }
            if cloud_quads > 0 && !pack_draws_clouds && !oit_on {
                pass.set_pipeline(&self.cloud_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_bind_group(1, &self.cloud_group, &[]);
                pass.set_vertex_buffer(0, self.cloud_buffer.slice(..));
                pass.draw_indexed(0..cloud_quads * 6, 0, 0..1);
            }
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            if !pack_draws_weather && !oit_on {
                let native_weather = self
                    .native
                    .as_ref()
                    .filter(|_| !frame.title)
                    .and_then(|n| Some((n.weather.as_ref()?, &n.frame.group)));
                self.weather.draw(&mut pass, &self.entity_group, native_weather);
                pass.set_bind_group(0, &self.group, &[]);
            }
            if let Some(b) = frame.border.as_ref().filter(|_| !frame.title && !oit_on) {
                pass.set_pipeline(&self.border_pipeline);
                pass.set_bind_group(0, &self.border_group, &[]);
                pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.set_vertex_buffer(0, self.border_vertices.slice(..));
                for &side in &b.sides {
                    let first = side as u32 * 6;
                    pass.draw_indexed(first..first + 6, 0, 0..1);
                }
                pass.set_bind_group(0, &self.group, &[]);
            }
            if see_through_quads > 0 {
                pass.set_pipeline(&self.see_through_pipeline);
                pass.set_bind_group(0, &self.entity_group, &[]);
                pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
                pass.draw_indexed(
                    0..see_through_quads * 6,
                    ((world_quads + additive_quads + hand_quads) * 4) as i32,
                    0..1,
                );
            }
        }
        if let Some((color, depth)) = &scaled && pack_post
            && let Some((dimension, Some(mut post))) = self.pack_post.take()
        {
            let size = self.world_post.size().unwrap_or([1, 1]);
            let weather = match &self.hud.atlas_texture {
                Some(atlas) if pack_draws_weather => {
                    self.pack_weather
                        .get_or_insert_with(|| pack_weather::PackWeather::new(
                            &self.device,
                        ))
                        .prepare(
                            &self.device,
                            &mut encoder,
                            &mut self.uploads,
                            atlas,
                            frame.weather,
                            frame.weather_time,
                            &self.indices,
                        )
                }
                _ => None,
            };
            post.set_weather(weather);
            let flat = self.flat.as_ref().filter(|_| flat_frame);
            let pages: Vec<(u32, wgpu::Buffer)> = match flat {
                Some(_) if pack_draws_terrain || pack_draws_shadow => {
                    self.arena.page_buffers().map(|(p, b)| (p, b.clone())).collect()
                }
                _ => Vec::new(),
            };
            let mut terrain = |
                rp: &mut wgpu::RenderPass<'_>,
                list: pack_post::TerrainList,
                page: &dyn Fn(&mut wgpu::RenderPass<'_>, u32),
                geometry: Option<(u32, &wgpu::BindGroupLayout)>|
            {
                use pack_post::TerrainList as L;
                let shadow = matches!(list, L::ShadowSolid | L::ShadowTranslucent);
                if !(if shadow { pack_draws_shadow } else { pack_draws_terrain }) {
                    return;
                }
                match flat {
                    Some(flat) => {
                        let [shadow, shadow_translucent] = flat.shadow_calls;
                        let calls = match list {
                            L::Solid => &flat.calls[..flat.solid_calls],
                            L::Translucent => flat.translucent_calls(),
                            L::ShadowSolid => &flat.calls[shadow..shadow_translucent],
                            L::ShadowTranslucent => &flat.calls[shadow_translucent..],
                        };
                        match geometry {
                            Some((instances, layout)) => {
                                let indices = self
                                    .device
                                    .create_bind_group(
                                        &wgpu::BindGroupDescriptor {
                                            label: Some("Shader pack geometry indices"),
                                            layout,
                                            entries: &[
                                                wgpu::BindGroupEntry {
                                                    binding: 0,
                                                    resource: flat.indices.as_entire_binding(),
                                                },
                                            ],
                                        },
                                    );
                                rp.set_bind_group(5, &indices, &[]);
                                let vertices = |p| self.arena.buffer(p);
                                flat.draw_geometry(rp, calls, vertices, page, instances);
                            }
                            None => {
                                flat.draw_with(rp, calls, |p| self.arena.buffer(p), page)
                            }
                        }
                    }
                    None if geometry.is_some() => {}
                    None => {
                        rp.set_index_buffer(
                            self.indices.slice(..),
                            wgpu::IndexFormat::Uint32,
                        );
                        rp.set_vertex_buffer(1, self.instances.slice(..));
                        let (first, count) = match list {
                            L::Solid => (0, solid_draws),
                            L::Translucent => (solid_draws, translucent_draws),
                            L::ShadowSolid => (shadow_first, shadow_solid),
                            L::ShadowTranslucent => {
                                (shadow_first + shadow_solid, shadow_translucent)
                            }
                        };
                        self.draw_sections(rp, &self.indirect, 0, first, count);
                    }
                }
            };
            post.set_clouds(
                pack_draws_clouds
                    .then(|| pack_post::Clouds {
                        vertices: self.cloud_buffer.clone(),
                        group: self.cloud_group.clone(),
                        indices: self.indices.clone(),
                        quads: cloud_quads,
                    }),
            );
            post.run(
                &self.device,
                &self.queue,
                &mut encoder,
                color,
                depth,
                &view_target,
                frame,
                &frame.pack,
                size,
                [self.config.width, self.config.height],
                &pages,
                &mut terrain,
            );
            self.pack_post = Some((dimension, Some(post)));
        } else if let Some((color, depth)) = &scaled && native_post
            && let Some(native) = &mut self.native && let Some(post) = &mut native.post
        {
            let size = self.world_post.size().unwrap_or([1, 1]);
            let history_reset = native.frame.take_history_reset();
            post.run(
                &self.device,
                &mut encoder,
                (color, depth),
                &view_target,
                size,
                history_reset,
                native.timing.as_mut(),
            );
        } else if scaled.is_some() {
            self.world_post
                .finish(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    &mut self.pending_commands,
                    &view_target,
                    [self.config.width, self.config.height],
                    self.own_timing.as_mut(),
                );
        }
        if !frame.title {
            let (depth, depth_size) = match &scaled {
                Some((_, depth)) => (depth, self.world_post.size().unwrap_or(size)),
                None => (&self.depth, size),
            };
            native_render::native_world_drawn(
                &mut native_render::WorldDrawn {
                    device: &self.device,
                    queue: &self.queue,
                    encoder: &mut encoder,
                    color: &target_texture,
                    color_view: &view_target,
                    color_format: self.config.format.remove_srgb_suffix(),
                    size,
                    depth,
                    depth_size,
                    view_proj,
                    jittered,
                    camera: frame.camera,
                    entities: frame.entities,
                    spans: frame.entity_spans,
                    atlas: self.hud.atlas_texture.as_ref(),
                    quad_indices: &self.indices,
                },
            );
        }
        if let Some(hdr) = &self.hdr {
            hdr.keep_world(&mut encoder, self.own_timing.as_mut());
        }
        if hand_quads > 0 && !pack_draws_hand {
            let attachments = [
                Some(wgpu::RenderPassColorAttachment {
                    view: &view_target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                }),
            ];
            let mut pass = encoder
                .begin_render_pass(
                    &wgpu::RenderPassDescriptor {
                        label: Some("First-person hand"),
                        timestamp_writes: self
                            .own_timing
                            .as_mut()
                            .and_then(|t| t.writes("Hand")),
                        color_attachments: &attachments,
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &self.depth,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(0.0),
                                store: wgpu::StoreOp::Discard,
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    },
                );
            pass.set_pipeline(&self.entity_pipeline);
            pass.set_bind_group(0, &self.hand_group, &[]);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(0, self.entity_buffer.slice(..));
            pass.draw_indexed(
                0..hand_quads * 6,
                ((world_quads + additive_quads) * 4) as i32,
                0..1,
            );
            drop(pass);
            if let Some(hdr) = &self.hdr {
                hdr.mark_hand(&mut encoder, self.own_timing.as_mut());
            }
        }
        self.entity_outline
            .draw(
                &mut encoder,
                &view_target,
                &self.entity_group,
                &self.indices,
                self.own_timing.as_mut(),
            );
        let readback = self
            .screenshot
            .take_if(|request| request.size.is_some())
            .and_then(|request| {
                self.take_readback(request, &mut encoder, &target_texture)
            });
        if !frame.title && !frame.post_effects.effects.is_empty()
            && target_texture.usage().contains(wgpu::TextureUsages::COPY_SRC)
        {
            let device = &self.device;
            self.post_effects
                .get_or_insert_with(|| crate::post_chain::PostEffects::new(device))
                .apply(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    &target_texture,
                    &view_target,
                    [self.config.width, self.config.height],
                    scaled.is_none().then_some(&self.depth),
                    &frame.post_effects,
                    self.own_timing.as_mut(),
                );
        }
        if !frame.screen.is_empty() {
            let attachments = [
                Some(wgpu::RenderPassColorAttachment {
                    view: &view_target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                }),
            ];
            let mut pass = encoder
                .begin_render_pass(
                    &wgpu::RenderPassDescriptor {
                        label: Some("Screen effects"),
                        timestamp_writes: self
                            .own_timing
                            .as_mut()
                            .and_then(|t| t.writes("Screen effects")),
                        color_attachments: &attachments,
                        ..Default::default()
                    },
                );
            pass.set_bind_group(0, &self.entity_group, &[]);
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.set_vertex_buffer(0, self.screen_buffer.slice(..));
            for (i, quad) in frame.screen.iter().enumerate() {
                let blend = match quad.blend {
                    crate::screen_effects::Blend::Alpha => 0,
                    crate::screen_effects::Blend::Vignette => 4,
                };
                pass.set_pipeline(
                    &self.screen_pipelines[blend + (quad.sampling & 3) as usize],
                );
                pass.draw_indexed(0..6, (i * 4) as i32, 0..1);
            }
        }
        if crosshair > 0 {
            let attachments = [
                Some(wgpu::RenderPassColorAttachment {
                    view: &view_target,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                }),
            ];
            let mut pass = encoder
                .begin_render_pass(
                    &wgpu::RenderPassDescriptor {
                        label: Some("3d crosshair"),
                        timestamp_writes: self
                            .own_timing
                            .as_mut()
                            .and_then(|t| t.writes("Crosshair")),
                        color_attachments: &attachments,
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: &self.depth,
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(0.0),
                                store: wgpu::StoreOp::Discard,
                            }),
                            stencil_ops: None,
                        }),
                        ..Default::default()
                    },
                );
            pass.set_pipeline(&self.debug_lines_on_top);
            pass.set_bind_group(0, &self.crosshair_group, &[]);
            pass.set_vertex_buffer(0, self.debug_line_buffer.slice(..));
            let first = debug_depth + debug_top;
            pass.draw(0..4, first..first + crosshair);
        }
        let menu_blur = frame
            .menu_blur
            .filter(|_| self.config.usage.contains(wgpu::TextureUsages::COPY_SRC));
        let blur_at = menu_blur.map_or(0, |_| frame.hud.blur_at);
        self.hud
            .draw_range(
                &mut encoder,
                &view_target,
                &self.depth,
                frame.hud,
                [self.config.width, self.config.height],
                0..blur_at,
                self.own_timing.as_mut(),
            );
        if let Some(radius) = menu_blur {
            let format = self.config.format;
            let device = &self.device;
            self.menu_blur
                .get_or_insert_with(|| crate::menu_blur::MenuBlur::new(device, format))
                .apply(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    &target_texture,
                    &view_target,
                    [self.config.width, self.config.height],
                    radius,
                    self.own_timing.as_mut(),
                );
        }
        self.hud
            .draw_range(
                &mut encoder,
                &view_target,
                &self.depth,
                frame.hud,
                [self.config.width, self.config.height],
                blur_at..frame.hud.vertices.len() as u32,
                self.own_timing.as_mut(),
            );
        if culling && let Some(cull) = &mut self.cull {
            cull.end(&self.device, &mut encoder);
        }
        if let Some(timer) = &mut self.gpu_timer {
            timer
                .end(
                    &self.device,
                    &mut encoder,
                    (&view_target, self.config.format.remove_srgb_suffix()),
                );
        }
        let readback = readback
            .or_else(|| {
                self.screenshot
                    .take()
                    .and_then(|request| {
                        self.take_readback(request, &mut encoder, &target_texture)
                    })
            });
        self.uploads.finish(&encoder);
        if has_section_copies {
            self.section_copy_bytes = 0;
            self.section_uploads.finish(&encoder);
        }
        if let Some(f) = &surface_frame {
            self.readback.present(&self.device, &mut encoder, &f.texture);
        }
        if let (Some(hdr), Some(f)) = (&self.hdr, &surface_frame) {
            hdr.present(
                &self.queue,
                &mut encoder,
                &f.texture,
                !frame.title,
                self.own_timing.as_mut(),
            );
        }
        let hdr_readback = readback
            .as_ref()
            .filter(|(request, _)| request.size.is_none())
            .zip(self.hdr.as_ref())
            .and_then(|(_, hdr)| {
                let texture = hdr
                    .capture(&self.device, &self.queue, &mut encoder, !frame.title)?;
                let size = [self.config.width, self.config.height];
                Some(copy_frame(&self.device, &mut encoder, &texture, size))
            });
        let commands = crate::spans::time("encode", || encoder.finish());
        let first_frame = self.first_frame == FirstFrame::Submit;
        if first_frame {
            startup_step(format_args!("submitting the first frame"));
            self.first_frame = FirstFrame::Drawn;
        }
        let earlier = std::mem::take(&mut self.pending_commands);
        let submission = crate::spans::time(
            "submit",
            || { self.queue.submit(earlier.into_iter().chain([commands])) },
        );
        if let Some(cull) = &mut self.cull {
            cull.submitted();
        }
        if let Some(timer) = &mut self.gpu_timer {
            timer.submitted(&self.queue);
            timer.collect(&self.device, &mut self.gpu_times);
        }
        if let Some(Some(timer)) = Self::pass_timer(
            &mut self.pack_post,
            &mut self.native,
        ) {
            timer.submitted(&self.queue);
        }
        if let Some(timer) = &mut self.own_timing {
            timer.submitted(&self.queue);
        }
        let failed = checks.and_then(GpuChecks::pop);
        if let Some((request, buffer)) = readback {
            if let Some(e) = failed {
                log::warn!(
                    "Horizon renderer: a {}x{} screenshot failed ({e}); trying half the size",
                    self.config.width, self.config.height
                );
                self.screenshot_halvings += 1;
                self.screenshot = Some(request);
            } else {
                self.screenshot_halvings = 0;
                if let Some(hdr_buffer) = hdr_readback {
                    let hdr_path = hdr_screenshot_path(&request.path);
                    match self.write_hdr_screenshot(&hdr_path, &hdr_buffer) {
                        Ok(()) => {
                            log::info!("Saved HDR screenshot to {}", hdr_path.display())
                        }
                        Err(e) => {
                            log::warn!(
                                "Horizon renderer: HDR screenshot {}: {e}", hdr_path
                                .display()
                            )
                        }
                    }
                }
                self.screenshot_result = Some(
                    self.write_screenshot(&request, &buffer).map_err(|e| e.to_string()),
                );
            }
        }
        let present = Instant::now();
        if let Some(surface_frame) = surface_frame {
            if self.config.present_mode == wgpu::PresentMode::Fifo {
                self.window.pre_present_notify();
            }
            if first_frame {
                startup_step(format_args!("presenting the first frame"));
            }
            self.queue.present(surface_frame);
            if self.hdr.is_some() && let Some(marker) = self.hdr_marker.take() {
                let _ = std::fs::remove_file(marker);
                log::info!("Horizon renderer: HDR output presented its first frame");
            }
            if reconfigure {
                self.configure_surface();
            }
        } else {
            self.in_flight.push_back(submission);
            if !self.paced_elsewhere {
                self.wait_in_flight();
            }
        }
        self.last_wait += present.elapsed();
        self.last_encode = started.elapsed().saturating_sub(self.last_wait);
        let _ = self.started;
        self.visible = visible;
        self.visible_lods = visible_lods;
        self.shadow_visible = shadow_visible;
        Ok(true)
    }
}
/// Out-of-memory and validation error scopes, popped together: the first error either caught.
struct GpuChecks {
    memory: wgpu::ErrorScopeGuard,
    validation: wgpu::ErrorScopeGuard,
}
impl GpuChecks {
    fn push(device: &wgpu::Device) -> Self {
        let memory = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
        Self { memory, validation }
    }
    fn pop(self) -> Option<wgpu::Error> {
        let validation = pollster::block_on(self.validation.pop());
        let memory = pollster::block_on(self.memory.pop());
        memory.or(validation)
    }
}
/// How many times the window's size a scaled screenshot is: the Resolution Scale
/// `world_scale` when above 1, times `quality`, as far as a side fits in
/// `max_side` pixels and the readback in `max_buffer` bytes.
fn scaled_screenshot_factor(
    [width,
    height,
    ]: [u32; 2],
    world_scale: f32,
    quality: u32,
    max_side: u32,
    max_buffer: u64,
) -> f32 {
    let wanted = world_scale.max(1.0) * quality.max(1) as f32;
    let (w, h) = (f64::from(width.max(1)), f64::from(height.max(1)));
    let side = f64::from(max_side) / w.max(h);
    let (a, b) = (4.0 * w * h, 256.0 * h);
    let buffer = ((b * b + 4.0 * a * max_buffer as f64).sqrt() - b) / (2.0 * a);
    wanted.min(side.min(buffer) as f32)
}
/// Bytes per row of a `width`-pixel frame read back at 4 bytes a pixel.
fn padded_row(width: u32) -> u32 {
    (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}
/// Encodes the copy of `texture`'s `size` pixels into a mappable buffer.
pub(crate) fn copy_frame(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    [width,
    height,
    ]: [u32; 2],
) -> wgpu::Buffer {
    let buffer = device
        .create_buffer(
            &wgpu::BufferDescriptor {
                label: Some("Horizon screenshot"),
                size: u64::from(padded_row(width)) * u64::from(height),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            },
        );
    encoder
        .copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_row(width)),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
    buffer
}
impl Renderer {
    /// No swapchain paces offscreen frames: keep two on the GPU at most.
    pub fn wait_in_flight(&mut self) {
        while self.in_flight.len() > 2 {
            let index = self.in_flight.pop_front();
            let _ = self
                .device
                .poll(wgpu::PollType::Wait {
                    submission_index: index,
                    timeout: Some(std::time::Duration::from_secs(5)),
                });
        }
    }
    /// Take a screenshot request: queue the frame's copy, or report why the
    /// frame cannot be read back.
    fn take_readback(
        &mut self,
        request: ScreenshotRequest,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
    ) -> Option<(ScreenshotRequest, wgpu::Buffer)> {
        if self.config.format.block_copy_size(None) == Some(4) {
            let size = [self.config.width, self.config.height];
            Some((request, copy_frame(&self.device, encoder, texture, size)))
        } else {
            self.screenshot_result = Some(
                Err(
                    format!(
                        "screenshots need a 32-bit surface format, not {:?}", self.config
                        .format
                    ),
                ),
            );
            None
        }
    }
    /// The pixels `copy_frame` read back into `buffer`, 4 bytes each, row after row.
    fn read_frame(&self, buffer: &wgpu::Buffer) -> Result<Vec<[u8; 4]>> {
        let (sender, receiver) = std::sync::mpsc::channel();
        buffer
            .map_async(
                wgpu::MapMode::Read,
                ..,
                move |r| {
                    let _ = sender.send(r);
                },
            );
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        receiver.recv().map_err(|e| e.to_string())?.map_err(|e| e.to_string())?;
        let (width, height, row) = (
            self.config.width as usize,
            self.config.height as usize,
            padded_row(self.config.width) as usize,
        );
        let mut pixels = Vec::with_capacity(width * height);
        {
            let data = buffer.get_mapped_range(..).map_err(|e| e.to_string())?;
            for y in 0..height {
                pixels
                    .extend_from_slice(
                        data[y * row..y * row + width * 4].as_chunks::<4>().0,
                    );
            }
        }
        buffer.unmap();
        Ok(pixels)
    }
    fn write_screenshot(
        &self,
        request: &ScreenshotRequest,
        buffer: &wgpu::Buffer,
    ) -> Result<[u32; 2]> {
        let bgra = matches!(
            self.config.format.remove_srgb_suffix(), wgpu::TextureFormat::Bgra8Unorm
        );
        let mut pixels = Vec::with_capacity(
            (self.config.width * self.config.height * 4) as usize,
        );
        for px in self.read_frame(buffer)? {
            let (r, b) = if bgra { (px[2], px[0]) } else { (px[0], px[2]) };
            pixels.extend_from_slice(&[r, px[1], b, 255]);
        }
        let (width, height, pixels) = match request.size {
            Some(size) => {
                (
                    size[0],
                    size[1],
                    square_downscale(
                        &pixels,
                        self.config.width,
                        self.config.height,
                        size,
                    ),
                )
            }
            None => (self.config.width, self.config.height, pixels),
        };
        let mut encoder = png::Encoder::new(
            std::io::BufWriter::new(std::fs::File::create(&request.path)?),
            width,
            height,
        );
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
        Ok([width, height])
    }
    /// The HDR10 copy (`Hdr::capture`) as a 16-bit PNG tagged BT.2020 with PQ (cICP, PNG's
    /// third edition), with the peak and paper white as its content light levels (cLLI).
    fn write_hdr_screenshot(
        &self,
        path: &std::path::Path,
        buffer: &wgpu::Buffer,
    ) -> Result<()> {
        let Some(hdr) = &self.hdr else {
            return Ok(());
        };
        let pixels = hdr10_to_rgb16(&self.read_frame(buffer)?);
        let mut encoder = png::Encoder::new(
            std::io::BufWriter::new(std::fs::File::create(path)?),
            self.config.width,
            self.config.height,
        );
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header()?;
        writer.write_chunk(png::chunk::cICP, &[9, 16, 0, 1])?;
        let nits = |n: f32| ((n * 10_000.0) as u32).to_be_bytes();
        let peak = hdr.peak.max(hdr.paper_white);
        writer
            .write_chunk(
                png::chunk::cLLI,
                &[nits(peak), nits(hdr.paper_white.min(peak))].concat(),
            )?;
        writer.write_image_data(&pixels)?;
        Ok(())
    }
}
/// `screenshots/2026-10-28_12.00.00.png` -> `screenshots/2026-10-28_12.00.00-hdr.png`.
fn hdr_screenshot_path(path: &std::path::Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!("{stem}-hdr.png"))
}
/// `Rgb10a2Unorm` pixels as 16-bit RGB, big-endian as PNG stores it: each 10-bit value
/// with its top bits repeated below, so 0 stays 0 and 1023 becomes 65535.
fn hdr10_to_rgb16(pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 6);
    for &px in pixels {
        let v = u32::from_le_bytes(px);
        for shift in [0, 10, 20] {
            let c = (v >> shift & 0x3ff) as u16;
            out.extend_from_slice(&(c << 6 | c >> 4).to_be_bytes());
        }
    }
    out
}
/// Centre-crop the frame to a square and average it down to `size`.
pub(crate) fn square_downscale(
    pixels: &[u8],
    width: u32,
    height: u32,
    size: [u32; 2],
) -> Vec<u8> {
    let (side, cx, cy) = if width > height {
        (height, (width - height) / 2, 0)
    } else {
        (width, 0, (height - width) / 2)
    };
    let [tw, th] = size;
    let mut out = vec![0u8; (tw * th * 4) as usize];
    for ty in 0..th {
        let y0 = cy + ty * side / th;
        let y1 = cy + (ty + 1) * side / th;
        for tx in 0..tw {
            let x0 = cx + tx * side / tw;
            let x1 = cx + (tx + 1) * side / tw;
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = ((y * width + x) * 4) as usize;
                    r += u32::from(pixels[p]);
                    g += u32::from(pixels[p + 1]);
                    b += u32::from(pixels[p + 2]);
                }
            }
            let count = (x1 - x0) * (y1 - y0);
            let o = ((ty * tw + tx) * 4) as usize;
            out[o..o + 4]
                .copy_from_slice(
                    &[(r / count) as u8, (g / count) as u8, (b / count) as u8, 255],
                );
        }
    }
    out
}
/// The union of two frusta (the camera's and its water mirror's), for `Resident::visible`.
#[derive(Clone, Copy, Debug)]
pub struct Frusta(pub Frustum, pub Option<Frustum>);
/// What `Resident::visible` culls with: a frustum or a union of them.
pub trait Cull {
    fn intersects(&self, min: Vec3, max: Vec3) -> bool;
    fn contains(&self, min: Vec3, max: Vec3) -> bool;
}
impl Cull for Frustum {
    fn intersects(&self, min: Vec3, max: Vec3) -> bool {
        Frustum::intersects(self, min, max)
    }
    fn contains(&self, min: Vec3, max: Vec3) -> bool {
        Frustum::contains(self, min, max)
    }
}
impl Cull for Frusta {
    fn intersects(&self, min: Vec3, max: Vec3) -> bool {
        self.0.intersects(min, max) || self.1.is_some_and(|f| f.intersects(min, max))
    }
    /// Entirely inside one of them is entirely inside the union.
    fn contains(&self, min: Vec3, max: Vec3) -> bool {
        self.0.contains(min, max) || self.1.is_some_and(|f| f.contains(min, max))
    }
}
/// The sections that can cast a shadow the camera sees (Iris's
/// `AdvancedShadowCullingFrustum`, after L. Spiro's tightly culled shadow casters): inside the
/// light's box, and on the inner side of the camera frustum's planes that face the light and of
/// the planes joining them to those that face away along the light.
pub struct ShadowCasters {
    light_box: Frustum,
    planes: Vec<Vec4>,
}
impl ShadowCasters {
    /// From the camera's frustum and the direction toward the light (camera-relative space).
    pub fn new(light_box: Frustum, camera: &Frustum, light: Vec3) -> Self {
        let planes = camera.planes;
        let back: Vec<bool> = planes
            .iter()
            .map(|p| p.truncate().dot(light) > 0.0)
            .collect();
        let mut out: Vec<Vec4> = planes
            .iter()
            .filter(|p| p.truncate().dot(light) >= 0.0)
            .copied()
            .collect();
        let neighbours = |i: usize| -> [usize; 4] {
            match i / 2 {
                0 => [2, 3, 4, 5],
                1 => [0, 1, 4, 5],
                _ => [0, 1, 2, 3],
            }
        };
        for (i, b) in planes.iter().enumerate() {
            if !back[i] {
                continue;
            }
            for j in neighbours(i) {
                if back[j] {
                    continue;
                }
                let f = planes[j];
                let (bn, fn_) = (b.truncate(), f.truncate());
                let intersection = bn.cross(fn_);
                let length = intersection.length_squared();
                if length < 1e-12 {
                    continue;
                }
                let normal = intersection.cross(light);
                let point = (intersection.cross(bn) * -f.w
                    + fn_.cross(intersection) * -b.w) / length;
                out.push(normal.extend(-normal.dot(point)));
            }
        }
        Self { light_box, planes: out }
    }
    fn plane_out(p: &Vec4, min: Vec3, max: Vec3) -> bool {
        let v = Vec3::new(
            if p.x >= 0.0 { max.x } else { min.x },
            if p.y >= 0.0 { max.y } else { min.y },
            if p.z >= 0.0 { max.z } else { min.z },
        );
        p.truncate().dot(v) + p.w < 0.0
    }
    fn plane_in(p: &Vec4, min: Vec3, max: Vec3) -> bool {
        let v = Vec3::new(
            if p.x >= 0.0 { min.x } else { max.x },
            if p.y >= 0.0 { min.y } else { max.y },
            if p.z >= 0.0 { min.z } else { max.z },
        );
        p.truncate().dot(v) + p.w >= 0.0
    }
}
impl Cull for ShadowCasters {
    fn intersects(&self, min: Vec3, max: Vec3) -> bool {
        self.light_box.intersects(min, max)
            && !self.planes.iter().any(|p| Self::plane_out(p, min, max))
    }
    fn contains(&self, min: Vec3, max: Vec3) -> bool {
        self.light_box.contains(min, max)
            && self.planes.iter().all(|p| Self::plane_in(p, min, max))
    }
}
/// Camera-relative clip planes (`Frustum`).
#[derive(Clone, Copy, Debug)]
pub struct Frustum {
    planes: [Vec4; 6],
}
impl Frustum {
    /// Whether the camera-relative box `min..max` is at least partly inside.
    pub fn intersects(&self, min: Vec3, max: Vec3) -> bool {
        !self
            .planes
            .iter()
            .any(|p| {
                let v = Vec3::new(
                    if p.x >= 0.0 { max.x } else { min.x },
                    if p.y >= 0.0 { max.y } else { min.y },
                    if p.z >= 0.0 { max.z } else { min.z },
                );
                p.truncate().dot(v) + p.w < 0.0
            })
    }
    /// Whether the camera-relative box `min..max` is entirely inside. Then
    /// `intersects` accepts every box within it: each plane's distance only
    /// grows from this box's nearest corner to the inner box's farthest, and
    /// rounding keeps that order.
    pub fn contains(&self, min: Vec3, max: Vec3) -> bool {
        self.planes
            .iter()
            .all(|p| {
                let v = Vec3::new(
                    if p.x >= 0.0 { min.x } else { max.x },
                    if p.y >= 0.0 { min.y } else { max.y },
                    if p.z >= 0.0 { min.z } else { max.z },
                );
                p.truncate().dot(v) + p.w >= 0.0
            })
    }
}
/// Vanilla's `Projection`: reversed depth (near maps to 1, far to 0, tests
/// are GREATER_THAN_OR_EQUAL), which keeps far faces a hair apart, like
/// fire_side's 0.01 pixel in front of its block, from z-fighting.
/// The section the camera is in.
fn camera_section(camera: DVec3, min_y: i32) -> SectionKey {
    (
        (camera.x.floor() as i32) >> 4,
        (camera.y.floor() as i32 - min_y) >> 4,
        (camera.z.floor() as i32) >> 4,
    )
}
fn world_projection(fov_degrees: f32, aspect: f32, far: f32) -> Mat4 {
    Mat4::perspective_rh(fov_degrees.to_radians(), aspect, far, 0.05)
}
/// `view_proj` mirrored about the horizontal plane at the camera-relative height `plane`:
/// with F the mirror (y flips and moves to 2 * plane), `view_proj * F` negates column 1
/// and moves column 3 by 2 * plane times column 1.
///
/// `mirror_inverse_view` is the inverse's other side: F * `inverse_view`.
fn mirror_view_projection(view_proj: Mat4, plane: f32) -> Mat4 {
    let mut m = view_proj.to_cols_array_2d();
    let col1 = m[1];
    m[1] = col1.map(|v| -v);
    m[3] = std::array::from_fn(|i| m[3][i] + 2.0 * plane * col1[i]);
    Mat4::from_cols_array_2d(&m)
}
/// The mirror's `inverse_view` (the sky's rays): what the view sees, mirrored about the
/// horizontal plane at the camera-relative height `plane`, so F * `inverse_view`.
fn mirror_inverse_view(inverse_view: [[f32; 4]; 4], plane: f32) -> [[f32; 4]; 4] {
    inverse_view.map(|[x, y, z, w]| [x, 2.0 * plane * w - y, z, w])
}
/// Where a perspective `view_proj` sees from, in its own (camera-relative)
/// space: the point whose clip x, y and w are all 0. `None` for a
/// projection without one (orthographic).
fn projection_center(view_proj: Mat4) -> Option<Vec3> {
    let m = view_proj.as_dmat4();
    let rows = [m.row(0), m.row(1), m.row(3)];
    let a = glam::DMat3::from_cols(
        DVec3::new(rows[0].x, rows[1].x, rows[2].x),
        DVec3::new(rows[0].y, rows[1].y, rows[2].y),
        DVec3::new(rows[0].z, rows[1].z, rows[2].z),
    );
    let det = a.determinant();
    if !det.is_normal() {
        return None;
    }
    let b = DVec3::new(rows[0].w, rows[1].w, rows[2].w);
    Some((a.inverse() * -b).as_vec3())
}
/// Calls `draw(first, quads)` for each run of a mesh's solid quads that can
/// face `eye` (`projection_center`), the mesh at the camera-relative
/// `origin`; all of them when there is no eye.
fn facing_runs(
    sides: &Sides,
    eye: Option<Vec3>,
    origin: [f32; 3],
    draw: impl FnMut(u32, u32),
) {
    facing_runs_from(sides, eye, None, origin, draw)
}
/// `facing_runs` for the eye and, with `low`, every eye straight below it down to that
/// camera-relative height (the water mirror's eye).
fn facing_runs_from(
    sides: &Sides,
    eye: Option<Vec3>,
    low: Option<f32>,
    origin: [f32; 3],
    mut draw: impl FnMut(u32, u32),
) {
    match eye {
        Some(eye) => {
            let eye = eye - Vec3::from(origin);
            let low = low.map_or(eye.y, |y| (y - origin[1]).min(eye.y));
            sides.visible_from(eye.to_array(), low, draw)
        }
        None if sides.quads() > 0 => draw(0, sides.quads()),
        None => {}
    }
}
fn frustum(m: Mat4) -> [Vec4; 6] {
    let r = |i| m.row(i);
    let planes = [r(3) + r(0), r(3) - r(0), r(3) + r(1), r(3) - r(1), r(2), r(3) - r(2)];
    planes.map(|p| p / p.truncate().length())
}
#[cfg(test)]
mod shadow_caster_tests {
    use super::*;
    /// The sun overhead, the camera looking north (-Z): what stands behind the camera casts
    /// its shadow behind it and is culled; what stands ahead is kept, as is all of the light's
    /// box in front.
    #[test]
    fn casters_behind_the_camera_are_culled() {
        let projection = Mat4::perspective_rh(
            70f32.to_radians(),
            16.0 / 9.0,
            0.05,
            512.0,
        );
        let view = Mat4::look_to_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let camera = Frustum {
            planes: frustum(projection * view),
        };
        let everything = Frustum { planes: [Vec4::W; 6] };
        let casters = ShadowCasters::new(everything, &camera, Vec3::Y);
        let section = |z: f32| (
            Vec3::new(-8.0, -16.0, z),
            Vec3::new(8.0, 0.0, z + 16.0),
        );
        let (min, max) = section(-64.0);
        assert!(casters.intersects(min, max), "ahead");
        let (min, max) = section(64.0);
        assert!(! casters.intersects(min, max), "behind");
        let (min, max) = (Vec3::new(-8.0, 100.0, -48.0), Vec3::new(8.0, 116.0, -32.0));
        assert!(casters.intersects(min, max), "above, ahead");
    }
}
#[cfg(test)]
mod tests {
    fn adapter(device_type: wgpu::DeviceType) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: "test adapter".into(),
            vendor: 0,
            device: 0,
            device_type,
            device_pci_bus_id: String::new(),
            driver: String::new(),
            driver_info: String::new(),
            backend: wgpu::Backend::Vulkan,
            subgroup_min_size: 0,
            subgroup_max_size: 0,
            transient_saves_memory: None,
            limit_bucket: None,
        }
    }
    #[test]
    fn software_occlusion_culling_is_opt_in() {
        let cpu = adapter(wgpu::DeviceType::Cpu);
        let discrete = adapter(wgpu::DeviceType::DiscreteGpu);
        assert!(! super::gpu_culling_requested(& cpu, None));
        assert!(super::gpu_culling_requested(& discrete, None));
        assert!(super::gpu_culling_requested(& cpu, Some("all")));
        assert!(! super::gpu_culling_requested(& discrete, Some("0")));
    }
    #[test]
    fn the_mirror_sees_each_point_where_its_reflection_is() {
        use glam::{Mat4, Vec3, Vec4};
        let view_proj = super::world_projection(70.0, 1.5, 512.0)
            * Mat4::look_to_rh(Vec3::ZERO, Vec3::new(0.3, -0.4, -1.0), Vec3::Y);
        let plane = -3.25;
        let mirror = super::mirror_view_projection(view_proj, plane);
        for p in [Vec3::new(1.0, 2.0, -9.0), Vec3::new(-4.0, -1.5, -20.0)] {
            let reflected = Vec3::new(p.x, 2.0 * plane - p.y, p.z);
            let a = mirror * Vec4::from((p, 1.0));
            let b = view_proj * Vec4::from((reflected, 1.0));
            assert!((a - b).abs().max_element() < 1e-4, "{a} {b}");
        }
    }
    #[test]
    fn the_mirrors_sky_rays_are_the_cameras_reflected() {
        use glam::{Mat4, Vec3, Vec4};
        let forward = Vec3::new(0.3, -0.64, -1.0).normalize();
        let view = Mat4::look_to_rh(Vec3::ZERO, forward, Vec3::Y);
        let mirrored = super::mirror_inverse_view(
            view.inverse().to_cols_array_2d(),
            -3.25,
        );
        let ray = Mat4::from_cols_array_2d(&mirrored) * Vec4::new(0.0, 0.0, -1.0, 0.0);
        let reflected = Vec3::new(forward.x, -forward.y, forward.z);
        assert!((ray.truncate() - reflected).length() < 1e-5, "{ray}");
        let eye = Mat4::from_cols_array_2d(&mirrored) * Vec4::W;
        assert!((eye.truncate() - Vec3::new(0.0, - 6.5, 0.0)).length() < 1e-5, "{eye}");
    }
    #[test]
    fn scaled_screenshots_follow_resolution_scale_and_quality_within_limits() {
        use super::scaled_screenshot_factor as factor;
        let big = u64::MAX / 2;
        assert_eq!(factor([1920, 1080], 1.0, 1, 16384, big), 1.0);
        assert_eq!(factor([1920, 1080], 0.5, 1, 16384, big), 1.0);
        assert_eq!(factor([1920, 1080], 2.0, 1, 16384, big), 2.0);
        assert_eq!(factor([1920, 1080], 1.5, 4, 16384, big), 6.0);
        assert_eq!(factor([1920, 1080], 0.5, 8, 16384, big), 8.0);
        let f = factor([3840, 2160], 1.0, 8, 16384, big);
        assert!((3840.0 * f) as u32 <= 16384 && (3840.0 * f) as u32 > 16300, "{f}");
        let max = 256 << 20;
        let f = factor([1920, 1080], 1.0, 8, 16384, max);
        let [w, h] = [1920, 1080].map(|s| (s as f32 * f) as u32);
        assert!(u64::from(super::padded_row(w)) * u64::from(h) <= max, "{f}");
        assert!(f > 3.7, "{f}");
    }
    #[test]
    fn drawable_size_skips_minimized_and_oversized_windows() {
        use super::drawable_size;
        assert!(drawable_size(1280, 720, 8192));
        assert!(drawable_size(1, 1, 8192));
        assert!(drawable_size(8192, 8192, 8192));
        assert!(! drawable_size(0, 720, 8192));
        assert!(! drawable_size(1280, 0, 8192));
        assert!(! drawable_size(0, 0, 8192));
        assert!(! drawable_size(8193, 720, 8192));
        assert!(! drawable_size(1280, 8193, 8192));
        assert!(! drawable_size(984, 65496, 32768));
        assert!(! drawable_size(984, u32::MAX, 32768));
    }
    #[test]
    fn os_luminances_become_auto_values() {
        use super::os_reported;
        use crate::graphics::Reported;
        let info = |max, white| wgpu::DisplayHdrInfo {
            luminance: Some(wgpu::DisplayLuminance {
                max_nits: max,
                sdr_white_nits: white,
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            os_reported(& info(Some(998.4), Some(240.0))), Some(Reported { paper_white :
            240, peak : 998 })
        );
        assert_eq!(
            os_reported(& info(Some(120.0), Some(1000.0))), Some(Reported { paper_white :
            480, peak : 480 })
        );
        assert_eq!(
            os_reported(& info(Some(380.0), Some(456.0))), Some(Reported { paper_white :
            456, peak : 456 })
        );
        assert_eq!(os_reported(& info(Some(1000.0), None)), None);
        assert_eq!(os_reported(& info(Some(f32::NAN), Some(80.0))), None);
        assert_eq!(os_reported(& wgpu::DisplayHdrInfo::default()), None);
    }
    #[test]
    fn surface_is_8_bit_and_not_srgb() {
        use super::surface_format;
        use wgpu::TextureFormat::{Bgra8Unorm, Bgra8UnormSrgb, Rgba8Unorm, Rgba16Float};
        assert_eq!(
            surface_format(& [Rgba16Float, Bgra8UnormSrgb, Bgra8Unorm], Bgra8UnormSrgb),
            Bgra8Unorm
        );
        assert_eq!(
            surface_format(& [Bgra8UnormSrgb, Rgba8Unorm], Bgra8UnormSrgb), Rgba8Unorm
        );
        assert_eq!(surface_format(& [Rgba16Float], Bgra8UnormSrgb), Rgba16Float);
    }
    /// A Wayland surface on a compositor with colour management, as wgpu lists it (Mesa 26.2
    /// ANV on an Intel HD 620 under weston 16): wide formats first. The pre-#1075 choice,
    /// the first non-sRGB format, took `Rgba16Float` and the window looked washed out, as if
    /// under a white overlay (#1007); XWayland lists no such format, which is why it looked fine.
    #[test]
    fn a_colour_managed_wayland_surface_still_gets_8_bit() {
        use super::surface_format;
        use wgpu::TextureFormat::*;
        let wayland = [
            Rgba16Float,
            Rgba16Unorm,
            Rgb10a2Unorm,
            Bgra8UnormSrgb,
            Bgra8Unorm,
            Rgba8UnormSrgb,
            Rgba8Unorm,
        ];
        assert_eq!(surface_format(& wayland, Bgra8UnormSrgb), Bgra8Unorm);
        let without_bgra = [
            Rgba16Float,
            Rgba16Unorm,
            Rgb10a2Unorm,
            Rgba8UnormSrgb,
            Rgba8Unorm,
        ];
        assert_eq!(surface_format(& without_bgra, Rgba8UnormSrgb), Rgba8Unorm);
    }
    #[test]
    fn special_material_batches_preserve_quad_order_and_offsets() {
        let quad = |layer, id| {
            [super::Vertex {
                pos: [0.0; 3],
                uv: [0.0; 2],
                layer,
                color: 0xffff_ffff,
                light: id,
                normal: [0; 4],
                glint_uv: [0.0, 0.0],
            }; 4]
        };
        let entities: Vec<_> = [
            (0, 0),
            (14, 9),
            (4, 1),
            (11, 2),
            (15, 10),
            (7, 3),
            (35, 11),
            (4, 4),
            (12, 7),
        ]
            .into_iter()
            .flat_map(|(layer, id)| quad(layer, id))
            .collect();
        let mut batch = super::EntityBatch::default();
        let counts = batch
            .update(&entities, &quad(3, 5), &quad(0, 6), &quad(0, 8), false);
        let vertices = &batch.combined;
        assert_eq!(counts, [4, 1, 1, 1, 0, 0, 1, 1, 0, 0]);
        assert_eq!(
            vertices.as_chunks::< 4 > ().0.iter().map(| q | q[0].light).collect::< Vec <
            _ >> (), [0, 1, 3, 4, 11, 2, 7, 9, 10, 5, 6, 8]
        );
    }
    #[test]
    fn software_adapters_are_last_resort() {
        use super::is_software;
        assert!(is_software(wgpu::DeviceType::Cpu));
        assert!(! is_software(wgpu::DeviceType::DiscreteGpu));
        assert!(! is_software(wgpu::DeviceType::IntegratedGpu));
        assert!(! is_software(wgpu::DeviceType::VirtualGpu));
    }
    #[test]
    fn auto_tries_vulkan_then_directx_12_then_opengl() {
        use super::{GraphicsApi, backend_order};
        use wgpu::Backends;
        let order = |api, os| backend_order(api, os, false);
        assert_eq!(
            order(GraphicsApi::Auto, "windows"), [Backends::VULKAN, Backends::DX12,
            Backends::GL]
        );
        assert_eq!(order(GraphicsApi::Vulkan, "windows"), [Backends::VULKAN]);
        assert_eq!(order(GraphicsApi::Dx12, "windows"), [Backends::DX12]);
        assert_eq!(order(GraphicsApi::OpenGl, "windows"), [Backends::GL]);
        assert_eq!(order(GraphicsApi::Auto, "linux"), [Backends::VULKAN, Backends::GL]);
        assert_eq!(order(GraphicsApi::Dx12, "linux"), [Backends::VULKAN]);
        assert_eq!(order(GraphicsApi::OpenGl, "linux"), [Backends::GL]);
        for api in GraphicsApi::ALL {
            assert_eq!(backend_order(api, "windows", true), [Backends::default()]);
            assert_eq!(order(api, "macos"), [Backends::default()]);
            assert_eq!(order(api, "ios"), [Backends::default()]);
        }
    }
    /// The second try at a backend shows the adapters wgpu hides for reporting
    /// no Vulkan conformance version (Mesa's hasvk, which drives Ivy Bridge and
    /// Haswell, reports 0.0.0.0 and works).
    #[test]
    fn the_second_try_at_a_backend_shows_nonconformant_adapters() {
        let shown = |allow| {
            super::instance_descriptor(wgpu::Backends::VULKAN, None, allow)
                .flags
                .contains(wgpu::InstanceFlags::ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER)
        };
        assert!(shown(true));
        if std::env::var_os("WGPU_ALLOW_UNDERLYING_NONCOMPLIANT_ADAPTER").is_none() {
            assert!(! shown(false));
        }
    }
    /// Every WGSL shader file translates to HLSL as wgpu's DirectX 12 backend
    /// writes it for FXC (shader model 5.1), entry point by entry point.
    #[test]
    fn shaders_translate_to_hlsl_for_directx_12() {
        fn wgsl_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    wgsl_files(&path, out);
                } else if path.extension().is_some_and(|e| e == "wgsl") {
                    out.push(path);
                }
            }
        }
        let mut files = Vec::new();
        wgsl_files(
            std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")),
            &mut files,
        );
        assert!(files.len() >= 10, "{files:?}");
        let mut sources: Vec<(std::path::PathBuf, String)> = Vec::new();
        for path in files {
            let text = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if name == "oit.wgsl" {
                continue;
            } else if name == "oit_world.wgsl" {
                let base = include_str!("terrain.wgsl").to_owned()
                    + include_str!("oit.wgsl");
                sources.push((path, base + &text));
            } else if name == "oit_features.wgsl" {
                let base = super::entity_shader() + include_str!("oit.wgsl");
                sources.push((path, base + &text));
            } else if name == "oit_border.wgsl" {
                let base = include_str!("border.wgsl").to_owned()
                    + include_str!("oit.wgsl");
                sources.push((path, base + &text));
            } else if name == "oit_clouds.wgsl" {
                let base = super::entity_shader() + include_str!("oit.wgsl");
                sources.push((path, base + &text));
            } else {
                sources.push((path, text));
            }
        }
        for (path, text) in sources {
            let module = naga::front::wgsl::parse_str(&text)
                .or_else(|_| {
                    naga::front::wgsl::parse_str(
                        &(crate::overlay::wgsl_constants() + &text),
                    )
                })
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            let info = naga::valid::Validator::new(
                    naga::valid::ValidationFlags::all(),
                    naga::valid::Capabilities::all(),
                )
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
            for entry in &module.entry_points {
                let (module, info) = naga::back::pipeline_constants::process_overrides(
                        &module,
                        &info,
                        Some((entry.stage, &entry.name)),
                        &Default::default(),
                    )
                    .unwrap();
                let mut hlsl = String::new();
                naga::back::hlsl::Writer::new(
                        &mut hlsl,
                        &naga::back::hlsl::Options::default(),
                        &naga::back::hlsl::PipelineOptions {
                            entry_point: Some((entry.stage, entry.name.clone())),
                        },
                    )
                    .write(&module, &info, None)
                    .unwrap_or_else(|e| {
                        panic!("{} {}: {e}", path.display(), entry.name)
                    });
                assert!(! hlsl.is_empty());
            }
        }
    }
    #[test]
    fn gl_sprite_arrays_are_neither_2d_textures_nor_cube_maps() {
        for (count, gl) in [(1, 2), (2, 2), (5, 5), (6, 7), (12, 13), (2048, 2048)] {
            assert_eq!(super::array_layers(count, true), gl);
            assert_eq!(super::array_layers(count, false), count);
        }
    }
    #[test]
    fn entity_shader_validates_with_its_overlay_constants() {
        let module = naga::front::wgsl::parse_str(&super::entity_shader()).unwrap();
        naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap();
    }
    #[test]
    fn chunk_fade_is_vanillas_get_visibility() {
        use super::{chunk_visibility, fade_millis};
        assert_eq!(fade_millis(0.75), 750);
        assert_eq!(fade_millis(0.0), 0);
        assert_eq!(chunk_visibility(0, 750), 0.0_f32);
        assert_eq!(chunk_visibility(375, 750), 0.5);
        assert_eq!(chunk_visibility(750, 750), 1.0);
        assert_eq!(chunk_visibility(0, 0), 1.0, "Off: whole at once");
        assert_eq!(chunk_visibility(u64::MAX, 750), 1.0);
    }
    #[test]
    fn section_instance_carries_the_fade_in_the_step() {
        use super::section_instance;
        let step = 1.0 / crate::mesher::UV_STEPS;
        assert_eq!(section_instance([1.0, 2.0, 3.0], 0, 1.0), [1.0, 2.0, 3.0, step]);
        for visibility in [0.0_f32, 0.25, 0.5, 0.999] {
            let w = section_instance([0.0; 3], 0, visibility)[3];
            let bits = w.to_bits();
            assert_eq!(f32::from_bits(bits & 0xff80_0000), step);
            let read = 1.0 - (bits & 0x7f_ffff) as f32 / 8_388_608.0;
            assert!((read - visibility).abs() < 1e-6, "{visibility}: {read}");
        }
        assert_eq!(section_instance([0.0; 3], 7, 0.5) [3], - (7.0 + step));
    }
    #[test]
    fn terrain_attributes_follow_the_terrain_vertex() {
        use super::TerrainVertex;
        use std::mem::offset_of;
        let offsets = super::TERRAIN_ATTRIBUTES
            .map(|a| (a.shader_location, a.offset as usize));
        assert_eq!(
            offsets, [(0, offset_of!(TerrainVertex, pos)), (1, offset_of!(TerrainVertex,
            uv)), (2, offset_of!(TerrainVertex, layer)), (4, offset_of!(TerrainVertex,
            light)), (3, offset_of!(TerrainVertex, color)),]
        );
        assert_eq!(std::mem::size_of::< TerrainVertex > (), 24);
    }
    #[test]
    fn cracks_multiply_instead_of_covering_the_block() {
        let blend = super::CRUMBLING_BLEND;
        assert_eq!(blend.color.src_factor, wgpu::BlendFactor::Dst);
        assert_eq!(blend.color.dst_factor, wgpu::BlendFactor::Src);
        assert_eq!(blend.alpha.src_factor, wgpu::BlendFactor::One);
        assert_eq!(blend.alpha.dst_factor, wgpu::BlendFactor::Zero);
    }
    #[test]
    fn hdr_screenshots_keep_every_10_bit_step() {
        let px = |r: u32, g: u32, b: u32| {
            (r | g << 10 | b << 20 | 3 << 30).to_le_bytes()
        };
        let out = super::hdr10_to_rgb16(&[px(0, 1023, 512)]);
        assert_eq!(out, [0, 0, 0xff, 0xff, 0x80, 0x20]);
        assert_eq!(
            super::hdr_screenshot_path(std::path::Path::new("screenshots/2026-10-28_12.00.00.png")),
            std::path::Path::new("screenshots/2026-10-28_12.00.00-hdr.png")
        );
    }
    #[test]
    fn texture_filtering_samplers() {
        use super::{sampler_anisotropy, sprite_sampler_descriptor};
        for aniso in [1, 8] {
            let d = sprite_sampler_descriptor(aniso);
            assert_eq!(d.mag_filter, wgpu::FilterMode::Linear);
            assert_eq!(d.min_filter, wgpu::FilterMode::Linear);
            assert_eq!(d.mipmap_filter, wgpu::MipmapFilterMode::Linear);
            assert_eq!(d.address_mode_v, wgpu::AddressMode::ClampToEdge);
            assert_eq!(d.anisotropy_clamp, aniso);
        }
        assert_eq!(
            [1, 2, 3].map(sampler_anisotropy), [2, 4, 8],
            "Options.maxAnisotropyValue is 1 << bit"
        );
    }
    #[test]
    fn distant_tiles_repeat_their_sprite_under_the_clamped_sampler() {
        let source = include_str!("terrain.wgsl");
        let body = source.split("fn tile_uv(").nth(1).unwrap();
        let body = body.split("return ").nth(1).unwrap();
        let expr = &body[..body.find(';').unwrap()];
        let tile_uv = |u: f32, v: f32| -> [f32; 2] {
            let uv = format!("vec2<f32>({u:?}, {v:?})");
            let wgsl = format!("const UV: vec2<f32> = {};", expr.replace("uv", & uv));
            let module = naga::front::wgsl::parse_str(&wgsl).unwrap();
            let (_, constant) = module.constants.iter().next().unwrap();
            let naga::Expression::Compose { components, .. } = &module
                .global_expressions[constant.init] else {
                panic!("{wgsl}");
            };
            components
                .iter()
                .map(|&c| match module.global_expressions[c] {
                    naga::Expression::Literal(naga::Literal::F32(x)) => x,
                    ref e => panic!("{e:?}"),
                })
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        };
        for (u, v) in [(0.0, 1.0), (0.25, 0.75), (1.0, 0.0)] {
            assert_eq!(tile_uv(u, v), [u, v]);
        }
        assert_eq!(tile_uv(1.25, 2.0), [0.25, 1.0]);
        assert_eq!(tile_uv(1023.5, 3.75), [0.5, 0.75]);
    }
    #[test]
    fn shader_globals_match_the_rust_layout() {
        let fields = |source: &str| -> Vec<String> {
            let body = source.split("struct Globals {").nth(1).unwrap();
            body[..body.find('}').unwrap()]
                .lines()
                .filter_map(|l| {
                    l.trim().split_once(':').map(|(name, _)| name.to_string())
                })
                .filter(|name| !name.starts_with("//"))
                .collect()
        };
        let terrain = fields(include_str!("terrain.wgsl"));
        assert_eq!(terrain, fields(include_str!("entity.wgsl")));
        let rust = fields(include_str!("gfx.rs"));
        assert_eq!(terrain, rust);
    }
    #[test]
    fn selection_outline_uses_vanilla_pixel_width() {
        for width in [640, 1280, 1920] {
            assert_eq!(super::outline_width(width), 2.5);
        }
        assert_eq!(super::outline_width(2560), 2560.0 / 1920.0 * 2.5);
        assert_eq!(super::outline_width(3840), 5.0);
    }
    #[test]
    fn the_projection_center_follows_the_view_bob() {
        use glam::{Mat4, Vec3};
        let projection = super::world_projection(70.0, 16.0 / 9.0, 512.0);
        let view = crate::camera::view_matrix(30.0, 20.0);
        let eye = super::projection_center(projection * view).unwrap();
        assert!(eye.length() < 1e-5, "{eye}");
        let bob = Mat4::from_rotation_z(0.02)
            * Mat4::from_translation(Vec3::new(0.03, -0.08, 0.0));
        let expected = (bob * view).inverse().transform_point3(Vec3::ZERO);
        let eye = super::projection_center(projection * bob * view).unwrap();
        assert!(eye.distance(expected) < 1e-5, "{eye} {expected}");
        assert!(expected.length() > 0.05);
        assert!(
            super::projection_center(Mat4::orthographic_rh(- 1.0, 1.0, - 1.0, 1.0, 0.0,
            1.0)).is_none()
        );
    }
    #[test]
    fn indirect_draws_are_validated_only_in_debug_builds_and_on_directx_12() {
        let validated = |backends| {
            super::instance_descriptor(backends, None, false)
                .flags
                .contains(wgpu::InstanceFlags::VALIDATION_INDIRECT_CALL)
        };
        if std::env::var_os("WGPU_VALIDATION_INDIRECT_CALL").is_none()
            && std::env::var_os("WGPU_BACKEND").is_none()
        {
            assert_eq!(validated(wgpu::Backends::default()), cfg!(debug_assertions));
            assert_eq!(validated(wgpu::Backends::VULKAN), cfg!(debug_assertions));
            assert_eq!(
                validated(wgpu::Backends::DX12), cfg!(debug_assertions) || cfg!(windows)
            );
        }
    }
    #[test]
    fn far_faces_a_hair_apart_keep_their_depth_order() {
        let m = super::world_projection(70.0, 16.0 / 9.0, 768.0);
        let depth = |distance: f32| {
            let clip = m * glam::Vec4::new(0.0, 0.0, -distance, 1.0);
            clip.z / clip.w
        };
        let (block, fire) = (depth(150.0), depth(150.0 - 0.01 / 16.0));
        assert!(fire > block, "{fire} {block}");
        assert!((0.0..= 1.0).contains(& block));
        assert!((depth(0.05) - 1.0).abs() < 1e-6);
    }
    #[test]
    fn selection_outline_has_vanilla_perspective_layering() {
        assert_eq!(super::outline_params(1280, 720), [1280.0, 720.0, 2.5, 0.99975586]);
        assert_eq!(super::outline_params(3840, 0), [3840.0, 1.0, 5.0, 0.99975586]);
    }
    #[test]
    fn selection_outline_preserves_shape_edges_without_inflation() {
        let edges = [[2.0, 97.5, 3.0, 3.0, 97.5, 3.0]];
        assert_eq!(
            super::outline_vertices(& edges, glam::DVec3::new(0.5, 98.62, 0.5)),
            vec![[1.5, (97.5 - 98.62) as f32, 2.5, 2.5, (97.5 - 98.62) as f32, 2.5]]
        );
        assert!(super::outline_vertices(& [], glam::DVec3::ZERO).is_empty());
    }
}
#[cfg(test)]
mod sprite_upload_tests {
    use super::*;
    #[test]
    fn real_rail_mips_do_not_change_with_larger_array_layers() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../.local/horizon-client")
            .join(horizon_core::VANILLA_VERSION);
        if !root.join("assets/minecraft/textures/block/rail.png").exists() {
            return;
        }
        let mut sprites = crate::sprites::Sprites::default();
        let layers: Vec<_> = [
            "rail",
            "powered_rail",
            "powered_rail_on",
            "detector_rail",
            "activator_rail",
        ]
            .map(|name| {
                sprites.insert(&root, &format!("minecraft:block/{name}")).unwrap()
            })
            .into();
        sprites.finish();
        assert_eq!(sprites.size, 16);
        let native: Vec<_> = layers
            .iter()
            .map(|&layer| {
                let start = layer as usize * 16 * 16 * 4;
                mip_chain(
                        &sprites.pixels[start..start + 16 * 16 * 4],
                        16,
                        &sprites.mips,
                        layer,
                        1,
                    )
                    .0
            })
            .collect();
        sprites.insert(&root, "minecraft:block/oak_sign").unwrap();
        sprites.finish();
        assert_eq!(sprites.size, 32);
        for (&layer, expected) in layers.iter().zip(native) {
            let start = layer as usize * 32 * 32 * 4;
            let (actual, _) = mip_chain(
                &sprites.pixels[start..start + 32 * 32 * 4],
                32,
                &sprites.mips,
                layer,
                1,
            );
            assert_eq!(& actual[32 * 32 * 4..], expected, "rail layer {layer}");
        }
    }
    #[test]
    fn prepared_texture_uploads_preserve_layer_order_and_settings() {
        let size = 4;
        let layers = 5;
        let pixels: Vec<u8> = (0..size * size * layers)
            .flat_map(|i| [i as u8, (i * 3) as u8, 99, if i % 3 == 0 { 0 } else { 255 }])
            .collect();
        let settings: Vec<_> = (0..layers)
            .map(|i| crate::mipmap::Settings {
                strategy: if i % 2 == 0 {
                    crate::mipmap::Strategy::Mean
                } else {
                    crate::mipmap::Strategy::StrictCutout
                },
                ..Default::default()
            })
            .collect();
        let border = [20, 30, 40, 128].repeat(16);
        let expected = mip_chain(&pixels, size, &settings, 0, layers);
        for split in [1, 2, 5, 8] {
            let prepared = PreparedTextures::with_split(
                &pixels,
                size,
                layers,
                &settings,
                (&border, size),
                split,
            );
            assert_eq!(prepared.sprites.len(), layers.div_ceil(split) as usize);
            let actual: Vec<_> = prepared
                .sprites
                .iter()
                .flat_map(|(bytes, levels)| {
                    assert_eq!(* levels, expected.1);
                    bytes.iter().copied()
                })
                .collect();
            assert_eq!(actual, expected.0);
            assert_eq!(prepared.forcefield, mip_chain(& border, size, & [], 0, 1));
            for to in [1, 2, 3, 5, 8] {
                let direct = PreparedTextures::with_split(
                    &pixels,
                    size,
                    layers,
                    &settings,
                    (&border, size),
                    to,
                );
                let resplit = PreparedTextures::with_split(
                        &pixels,
                        size,
                        layers,
                        &settings,
                        (&border, size),
                        split,
                    )
                    .resplit(layers, to);
                assert_eq!(resplit.split, to);
                assert_eq!(resplit.sprites, direct.sprites, "{split} -> {to}");
            }
        }
    }
    #[test]
    fn sprite_split_follows_the_adapters_layer_limit() {
        assert_eq!(layer_split(512, false, None, 1291), Ok(512));
        assert_eq!(layer_split(512, true, None, 1291), Ok(512));
        assert_eq!(layer_split(2048, false, None, 1291), Ok(SPRITE_SPLIT));
        assert_eq!(layer_split(8192, false, None, 1291), Ok(SPRITE_SPLIT));
        assert_eq!(layer_split(2048, false, Some(512), 1291), Ok(512));
        assert_eq!(layer_split(256, false, Some(512), 1291), Ok(256));
        assert_eq!(layer_split(600, true, None, 1291), Ok(599));
        assert_eq!(layer_split(600, false, None, 1291), Ok(600));
        assert_eq!(array_layers(599, true), 599);
        assert_eq!(layer_split(256, false, None, 256 * SPRITE_ARRAYS), Ok(256));
        let err = layer_split(128, false, None, 1291).unwrap_err();
        assert!(err.contains("128 texture layers per array"), "{err}");
        assert!(layer_split(512, false, None, 512 * SPRITE_ARRAYS + 1).is_err());
    }
    #[test]
    fn mip_chain_allocates_exactly_its_size() {
        for size in [16, 64] {
            let animation = crate::sprites::test_animation(size, 0);
            let (chain, _) = mip_chain(animation.pixels(0), size, &[], 0, 1);
            assert_eq!(chain.capacity(), chain.len());
        }
    }
    #[test]
    fn collect_animated_layers_masks_opaque_layer() {
        use crate::mesher::{self, SectionMesh, TerrainVertex};
        let opaque_vertex = TerrainVertex::new(
            [0.0, 0.0, 0.0],
            [0.0, 0.0],
            7 | mesher::OPAQUE_LAYER,
            0,
            0,
        );
        let translucent_vertex = TerrainVertex::new(
            [0.0, 0.0, 0.0],
            [0.0, 0.0],
            12,
            0,
            0,
        );
        let mut mesh = SectionMesh {
            solid: vec![opaque_vertex; 4],
            translucent: vec![translucent_vertex; 4],
            ..Default::default()
        };
        mesh.note_sprite_layer(7 | mesher::OPAQUE_LAYER);
        mesh.note_sprite_layer(12);
        mesh.finish_sprite_layers();
        let animated = super::collect_animated_layers(
            &mesh,
            |layer| layer == 7 || layer == 12,
        );
        assert_eq!(&* animated, & [7, 12]);
    }
}
/// What the system says about the window's display, kept up to date: on Wayland, the
/// compositor's preferred image description of the surface; elsewhere what wgpu reads
/// from the OS (on Windows, DXGI's luminances and the SDR white level).
#[derive(Default)]
struct DisplayWatch {
    #[cfg(target_os = "linux")]
    wayland: Option<horizon_hdr::wayland::Watch>,
    /// Without Wayland's event, what wgpu last read and when to read it again: the OS
    /// sends no event for a moved window or a changed SDR brightness slider.
    polled: Option<(Option<crate::graphics::Reported>, std::time::Instant)>,
}
/// How often [`DisplayWatch`] reads the OS's values again where no event says they changed.
const DISPLAY_POLL: std::time::Duration = std::time::Duration::from_secs(2);
impl DisplayWatch {
    /// Starts watching, with what the system reports now.
    fn new(
        window: &Window,
        surface: Option<&wgpu::Surface>,
        adapter: &wgpu::Adapter,
    ) -> (Self, Option<crate::graphics::Reported>) {
        #[cfg(target_os = "linux")]
        if let Some((wayland, now)) = horizon_hdr::wayland::Watch::new(window) {
            let watch = Self {
                wayland: Some(wayland),
                polled: None,
            };
            return (watch, now.map(reported));
        }
        let _ = window;
        let now = surface
            .and_then(|surface| os_reported(&surface.display_hdr_info(adapter)));
        log_os_reported(now);
        let watch = Self {
            #[cfg(target_os = "linux")]
            wayland: None,
            polled: Some((now, std::time::Instant::now() + DISPLAY_POLL)),
        };
        (watch, now)
    }
    /// What the system reports, if that changed since the last call.
    fn changed(
        &mut self,
        surface: Option<&wgpu::Surface>,
        adapter: &wgpu::Adapter,
    ) -> Option<Option<crate::graphics::Reported>> {
        #[cfg(target_os = "linux")]
        if let Some(wayland) = &mut self.wayland {
            return wayland.changed().map(|now| now.map(reported));
        }
        let (last, next) = self.polled.as_mut()?;
        let time = std::time::Instant::now();
        if time < *next {
            return None;
        }
        *next = time + DISPLAY_POLL;
        let now = surface
            .and_then(|surface| os_reported(&surface.display_hdr_info(adapter)));
        (now != *last)
            .then(|| {
                log_os_reported(now);
                *last = now;
                now
            })
    }
}
/// The log of what the system reports about the display: one line per change. The
/// renderer is made anew a few times while the game starts and each asks again, and a
/// slider dragged in the desktop's settings changes the values many times a second, so
/// a change within [`DISPLAY_LOG_QUIET`] of the last line waits until the values have
/// held that long, and only the one they settled on is logged.
struct DisplayLog {
    last: String,
    at: Option<std::time::Instant>,
    pending: Option<(String, std::time::Instant)>,
}
static DISPLAY_LOG: std::sync::Mutex<DisplayLog> = std::sync::Mutex::new(DisplayLog {
    last: String::new(),
    at: None,
    pending: None,
});
const DISPLAY_LOG_QUIET: std::time::Duration = std::time::Duration::from_secs(1);
fn log_display(line: String) {
    let now = std::time::Instant::now();
    let mut log = DISPLAY_LOG.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if line == log.last {
        log.pending = None;
    } else if log.at.is_none_or(|at| now - at >= DISPLAY_LOG_QUIET) {
        log::info!("{line}");
        (log.last, log.at, log.pending) = (line, Some(now), None);
    } else {
        log.pending = Some((line, now));
    }
}
/// Logs a change [`log_display`] held back, once the values have held for
/// [`DISPLAY_LOG_QUIET`].
fn flush_display_log() {
    let now = std::time::Instant::now();
    let mut log = DISPLAY_LOG.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, since)) = &log.pending && now - *since >= DISPLAY_LOG_QUIET
        && let Some((line, _)) = log.pending.take()
    {
        log::info!("{line}");
        (log.last, log.at) = (line, Some(now));
    }
}
fn log_os_reported(reported: Option<crate::graphics::Reported>) {
    log_display(
        match reported {
            Some(r) => {
                format!(
                    "Horizon renderer: the system reports SDR white at {} nits and a peak of {} nits",
                    r.paper_white, r.peak
                )
            }
            None => {
                "Horizon renderer: the system doesn't report the display's luminance"
                    .into()
            }
        },
    );
}
/// What the OS reports in absolute nits (Windows: DXGI's `MaxLuminance` and the SDR
/// white level the brightness slider sets), which is HDR output's scale there: SDR
/// white is Paper White, the display's peak is Peak Brightness. Both are kept within
/// the settings' ranges. The OS's figures often come from the display's EDID and may
/// run optimistic; the player's own value always wins.
fn os_reported(info: &wgpu::DisplayHdrInfo) -> Option<crate::graphics::Reported> {
    let luminance = info.luminance?;
    let usable = |n: f32| n.is_finite() && n > 0.0;
    let peak = luminance.max_nits.filter(|&n| usable(n))?;
    let white = luminance.sdr_white_nits.filter(|&n| usable(n))?;
    let paper_white = (white.round() as u32).clamp(80, 480);
    Some(crate::graphics::Reported {
        paper_white,
        peak: (peak.round() as u32).clamp(200, 10_000).max(paper_white),
    })
}
/// What a compositor's luminances mean in HDR output's scale.
///
/// KWin maps content's reference white (203 nits in PQ, BT.2408) onto its own, so the
/// desktop's white is 203 there and the peak is the target's maximum over that ratio.
/// Checked on KWin. Hyprland (0.57) reports the standard 203, and shows HDR windows below
/// the SDR white of its desktop (which it doesn't report), so Auto can't match its desktop
/// there. Other compositors are unchecked. The peak is kept within the settings' lowest and
/// PQ's top, so the metadata never ends below the black level.
#[cfg(target_os = "linux")]
fn reported(l: horizon_hdr::wayland::Luminances) -> crate::graphics::Reported {
    let peak = (l.target_max * 203.0 / l.reference.max(1.0)).round() as u32;
    log_display(
        format!(
            "Horizon renderer: the compositor shows this window with reference white {} nits, \
         {}..{} nits: peak {peak} nits in HDR output's scale",
            l.reference, l.target_min, l.target_max,
        ),
    );
    crate::graphics::Reported {
        paper_white: 203,
        peak: peak.clamp(200, 10_000),
    }
}
pub mod astral_furnish {
    use super::astral_layout::{Face, Material, Material::*, Prop, Room, RoomKind, Shape};
    use glam::DVec3;
    const DECK: f64 = -4.0;
    fn make(
        min: [f64; 3],
        max: [f64; 3],
        material: Material,
        shape: Shape,
        solid: bool,
    ) -> Prop {
        Prop {
            min: DVec3::from_array(min),
            max: DVec3::from_array(max),
            material,
            shape,
            solid,
            slide: DVec3::ZERO,
            door: DVec3::ZERO,
        }
    }
    fn solid(min: [f64; 3], max: [f64; 3], material: Material) -> Prop {
        make(min, max, material, Shape::Block, true)
    }
    fn decor(min: [f64; 3], max: [f64; 3], material: Material) -> Prop {
        make(min, max, material, Shape::Block, false)
    }
    fn barrier(min: [f64; 3], max: [f64; 3]) -> Prop {
        make(min, max, Metal, Shape::Hidden, true)
    }
    fn pillar(x: f64, z: f64, radius: f64, y: [f64; 2], material: Material) -> Prop {
        let min = [x - radius, y[0], z - radius];
        make(min, [x + radius, y[1], z + radius], material, Shape::Column, true)
    }
    fn glow(x: f64, z: f64, radius: f64, y: [f64; 2], material: Material) -> Prop {
        let min = [x - radius, y[0], z - radius];
        make(min, [x + radius, y[1], z + radius], material, Shape::Column, false)
    }
    /// A desk whose working top leans toward `face`.
    fn desk(min: [f64; 3], max: [f64; 3], face: Face, low: f64) -> Prop {
        make(min, max, Console, Shape::Slope { face, low }, true)
    }
    /// These props and their twins on the other side of the ship.
    fn twinned(props: Vec<Prop>) -> Vec<Prop> {
        let twins: Vec<Prop> = props.iter().map(|p| p.mirrored()).collect();
        props.into_iter().chain(twins).collect()
    }
    /// A chair facing +Z, its seat's middle at (x, z).
    fn chair(x: f64, z: f64) -> Vec<Prop> {
        vec![
            pillar(x, z, 0.3, [DECK, - 3.55], Metal), solid([x - 0.5, - 3.55, z - 0.5],
            [x + 0.5, - 3.25, z + 0.5], Seat), solid([x - 0.5, - 3.25, z - 0.65], [x +
            0.5, - 1.9, z - 0.45], Seat), decor([x - 0.28, - 1.9, z - 0.65], [x + 0.28, -
            1.5, z - 0.45], Seat), decor([x - 0.68, - 3.0, z - 0.5], [x - 0.5, - 2.88, z
            + 0.4], Rail), decor([x + 0.5, - 3.0, z - 0.5], [x + 0.68, - 2.88, z + 0.4],
            Rail),
        ]
    }
    fn bridge() -> Vec<Prop> {
        let mut props = chair(0.0, 50.0);
        props
            .extend([
                desk([-3.2, DECK, 51.2], [3.2, -2.7, 52.8], Face::Back, -3.3),
                decor([-3.2, -2.7, 52.5], [3.2, -2.1, 52.8], Screen),
                desk([3.2, DECK, 49.8], [5.4, -2.7, 52.2], Face::Back, -3.3),
                desk([-5.4, DECK, 49.8], [-3.2, -2.7, 52.2], Face::Back, -3.3),
                decor([-1.2, -3.22, 51.6], [1.2, -3.1, 52.0], Lamp),
                decor([-8.0, -2.6, 53.7], [8.0, -2.4, 54.0], Trim),
                decor([-8.0, 1.4, 53.7], [8.0, 1.6, 54.0], Trim),
                decor([-0.12, -2.5, 53.7], [0.12, 1.5, 54.0], Trim),
                pillar(0.0, 43.5, 1.7, [DECK, -3.0], Console),
                glow(0.0, 43.5, 1.75, [-3.0, -2.92], Screen),
                glow(0.0, 43.5, 1.45, [-2.92, -1.3], Holo),
                decor([-3.0, -2.1, 40.02], [3.0, 0.8, 40.12], Screen),
            ]);
        let mut side = vec![
            desk([7.2, DECK, 41.5], [8.9, - 2.7, 45.5], Face::Right, - 3.3), decor([8.8,
            - 2.6, 41.5], [8.95, - 0.3, 45.5], Screen), decor([5.0, 1.72, 41.0], [5.5,
            1.98, 53.0], Lamp), decor([3.1, - 2.6, 53.7], [3.34, 1.5, 54.0], Trim),
            decor([6.2, - 2.6, 53.7], [6.44, 1.5, 54.0], Trim), decor([8.6, - 2.0, 49.2],
            [8.95, 1.2, 49.5], Trim), decor([3.2, - 2.1, 40.02], [8.0, - 0.2, 40.12],
            Screen), decor([7.0, - 4.0, 40.02], [8.95, 2.0, 40.3], Metal), solid([8.3,
            DECK, 46.0], [9.0, - 3.2, 53.6], Metal), decor([8.3, - 3.2, 46.0], [8.36, -
            3.1, 53.6], Lamp),
        ];
        let seats = [chair(6.0, 43.5)];
        for mut seat in seats {
            for prop in &mut seat {
                if prop.material == Seat && prop.max.z - prop.min.z < 0.4 {
                    prop.min = DVec3::new(5.35, prop.min.y, 43.0);
                    prop.max = DVec3::new(5.55, prop.max.y, 44.0);
                }
            }
            side.extend(seat);
        }
        props.extend(twinned(side));
        props
    }
    fn corridors() -> Vec<Prop> {
        let mut props = Vec::new();
        for (from, to) in [(-7.5, 39.5), (-42.0, -30.5)] {
            props.push(decor([-0.08, DECK, from], [0.08, -3.97, to], Lamp));
            let sides = vec![
                decor([1.95, 1.05, from], [2.22, 1.32, to], Pipe), decor([1.95, 1.45,
                from], [2.22, 1.72, to], Pipe), decor([2.3, - 4.0, from], [2.5, - 3.72,
                to], Metal), decor([1.7, DECK, from], [1.75, - 3.97, to], Hazard),
            ];
            props.extend(twinned(sides));
            let ribs = ((from / 6.0).ceil() as i32)..=((to / 6.0).floor() as i32);
            for rib in ribs {
                let z = f64::from(rib) * 6.0;
                props.push(decor([-2.5, 1.68, z - 0.25], [2.5, 2.0, z + 0.25], Metal));
                props
                    .extend(
                        twinned(
                            vec![
                                decor([2.32, DECK, z - 0.25], [2.5, 2.0, z + 0.25], Metal),
                                decor([2.26, - 2.0, z - 0.1], [2.32, - 1.4, z + 0.1], Lamp),
                            ],
                        ),
                    );
            }
        }
        props.push(decor([3.0, -0.04 + DECK, -3.58], [14.0, DECK + 0.03, -3.42], Lamp));
        let along = [
            decor([3.0, 1.45, -4.9], [14.0, 1.72, -4.63], Pipe),
            decor([3.0, 1.05, -4.9], [14.0, 1.32, -4.63], Pipe),
            decor([3.0, 1.45, -2.37], [14.0, 1.72, -2.1], Pipe),
            decor([3.0, DECK, -5.0], [14.0, -3.72, -4.8], Metal),
            decor([3.0, DECK, -2.2], [14.0, -3.72, -2.0], Metal),
        ];
        props.extend(along);
        for x in [5.0, 8.5, 12.0] {
            props
                .extend([
                    decor([x - 0.25, DECK, -5.0], [x + 0.25, 2.0, -4.82], Metal),
                    decor([x - 0.25, DECK, -2.18], [x + 0.25, 2.0, -2.0], Metal),
                    decor([x - 0.25, 1.68, -5.0], [x + 0.25, 2.0, -2.0], Metal),
                    decor([x - 0.1, -2.0, -4.84], [x + 0.1, -1.4, -4.78], Lamp),
                ]);
        }
        for z in [15.0, 21.0, -3.0 + 3.0 * 3.0, -39.0, -33.0] {
            props
                .extend(
                    twinned(
                        vec![
                            decor([2.4, - 3.72, z], [2.5, 0.2, z + 2.0], Metal),
                            decor([2.36, - 1.2, z + 0.4], [2.4, 0.0, z + 1.6], Screen),
                        ],
                    ),
                );
        }
        props
    }
    fn quarters() -> Vec<Prop> {
        let mut props = vec![
            solid([3.6, DECK, 36.6], [8.0, - 3.1, 38.0], Metal), decor([4.4, - 3.1,
            37.5], [6.4, - 2.0, 37.6], Screen), glow(7.3, 37.3, 0.12, [- 3.1, - 2.5],
            Rail), glow(7.3, 37.3, 0.3, [- 2.5, - 2.3], Lamp), pillar(5.4, 35.7, 0.32,
            [DECK, - 3.5], Seat), decor([3.6, DECK, 27.0], [8.8, - 3.98, 35.5], Cloth),
            decor([5.0, 1.8, 26.0], [10.0, 1.98, 26.3], Lamp), decor([5.0, 1.8, 34.0],
            [10.0, 1.98, 34.3], Lamp),
        ];
        for i in 0..5 {
            let z = 24.1 + 1.0 * f64::from(i);
            props.push(solid([3.0, DECK, z], [3.7, 1.0, z + 0.9], Metal));
            props.push(decor([3.7, -1.4, z + 0.1], [3.72, -1.0, z + 0.3], Lamp));
        }
        for z in [25.0, 29.4, 33.8] {
            props
                .extend([
                    solid([9.4, DECK, z], [11.9, -3.5, z + 1.9], Metal),
                    solid([9.4, -3.5, z + 0.03], [11.87, -3.2, z + 1.87], Cloth),
                    decor([11.3, -3.2, z + 0.3], [11.85, -3.05, z + 1.6], Cloth),
                    solid([9.4, -2.1, z], [11.9, -1.8, z + 1.9], Metal),
                    decor([9.4, -1.8, z + 0.03], [11.87, -1.55, z + 1.87], Cloth),
                    solid([9.3, DECK, z], [9.42, -1.5, z + 0.1], Rail),
                    solid([9.3, DECK, z + 1.8], [9.42, -1.5, z + 1.9], Rail),
                    decor([9.42, -1.72, z + 0.1], [9.5, -1.58, z + 1.8], Rail),
                    decor([11.86, -3.0, z + 0.2], [11.9, -2.3, z + 1.7], Screen),
                ]);
        }
        props
    }
    fn mess() -> Vec<Prop> {
        let mut props = vec![
            solid([- 12.0, DECK, 36.4], [- 4.0, - 3.0, 38.0], Metal), decor([- 12.0, -
            3.0, 36.4], [- 4.0, - 2.92, 38.0], Rail), solid([- 11.6, - 2.92, 37.3], [-
            9.0, 0.4, 38.0], Metal), decor([- 11.3, - 1.6, 37.26], [- 9.3, - 0.1, 37.3],
            Screen), decor([- 8.6, - 2.9, 36.7], [- 7.4, - 2.86, 37.7], Lamp), decor([-
            6.8, 0.2, 37.2], [- 4.0, 1.9, 38.0], Metal), decor([- 6.6, - 0.2, 37.5], [-
            4.2, 0.2, 37.8], Lamp), decor([- 4.0, - 4.0, 24.0], [- 3.0, 2.0, 24.3],
            Metal), decor([- 10.0, 1.8, 28.8], [- 5.0, 1.98, 29.1], Lamp), decor([- 10.0,
            1.8, 32.8], [- 5.0, 1.98, 33.1], Lamp), decor([- 8.4, 1.0, 24.02], [- 4.6,
            0.6 + 1.0, 24.1], Screen),
        ];
        for z in [25.2, 33.0] {
            props
                .extend([
                    solid([-11.2, DECK, z + 1.05], [-5.4, -3.08, z + 2.05], Metal),
                    decor([-11.25, -3.08, z + 1.0], [-5.35, -3.0, z + 2.1], Rail),
                    solid([-11.0, DECK, z + 0.1], [-5.6, -3.5, z + 0.6], Seat),
                    solid([-11.0, DECK, z + 2.5], [-5.6, -3.5, z + 3.0], Seat),
                    decor([-8.5, -3.0, z + 1.4], [-8.2, -2.84, z + 1.7], Lamp),
                ]);
            for x in [-10.4, -9.0, -7.6, -6.2] {
                props
                    .extend([
                        decor(
                            [x - 0.25, -3.0, z + 1.12],
                            [x + 0.25, -2.97, z + 1.42],
                            Rail,
                        ),
                        decor(
                            [x - 0.25, -3.0, z + 1.73],
                            [x + 0.25, -2.97, z + 2.03],
                            Rail,
                        ),
                        glow(x + 0.36, z + 1.3, 0.06, [-3.0, -2.86], Cloth),
                        glow(x - 0.36, z + 1.85, 0.06, [-3.0, -2.86], Cloth),
                    ]);
            }
        }
        props
    }
    /// One side's gun bay: the guns' breeches overhead and the shells racked for them.
    fn gun_bay() -> Vec<Prop> {
        let mut props = vec![
            desk([5.5, DECK, 18.2], [12.5, - 2.7, 19.8], Face::Back, - 3.3), decor([5.5,
            - 2.7, 19.5], [12.5, - 1.0, 19.8], Screen), decor([3.1, - 2.2, 19.9], [5.0,
            0.6, 19.98], Screen), decor([15.9, - 2.2, 9.0], [15.98, 0.6, 13.0], Screen),
            decor([4.0, - 3.98, 8.5], [15.0, - 3.96, 8.65], Hazard), decor([4.0, - 3.98,
            13.35], [15.0, - 3.96, 13.5], Hazard),
        ];
        props.extend(chair(9.0, 16.6));
        for x in [6.0, 10.0, 14.0] {
            props
                .extend([
                    pillar(x, 5.5, 1.2, [DECK, -1.0], Metal),
                    glow(x, 5.5, 1.35, [-2.6, -2.3], Hazard),
                    glow(x, 5.5, 0.95, [-1.0, 0.4], Pipe),
                    decor([x - 0.4, 0.4, 5.1], [x + 0.4, 2.0, 5.9], Pipe),
                    decor([x - 0.6, 1.5, 2.1], [x + 0.6, 2.0, 15.8], Metal),
                    decor([x - 0.15, -1.5, 4.25], [x + 0.15, -1.2, 4.3], Lamp),
                ]);
            for row in 0..3 {
                let y = -3.7 + 1.2 * f64::from(row);
                props
                    .push(
                        solid(
                            [x - 1.45, y - 0.3, 14.2],
                            [x + 1.45, y - 0.2, 15.6],
                            Metal,
                        ),
                    );
                for shell in 0..4 {
                    let along = x - 1.05 + 0.7 * f64::from(shell);
                    props.push(glow(along, 14.9, 0.3, [y - 0.2, y + 0.65], Crate));
                }
            }
            props.push(solid([x - 1.5, DECK, 14.15], [x - 1.42, 0.0, 15.65], Rail));
            props.push(solid([x + 1.42, DECK, 14.15], [x + 1.5, 0.0, 15.65], Rail));
        }
        props
    }
    fn sickbay() -> Vec<Prop> {
        let mut props = vec![
            decor([- 12.6, DECK, - 6.0], [- 12.3, - 0.6, - 3.8], Rail), decor([- 9.7,
            DECK, - 6.0], [- 9.4, - 0.6, - 3.8], Rail), decor([- 12.6, - 0.9, - 5.2], [-
            9.4, - 0.6, - 4.6], Lamp), decor([- 12.3, - 2.6, - 5.1], [- 9.7, - 2.5, -
            4.7], Holo), desk([- 7.0, DECK, 0.0], [- 3.2, - 2.7, 0.95], Face::Back, -
            3.3), decor([- 7.0, - 2.7, 0.9], [- 3.2, - 0.8, 0.98], Screen), decor([-
            18.0, 1.76, - 3.2], [- 5.0, 1.98, - 2.9], Lamp), decor([- 18.0, 1.76, 0.0],
            [- 5.0, 1.98, 0.3], Lamp), decor([- 19.9, - 2.6, - 2.0], [- 19.8, - 0.2,
            0.8], Screen),
        ];
        for x in [-18.0, -12.0, -6.0] {
            props
                .extend([
                    solid([x - 0.9, DECK, -6.95], [x + 0.9, -3.3, -3.3], Metal),
                    solid([x - 0.85, -3.3, -6.92], [x + 0.85, -3.05, -3.33], Cloth),
                    decor([x - 0.6, -3.05, -6.75], [x + 0.6, -2.9, -6.0], Cloth),
                    decor([x - 0.8, -1.8, -6.97], [x + 0.8, -0.4, -6.9], Screen),
                    pillar(x + 1.2, -6.2, 0.05, [DECK, -1.4], Rail),
                    decor([x + 1.05, -1.5, -6.3], [x + 1.35, -1.1, -6.1], Holo),
                ]);
        }
        for i in 0..6 {
            let x = -19.9 + 1.15 * f64::from(i);
            props.push(solid([x, DECK, 0.1], [x + 1.05, 1.0, 1.0], Cloth));
            props.push(decor([x + 0.45, -1.6, 0.06], [x + 0.6, -1.2, 0.1], Lamp));
        }
        props
    }
    fn airlock() -> Vec<Prop> {
        let mut props = vec![
            decor([19.94, - 0.5, - 4.8], [20.0, - 0.2, - 1.2], Hazard), decor([19.94,
            DECK, - 4.9], [20.0, - 0.2, - 4.6], Hazard), decor([19.94, DECK, - 1.4],
            [20.0, - 0.2, - 1.1], Hazard), decor([14.6, - 3.98, - 5.2], [19.9, - 3.96, -
            5.0], Hazard), decor([14.6, - 3.98, - 2.0], [19.9, - 3.96, - 1.8], Hazard),
            decor([14.6, - 3.99, - 5.0], [20.0, - 3.97, - 2.0], Grate), solid([14.6,
            DECK, 0.3], [19.8, - 3.5, 1.0], Seat), decor([14.52, - 0.5, - 5.3], [14.58, -
            0.3, - 1.7], Lamp), decor([15.0, 1.76, - 3.7], [19.5, 1.98, - 3.3], Lamp),
            decor([19.92, - 2.2, - 6.6], [20.0, - 0.6, - 5.2], Screen),
        ];
        for i in 0..4 {
            let x = 15.0 + 1.3 * f64::from(i);
            props
                .extend([
                    solid([x, DECK, -7.0], [x + 1.1, 1.0, -6.3], Metal),
                    decor([x + 0.25, -2.4, -6.32], [x + 0.85, -0.9, -6.25], Rail),
                    decor([x + 0.38, -0.8, -6.3], [x + 0.72, -0.4, -6.26], Screen),
                    decor([x + 0.1, -0.2, -6.3], [x + 1.0, -0.1, -6.28], Lamp),
                ]);
        }
        props
    }
    /// The reactor hall. The spine crosses on a catwalk; below it is the pit, with
    /// a core on each side and stairs down.
    fn reactor() -> Vec<Prop> {
        const PIT: f64 = -9.0;
        const TOP: f64 = 4.0;
        let mut props = vec![
            solid([- 2.5, - 4.5, - 30.0], [2.5, DECK, - 8.0], Grate), decor([- 0.08,
            DECK, - 30.0], [0.08, - 3.97, - 8.0], Lamp), decor([- 20.0, 3.4, - 19.4],
            [20.0, 3.9, - 18.6], Metal), decor([- 20.0, 2.6, - 28.0], [20.0, 2.9, -
            27.7], Pipe), decor([- 20.0, 2.6, - 10.3], [20.0, 2.9, - 10.0], Pipe),
        ];
        let mut side = vec![
            pillar(13.0, - 19.0, 4.0, [PIT, TOP], Reactor), glow(13.0, - 19.0, 5.2, [PIT,
            - 8.0], Metal), glow(13.0, - 19.0, 4.7, [- 1.2, - 0.7], Metal), glow(13.0, -
            19.0, 4.4, [- 1.3, - 1.2], Lamp), glow(13.0, - 19.0, 4.7, [- 5.4, - 4.9],
            Metal), glow(13.0, - 19.0, 4.4, [- 5.5, - 5.4], Lamp), glow(13.0, - 19.0,
            5.0, [3.2, 3.8], Metal), decor([2.0, 2.0, - 19.5], [9.0, 2.6, - 18.5], Pipe),
            decor([2.0, 1.2, - 21.5], [9.5, 1.5, - 21.2], Pipe), decor([2.0, 1.2, -
            16.8], [9.5, 1.5, - 16.5], Pipe), barrier([2.35, DECK, - 30.0], [2.5, - 2.7,
            - 13.0]), barrier([2.35, DECK, - 10.0], [2.5, - 2.7, - 8.0]), decor([2.38, -
            2.95, - 30.0], [2.46, - 2.87, - 13.0], Rail), decor([2.38, - 3.5, - 30.0],
            [2.46, - 3.44, - 13.0], Rail), decor([2.38, - 2.95, - 10.0], [2.46, - 2.87, -
            8.0], Rail), decor([2.38, - 3.5, - 10.0], [2.46, - 3.44, - 8.0], Rail),
            decor([6.0, PIT, - 28.5], [19.5, - 8.98, - 28.3], Hazard), decor([6.0, PIT, -
            9.7], [19.5, - 8.98, - 9.5], Hazard), desk([6.0, PIT, - 28.0], [10.0, - 7.7,
            - 26.0], Face::Front, - 8.3), decor([6.0, - 7.7, - 28.0], [10.0, - 6.0, -
            27.8], Screen), decor([19.9, - 7.6, - 27.0], [20.0, - 3.0, - 22.0], Screen),
            decor([19.9, - 7.6, - 16.0], [20.0, - 3.0, - 11.0], Screen), decor([19.6,
            PIT, - 19.8], [20.0, TOP, - 18.2], Pipe), decor([19.0, 3.0, - 30.0], [19.4,
            3.5, - 8.0], Pipe),
        ];
        for z in [-27.0, -21.0, -15.0, -9.0] {
            side.push(solid([2.1, PIT, z - 0.2], [2.5, -4.5, z + 0.2], Metal));
        }
        for z in [-29.0, -26.0, -23.0, -20.0, -17.0, -14.0, -9.5] {
            side.push(decor([2.38, DECK, z - 0.04], [2.46, -2.87, z + 0.04], Rail));
        }
        for step in 0..9 {
            let (x, top) = (2.5 + f64::from(step), -4.5 - 0.5 * f64::from(step));
            side.push(solid([x, PIT, -13.0], [x + 1.0, top, -10.0], Grate));
        }
        side.extend([
            decor([2.5, -3.55, -13.04], [12.5, -3.5, -12.98], Hazard),
            barrier([3.0, -8.5, -13.15], [12.0, -2.7, -13.0]),
            barrier([3.0, -8.5, -10.0], [12.0, -2.7, -9.85]),
        ]);
        props.extend(twinned(side));
        props
    }
    /// A stack of crates: `layers` of them, each a little smaller than the one under.
    fn stack(x: f64, z: f64, wide: f64, deep: f64, layers: u32) -> Vec<Prop> {
        (0..layers)
            .map(|layer| {
                let inset = 0.15 * f64::from(layer);
                let y = DECK + 2.0 * f64::from(layer);
                solid(
                    [x + inset, y, z + inset],
                    [x + wide - inset, y + 2.0, z + deep - inset],
                    Crate,
                )
            })
            .collect()
    }
    fn cargo() -> Vec<Prop> {
        let mut props = vec![
            decor([- 13.0, DECK, - 63.98], [13.0, 3.0, - 63.9], Metal), decor([- 13.4,
            3.0, - 63.98], [13.4, 3.4, - 63.86], Hazard), decor([- 0.05, DECK, - 63.9],
            [0.05, 3.0, - 63.86], Rail), decor([- 24.0, 3.3, - 54.6], [24.0, 3.9, -
            53.8], Metal), decor([- 3.4, 2.5, - 55.2], [- 1.4, 3.3, - 53.2], Hazard),
            glow(- 2.4, - 54.2, 0.06, [- 0.2, 2.5], Rail), decor([- 3.0, - 0.6, - 54.8],
            [- 1.8, - 0.2, - 53.6], Metal), decor([- 3.1, - 3.98, - 64.0], [- 2.9, -
            3.96, - 44.0], Hazard), decor([2.9, - 3.98, - 64.0], [3.1, - 3.96, - 44.0],
            Hazard),
        ];
        let mut side = vec![
            decor([24.0, 3.3, - 64.0], [24.5, 3.9, - 44.0], Metal), decor([8.0, 3.72, -
            62.0], [8.3, 3.98, - 46.0], Lamp), decor([18.0, 3.72, - 62.0], [18.3, 3.98, -
            46.0], Lamp),
        ];
        const RISE: [[u32; 4]; 3] = [[3, 2, 4, 1], [2, 4, 1, 3], [4, 1, 3, 2]];
        for (row, z) in [-62.5, -56.5, -50.5].into_iter().enumerate() {
            for (column, x) in [4.5, 10.5, 15.5, 20.5].into_iter().enumerate() {
                let wide = if column == 0 { 5.0 } else { 3.8 };
                side.extend(stack(x, z, wide, 4.0, RISE[row][column]));
            }
        }
        props.extend(twinned(side));
        props
    }
    /// Everything fixed in place. Door leaves come from the rooms: `door_leaves`.
    pub fn furnishings() -> Vec<Prop> {
        let mut props = bridge();
        props.extend(corridors());
        props.extend(quarters());
        props.extend(mess());
        props.extend(twinned(gun_bay()));
        props.extend(sickbay());
        props.extend(airlock());
        props.extend(reactor());
        props.extend(cargo());
        props
    }
    /// The two leaves of the door in each doorway, sliding apart along its wall.
    pub fn door_leaves(rooms: &[Room]) -> Vec<Prop> {
        let mut leaves = Vec::new();
        for room in rooms.iter().filter(|r| r.kind == RoomKind::Doorway) {
            let size = room.max - room.min;
            let door = (room.min + room.max) / 2.0;
            let (thin, long) = if size.x < size.z {
                (DVec3::X, DVec3::Z)
            } else {
                (DVec3::Z, DVec3::X)
            };
            let half = long * (size.dot(long) / 2.0);
            let depth = thin * 0.1;
            let height = DVec3::Y * size.y;
            let bottom = door - DVec3::Y * (size.y / 2.0);
            for side in [-1.0, 1.0] {
                let (a, b) = (bottom + half * side, bottom);
                let (low, high) = (a.min(b) - depth, a.max(b) + depth + height);
                leaves
                    .push(Prop {
                        min: low,
                        max: high,
                        material: Door,
                        shape: Shape::Block,
                        solid: false,
                        slide: half * side,
                        door,
                    });
            }
        }
        leaves
    }
}
pub mod astral_hull {
    use super::astral_layout::{
        Face, Material, Part, Prop, Room, Shape, ShipLayout, WeaponMountKind,
    };
    use glam::{DQuat, DVec3, Vec3};
    use std::f32::consts::TAU;
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
    pub struct HullVertex {
        pub position: [f32; 3],
        pub normal: [f32; 3],
        pub material: u32,
        /// A door leaf: how far this vertex moves as the door opens.
        pub slide: [f32; 3],
        /// A door leaf: the door's middle, which it opens for.
        pub door: [f32; 3],
    }
    /// The corners of each face by (right, up, front) as signs and sides, wound
    /// counter-clockwise seen from outside the part.
    const FACES: [[[i8; 3]; 4]; 6] = [
        [[-1, -1, 1], [1, -1, 1], [1, 1, 1], [-1, 1, 1]],
        [[1, -1, -1], [-1, -1, -1], [-1, 1, -1], [1, 1, -1]],
        [[1, -1, 1], [1, -1, -1], [1, 1, -1], [1, 1, 1]],
        [[-1, -1, -1], [-1, -1, 1], [-1, 1, 1], [-1, 1, -1]],
        [[-1, 1, -1], [-1, 1, 1], [1, 1, 1], [1, 1, -1]],
        [[-1, -1, -1], [1, -1, -1], [1, -1, 1], [-1, -1, 1]],
    ];
    /// The sides of a round pillar.
    const SEGMENTS: usize = 16;
    fn corner(part: &Part, [side, up, front]: [i8; 3]) -> Vec3 {
        let y = if up > 0 { part.max.y } else { part.min.y };
        let z = if front > 0 { part.max.z } else { part.min.z };
        let middle = (part.min.x + part.max.x) / 2.0;
        let x = middle + f64::from(side) * part.half_width(y, z);
        Vec3::new(x as f32, y as f32, z as f32)
    }
    fn triangle(out: &mut Vec<HullVertex>, corners: [Vec3; 3], material: u32) {
        let [a, b, c] = corners;
        let normal = (b - a).cross(c - a).normalize_or_zero().to_array();
        out.extend(
            corners
                .map(|p| HullVertex {
                    position: p.to_array(),
                    normal,
                    material,
                    slide: [0.0; 3],
                    door: [0.0; 3],
                }),
        );
    }
    fn quad(out: &mut Vec<HullVertex>, [a, b, c, d]: [Vec3; 4], material: u32) {
        triangle(out, [a, b, c], material);
        triangle(out, [a, c, d], material);
    }
    pub fn part_vertices(part: &Part) -> Vec<HullVertex> {
        let material = part.material as u32;
        let mut out = Vec::with_capacity(36);
        for face in &FACES {
            quad(&mut out, face.map(|c| corner(part, c)), material);
        }
        out
    }
    pub fn hull_vertices(layout: &ShipLayout) -> Vec<HullVertex> {
        layout.parts.iter().flat_map(part_vertices).collect()
    }
    /// A corner of a prop's box, on a sloped top where that has fallen.
    fn box_corner(prop: &Prop, [right, up, front]: [i8; 3]) -> Vec3 {
        let x = if right > 0 { prop.max.x } else { prop.min.x };
        let z = if front > 0 { prop.max.z } else { prop.min.z };
        let y = if up < 0 {
            prop.min.y
        } else {
            match prop.shape {
                Shape::Slope { face, low } => {
                    let fallen = match face {
                        Face::Left => right > 0,
                        Face::Right => right < 0,
                        Face::Front => front > 0,
                        Face::Back => front < 0,
                    };
                    if fallen { low } else { prop.max.y }
                }
                _ => prop.max.y,
            }
        };
        Vec3::new(x as f32, y as f32, z as f32)
    }
    fn column_vertices(prop: &Prop, out: &mut Vec<HullVertex>) {
        let material = prop.material as u32;
        let (low, high) = (prop.min.as_vec3(), prop.max.as_vec3());
        let middle = (low + high) / 2.0;
        let half = (high - low) / 2.0;
        let rim = |i: usize, y: f32| {
            let turn = TAU * i as f32 / SEGMENTS as f32;
            Vec3::new(middle.x + half.x * turn.cos(), y, middle.z + half.z * turn.sin())
        };
        for i in 0..SEGMENTS {
            let next = i + 1;
            quad(
                out,
                [rim(next, low.y), rim(i, low.y), rim(i, high.y), rim(next, high.y)],
                material,
            );
            let top = Vec3::new(middle.x, high.y, middle.z);
            let bottom = Vec3::new(middle.x, low.y, middle.z);
            triangle(out, [top, rim(next, high.y), rim(i, high.y)], material);
            triangle(out, [bottom, rim(i, low.y), rim(next, low.y)], material);
        }
    }
    pub fn prop_vertices(prop: &Prop) -> Vec<HullVertex> {
        let mut out = Vec::new();
        match prop.shape {
            Shape::Hidden => {}
            Shape::Column => column_vertices(prop, &mut out),
            Shape::Block | Shape::Slope { .. } => {
                for face in &FACES {
                    quad(
                        &mut out,
                        face.map(|c| box_corner(prop, c)),
                        prop.material as u32,
                    );
                }
            }
        }
        let (slide, door) = (
            prop.slide.as_vec3().to_array(),
            prop.door.as_vec3().to_array(),
        );
        for vertex in &mut out {
            vertex.slide = slide;
            vertex.door = door;
        }
        out
    }
    /// One turret: a domed base that turns and twin barrels that also elevate. The
    /// vertex shader moves them about the mount, so each vertex says whose it is:
    /// `slide` holds the turret's number from 1, then 1 on the barrels.
    fn turret_model(number: usize, mount: Vec3) -> Vec<HullVertex> {
        let at = mount.as_dvec3();
        let block = |shape, min: DVec3, max: DVec3| Prop {
            min: at + min,
            max: at + max,
            material: Material::Turret,
            shape,
            solid: false,
            slide: DVec3::ZERO,
            door: DVec3::ZERO,
        };
        let base = block(
            Shape::Column,
            DVec3::new(-1.6, 0.0, -1.6),
            DVec3::new(1.6, 0.9, 1.6),
        );
        let cap = block(
            Shape::Column,
            DVec3::new(-1.1, 0.9, -1.1),
            DVec3::new(1.1, 1.5, 1.1),
        );
        let barrels = [-0.5, 0.5]
            .map(|x| {
                block(
                    Shape::Block,
                    DVec3::new(x - 0.16, 0.95, 0.4),
                    DVec3::new(x + 0.16, 1.27, 4.8),
                )
            });
        let mark = |prop: &Prop, barrel: f32| {
            let mut vertices = prop_vertices(prop);
            for vertex in &mut vertices {
                vertex.slide = [number as f32, barrel, 0.0];
                vertex.door = mount.to_array();
            }
            vertices
        };
        let mut out = mark(&base, 0.0);
        out.extend(mark(&cap, 0.0));
        out.extend(barrels.iter().flat_map(|barrel| mark(barrel, 1.0)));
        out
    }
    pub fn turret_vertices(layout: &ShipLayout) -> Vec<HullVertex> {
        layout
            .hardpoints
            .iter()
            .filter(|h| h.kind == WeaponMountKind::Turret)
            .enumerate()
            .flat_map(|(index, h)| turret_model(index + 1, h.position.as_vec3()))
            .collect()
    }
    /// A shot's light, in world coordinates: a beam from gun to hit, and a flash where
    /// it ended. No beam at zero width, no flash at zero size.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Bolt {
        pub from: DVec3,
        pub to: DVec3,
        pub width: f32,
        pub flash: f32,
        pub color: [f32; 4],
    }
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
    pub struct BoltVertex {
        pub position: [f32; 3],
        /// Across the beam, or across and up the flash, from -1 to 1.
        pub across: [f32; 2],
        pub color: [f32; 4],
    }
    /// The most vertices a frame's shots may take: the size of their GPU buffer.
    pub const BOLT_VERTICES: usize = 6 * 512;
    /// A beam never looks thinner than this, per block from the camera: the pilot's
    /// view hangs far behind the guns.
    const BOLT_LEAST_WIDTH: f32 = 0.0015;
    fn bolt_quad(
        out: &mut Vec<BoltVertex>,
        corners: [(Vec3, [f32; 2]); 4],
        color: [f32; 4],
    ) {
        for index in [0, 1, 2, 0, 2, 3] {
            let (position, across) = corners[index];
            out.push(BoltVertex {
                position: position.to_array(),
                across,
                color,
            });
        }
    }
    /// A spiral of light hanging square behind the ship, turned by `spin` radians.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Swirl {
        pub middle: DVec3,
        pub rotation: DQuat,
        pub radius: f64,
        pub spin: f64,
        pub power: f32,
    }
    /// A swirl's quad from the camera. `across` holds the spot on it, -1 to 1.
    pub fn swirl_vertices(swirl: &Swirl, camera: DVec3) -> Vec<BoltVertex> {
        if swirl.power <= 0.0 {
            return Vec::new();
        }
        let middle = (swirl.middle - camera).as_vec3();
        let turn = swirl.rotation * DQuat::from_rotation_z(swirl.spin);
        let right = (turn * DVec3::X * swirl.radius).as_vec3();
        let up = (turn * DVec3::Y * swirl.radius).as_vec3();
        let corners = [
            (middle - right - up, [-1.0, -1.0]),
            (middle + right - up, [1.0, -1.0]),
            (middle + right + up, [1.0, 1.0]),
            (middle - right + up, [-1.0, 1.0]),
        ];
        let mut out = Vec::with_capacity(6);
        bolt_quad(
            &mut out,
            corners,
            [WARP_DEEP[0], WARP_DEEP[1], WARP_DEEP[2], swirl.power],
        );
        out
    }
    /// The rings of a gathering jump: how far behind the stern, how wide at full
    /// charge, how fast each turns against `spin`, in how many arcs.
    const WARP_RINGS: [(f64, f64, f64, u32); 3] = [
        (30.0, 40.0, 1.0, 3),
        (55.0, 62.0, -0.7, 4),
        (85.0, 84.0, 0.45, 5),
    ];
    const WARP_ARC_SEGMENTS: u32 = 7;
    /// How much of a ring its arcs fill.
    const WARP_ARC_SHARE: f64 = 0.62;
    const WARP_SHARDS: u32 = 30;
    /// Where the shards start, spiralling in from far behind the stern.
    const WARP_SHARD_FROM: f64 = 240.0;
    const WARP_SHARD_WIDE: f64 = 95.0;
    const WARP_DEEP: [f32; 3] = [0.55, 0.14, 1.0];
    const WARP_PALE: [f32; 3] = [0.95, 0.45, 1.0];
    /// The pieces of light that turn behind the stern as a jump gathers. `spin` keeps
    /// growing as they turn; `power` is the charge, 0 to 1.
    pub fn warp_bolts(
        stern: DVec3,
        rotation: DQuat,
        spin: f64,
        power: f32,
    ) -> Vec<Bolt> {
        if power <= 0.0 {
            return Vec::new();
        }
        let share = f64::from(power);
        let at = |behind: f64, wide: f64, angle: f64| {
            stern
                + rotation * DVec3::new(angle.cos() * wide, angle.sin() * wide, -behind)
        };
        let mut bolts = Vec::new();
        for (ring, &(behind, wide, rate, arcs)) in WARP_RINGS.iter().enumerate() {
            let wide = wide * (0.3 + 0.7 * share);
            let [r, g, b] = if ring == 1 { WARP_PALE } else { WARP_DEEP };
            for arc in 0..arcs {
                let first = spin * rate
                    + std::f64::consts::TAU * f64::from(arc) / f64::from(arcs);
                let length = std::f64::consts::TAU * WARP_ARC_SHARE / f64::from(arcs);
                for step in 0..WARP_ARC_SEGMENTS {
                    let along = |at_step: u32| {
                        f64::from(at_step) / f64::from(WARP_ARC_SEGMENTS)
                    };
                    bolts
                        .push(Bolt {
                            from: at(behind, wide, first + length * along(step)),
                            to: at(behind, wide, first + length * along(step + 1)),
                            width: 0.5 + 0.9 * power,
                            flash: 0.0,
                            color: [r, g, b, 0.35 + 0.65 * power],
                        });
                }
            }
        }
        for shard in 0..WARP_SHARDS {
            let seed = f64::from(shard) / f64::from(WARP_SHARDS);
            let way = (seed + spin * 0.07).fract();
            let near = way * way;
            let angle = seed * 53.0 + spin * (1.0 + near * 2.5);
            let wide = WARP_SHARD_WIDE * (1.0 - near) * (0.4 + 0.6 * share) + 6.0;
            let behind = WARP_SHARD_FROM + (20.0 - WARP_SHARD_FROM) * near;
            let [r, g, b] = if shard % 3 == 0 { WARP_PALE } else { WARP_DEEP };
            bolts
                .push(Bolt {
                    from: at(behind, wide, angle),
                    to: at(behind - 4.0 - 10.0 * near, wide * 0.97, angle + 0.14),
                    width: 0.45,
                    flash: 0.0,
                    color: [r, g, b, power * (1.0 - near as f32 * 0.4)],
                });
        }
        let [r, g, b] = WARP_PALE;
        bolts
            .push(Bolt {
                from: at(26.0, 0.0, 0.0),
                to: at(26.0, 0.0, 0.0),
                width: 0.0,
                flash: 3.0 + 13.0 * power * power,
                color: [r, g, b, power * 0.7],
            });
        bolts
    }
    /// The wave a ship coming out of a jump sends round itself. `age` runs from 0 to 1.
    pub fn arrival_ring(middle: DVec3, rotation: DQuat, age: f32) -> Vec<Bolt> {
        if age >= 1.0 {
            return Vec::new();
        }
        const SEGMENTS: u32 = 48;
        let wide = 70.0 + 230.0 * f64::from(age);
        let point = |step: u32| {
            let angle = std::f64::consts::TAU * f64::from(step) / f64::from(SEGMENTS);
            middle + rotation * DVec3::new(angle.cos() * wide, angle.sin() * wide, 0.0)
        };
        let [r, g, b] = WARP_PALE;
        (0..SEGMENTS)
            .map(|step| Bolt {
                from: point(step),
                to: point(step + 1),
                width: 2.4,
                flash: 0.0,
                color: [r, g, b, (1.0 - age) * (1.0 - age)],
            })
            .collect()
    }
    /// The quads of this frame's shots, from the camera, turned to face it.
    pub fn bolt_vertices(bolts: &[Bolt], camera: DVec3) -> Vec<BoltVertex> {
        let mut out = Vec::new();
        for bolt in bolts {
            if out.len() + 12 > BOLT_VERTICES {
                break;
            }
            let (from, to) = (
                (bolt.from - camera).as_vec3(),
                (bolt.to - camera).as_vec3(),
            );
            if bolt.width > 0.0 {
                let side = (to - from).cross(from).normalize_or_zero();
                let near = side * bolt.width.max(from.length() * BOLT_LEAST_WIDTH);
                let far = side * bolt.width.max(to.length() * BOLT_LEAST_WIDTH);
                let corners = [
                    (from - near, [-1.0, 0.0]),
                    (from + near, [1.0, 0.0]),
                    (to + far, [1.0, 0.0]),
                    (to - far, [-1.0, 0.0]),
                ];
                bolt_quad(&mut out, corners, bolt.color);
            }
            if bolt.flash > 0.0 {
                let look = to.normalize_or_zero();
                let right = look.cross(Vec3::Y).normalize_or(Vec3::X) * bolt.flash;
                let up = right.cross(look).normalize_or(Vec3::Y) * bolt.flash;
                let corners = [
                    (to - right - up, [-1.0, -1.0]),
                    (to + right - up, [1.0, -1.0]),
                    (to + right + up, [1.0, 1.0]),
                    (to - right + up, [-1.0, 1.0]),
                ];
                bolt_quad(&mut out, corners, bolt.color);
            }
        }
        out
    }
    /// Everything standing in the rooms.
    pub fn furniture_vertices(layout: &ShipLayout) -> Vec<HullVertex> {
        layout.props.iter().flat_map(prop_vertices).collect()
    }
    /// A rectangle in the two coordinates along a surface.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Rect {
        pub min: [f32; 2],
        pub max: [f32; 2],
    }
    fn cut(piece: Rect, hole: &Rect) -> Vec<Rect> {
        let low = [piece.min[0].max(hole.min[0]), piece.min[1].max(hole.min[1])];
        let high = [piece.max[0].min(hole.max[0]), piece.max[1].min(hole.max[1])];
        if low[0] >= high[0] || low[1] >= high[1] {
            return vec![piece];
        }
        let mut left = Vec::with_capacity(4);
        if piece.min[0] < low[0] {
            left.push(Rect {
                min: piece.min,
                max: [low[0], piece.max[1]],
            });
        }
        if high[0] < piece.max[0] {
            left.push(Rect {
                min: [high[0], piece.min[1]],
                max: piece.max,
            });
        }
        if piece.min[1] < low[1] {
            left.push(Rect {
                min: [low[0], piece.min[1]],
                max: [high[0], low[1]],
            });
        }
        if high[1] < piece.max[1] {
            left.push(Rect {
                min: [low[0], high[1]],
                max: [high[0], piece.max[1]],
            });
        }
        left
    }
    /// What remains of a rectangle with the holes taken out.
    pub fn subtract(rect: Rect, holes: &[Rect]) -> Vec<Rect> {
        holes
            .iter()
            .fold(
                vec![rect],
                |pieces, hole| {
                    pieces.into_iter().flat_map(|piece| cut(piece, hole)).collect()
                },
            )
    }
    const Y: usize = 1;
    /// The two axes along a face across `axis`, so that the first crossed with the
    /// second points along `axis`.
    fn along(axis: usize) -> (usize, usize) {
        ((axis + 1) % 3, (axis + 2) % 3)
    }
    fn span(min: glam::DVec3, max: glam::DVec3, axis: usize) -> Rect {
        let (u, v) = along(axis);
        Rect {
            min: [min[u] as f32, min[v] as f32],
            max: [max[u] as f32, max[v] as f32],
        }
    }
    /// A face of a room looking into it, in the room's material for that side.
    fn inward_quad(
        out: &mut Vec<HullVertex>,
        axis: usize,
        plane: f32,
        positive_side: bool,
        rect: Rect,
    ) {
        let (u, v) = along(axis);
        let point = |a: f32, b: f32| {
            let mut p = [0.0; 3];
            p[axis] = plane;
            p[u] = a;
            p[v] = b;
            Vec3::from_array(p)
        };
        let (a, b, c, d) = (
            point(rect.min[0], rect.min[1]),
            point(rect.max[0], rect.min[1]),
            point(rect.max[0], rect.max[1]),
            point(rect.min[0], rect.max[1]),
        );
        let material = match (axis, positive_side) {
            (Y, false) => Material::Deck,
            (Y, true) => Material::Ceiling,
            _ => Material::Wall,
        } as u32;
        if positive_side {
            quad(out, [a, d, c, b], material);
        } else {
            quad(out, [a, b, c, d], material);
        }
    }
    /// Where another room opens through this face, on the side the face looks away from.
    fn opening(
        room: &Room,
        other: &Room,
        axis: usize,
        plane: f64,
        positive_side: bool,
    ) -> Option<Rect> {
        let beyond = if positive_side {
            other.max[axis] > plane && other.min[axis] <= plane
        } else {
            other.min[axis] < plane && other.max[axis] >= plane
        };
        let overlap = room.min.max(other.min);
        let top = room.max.min(other.max);
        beyond.then(|| span(overlap, top, axis))
    }
    fn room_faces(out: &mut Vec<HullVertex>, layout: &ShipLayout, index: usize) {
        let room = &layout.rooms[index];
        for axis in 0..3 {
            for positive_side in [false, true] {
                let plane = if positive_side { room.max[axis] } else { room.min[axis] };
                let holes: Vec<Rect> = if axis == Y {
                    layout
                        .rooms[..index]
                        .iter()
                        .filter(|other| other.min.y == room.min.y)
                        .map(|other| span(other.min, other.max, axis))
                        .collect()
                } else {
                    let rooms = layout
                        .rooms
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| *i != index)
                        .filter_map(|(_, other)| opening(
                            room,
                            other,
                            axis,
                            plane,
                            positive_side,
                        ));
                    let windows = layout
                        .parts
                        .iter()
                        .filter(|p| p.material == Material::Glass)
                        .filter(|p| p.min[axis] <= plane && plane <= p.max[axis])
                        .map(|p| span(p.min, p.max, axis));
                    rooms.chain(windows).collect()
                };
                for piece in subtract(span(room.min, room.max, axis), &holes) {
                    inward_quad(out, axis, plane as f32, positive_side, piece);
                }
            }
        }
    }
    /// Floors, walls and ceilings of every room, facing in. Openings between rooms
    /// and the windows stay open.
    pub fn interior_vertices(layout: &ShipLayout) -> Vec<HullVertex> {
        let mut out = Vec::new();
        for index in 0..layout.rooms.len() {
            room_faces(&mut out, layout, index);
        }
        out
    }
}
pub mod astral_layout {
    use super::astral_furnish::{door_leaves, furnishings};
    use glam::DVec3;
    #[repr(u32)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Material {
        Hull = 0,
        Armor = 1,
        Trim = 2,
        Light = 3,
        Reactor = 4,
        Engine = 5,
        Glass = 6,
        Deck = 7,
        Wall = 8,
        Ceiling = 9,
        Console = 10,
        Screen = 11,
        Metal = 12,
        Hazard = 13,
        Crate = 14,
        Rail = 15,
        Pipe = 16,
        Seat = 17,
        Holo = 18,
        Grate = 19,
        Cloth = 20,
        Lamp = 21,
        Door = 22,
        Turret = 23,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum RoomKind {
        Bridge,
        Corridor,
        Reactor,
        Weapons,
        Cargo,
        Airlock,
        Quarters,
        Mess,
        Medbay,
        Doorway,
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum WeaponMountKind {
        Turret,
        NosePulse,
        BellyBeam,
        MainBeam,
    }
    /// A hull block: a box whose width shrinks toward its nose and its top.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Part {
        pub min: DVec3,
        pub max: DVec3,
        pub material: Material,
        /// The share of the width left at `max.z`.
        pub front_scale: f64,
        /// The share of the width left at `max.y`.
        pub top_scale: f64,
    }
    impl Part {
        pub fn half_width(&self, y: f64, z: f64) -> f64 {
            let along = (z - self.min.z) / (self.max.z - self.min.z);
            let up = (y - self.min.y) / (self.max.y - self.min.y);
            (self.max.x - self.min.x) / 2.0 * (1.0 + (self.front_scale - 1.0) * along)
                * (1.0 + (self.top_scale - 1.0) * up)
        }
        fn middle(&self) -> f64 {
            (self.min.x + self.max.x) / 2.0
        }
        pub fn contains(&self, p: DVec3) -> bool {
            (self.min.y..=self.max.y).contains(&p.y)
                && (self.min.z..=self.max.z).contains(&p.z)
                && (p.x - self.middle()).abs() <= self.half_width(p.y, p.z)
        }
        /// The heights at which a vertical line through (x, z) is inside the part.
        fn span(&self, x: f64, z: f64) -> Option<(f64, f64)> {
            if !(self.min.z..=self.max.z).contains(&z) {
                return None;
            }
            let out = (x - self.middle()).abs();
            let (bottom, top) = (
                self.half_width(self.min.y, z),
                self.half_width(self.max.y, z),
            );
            if out > bottom {
                return None;
            }
            if out <= top {
                return Some((self.min.y, self.max.y));
            }
            let share = (bottom - out) / (bottom - top);
            Some((self.min.y, self.min.y + (self.max.y - self.min.y) * share))
        }
    }
    /// The side a sloped top looks toward.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Face {
        Left,
        Right,
        Front,
        Back,
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Shape {
        Block,
        /// A round pillar in its box.
        Column,
        /// A block whose top falls to `low` on the side it faces, as a desk's does.
        Slope { face: Face, low: f64 },
        /// Stops a body and draws nothing, as the air between a rail's bars.
        Hidden,
    }
    /// Something standing in a room.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Prop {
        pub min: DVec3,
        pub max: DVec3,
        pub material: Material,
        pub shape: Shape,
        /// Stops a body. What is not solid is only seen.
        pub solid: bool,
        /// A door's leaf: how far it moves as the door opens.
        pub slide: DVec3,
        /// A door's leaf: the middle of its door.
        pub door: DVec3,
    }
    impl Prop {
        /// The same prop on the other side of the ship.
        pub fn mirrored(self) -> Self {
            let shape = match self.shape {
                Shape::Slope { face: Face::Left, low } => {
                    Shape::Slope {
                        face: Face::Right,
                        low,
                    }
                }
                Shape::Slope { face: Face::Right, low } => {
                    Shape::Slope {
                        face: Face::Left,
                        low,
                    }
                }
                other => other,
            };
            Self {
                min: DVec3::new(-self.max.x, self.min.y, self.min.z),
                max: DVec3::new(-self.min.x, self.max.y, self.max.z),
                shape,
                slide: self.slide * DVec3::new(-1.0, 1.0, 1.0),
                door: self.door * DVec3::new(-1.0, 1.0, 1.0),
                ..self
            }
        }
        /// The box that stops a body: a round pillar is met inside its corners.
        fn bounds(&self) -> (DVec3, DVec3) {
            if self.shape != Shape::Column {
                return (self.min, self.max);
            }
            let inset = (self.max - self.min) * DVec3::new(0.075, 0.0, 0.075);
            (self.min + inset, self.max - inset)
        }
        fn overlaps(&self, low: DVec3, high: DVec3) -> bool {
            let (min, max) = self.bounds();
            low.cmplt(max).all() && high.cmpgt(min).all()
        }
        /// The top a body of this radius at (x, z) would stand on.
        fn top_under(&self, x: f64, z: f64, radius: f64) -> Option<f64> {
            let (min, max) = self.bounds();
            let over = x + radius > min.x && x - radius < max.x && z + radius > min.z
                && z - radius < max.z;
            (self.solid && over).then_some(max.y)
        }
    }
    /// The air of a room. Rooms that touch are open to each other: a wall is the gap
    /// between two rooms, and a doorway a small room across that gap.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Room {
        pub kind: RoomKind,
        pub min: DVec3,
        pub max: DVec3,
        /// A place to stand, on whole-block coordinates.
        pub entry: DVec3,
    }
    impl Room {
        fn covers(&self, p: DVec3) -> bool {
            p.cmpge(self.min).all() && p.cmple(self.max).all()
        }
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Hardpoint {
        pub id: u32,
        pub kind: WeaponMountKind,
        pub position: DVec3,
        pub forward: DVec3,
    }
    #[derive(Clone, Debug, PartialEq)]
    pub struct ShipLayout {
        pub parts: Vec<Part>,
        pub rooms: Vec<Room>,
        pub props: Vec<Prop>,
        pub hardpoints: Vec<Hardpoint>,
    }
    const DECK: f64 = -4.0;
    const CEILING: f64 = 2.0;
    /// The top of a door.
    const LINTEL: f64 = -0.6;
    /// The passage to the outer door, past the airlock.
    const OUTER_DOOR: [f64; 2] = [20.9, 21.4];
    fn part(min: [f64; 3], max: [f64; 3], material: Material) -> Part {
        Part {
            min: DVec3::from_array(min),
            max: DVec3::from_array(max),
            material,
            front_scale: 1.0,
            top_scale: 1.0,
        }
    }
    fn tapered(
        min: [f64; 3],
        max: [f64; 3],
        material: Material,
        front: f64,
        top: f64,
    ) -> Part {
        Part {
            front_scale: front,
            top_scale: top,
            ..part(min, max, material)
        }
    }
    /// The same part on the other side of the ship.
    fn mirrored(p: Part) -> Part {
        Part {
            min: DVec3::new(-p.max.x, p.min.y, p.min.z),
            max: DVec3::new(-p.min.x, p.max.y, p.max.z),
            ..p
        }
    }
    fn hull() -> Vec<Part> {
        use Material::*;
        let mut parts = vec![
            tapered([- 40.0, - 10.0, - 70.0], [40.0, 6.0, 78.0], Hull, 0.12, 0.85),
            tapered([- 30.0, 6.0, - 66.0], [30.0, 10.0, 54.0], Armor, 0.18, 0.82),
            tapered([- 20.0, 10.0, - 62.0], [20.0, 13.0, 14.0], Hull, 0.3, 0.8),
            tapered([- 6.0, 13.0, - 50.0], [6.0, 15.0, - 6.0], Armor, 0.75, 0.7),
            tapered([- 9.0, 15.0, - 42.0], [9.0, 17.0, - 20.0], Hull, 0.8, 0.75), part([-
            1.0, 17.0, - 36.0], [1.0, 18.0, - 30.0], Trim), tapered([- 26.0, - 14.0, -
            62.0], [26.0, - 10.0, 50.0], Armor, 0.22, 1.0), tapered([- 6.0, - 18.0, -
            20.0], [6.0, - 14.0, 46.0], Armor, 0.5, 1.0), part([- 2.0, - 17.0, 46.0],
            [2.0, - 15.0, 66.0], Trim), part([- 1.0, - 15.0, 48.0], [1.0, - 10.0, 65.0],
            Armor), part([- 1.5, - 16.6, 66.0], [1.5, - 15.4, 66.5], Light), part([- 2.0,
            - 3.0, 78.0], [2.0, 1.0, 80.0], Light), part([- 24.0, - 8.0, - 76.0], [24.0,
            4.0, - 70.0], Armor), part([- 20.0, - 6.0, - 77.0], [- 8.0, 2.0, - 76.0],
            Engine), part([- 6.0, - 6.0, - 77.0], [6.0, 2.0, - 76.0], Engine), part([8.0,
            - 6.0, - 77.0], [20.0, 2.0, - 76.0], Engine), part([- 0.5, 15.0, - 50.0],
            [0.5, 15.25, - 6.0], Light), part([- 7.0, 10.0, 40.0], [7.0, 11.2, 52.0],
            Glass), part([- 8.0, - 2.5, 54.0], [8.0, 1.5, 54.2], Glass), part([21.4, -
            4.7, - 5.6], [23.6, - 0.1, - 0.4], Trim), part([23.6, - 4.0, - 4.6], [23.8, -
            0.8, - 1.4], Light),
        ];
        let side = [
            tapered([32.0, -8.0, -79.0], [48.0, 6.0, -24.0], Hull, 0.7, 0.8),
            part([24.0, -5.0, -56.0], [36.0, 2.0, -36.0], Armor),
            part([34.0, -6.0, -80.0], [46.0, 4.0, -79.0], Engine),
            part([39.5, 6.0, -70.0], [40.5, 6.2, -30.0], Light),
            part([8.9, -2.0, 46.0], [9.1, 1.2, 53.0], Glass),
            part([11.9, -2.2, 26.0], [12.1, 0.6, 36.0], Glass),
        ];
        parts.extend(side);
        parts.extend(side.map(mirrored));
        parts
            .extend(
                turret_mounts()
                    .iter()
                    .map(|m| {
                        part(
                            [m[0] - 2.0, m[1], m[2] - 2.0],
                            [m[0] + 2.0, m[1] + 1.5, m[2] + 2.0],
                            Trim,
                        )
                    }),
            );
        parts
    }
    const fn room(
        kind: RoomKind,
        min: [f64; 2],
        max: [f64; 2],
        entry: [f64; 2],
    ) -> Room {
        Room {
            kind,
            min: DVec3::new(min[0], DECK, min[1]),
            max: DVec3::new(max[0], CEILING, max[1]),
            entry: DVec3::new(entry[0], DECK, entry[1]),
        }
    }
    /// A doorway across the wall between two rooms.
    const fn doorway(min: [f64; 2], max: [f64; 2]) -> Room {
        Room {
            kind: RoomKind::Doorway,
            min: DVec3::new(min[0], DECK, min[1]),
            max: DVec3::new(max[0], LINTEL, max[1]),
            entry: DVec3::new((min[0] + max[0]) / 2.0, DECK, (min[1] + max[1]) / 2.0),
        }
    }
    /// A room with a door in the spine's left wall, and its twin on the right.
    fn off_the_spine(
        kind: RoomKind,
        right: RoomKind,
        near: f64,
        far: f64,
        wide: f64,
        door: f64,
    ) -> [Room; 4] {
        let (middle, entry) = ((near + far) / 2.0, (3.0 + wide) / 2.0);
        [
            room(kind, [3.0, near], [wide, far], [entry.round(), middle.round()]),
            room(right, [-wide, near], [-3.0, far], [-entry.round(), middle.round()]),
            doorway([2.5, door - 1.5], [3.0, door + 1.5]),
            doorway([-3.0, door - 1.5], [-2.5, door + 1.5]),
        ]
    }
    fn rooms() -> Vec<Room> {
        use RoomKind::*;
        let mut rooms = vec![
            room(Bridge, [- 9.0, 40.0], [9.0, 54.0], [0.0, 46.0]), doorway([- 1.5, 39.5],
            [1.5, 40.0]), room(Corridor, [- 2.5, - 7.5], [2.5, 39.5], [0.0, 30.0]),
            doorway([- 1.5, - 8.0], [1.5, - 7.5]), Room { kind : Reactor, min :
            DVec3::new(- 20.0, - 9.0, - 30.0), max : DVec3::new(20.0, 4.0, - 8.0), entry
            : DVec3::new(0.0, DECK, - 19.0), }, doorway([- 1.5, - 30.5], [1.5, - 30.0]),
            room(Corridor, [- 2.5, - 42.0], [2.5, - 30.5], [0.0, - 36.0]), doorway([-
            2.0, - 44.0], [2.0, - 42.0]), Room { kind : Cargo, min : DVec3::new(- 26.0,
            DECK, - 64.0), max : DVec3::new(26.0, 4.0, - 44.0), entry : DVec3::new(0.0,
            DECK, - 46.0), }, doorway([2.5, - 5.0], [3.0, - 2.0]), room(Corridor, [3.0, -
            5.0], [14.0, - 2.0], [8.0, - 4.0]), doorway([14.0, - 5.0], [14.5, - 2.0]),
            room(Airlock, [14.5, - 7.0], [20.0, 1.0], [17.0, - 3.0]), doorway([20.0, -
            4.5], [21.4, - 1.5]), doorway([- 3.0, - 5.0], [- 2.5, - 2.0]), room(Medbay,
            [- 20.0, - 7.0], [- 3.0, 1.0], [- 11.0, - 2.0]),
        ];
        rooms.extend(off_the_spine(Weapons, Weapons, 2.0, 20.0, 16.0, 11.0));
        rooms.extend(off_the_spine(Quarters, Mess, 24.0, 38.0, 12.0, 31.0));
        rooms
    }
    /// Where the turrets stand, on the upper deck: x, the deck's height, z.
    const fn turret_mounts() -> [[f64; 3]; 8] {
        [
            [5.5, 10.0, 30.0],
            [-5.5, 10.0, 30.0],
            [10.5, 10.0, 0.0],
            [-10.5, 10.0, 0.0],
            [15.5, 10.0, -30.0],
            [-15.5, 10.0, -30.0],
            [10.0, 13.0, -40.0],
            [-10.0, 13.0, -40.0],
        ]
    }
    fn hardpoints() -> Vec<Hardpoint> {
        let mut mounts: Vec<(WeaponMountKind, DVec3)> = turret_mounts()
            .iter()
            .map(|m| { (WeaponMountKind::Turret, DVec3::new(m[0], m[1] + 1.5, m[2])) })
            .collect();
        mounts
            .extend([
                (WeaponMountKind::NosePulse, DVec3::new(3.0, -1.0, 78.0)),
                (WeaponMountKind::NosePulse, DVec3::new(-3.0, -1.0, 78.0)),
                (WeaponMountKind::BellyBeam, DVec3::new(0.0, -16.0, 66.5)),
                (WeaponMountKind::MainBeam, DVec3::new(0.0, -1.0, 80.0)),
            ]);
        mounts
            .into_iter()
            .zip(0..)
            .map(|((kind, position), id)| Hardpoint {
                id,
                kind,
                position,
                forward: DVec3::Z,
            })
            .collect()
    }
    /// Evenly from `low` to `high`, both included, no further apart than `spacing`.
    fn steps(low: f64, high: f64, spacing: f64) -> Vec<f64> {
        let count = (((high - low) / spacing).ceil() as usize).max(1);
        (0..=count).map(|i| low + (high - low) * i as f64 / count as f64).collect()
    }
    impl ShipLayout {
        pub fn cruiser() -> Self {
            let rooms = rooms();
            let mut props = furnishings();
            props.extend(door_leaves(&rooms));
            Self {
                parts: hull(),
                rooms,
                props,
                hardpoints: hardpoints(),
            }
        }
        pub fn half_extents(&self) -> DVec3 {
            DVec3::new(48.0, 18.0, 80.0)
        }
        pub fn room(&self, kind: RoomKind) -> Option<&Room> {
            self.rooms.iter().find(|r| r.kind == kind)
        }
        /// Where the pilot's feet rest, in the chair at the front of the bridge.
        pub fn pilot_seat(&self) -> DVec3 {
            DVec3::new(0.0, -3.6, 50.0)
        }
        /// Where someone stands who got up from the helm.
        pub fn bridge_stand(&self) -> DVec3 {
            DVec3::new(0.0, DECK, 48.2)
        }
        /// Just outside the airlock's outer door.
        pub fn airlock_exit(&self) -> DVec3 {
            DVec3::new(27.0, DECK, -3.0)
        }
        /// Whether someone has walked up to the outer door, at the end of its passage.
        pub fn in_outer_door(&self, at: DVec3) -> bool {
            (OUTER_DOOR[0]..=OUTER_DOOR[1]).contains(&at.x)
                && (-4.5..=-1.5).contains(&at.z)
        }
        /// The walkable surface under `from_y` at a spot, if a room has one.
        pub fn floor_height(&self, x: f64, z: f64, from_y: f64) -> Option<f64> {
            self.standing_height(x, z, 0.0, from_y)
        }
        /// The same for a body of this radius, which rests on what its edge reaches.
        pub fn standing_height(
            &self,
            x: f64,
            z: f64,
            radius: f64,
            from_y: f64,
        ) -> Option<f64> {
            let room = self
                .rooms
                .iter()
                .filter(|r| {
                    (r.min.x..=r.max.x).contains(&x) && (r.min.z..=r.max.z).contains(&z)
                        && r.min.y <= from_y
                })
                .map(|r| r.min.y)
                .max_by(f64::total_cmp)?;
            let tops = self.props.iter().filter_map(|p| p.top_under(x, z, radius));
            Some(tops.filter(|&top| top <= from_y).fold(room, f64::max))
        }
        fn in_a_room(&self, p: DVec3) -> bool {
            self.rooms.iter().any(|r| r.covers(p))
        }
        fn blocked(&self, low: DVec3, high: DVec3) -> bool {
            self.props.iter().any(|p| p.solid && p.overlaps(low, high))
        }
        /// Whether a standing body of this radius and height fits in the air of
        /// the rooms from its feet at `base` up.
        pub fn capsule_clear(&self, base: DVec3, radius: f64, height: f64) -> bool {
            const LAYER: f64 = 0.5;
            if !base.is_finite() || !radius.is_finite() || !height.is_finite()
                || radius < 0.0 || height <= 0.0
            {
                return false;
            }
            let side = DVec3::new(radius, 0.0, radius);
            if self.blocked(base - side, base + side + DVec3::Y * height) {
                return false;
            }
            let layers = (height / LAYER).ceil() as u32;
            (0..=layers)
                .all(|layer| {
                    let y = base.y + height * f64::from(layer) / f64::from(layers);
                    [-radius, 0.0, radius]
                        .iter()
                        .all(|&dx| {
                            [-radius, 0.0, radius]
                                .iter()
                                .all(|&dz| {
                                    self.in_a_room(DVec3::new(base.x + dx, y, base.z + dz))
                                })
                        })
                })
        }
        /// The solid heights of the hull along a vertical line, lowest first.
        pub fn hull_spans(&self, x: f64, z: f64) -> Vec<(f64, f64)> {
            let mut spans: Vec<(f64, f64)> = self
                .parts
                .iter()
                .filter_map(|p| p.span(x, z))
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut joined: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
            for (low, high) in spans {
                match joined.last_mut() {
                    Some(last) if low <= last.1 => last.1 = last.1.max(high),
                    _ => joined.push((low, high)),
                }
            }
            joined
        }
        /// Whether a shot from a gun at `from` along the unit vector `along` runs into
        /// the ship. It starts a little clear of the gun, which stands on the hull.
        pub fn ray_meets_hull(&self, from: DVec3, along: DVec3) -> bool {
            const CLEAR_OF_THE_GUN: f64 = 2.5;
            const ACROSS_THE_SHIP: u32 = 190;
            (0..ACROSS_THE_SHIP)
                .any(|step| {
                    let at = from + along * (CLEAR_OF_THE_GUN + f64::from(step));
                    self.parts.iter().any(|part| part.contains(at))
                })
        }
        /// Points over the outside of the hull, no further apart than `spacing`,
        /// where it meets the world. Those buried in another part are left out.
        pub fn hull_points(&self, spacing: f64) -> Vec<DVec3> {
            let mut points = Vec::new();
            for part in &self.parts {
                let middle = part.middle();
                let (ys, zs) = (
                    steps(part.min.y, part.max.y, spacing),
                    steps(part.min.z, part.max.z, spacing),
                );
                let across = |y: f64, z: f64| {
                    let half = part.half_width(y, z);
                    steps(-half, half, spacing)
                        .into_iter()
                        .map(move |x| DVec3::new(middle + x, y, z))
                };
                for &z in &zs {
                    for &y in &ys {
                        let half = part.half_width(y, z);
                        points.push(DVec3::new(middle - half, y, z));
                        points.push(DVec3::new(middle + half, y, z));
                    }
                    points.extend(across(part.min.y, z));
                    points.extend(across(part.max.y, z));
                }
                for &y in &ys {
                    points.extend(across(y, part.min.z));
                    points.extend(across(y, part.max.z));
                }
            }
            let buried = |p: &DVec3| {
                let inside = |q: &Part| {
                    q.contains(*p + DVec3::Y) && q.contains(*p - DVec3::Y)
                        && q.contains(*p + DVec3::X) && q.contains(*p - DVec3::X)
                        && q.contains(*p + DVec3::Z) && q.contains(*p - DVec3::Z)
                };
                self.parts.iter().any(inside)
            };
            points.retain(|p| !buried(p));
            points
        }
    }
}
pub mod astral_passenger {
    use super::astral_layout::ShipLayout;
    use glam::DVec3;
    const WALK_SPEED: f64 = 4.3;
    const SPRINT_SPEED: f64 = 5.6;
    const JUMP_SPEED: f64 = 8.4;
    const GRAVITY: f64 = 32.0;
    const BODY_RADIUS: f64 = 0.3;
    const BODY_HEIGHT: f64 = 1.8;
    /// How far above a floor still counts as standing on it.
    const FOOTING: f64 = 1e-6;
    /// The tallest thing walked up without a jump, as a player's own step.
    const STEP: f64 = 0.6;
    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct WalkKeys {
        pub forward: bool,
        pub back: bool,
        pub left: bool,
        pub right: bool,
        pub jump: bool,
        pub sprint: bool,
    }
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Passenger {
        /// Where the feet are, in ship coordinates.
        pub local: DVec3,
        /// Vertical speed, up.
        pub rise: f64,
    }
    fn axis(positive: bool, negative: bool) -> f64 {
        f64::from(u8::from(positive)) - f64::from(u8::from(negative))
    }
    impl Passenger {
        pub fn at(local: DVec3) -> Self {
            Self { local, rise: 0.0 }
        }
        fn fits(layout: &ShipLayout, at: DVec3) -> bool {
            layout.capsule_clear(at, BODY_RADIUS, BODY_HEIGHT)
        }
        fn floor(&self, layout: &ShipLayout) -> Option<f64> {
            let at = self.local;
            layout.standing_height(at.x, at.z, BODY_RADIUS, at.y + FOOTING)
        }
        fn walk(&mut self, keys: &WalkKeys, heading: f64, layout: &ShipLayout, dt: f64) {
            let forward = DVec3::new(heading.sin(), 0.0, heading.cos());
            let left = DVec3::new(heading.cos(), 0.0, -heading.sin());
            let wish = forward * axis(keys.forward, keys.back)
                + left * axis(keys.left, keys.right);
            let speed = if keys.sprint { SPRINT_SPEED } else { WALK_SPEED };
            let step = wish.normalize_or_zero() * speed * dt;
            for part in [DVec3::new(step.x, 0.0, 0.0), DVec3::new(0.0, 0.0, step.z)] {
                let ahead = self.local + part;
                if Self::fits(layout, ahead) {
                    self.local = ahead;
                } else if let Some(up) = Self::stepped_up(layout, ahead) {
                    self.local = up;
                }
            }
        }
        /// `ahead` on top of what stands there, if that is a step and not a wall.
        fn stepped_up(layout: &ShipLayout, ahead: DVec3) -> Option<DVec3> {
            let top = layout
                .standing_height(ahead.x, ahead.z, BODY_RADIUS, ahead.y + STEP)?;
            let up = DVec3::new(ahead.x, top, ahead.z);
            (top > ahead.y && Self::fits(layout, up)).then_some(up)
        }
        fn fall(&mut self, keys: &WalkKeys, floor: f64, dt: f64, layout: &ShipLayout) {
            if self.local.y <= floor + FOOTING && self.rise <= 0.0 {
                self.local.y = floor;
                self.rise = if keys.jump { JUMP_SPEED } else { 0.0 };
                if self.rise == 0.0 {
                    return;
                }
            }
            self.rise -= GRAVITY * dt;
            let next = self.local + DVec3::Y * (self.rise * dt);
            if next.y <= floor {
                self.local.y = floor;
                self.rise = 0.0;
            } else if Self::fits(layout, next) {
                self.local = next;
            } else {
                self.rise = 0.0;
            }
        }
        /// One tick on foot. `heading` is the way the person faces, as a turn about
        /// the ship's Y axis from its nose. Someone not over a room stays put.
        pub fn tick(
            &mut self,
            keys: &WalkKeys,
            heading: f64,
            layout: &ShipLayout,
            dt: f64,
        ) {
            if !dt.is_finite() || dt <= 0.0 || !heading.is_finite() {
                return;
            }
            if self.floor(layout).is_none() {
                return;
            }
            self.walk(keys, heading, layout, dt);
            if let Some(floor) = self.floor(layout) {
                self.fall(keys, floor, dt, layout);
            }
        }
    }
}
pub mod astral_portal {
    use super::astral_portal_shader::SHADER;
    use super::astral_ship;
    use super::{Frame, Renderer, View};
    use crate::environment::Sky;
    use crate::hud::HudBatch;
    use crate::mesher::Vertex;
    use glam::{DQuat, DVec3, Mat4, Vec4};
    use std::cell::{Cell, RefCell};
    use std::time::Instant;
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct Uniform {
        view_proj: [[f32; 4]; 4],
        corners: [[f32; 4]; 4],
        size: [f32; 4],
        state: [f32; 4],
    }
    /// The portal this frame.
    #[derive(Clone, Copy)]
    pub struct Pose {
        /// Where its plane stands on this side, in the coordinates the game draws in.
        pub entry: DVec3,
        pub rotation: DQuat,
        /// The half width and height of the opening.
        pub opening: [f64; 2],
        /// How far it has opened, 0 to 1.
        pub opened: f32,
        /// What takes the game's camera to the camera of the far side.
        pub shift: DVec3,
        /// Whether the far side has been prepared.
        pub ready: bool,
        /// Whether an opening stands there at all: a jump's arrival is prepared the
        /// same way, with nothing to see until the veil.
        pub shown: bool,
        /// The share of the screen's image taken from the far side, over everything.
        pub veil: f32,
        pub distance: f32,
        pub sky: Sky,
        pub skybox: bool,
        pub end_sky: bool,
        pub nether: bool,
        pub going: bool,
    }
    struct Gpu {
        renderer: Renderer,
        pipeline: wgpu::RenderPipeline,
        veil: wgpu::RenderPipeline,
        layout: wgpu::BindGroupLayout,
        uniform: wgpu::Buffer,
        sampler: wgpu::Sampler,
        texture: wgpu::Texture,
        group: wgpu::BindGroup,
        size: [u32; 2],
        pose: Option<Pose>,
    }
    /// What the world pass has to draw this frame.
    #[derive(Clone)]
    struct Draw {
        pipeline: wgpu::RenderPipeline,
        group: wgpu::BindGroup,
        opening: bool,
        veil: Option<wgpu::RenderPipeline>,
    }
    thread_local! {
        static GPU : RefCell < Option < Gpu >> = const { RefCell::new(None) }; static
        DRAW : RefCell < Option < Draw >> = const { RefCell::new(None) }; static LAST_MS
        : Cell < f32 > = const { Cell::new(0.0) }; static OBLIQUE : Cell < Option < [f32;
        4] >> = const { Cell::new(None) }; static ENTITIES : RefCell < Vec < Vertex >> =
        const { RefCell::new(Vec::new()) }; static VIEW_CAMERA : Cell < DVec3 > = const {
        Cell::new(DVec3::ZERO) };
    }
    /// The projection of the far side's view with its near plane on the exit plane
    /// (Lengyel's oblique clipping, reversed Z), so nothing between the virtual
    /// camera and the exit shows.
    pub fn oblique(mut view: View) -> View {
        if let Some(plane) = OBLIQUE.get() {
            let plane = Vec4::from_array(plane);
            let projection = view.projection;
            let inverse = projection.inverse();
            let clip = inverse.transpose() * plane;
            let corner = inverse * Vec4::new(clip.x.signum(), clip.y.signum(), 0.0, 1.0);
            let w = projection.row(3);
            let row = w - plane * (w.dot(corner) / plane.dot(corner));
            let mut columns = projection.to_cols_array_2d();
            for (column, value) in columns.iter_mut().zip(row.to_array()) {
                column[2] = value;
            }
            view.projection = Mat4::from_cols_array_2d(&columns);
        }
        view
    }
    /// The camera of the last view of the far side, for camera-relative entity geometry.
    pub fn view_camera() -> DVec3 {
        VIEW_CAMERA.get()
    }
    pub fn take_entities() -> Vec<Vertex> {
        ENTITIES.take()
    }
    pub fn set_entities(entities: Vec<Vertex>) {
        ENTITIES.set(entities);
    }
    fn view_target(
        device: &wgpu::Device,
        size: [u32; 2],
        format: wgpu::TextureFormat,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
    ) -> (wgpu::Texture, wgpu::BindGroup) {
        let texture = device
            .create_texture(
                &wgpu::TextureDescriptor {
                    label: Some("Astral portal view"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                },
            );
        let view = texture.create_view(&Default::default());
        let group = device
            .create_bind_group(
                &wgpu::BindGroupDescriptor {
                    label: Some("Astral portal"),
                    layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: uniform.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(sampler),
                        },
                    ],
                },
            );
        (texture, group)
    }
    pub fn installed() -> bool {
        GPU.with_borrow(Option::is_some)
    }
    pub fn install(main: &Renderer, second: Renderer) {
        let device = &main.device;
        let format = main.config.format.remove_srgb_suffix();
        let layout = device
            .create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("Astral portal"),
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float {
                                    filterable: true,
                                },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(
                                wgpu::SamplerBindingType::Filtering,
                            ),
                            count: None,
                        },
                    ],
                },
            );
        let shader = device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Astral portal"),
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
        let pipeline_layout = device
            .create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("Astral portal"),
                    bind_group_layouts: &[Some(&layout)],
                    ..Default::default()
                },
            );
        let pipeline = device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("Astral portal"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs"),
                        compilation_options: Default::default(),
                        targets: &[
                            Some(wgpu::ColorTargetState {
                                format,
                                blend: None,
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                        ],
                    }),
                    multiview_mask: None,
                    cache: None,
                },
            );
        let veil = device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("Astral portal veil"),
                    layout: Some(&pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &shader,
                        entry_point: Some("vs_veil"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::Always),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &shader,
                        entry_point: Some("fs_veil"),
                        compilation_options: Default::default(),
                        targets: &[
                            Some(wgpu::ColorTargetState {
                                format,
                                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                        ],
                    }),
                    multiview_mask: None,
                    cache: None,
                },
            );
        let uniform = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Astral portal"),
                    size: std::mem::size_of::<Uniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let sampler = device
            .create_sampler(
                &wgpu::SamplerDescriptor {
                    label: Some("Astral portal"),
                    mag_filter: wgpu::FilterMode::Linear,
                    min_filter: wgpu::FilterMode::Linear,
                    ..Default::default()
                },
            );
        let size = [second.config.width, second.config.height];
        let (texture, group) = view_target(
            device,
            size,
            format,
            &layout,
            &uniform,
            &sampler,
        );
        GPU.with_borrow_mut(|gpu| {
            *gpu = Some(Gpu {
                renderer: second,
                pipeline,
                veil,
                layout,
                uniform,
                sampler,
                texture,
                group,
                size,
                pose: None,
            });
        });
    }
    pub fn remove() {
        GPU.with_borrow_mut(|gpu| *gpu = None);
        DRAW.with_borrow_mut(|draw| *draw = None);
        astral_ship::forget_second();
    }
    pub fn set_pose(pose: Option<Pose>) {
        GPU.with_borrow_mut(|gpu| {
            if let Some(gpu) = gpu {
                gpu.pose = pose;
            }
        });
    }
    pub fn with_renderer(f: impl FnOnce(&mut Renderer)) {
        GPU.with_borrow_mut(|gpu| {
            if let Some(gpu) = gpu {
                f(&mut gpu.renderer);
            }
        });
    }
    pub fn last_ms() -> f32 {
        LAST_MS.get()
    }
    /// The far side drawn from where the eye would stand there, on the image the
    /// portal shows. False if nothing came of it.
    fn draw_far_side(
        gpu: &mut Gpu,
        main: &Renderer,
        frame: &Frame<'_>,
        pose: &Pose,
        size: [u32; 2],
    ) -> bool {
        let plane_forward = pose.rotation * DVec3::Z;
        let behind = (frame.camera - pose.entry).dot(plane_forward) >= 0.0;
        let camera = frame.camera + pose.shift;
        VIEW_CAMERA.set(camera);
        let forward = if behind { -plane_forward } else { plane_forward };
        if pose.veil <= 0.0 {
            let plane_at = pose.entry + pose.shift - camera;
            let plane = Vec4::new(
                forward.x as f32,
                forward.y as f32,
                forward.z as f32,
                -forward.dot(plane_at) as f32,
            );
            let eye = frame.bob * frame.spin
                * crate::camera::view_matrix(frame.yaw, frame.pitch);
            OBLIQUE.set(Some((eye.inverse().transpose() * plane).to_array()));
        }
        let entities = ENTITIES.take();
        let hud = HudBatch::new(size);
        let view = Frame {
            camera,
            sky: pose.sky,
            distance: pose.distance,
            detail_distance: pose.distance,
            underwater: false,
            cave_culling: false,
            sky_blocked: false,
            skybox: pose.skybox,
            end_sky: pose.end_sky,
            environment_fog: pose
                .nether
                .then_some((pose.sky.fog_start, pose.sky.fog_end)),
            fog: None,
            dark_disc: false,
            outline: Vec::new(),
            debug_lines: &[],
            debug_lines_on_top: &[],
            debug_crosshair: &[],
            hud: &hud,
            nether_lighting: pose.nether,
            entities: &entities,
            glowing: &[],
            entity_spans: &[],
            weather: &[],
            dynamic_lights: &[],
            clouds: None,
            lightning: Default::default(),
            additive: &[],
            see_through: &[],
            celestial: if pose.skybox { frame.celestial } else { &[] },
            stars: if pose.skybox { frame.stars } else { None },
            hand: &[],
            screen: &[],
            border: None,
            menu_blur: None,
            post_effects: crate::post_chain::Request::none(),
            ..*frame
        };
        if pose.going && !behind {
            astral_ship::set_second_shift(pose.shift);
        } else {
            astral_ship::skip_second();
        }
        let rendered = gpu.renderer.render(&view).is_ok();
        astral_ship::clear_skip_second();
        drop(view);
        OBLIQUE.set(None);
        ENTITIES.set(entities);
        if !rendered {
            return false;
        }
        let Some(source) = gpu.renderer.offscreen_frame() else {
            return false;
        };
        let mut encoder = main
            .device
            .create_command_encoder(
                &wgpu::CommandEncoderDescriptor {
                    label: Some("Astral portal copy"),
                },
            );
        encoder
            .copy_texture_to_texture(
                source.as_image_copy(),
                gpu.texture.as_image_copy(),
                wgpu::Extent3d {
                    width: size[0],
                    height: size[1],
                    depth_or_array_layers: 1,
                },
            );
        main.queue.submit([encoder.finish()]);
        true
    }
    pub fn before_main(main: &mut Renderer, frame: &Frame<'_>) {
        if frame.title {
            return;
        }
        let Some(mut gpu) = GPU.with_borrow_mut(Option::take) else {
            return;
        };
        let started = Instant::now();
        gpu.renderer.gamma = main.gamma;
        gpu.renderer.fullbright = main.fullbright;
        let size = [main.config.width, main.config.height];
        if gpu.size != size {
            gpu.renderer.resize(size[0], size[1]);
            let format = main.config.format.remove_srgb_suffix();
            let (texture, group) = view_target(
                &main.device,
                size,
                format,
                &gpu.layout,
                &gpu.uniform,
                &gpu.sampler,
            );
            gpu.texture = texture;
            gpu.group = group;
            gpu.size = size;
        }
        if let Some(pose) = gpu.pose {
            let facing = pose.shown;
            let seen = pose.ready && (facing || pose.veil > 0.0);
            let drawn = seen && draw_far_side(&mut gpu, main, frame, &pose, size);
            let right = pose.rotation * DVec3::X;
            let corner = |side: f64, up: f64| {
                let at = pose.entry + right * (side * pose.opening[0])
                    + DVec3::Y * (up * pose.opening[1]) - frame.camera;
                [at.x as f32, at.y as f32, at.z as f32, 1.0]
            };
            let uniform = Uniform {
                view_proj: main
                    .views(frame)
                    .primary()
                    .view_proj(frame.bob * frame.spin)
                    .to_cols_array_2d(),
                corners: [
                    corner(-1.0, -1.0),
                    corner(1.0, -1.0),
                    corner(-1.0, 1.0),
                    corner(1.0, 1.0),
                ],
                size: [
                    size[0] as f32,
                    size[1] as f32,
                    frame.game_time / 20.0,
                    pose.opened,
                ],
                state: [pose.veil, if drawn { 1.0 } else { 0.0 }, 0.0, 0.0],
            };
            main.queue.write_buffer(&gpu.uniform, 0, bytemuck::bytes_of(&uniform));
            if facing || pose.veil > 0.0 {
                DRAW.with_borrow_mut(|draw| {
                    *draw = Some(Draw {
                        pipeline: gpu.pipeline.clone(),
                        group: gpu.group.clone(),
                        opening: facing,
                        veil: (drawn && pose.veil > 0.0).then(|| gpu.veil.clone()),
                    });
                });
            }
        }
        LAST_MS.set(started.elapsed().as_secs_f32() * 1000.0);
        GPU.with_borrow_mut(|slot| *slot = Some(gpu));
    }
    /// In the main world pass: the opening, among the world by its depth.
    pub fn draw(pass: &mut wgpu::RenderPass<'_>) {
        DRAW.with_borrow(|draw| {
            if let Some(draw) = draw.as_ref().filter(|draw| draw.opening) {
                pass.set_pipeline(&draw.pipeline);
                pass.set_bind_group(0, &draw.group, &[]);
                pass.draw(0..6, 0..1);
            }
        });
    }
    /// Last in the main world pass, over the ship too: the far side over everything.
    pub fn draw_veil(pass: &mut wgpu::RenderPass<'_>) {
        DRAW.with_borrow_mut(|draw| {
            if let Some(draw) = draw.take() && let Some(veil) = draw.veil {
                pass.set_pipeline(&veil);
                pass.set_bind_group(0, &draw.group, &[]);
                pass.draw(0..3, 0..1);
            }
        });
    }
}
pub mod astral_portal_shader {
    pub const SHADER: &str = r#"
struct Uniform {
    view_proj: mat4x4<f32>,
    corners: array<vec4<f32>, 4>,
    // xy: the screen's size. z: seconds. w: how far the portal has opened, 0 to 1.
    size: vec4<f32>,
    // x: the veil's share over the scene. y: whether the far side's image is ready.
    state: vec4<f32>,
}
@group(0) @binding(0) var<uniform> u: Uniform;
@group(0) @binding(1) var view_texture: texture_2d<f32>;
@group(0) @binding(2) var view_sampler: sampler;

struct Out {
    @builtin(position) position: vec4<f32>,
    @location(0) quad: vec2<f32>,
}

@vertex fn vs(@builtin(vertex_index) index: u32) -> Out {
    var order = array<u32, 6>(0u, 1u, 2u, 2u, 1u, 3u);
    var quads = array<vec2<f32>, 4>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(-1.0, 1.0), vec2<f32>(1.0, 1.0));
    let corner = order[index];
    var out: Out;
    out.position = u.view_proj * vec4<f32>(u.corners[corner].xyz, 1.0);
    out.quad = quads[corner];
    return out;
}

fn image(position: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(view_texture, view_sampler, position / u.size.xy, 0.0).rgb;
}

// Light running round the rim, so that it is plainly alive.
fn rim(angle: f32, seconds: f32) -> f32 {
    let waves = sin(angle * 5.0 + seconds * 2.3) + sin(angle * 11.0 - seconds * 3.7) * 0.5;
    return 0.75 + 0.25 * waves;
}

@fragment fn fs(in: Out) -> @location(0) vec4<f32> {
    let opened = u.size.w;
    let reach = length(in.quad) / max(opened, 0.001);
    if reach > 1.0 {
        discard;
    }
    let edge = 1.0 - reach;
    let width = fwidth(reach);
    let band = 0.035 + width * 2.0;
    let angle = atan2(in.quad.y, in.quad.x);
    let glow = vec3<f32>(0.25, 0.9, 1.0) * rim(angle, u.size.z);
    var seen = vec3<f32>(0.01, 0.03, 0.05) + glow * 0.04 * rim(angle * 3.0, u.size.z * 0.5);
    if u.state.y > 0.5 {
        seen = image(in.position.xy);
    }
    // A thin bright line, and a soft halo over the view inside it.
    let line = 1.0 - smoothstep(band * 0.3, band, edge);
    let halo = (1.0 - smoothstep(band, band * 5.0, edge)) * 0.35;
    return vec4<f32>(seen + glow * halo + glow * line, 1.0);
}

@vertex fn vs_veil(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    var corners = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
    return vec4<f32>(corners[index], 0.0, 1.0);
}

@fragment fn fs_veil(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(image(position.xy), u.state.x);
}
"#;
}
pub mod astral_shader {
    pub const SHADER: &str = r#"
struct Globals {
    view_proj: mat4x4<f32>,
    fog_color: vec4<f32>,
    fog: vec4<f32>,
    sky_color: vec4<f32>,
    misc: vec4<f32>,
    inverse_view: mat4x4<f32>,
    sunrise: vec4<f32>,
    sun: vec4<f32>,
    fog_ends: vec4<f32>,
    end_portal_sprites: array<vec4<f32>, 2>,
    time: vec4<f32>,
}
struct Ship {
    rotation: mat4x4<f32>,
    // xyz: the ship's origin from the camera.
    offset: vec4<f32>,
    // x: engine power 0..1, y: seconds, for the pulsing lights, z: how much fog
    // reaches the ship, 0 while the pilot looks at it from the chase camera.
    glow: vec4<f32>,
    // x: each turret's turn, y: its barrels' elevation, in radians.
    turrets: array<vec4<f32>, 8>,
    // A portal's plane from the camera: what lies past it is in the other world.
    clip: vec4<f32>,
}
@group(0) @binding(0) var<uniform> globals: Globals;
@group(0) @binding(1) var<uniform> ship: Ship;

struct In {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) material: u32,
    @location(3) slide: vec3<f32>,
    @location(4) door: vec3<f32>,
}
struct Out {
    @builtin(position) clip: vec4<f32>,
    @location(0) local: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) relative: vec3<f32>,
    @location(3) @interpolate(flat) material: u32,
}

// Elevated about X, then turned about Y, the way the ship itself turns.
fn turned(v: vec3<f32>, turn: f32, elevation: f32) -> vec3<f32> {
    let raised = vec3<f32>(
        v.x,
        v.y * cos(elevation) + v.z * sin(elevation),
        v.z * cos(elevation) - v.y * sin(elevation),
    );
    return vec3<f32>(
        raised.x * cos(turn) + raised.z * sin(turn),
        raised.y,
        raised.z * cos(turn) - raised.x * sin(turn),
    );
}

@vertex fn vs(in: In) -> Out {
    var out: Out;
    var position = in.position;
    var normal = in.normal;
    if in.material == 23u {
        let aim = ship.turrets[u32(in.slide.x) - 1u];
        let pivot = in.door + vec3<f32>(0.0, 1.1, 0.0);
        position = pivot + turned(position - pivot, aim.x, aim.y * in.slide.y);
        normal = turned(normal, aim.x, aim.y * in.slide.y);
    } else if dot(in.slide, in.slide) > 0.0 {
        // A door opens for whoever comes near it.
        let turn = mat3x3<f32>(ship.rotation[0].xyz, ship.rotation[1].xyz, ship.rotation[2].xyz);
        let eye = transpose(turn) * (-ship.offset.xyz);
        position += in.slide * (1.0 - smoothstep(3.0, 5.0, distance(eye, in.door)));
    }
    let relative = (ship.rotation * vec4<f32>(position, 1.0)).xyz + ship.offset.xyz;
    out.clip = globals.view_proj * vec4<f32>(relative, 1.0);
    out.local = position;
    out.normal = normal;
    out.relative = relative;
    out.material = in.material;
    return out;
}

fn hash(p: vec2<f32>) -> f32 {
    return fract(sin(dot(p, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

// 1 inside a panel, 0 on the seam between panels, fading out with distance
// before the seam gets thinner than a pixel.
fn seams(uv: vec2<f32>, size: f32) -> f32 {
    let w = fwidth(uv);
    let d = abs(fract(uv / size + 0.5) - 0.5) * size;
    let line = smoothstep(vec2<f32>(0.05), vec2<f32>(0.12) + w, d);
    let fade = clamp(1.0 - max(w.x, w.y) / (size * 0.3), 0.0, 1.0);
    return mix(1.0, min(line.x, line.y), fade);
}

// The two coordinates running along a face.
fn surface(local: vec3<f32>, normal: vec3<f32>) -> vec2<f32> {
    if abs(normal.y) > 0.6 { return local.xz; }
    if abs(normal.x) > 0.6 { return local.zy; }
    return local.xy;
}

fn fog_share(d: f32, start: f32, end: f32) -> f32 {
    return clamp((d - start) / max(end - start, 0.001), 0.0, 1.0);
}

fn base_color(material: u32) -> vec3<f32> {
    switch material {
        case 0u: { return vec3<f32>(0.20, 0.22, 0.26); }
        case 1u: { return vec3<f32>(0.13, 0.15, 0.19); }
        default: { return vec3<f32>(0.30, 0.33, 0.37); }
    }
}

fn lit(color: vec3<f32>, normal: vec3<f32>) -> vec3<f32> {
    // Never as dark as the sky: the End and the Nether have no sun at all, and
    // the ship carries its own running lights.
    let day = clamp(1.0 - globals.misc.x, 0.5, 1.0);
    let sun = max(dot(normal, normalize(globals.sun.xyz)), 0.0);
    let sky = (normal.y * 0.5 + 0.5) * 0.55;
    return color * ((0.34 + sky + sun * 0.75) * day);
}

// Rows of small lit windows along the hull's sides; a far side keeps their
// average glow instead of shimmering.
fn windows(local: vec3<f32>) -> f32 {
    let cell = vec2<f32>(local.z / 1.5, local.y / 1.6);
    let w = fwidth(cell);
    let spot = fract(cell);
    let on = step(0.7, hash(floor(cell))) * step(0.2, spot.x) * step(spot.x, 0.8)
        * step(0.3, spot.y) * step(spot.y, 0.7);
    return mix(on, 0.09, clamp(max(w.x, w.y) * 1.6, 0.0, 1.0));
}

fn finish(color: vec3<f32>, in: Out, emission: f32) -> vec3<f32> {
    let spherical = length(in.relative);
    let cylindrical = max(length(in.relative.xz), abs(in.relative.y));
    let f = max(fog_share(spherical, globals.fog.x, globals.fog.y),
                fog_share(cylindrical, globals.fog.z, globals.fog.w));
    return mix(color, globals.fog_color.rgb, f * globals.fog_color.a * (1.0 - emission * 0.7) * ship.glow.z);
}

// The colour of the light in each part of the ship.
fn room_light(p: vec3<f32>) -> vec3<f32> {
    let side = abs(p.x) > 2.75;
    if p.z > 39.75 { return vec3<f32>(0.72, 0.88, 1.0); }
    if p.z > 23.0 && side {
        if p.x > 0.0 { return vec3<f32>(1.0, 0.84, 0.64); }
        return vec3<f32>(1.0, 0.9, 0.72);
    }
    if p.z > 1.5 && side { return vec3<f32>(1.0, 0.52, 0.38); }
    if p.z > -7.25 && side {
        if p.x > 0.0 { return vec3<f32>(1.0, 0.82, 0.5); }
        return vec3<f32>(0.9, 1.0, 1.0);
    }
    if p.z > -30.25 && p.z < -7.75 { return vec3<f32>(0.42, 1.0, 0.86); }
    if p.z < -43.0 { return vec3<f32>(1.0, 0.86, 0.62); }
    return vec3<f32>(0.78, 0.9, 1.0);
}

// The nearest of the lamps set out along the ceilings, every six blocks.
fn lamp_near(p: vec3<f32>) -> vec3<f32> {
    let spot = round(p.xz / 6.0 + 0.001) * 6.0;
    return vec3<f32>(spot.x, 1.6, spot.y);
}

fn lamplight(p: vec3<f32>, normal: vec3<f32>) -> f32 {
    let to = lamp_near(p) - p;
    let facing = dot(normalize(to), normal) * 0.6 + 0.4;
    return max(facing, 0.0) / (1.0 + dot(to, to) * 0.028);
}

// Corners and the foot of a wall sit in shadow.
fn shadow(p: vec3<f32>, normal: vec3<f32>) -> f32 {
    let height = p.y + 4.0;
    let floor_side = mix(smoothstep(0.0, 1.3, height), 1.0, step(0.5, abs(normal.y)));
    let ceiling_side = mix(1.0 - 0.45 * smoothstep(0.7, 2.0, p.y), 1.0, step(0.5, abs(normal.y)));
    return mix(0.55, 1.0, floor_side) * ceiling_side;
}

// A working display: a wall of small panels, each showing one instrument.
fn display(uv: vec2<f32>, seed: f32, tint: vec3<f32>) -> vec3<f32> {
    let t = ship.glow.y;
    let f = fract(uv);
    let pick = hash(floor(uv) + seed * 9.0);
    if min(min(f.x, f.y), min(1.0 - f.x, 1.0 - f.y)) < 0.05 {
        return tint * 0.02;
    }
    let c = (f - 0.5) * 2.0;
    // A radar: rings, a sweep and what it has found.
    if pick < 0.25 {
        let r = length(c);
        let sweep = fract(atan2(c.y, c.x) / 6.2832 + t * 0.2);
        let rings = step(0.88, fract(r * 3.0));
        let blip = step(0.97, hash(floor(f * 11.0) + pick));
        return tint * step(r, 0.95) * (0.05 + 0.16 * rings + 0.75 * pow(sweep, 7.0) + blip * sweep);
    }
    // A trace over a grid.
    if pick < 0.5 {
        let wave = 0.5 + 0.32 * sin(f.x * 9.0 + t * (1.0 + pick * 4.0)) * sin(f.x * 3.0 - t * 0.7 + pick * 30.0);
        let trace = 1.0 - smoothstep(0.012, 0.03, abs(f.y - wave));
        let grid = max(step(0.92, fract(f.x * 5.0)), step(0.92, fract(f.y * 4.0)));
        return tint * (0.04 + 0.08 * grid + 0.85 * trace);
    }
    // Levels rising and falling.
    if pick < 0.75 {
        let column = floor(f.x * 8.0);
        let level = 0.25 + 0.65 * (0.5 + 0.5 * sin(t * (0.6 + hash(vec2<f32>(column, pick))) + column * 1.7));
        let across = fract(f.x * 8.0);
        return tint * (0.04 + 0.7 * step(f.y, level) * step(0.16, across) * step(across, 0.84));
    }
    // Lines of readout.
    let row = floor(f.y * 7.0);
    let run = 0.25 + 0.6 * hash(vec2<f32>(row, pick));
    let lit = step(f.x, run) * step(0.3, fract(f.y * 7.0)) * step(0.5, hash(vec2<f32>(floor(f.x * 16.0 + t), row)) + 0.25);
    return tint * (0.04 + 0.62 * lit);
}

// Lit keys and dials on a desk's dark front.
fn studs(uv: vec2<f32>) -> vec3<f32> {
    let cell = floor(uv * 3.3);
    let spot = fract(uv * 3.3) - 0.5;
    let on = step(0.72, hash(cell)) * step(length(spot), 0.2);
    let blink = 0.65 + 0.35 * sin(ship.glow.y * (1.0 + 2.0 * hash(cell + 3.0)));
    return mix(vec3<f32>(1.0, 0.65, 0.2), vec3<f32>(0.3, 1.0, 0.8), step(0.5, hash(cell + 9.0))) * on * blink;
}

// Rooms light themselves: the sun never reaches them.
fn interior(in: Out) -> vec3<f32> {
    let p = in.local;
    let n = in.normal;
    let uv = surface(p, n);
    let tint = room_light(p);
    let seed = hash(floor(p.xz / 7.0));
    var albedo = vec3<f32>(0.3);
    var emit = vec3<f32>(0.0);
    switch in.material {
        // Deck plates, a shade apart, and a sheen under the lamps.
        case 7u: {
            let plate = hash(floor(uv / 2.0));
            albedo = vec3<f32>(0.2, 0.215, 0.24) * (0.82 + plate * 0.28) * (0.6 + 0.4 * seams(uv, 2.0));
        }
        // Walls: pale panels above a dark band, with a lit line between.
        case 8u: {
            let upper = vec3<f32>(0.5, 0.53, 0.57) * (0.7 + 0.3 * seams(uv, 3.0));
            let lower = vec3<f32>(0.19, 0.21, 0.25) * (0.8 + 0.2 * seams(uv, 1.5));
            albedo = mix(lower, upper, step(-2.7, p.y));
            emit = tint * (1.0 - smoothstep(0.03, 0.07, abs(p.y + 2.7))) * 0.9;
        }
        // Ceiling plates with the lamps let into them.
        case 9u: {
            albedo = vec3<f32>(0.16, 0.17, 0.2) * (0.7 + 0.3 * seams(uv, 3.0));
            let from_lamp = abs(p.xz - lamp_near(p).xz);
            let panel = (1.0 - smoothstep(1.0, 1.1, from_lamp.x)) * (1.0 - smoothstep(0.3, 0.38, from_lamp.y));
            emit = tint * panel * 1.2;
        }
        // Desks: a tilted top is a display, the rest dark casing with keys.
        case 10u: {
            albedo = vec3<f32>(0.09, 0.11, 0.15) * (0.7 + 0.3 * seams(uv, 1.0));
            if abs(n.y) > 0.05 && abs(n.y) < 0.98 {
                emit = display(uv * 1.3, seed, vec3<f32>(0.3, 0.85, 1.0));
            } else if abs(n.y) < 0.05 {
                emit = studs(uv);
            }
        }
        case 11u: {
            albedo = vec3<f32>(0.02, 0.03, 0.04);
            let warm = step(0.72, seed);
            emit = display(uv * 0.85, seed, mix(vec3<f32>(0.25, 0.85, 1.0), vec3<f32>(1.0, 0.7, 0.3), warm));
        }
        case 12u: {
            albedo = vec3<f32>(0.3, 0.32, 0.35) * (0.78 + 0.22 * seams(uv, 1.0)) * (0.92 + 0.08 * hash(floor(uv * 8.0)));
        }
        case 13u: {
            let stripe = step(0.5, fract((uv.x + uv.y) * 0.8));
            albedo = mix(vec3<f32>(0.05, 0.05, 0.06), vec3<f32>(0.85, 0.62, 0.08), stripe);
        }
        // Crates: a painted shell with a pale band and a stencilled mark.
        case 14u: {
            let which = hash(floor((p.xz + vec2<f32>(0.3)) / 5.0) + floor(p.y / 2.0 + 2.0) * 3.0);
            var paint = vec3<f32>(0.32, 0.36, 0.25);
            if which > 0.66 {
                paint = vec3<f32>(0.5, 0.26, 0.12);
            } else if which > 0.33 {
                paint = vec3<f32>(0.2, 0.3, 0.42);
            }
            let band = 1.0 - smoothstep(0.1, 0.13, abs(fract(p.y / 2.0) - 0.5));
            albedo = mix(paint * (0.7 + 0.3 * seams(uv, 1.0)), vec3<f32>(0.75, 0.72, 0.62), band * 0.55);
        }
        case 15u: { albedo = vec3<f32>(0.6, 0.62, 0.62); }
        // Pipes, banded at their joints.
        case 16u: {
            let run = max(uv.x, uv.y);
            albedo = vec3<f32>(0.44, 0.3, 0.2) * (0.72 + 0.28 * step(0.08, fract(run / 3.0)));
        }
        case 17u: {
            albedo = vec3<f32>(0.2, 0.25, 0.4) * (0.8 + 0.2 * seams(uv, 0.45));
        }
        // Open floor mesh, dark under the bars.
        case 19u: {
            let bars = abs(fract(uv * 3.0) - 0.5);
            let hole = step(max(bars.x, bars.y), 0.32);
            albedo = mix(vec3<f32>(0.3, 0.32, 0.34), vec3<f32>(0.035, 0.04, 0.05), hole);
        }
        case 20u: {
            let weave = 0.92 + 0.08 * sin(uv.x * 30.0) * sin(uv.y * 30.0);
            albedo = mix(vec3<f32>(0.2, 0.3, 0.46), vec3<f32>(0.72, 0.72, 0.68), step(0.45, seed)) * weave;
        }
        case 21u: { return tint * 0.98; }
        // Doors: brushed steel leaves with a lit bar across.
        case 22u: {
            albedo = vec3<f32>(0.55, 0.57, 0.6) * (0.85 + 0.15 * seams(uv, 1.5));
            emit = tint * (1.0 - smoothstep(0.03, 0.06, abs(p.y + 2.3))) * 0.8;
            albedo = mix(albedo, vec3<f32>(0.85, 0.62, 0.08), step(abs(p.y + 3.7), 0.12) * step(0.5, fract((uv.x + uv.y) * 0.8)));
        }
        default: {}
    }
    let core = vec3<f32>(abs(p.x) - 13.0, min(p.y + 2.0, 0.0), p.z + 19.0);
    let reactor = vec3<f32>(0.1, 0.6, 0.52) * 3.0 / (1.0 + dot(core, core) * 0.03)
        * (0.8 + 0.2 * sin(ship.glow.y * 3.0)) * step(p.z, -7.75) * step(-30.25, p.z);
    let light = tint * (0.34 + 1.15 * lamplight(p, n)) * shadow(p, n) + reactor;
    return albedo * light + emit;
}

@fragment fn fs(in: Out) -> @location(0) vec4<f32> {
    if dot(ship.clip.xyz, in.relative) > ship.clip.w {
        discard;
    }
    let cold = vec3<f32>(0.45, 0.95, 1.0);
    let normal = normalize((ship.rotation * vec4<f32>(in.normal, 0.0)).xyz);
    if in.material == 23u {
        let plates = vec3<f32>(0.25, 0.28, 0.32) * (0.75 + 0.25 * seams(surface(in.local, in.normal), 0.8));
        return vec4<f32>(finish(lit(plates, normal), in, 0.0), 1.0);
    }
    if in.material >= 7u {
        return vec4<f32>(interior(in), 1.0);
    }
    if in.material == 3u {
        let pulse = 0.9 + 0.1 * sin(ship.glow.y * 2.0 + in.local.z * 0.08);
        return vec4<f32>(finish(cold * pulse, in, 1.0), 1.0);
    }
    if in.material == 4u {
        // Bands of energy climbing a ribbed core.
        let flow = 0.5 + 0.5 * sin(in.local.y * 2.2 - ship.glow.y * 4.0);
        let ribs = 0.45 + 0.55 * seams(surface(in.local, in.normal), 2.0);
        let pulse = 0.8 + 0.2 * sin(ship.glow.y * 3.0);
        let energy = mix(vec3<f32>(0.02, 0.3, 0.28), vec3<f32>(0.6, 1.0, 0.92), flow * flow);
        return vec4<f32>(energy * ribs * pulse, 1.0);
    }
    if in.material == 5u {
        let power = 0.72 + 0.28 * ship.glow.x;
        let flicker = 0.96 + 0.04 * sin(ship.glow.y * 37.0);
        let bands = 0.9 + 0.1 * sin(surface(in.local, in.normal).x * 2.2);
        let heart = mix(vec3<f32>(0.3, 0.72, 1.0), vec3<f32>(0.9, 0.98, 1.0), ship.glow.x);
        return vec4<f32>(finish(heart * power * flicker * bands * 1.25, in, 1.0), 1.0);
    }
    let uv = surface(in.local, in.normal);
    let big = hash(floor(uv / 9.0));
    let small = hash(floor(uv / 3.0) + 7.0);
    var color = base_color(in.material) * (0.82 + big * 0.26 + small * 0.1);
    color *= 0.55 + 0.45 * seams(uv, 9.0);
    color *= 0.8 + 0.2 * seams(uv, 3.0);
    var shaded = lit(color, normal);
    var emission = 0.0;
    if abs(in.normal.x) > 0.5 && in.material == 0u {
        let window = windows(in.local) * (0.55 + 0.45 * hash(floor(in.local.zz / 20.0)));
        shaded += vec3<f32>(0.75, 0.9, 1.0) * window * 0.8;
        emission = window;
        let seam = 1.0 - smoothstep(0.08, 0.2 + fwidth(in.local.y), abs(in.local.y + 7.0));
        shaded += cold * seam;
        emission = max(emission, seam);
    }
    return vec4<f32>(finish(shaded, in, emission), 1.0);
}

@fragment fn fs_glass(in: Out) -> @location(0) vec4<f32> {
    if dot(ship.clip.xyz, in.relative) > ship.clip.w {
        discard;
    }
    if in.material == 18u {
        // A hologram: bright slices of light with air between them.
        let slice = 0.35 + 0.65 * step(0.5, fract(in.local.y * 6.0 - ship.glow.y * 0.8));
        return vec4<f32>(vec3<f32>(0.35, 0.9, 1.0) * slice, 0.28 * slice);
    }
    let normal = normalize((ship.rotation * vec4<f32>(in.normal, 0.0)).xyz);
    let view = normalize(in.relative);
    let edge = pow(1.0 - abs(dot(view, normal)), 3.0);
    let sky = mix(vec3<f32>(0.05, 0.1, 0.14), globals.sky_color.rgb, 0.35 + edge * 0.5);
    return vec4<f32>(finish(sky + vec3<f32>(0.1, 0.3, 0.35), in, 0.4), 0.55 + edge * 0.4);
}

struct BoltIn {
    @location(0) position: vec3<f32>,
    @location(1) across: vec2<f32>,
    @location(2) color: vec4<f32>,
}
struct BoltOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) across: vec2<f32>,
    @location(1) color: vec4<f32>,
}

@vertex fn vs_bolt(in: BoltIn) -> BoltOut {
    var out: BoltOut;
    out.clip = globals.view_proj * vec4<f32>(in.position, 1.0);
    out.across = in.across;
    out.color = in.color;
    return out;
}

// A spiral with a burning eye. It is turned by turning its quad.
@fragment fn fs_swirl(in: BoltOut) -> @location(0) vec4<f32> {
    let reach = length(in.across);
    if reach >= 1.0 {
        discard;
    }
    let angle = atan2(in.across.y, in.across.x);
    let arms = 0.5 + 0.5 * sin(angle * 3.0 + log(reach + 0.03) * 7.0);
    let fine = 0.5 + 0.5 * sin(angle * 11.0 - log(reach + 0.03) * 13.0);
    let edge = 1.0 - smoothstep(0.55, 1.0, reach);
    let eye = exp(-reach * reach * 40.0);
    let body = pow(arms, 3.0) * (0.6 + 0.4 * fine) * edge;
    let light = in.color.rgb * body * 0.9 + vec3<f32>(0.5, 0.25, 0.8) * eye;
    return vec4<f32>(light * in.color.a, 0.0);
}

// Light only adds: a soft body round a white-hot core.
@fragment fn fs_bolt(in: BoltOut) -> @location(0) vec4<f32> {
    let d = dot(in.across, in.across);
    let body = exp(-d * 5.0) - exp(-5.0);
    let core = exp(-d * 45.0);
    return vec4<f32>((in.color.rgb * body + vec3<f32>(core)) * in.color.a, 0.0);
}
"#;
}
pub mod astral_ship {
    use super::astral_hull::{
        BOLT_VERTICES, Bolt, BoltVertex, HullVertex, Swirl, bolt_vertices,
        furniture_vertices, hull_vertices, interior_vertices, swirl_vertices,
        turret_vertices,
    };
    use super::astral_layout::{Material, ShipLayout};
    use super::astral_shader::SHADER;
    use super::{Frame, Renderer};
    use glam::{DQuat, DVec3, Mat4};
    use std::cell::{Cell, RefCell};
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct Uniform {
        rotation: [[f32; 4]; 4],
        offset: [f32; 4],
        glow: [f32; 4],
        turrets: [[f32; 4]; 8],
        clip: [f32; 4],
    }
    /// Where to draw the ship this frame.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct ShipView {
        pub position: DVec3,
        pub rotation: DQuat,
        /// The ship point the camera is fixed to while aboard: the ship is drawn
        /// around the camera, so it cannot jitter against the view.
        pub anchor: Option<DVec3>,
        /// Engine power, 0 to 1.
        pub power: f32,
        /// Whether the air's fog reaches the ship. The pilot's camera stands further
        /// back than a short render distance's fog, and must still see the ship.
        pub fog: bool,
        /// Each turret's turn and elevation, in radians.
        pub turrets: [[f32; 2]; 8],
    }
    struct Gpu {
        pipeline: wgpu::RenderPipeline,
        glass: wgpu::RenderPipeline,
        bolt: wgpu::RenderPipeline,
        swirl: wgpu::RenderPipeline,
        bolts: wgpu::Buffer,
        bolts_used: u32,
        swirl_used: u32,
        vertices: wgpu::Buffer,
        solid: u32,
        total: u32,
        uniform: wgpu::Buffer,
        group: wgpu::BindGroup,
        /// The renderer's globals this was built on: a new renderer means a new buffer.
        globals: wgpu::Buffer,
    }
    /// Which of the two renderers the next draw belongs to.
    #[derive(Clone, Copy, PartialEq)]
    enum Armed {
        Not,
        Main,
        Second,
    }
    thread_local! {
        static VIEW : Cell < Option < ShipView >> = const { Cell::new(None) }; static GPU
        : RefCell < Option < Gpu >> = const { RefCell::new(None) }; #[doc =
        " The same for the renderer of a portal's far side, on its own globals."] static
        SECOND : RefCell < Option < Gpu >> = const { RefCell::new(None) }; #[doc =
        " Set just before that renderer draws: what takes the ship over there."] static
        SECOND_SHIFT : Cell < Option < DVec3 >> = const { Cell::new(None) }; static
        SKIP_SECOND : Cell < bool > = const { Cell::new(false) }; static ARMED : Cell <
        Armed > = const { Cell::new(Armed::Not) }; static CHASE : Cell < Option < DVec3
        >> = const { Cell::new(None) }; static FAR_LEAD : Cell < Option < [f64; 2] >> =
        const { Cell::new(None) }; static BOLTS : RefCell < Vec < Bolt >> = const {
        RefCell::new(Vec::new()) }; static SWIRL : Cell < Option < Swirl >> = const {
        Cell::new(None) }; #[doc =
        " What the light of the frame is drawn from, once the hull is down."] static
        LIGHT : Cell < Armed > = const { Cell::new(Armed::Not) }; #[doc =
        " A portal the ship is flying into: a point on its plane, and the way through."]
        static CLIP : Cell < Option < (DVec3, DVec3) >> = const { Cell::new(None) };
    }
    pub fn set_view(view: Option<ShipView>) {
        VIEW.set(view);
    }
    /// This frame's shots.
    pub fn set_bolts(bolts: Vec<Bolt>) {
        BOLTS.set(bolts);
    }
    /// The portal plane the hull ends at this frame, if it is flying through one.
    pub fn set_clip(clip: Option<(DVec3, DVec3)>) {
        CLIP.set(clip);
    }
    /// The next render is of a portal's far side, where the ship stands this far off.
    pub fn set_second_shift(shift: DVec3) {
        SECOND_SHIFT.set(Some(shift));
    }
    /// The next nested render must not draw the ship at all.
    pub fn skip_second() {
        SKIP_SECOND.set(true);
    }
    pub fn clear_skip_second() {
        SKIP_SECOND.set(false);
    }
    /// The renderer of the far side has gone, and what was built on it.
    pub fn forget_second() {
        SECOND.with_borrow_mut(|slot| *slot = None);
        SECOND_SHIFT.set(None);
        SKIP_SECOND.set(false);
    }
    /// The spiral behind a ship gathering a jump, if it is.
    pub fn set_swirl(swirl: Option<Swirl>) {
        SWIRL.set(swirl);
    }
    /// Where the pilot's camera stands this frame, if it is on.
    pub fn set_chase(camera: Option<DVec3>) {
        CHASE.set(camera);
    }
    /// The x and z offset of the far terrain's window from the player, on while a light dash runs.
    pub fn set_far_lead(lead: Option<[f64; 2]>) {
        FAR_LEAD.set(lead);
    }
    pub fn far_lead() -> Option<[f64; 2]> {
        FAR_LEAD.get()
    }
    /// The game's own camera, moved out to the pilot's. False if that is not on.
    pub fn place_camera(position: &mut [f64; 3]) -> bool {
        let camera = CHASE.get();
        if let Some(camera) = camera {
            *position = camera.to_array();
        }
        camera.is_some()
    }
    fn pipeline(
        main: &Renderer,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
        glass: bool,
    ) -> wgpu::RenderPipeline {
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Uint32, 3 => Float32x3, 4 => Float32x3
        ];
        main.device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("Astral ship"),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: shader,
                        entry_point: Some("vs"),
                        compilation_options: Default::default(),
                        buffers: &[
                            Some(wgpu::VertexBufferLayout {
                                array_stride: std::mem::size_of::<HullVertex>() as u64,
                                step_mode: wgpu::VertexStepMode::Vertex,
                                attributes: &attributes,
                            }),
                        ],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        cull_mode: Some(wgpu::Face::Back),
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(!glass),
                        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: shader,
                        entry_point: Some(if glass { "fs_glass" } else { "fs" }),
                        compilation_options: Default::default(),
                        targets: &[
                            Some(wgpu::ColorTargetState {
                                format: main.config.format.remove_srgb_suffix(),
                                blend: glass.then_some(wgpu::BlendState::ALPHA_BLENDING),
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                        ],
                    }),
                    multiview_mask: None,
                    cache: None,
                },
            )
    }
    /// Shots are light: they add to what is behind them and hide nothing.
    fn bolt_pipeline(
        main: &Renderer,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
        fragment: &str,
    ) -> wgpu::RenderPipeline {
        let attributes = wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x2, 2 => Float32x4
        ];
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        main.device
            .create_render_pipeline(
                &wgpu::RenderPipelineDescriptor {
                    label: Some("Astral bolts"),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module: shader,
                        entry_point: Some("vs_bolt"),
                        compilation_options: Default::default(),
                        buffers: &[
                            Some(wgpu::VertexBufferLayout {
                                array_stride: std::mem::size_of::<BoltVertex>() as u64,
                                step_mode: wgpu::VertexStepMode::Vertex,
                                attributes: &attributes,
                            }),
                        ],
                    },
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        ..Default::default()
                    },
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: wgpu::TextureFormat::Depth32Float,
                        depth_write_enabled: Some(false),
                        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: shader,
                        entry_point: Some(fragment),
                        compilation_options: Default::default(),
                        targets: &[
                            Some(wgpu::ColorTargetState {
                                format: main.config.format.remove_srgb_suffix(),
                                blend: Some(wgpu::BlendState {
                                    color: add,
                                    alpha: add,
                                }),
                                write_mask: wgpu::ColorWrites::ALL,
                            }),
                        ],
                    }),
                    multiview_mask: None,
                    cache: None,
                },
            )
    }
    fn build(main: &Renderer) -> Gpu {
        let device = &main.device;
        let uniform_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let bindings = device
            .create_bind_group_layout(
                &wgpu::BindGroupLayoutDescriptor {
                    label: Some("Astral ship"),
                    entries: &[uniform_entry(0), uniform_entry(1)],
                },
            );
        let layout = device
            .create_pipeline_layout(
                &wgpu::PipelineLayoutDescriptor {
                    label: Some("Astral ship"),
                    bind_group_layouts: &[Some(&bindings)],
                    ..Default::default()
                },
            );
        let shader = device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("Astral ship"),
                source: wgpu::ShaderSource::Wgsl(SHADER.into()),
            });
        let ship_layout = ShipLayout::cruiser();
        let mut mesh = hull_vertices(&ship_layout);
        mesh.extend(interior_vertices(&ship_layout));
        mesh.extend(furniture_vertices(&ship_layout));
        mesh.extend(turret_vertices(&ship_layout));
        let clear = |v: &HullVertex| {
            v.material == Material::Glass as u32 || v.material == Material::Holo as u32
        };
        mesh.sort_by_key(clear);
        let solid = mesh.iter().take_while(|v| !clear(v)).count() as u32;
        let vertices = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Astral ship hull"),
                    size: std::mem::size_of_val(mesh.as_slice()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        main.queue.write_buffer(&vertices, 0, bytemuck::cast_slice(&mesh));
        let uniform = device
            .create_buffer(
                &wgpu::BufferDescriptor {
                    label: Some("Astral ship"),
                    size: std::mem::size_of::<Uniform>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                },
            );
        let group = device
            .create_bind_group(
                &wgpu::BindGroupDescriptor {
                    label: Some("Astral ship"),
                    layout: &bindings,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: main.globals.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: uniform.as_entire_binding(),
                        },
                    ],
                },
            );
        Gpu {
            pipeline: pipeline(main, &layout, &shader, false),
            glass: pipeline(main, &layout, &shader, true),
            bolt: bolt_pipeline(main, &layout, &shader, "fs_bolt"),
            swirl: bolt_pipeline(main, &layout, &shader, "fs_swirl"),
            bolts: device
                .create_buffer(
                    &wgpu::BufferDescriptor {
                        label: Some("Astral bolts"),
                        size: (BOLT_VERTICES * std::mem::size_of::<BoltVertex>()) as u64,
                        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    },
                ),
            bolts_used: 0,
            swirl_used: 0,
            vertices,
            solid,
            total: mesh.len() as u32,
            uniform,
            group,
            globals: main.globals.clone(),
        }
    }
    /// Before the main renderer draws: this frame's transform.
    pub fn before_main(main: &mut Renderer, frame: &Frame<'_>) {
        ARMED.set(Armed::Not);
        if SKIP_SECOND.replace(false) {
            SECOND_SHIFT.take();
            return;
        }
        let shift = SECOND_SHIFT.take();
        let view = VIEW.get();
        let Some(view) = view.filter(|_| !frame.title) else {
            return;
        };
        let slots = if shift.is_some() { &SECOND } else { &GPU };
        slots
            .with_borrow_mut(|slot| {
                if slot.as_ref().is_none_or(|gpu| gpu.globals != main.globals) {
                    *slot = Some(build(main));
                }
                let Some(gpu) = slot else {
                    return;
                };
                let offset = match view.anchor {
                    Some(anchor) => -(view.rotation * anchor),
                    None => view.position + shift.unwrap_or(DVec3::ZERO) - frame.camera,
                };
                let clip = CLIP
                    .get()
                    .filter(|_| shift.is_none())
                    .map_or(
                        [0.0, 0.0, 0.0, 1.0],
                        |(at, way)| {
                            let distance = way.dot(at - frame.camera);
                            [way.x as f32, way.y as f32, way.z as f32, distance as f32]
                        },
                    );
                let uniform = Uniform {
                    rotation: Mat4::from_quat(view.rotation.as_quat())
                        .to_cols_array_2d(),
                    offset: [offset.x as f32, offset.y as f32, offset.z as f32, 0.0],
                    glow: [
                        view.power,
                        frame.game_time / 20.0,
                        if view.fog { 1.0 } else { 0.0 },
                        0.0,
                    ],
                    turrets: view
                        .turrets
                        .map(|[turn, elevation]| [turn, elevation, 0.0, 0.0]),
                    clip,
                };
                main.queue.write_buffer(&gpu.uniform, 0, bytemuck::bytes_of(&uniform));
                let mut light = if shift.is_some() {
                    Vec::new()
                } else {
                    BOLTS.with_borrow(|bolts| bolt_vertices(bolts, frame.camera))
                };
                gpu.bolts_used = light.len() as u32;
                if let Some(swirl) = SWIRL.get().filter(|_| shift.is_none()) {
                    light.extend(swirl_vertices(&swirl, frame.camera));
                }
                gpu.swirl_used = light.len() as u32 - gpu.bolts_used;
                main.queue.write_buffer(&gpu.bolts, 0, bytemuck::cast_slice(&light));
                ARMED.set(if shift.is_some() { Armed::Second } else { Armed::Main });
            });
    }
    /// In the world pass, after the opaque terrain and entities.
    pub fn draw(pass: &mut wgpu::RenderPass<'_>) {
        let armed = ARMED.replace(Armed::Not);
        LIGHT.set(armed);
        let slots = match armed {
            Armed::Not => return,
            Armed::Main => &GPU,
            Armed::Second => &SECOND,
        };
        slots
            .with_borrow(|slot| {
                if let Some(gpu) = slot {
                    pass.set_bind_group(0, &gpu.group, &[]);
                    pass.set_vertex_buffer(0, gpu.vertices.slice(..));
                    pass.set_pipeline(&gpu.pipeline);
                    pass.draw(0..gpu.solid, 0..1);
                    pass.set_pipeline(&gpu.glass);
                    pass.draw(gpu.solid..gpu.total, 0..1);
                }
            });
    }
    /// Last in the world pass: the light of the guns and of a jump, over a veil too.
    pub fn draw_light(pass: &mut wgpu::RenderPass<'_>) {
        let slots = match LIGHT.replace(Armed::Not) {
            Armed::Not => return,
            Armed::Main => &GPU,
            Armed::Second => &SECOND,
        };
        slots
            .with_borrow(|slot| {
                if let Some(gpu) = slot {
                    if gpu.bolts_used + gpu.swirl_used == 0 {
                        return;
                    }
                    pass.set_bind_group(0, &gpu.group, &[]);
                    pass.set_vertex_buffer(0, gpu.bolts.slice(..));
                    pass.set_pipeline(&gpu.bolt);
                    pass.draw(0..gpu.bolts_used, 0..1);
                    pass.set_pipeline(&gpu.swirl);
                    pass.draw(gpu.bolts_used..gpu.bolts_used + gpu.swirl_used, 0..1);
                }
            });
    }
}
