//! A resource pack's `core/lightmap.fsh` (`RenderPipelines.LIGHTMAP`: `core/screenquad.vsh` and
//! `core/lightmap.fsh` drawn into the 16 x 16 lightmap): Fullbright packs and other lighting
//! packs. Without one, `gfx.rs` `update_lightmap` computes vanilla's lightmap on the CPU.

use std::path::Path;
use std::sync::Arc;

use horizon_shaders::{CoreProgram, Glue};

/// screenquad.vsh has no vertex inputs. GL draws row 0 of a texture at clip y = -1, wgpu at
/// y = 1: the flip keeps sky level 0 in row 0, where the CPU lightmap has it.
const GLUE: Glue = Glue {
    inputs: &[],
    prelude: "",
    setup: "",
    finish: "gl_Position.y = -gl_Position.y;",
    vertex_id: "gl_VertexIndex",
};

const VERTEX: &str = "assets/minecraft/shaders/core/screenquad.vsh";
const FRAGMENT: &str = "assets/minecraft/shaders/core/lightmap.fsh";
/// Vanilla 26.3's screenquad.vsh, for game files that lack it.
const SCREENQUAD: &str = "#version 330\nlayout(location = 0) out vec2 texCoord;\nvoid main() {\n    \
    vec2 uv = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2);\n    \
    gl_Position = vec4(uv * vec2(2, 2) + vec2(-1, -1), 0, 1);\n    texCoord = uv;\n}\n";

/// The packs' lightmap shader over `defaults` (the game's own resources), when a pack replaces
/// `lightmap.fsh`.
pub fn load(root: &Path, defaults: &Path) -> Option<Arc<CoreProgram>> {
    if root == defaults {
        return None;
    }
    let read = |base: &Path, path: &str| std::fs::read_to_string(base.join(path)).ok();
    let fragment = read(root, FRAGMENT).filter(|text| read(defaults, FRAGMENT).as_ref() != Some(text))?;
    let vertex = read(root, VERTEX)
        .or_else(|| read(defaults, VERTEX))
        .unwrap_or_else(|| SCREENQUAD.to_owned());
    let include = |id: &str| {
        let (namespace, path) = id.split_once(':')?;
        let path = format!("assets/{namespace}/{path}");
        read(root, &path).or_else(|| read(defaults, &path))
    };
    match horizon_shaders::translate_core(&vertex, &fragment, &[], &include, &GLUE) {
        Ok(program) => {
            log::info!("the resource pack's lightmap shader lights the world");
            Some(Arc::new(program))
        }
        Err(e) => {
            log::warn!("the resource pack's lightmap shader is not used: {e}");
            None
        }
    }
}

/// `LightmapInfo` as `LightmapTextureManager` fills it, from what the CPU lightmap uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightmapInfo {
    pub sky_factor: f32,
    pub block_factor: f32,
    pub night_vision: f32,
    pub darkness: f32,
    pub boss_darken: f32,
    pub brightness: f32,
    pub block_light_tint: [f32; 3],
    pub sky_light_color: [f32; 3],
    pub ambient_color: [f32; 3],
}

impl LightmapInfo {
    /// The std140 block (96 bytes).
    pub fn bytes(&self) -> [u8; 96] {
        let mut f = [0f32; 24];
        f[..6].copy_from_slice(&[
            self.sky_factor,
            self.block_factor,
            self.night_vision,
            self.darkness,
            self.boss_darken,
            self.brightness,
        ]);
        f[8..11].copy_from_slice(&self.block_light_tint);
        f[12..15].copy_from_slice(&self.sky_light_color);
        f[16..19].copy_from_slice(&self.ambient_color);
        // NightVisionColor: 0x999999.
        f[20..23].copy_from_slice(&[0.6; 3]);
        let mut out = [0u8; 96];
        for (i, v) in f.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        out
    }
}

/// The pipeline drawing into the lightmap.
pub struct PackLightmap {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
    uniform: wgpu::Buffer,
    /// The block last drawn with, so an unchanged lightmap isn't drawn again.
    pub last: Option<[u8; 96]>,
}

/// Where `LightmapInfo` sits in the uniform buffer; the other blocks (zeros) before it.
const INFO_OFFSET: u64 = 1024;

impl PackLightmap {
    pub fn new(device: &wgpu::Device, program: &CoreProgram) -> Option<Self> {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let module = |label, module: &naga::Module| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module.clone())),
            })
        };
        let vertex = module("Resource pack lightmap (vertex)", &program.vertex);
        let fragment = module("Resource pack lightmap (fragment)", &program.fragment);
        let info_binding = horizon_shaders::PIPELINE_BLOCKS[0].1;
        let bindings: Vec<(u32, u64, u64)> = horizon_shaders::BLOCKS
            .iter()
            .enumerate()
            .map(|(i, (_, b))| (*b, i as u64 * 256, 256))
            .chain([(info_binding, INFO_OFFSET, 96)])
            .collect();
        let entries: Vec<wgpu::BindGroupLayoutEntry> = bindings
            .iter()
            .map(|&(binding, _, _)| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            })
            .collect();
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Resource pack lightmap"),
            entries: &entries,
        });
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Resource pack lightmap uniforms"),
            size: INFO_OFFSET + 256,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let resources: Vec<wgpu::BindGroupEntry> = bindings
            .iter()
            .map(|&(binding, offset, size)| wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &uniform,
                    offset,
                    size: wgpu::BufferSize::new(size),
                }),
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Resource pack lightmap"),
            layout: &layout,
            entries: &resources,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Resource pack lightmap"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Resource pack lightmap"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &vertex,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &fragment,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        if let Some(e) = pollster::block_on(scope.pop()) {
            log::warn!("the resource pack's lightmap shader is not used: {e}");
            return None;
        }
        Some(Self {
            pipeline,
            group,
            uniform,
            last: None,
        })
    }

    /// Draws the lightmap into `target` (16 x 16, Rgba8Unorm) with `info`, unless it was already.
    pub fn draw(
        &mut self,
        uploads: &mut crate::gfx::upload::Uploads,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        info: &LightmapInfo,
    ) {
        let bytes = info.bytes();
        if self.last == Some(bytes) {
            return;
        }
        self.last = Some(bytes);
        uploads.buffer(encoder, &self.uniform, INFO_OFFSET, &bytes);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Resource pack lightmap"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lightmap.fsh laid out like vanilla 26.3's: the whole block, every field read.
    const LIKE_VANILLA: &str = "#version 330\n#extension GL_ARB_separate_shader_objects : require\n\
        layout(std140) uniform LightmapInfo {\n float SkyFactor; float BlockFactor; float NightVisionFactor;\n\
        float DarknessScale; float BossOverlayWorldDarkeningFactor; float BrightnessFactor;\n\
        vec3 BlockLightTint; vec3 SkyLightColor; vec3 AmbientColor; vec3 NightVisionColor;\n} lightmapInfo;\n\
        layout(location = 0) in vec2 texCoord;\nlayout(location = 0) out vec4 fragColor;\n\
        float level(float x) { return floor(x * 16) / 15; }\n\
        void main() {\n vec3 c = max(lightmapInfo.AmbientColor, lightmapInfo.NightVisionColor * lightmapInfo.NightVisionFactor);\n\
        c += lightmapInfo.SkyLightColor * level(texCoord.y) * lightmapInfo.SkyFactor;\n\
        c += lightmapInfo.BlockLightTint * level(texCoord.x) * lightmapInfo.BlockFactor;\n\
        c = mix(c, c * 0.5, lightmapInfo.BossOverlayWorldDarkeningFactor) - vec3(lightmapInfo.DarknessScale);\n\
        fragColor = vec4(clamp(c, 0.0, 1.0) * (1.0 + lightmapInfo.BrightnessFactor), 1.0);\n}\n";

    #[test]
    fn vanilla_and_fullbright_lightmaps_translate() {
        let none = |_: &str| None;
        horizon_shaders::translate_core(SCREENQUAD, LIKE_VANILLA, &[], &none, &GLUE).unwrap();
        let fullbright = "#version 330\nlayout(std140) uniform LightmapInfo {\n    float SkyFactor;\n} lightmapInfo;\n\
            layout(location = 0) in vec2 texCoord;\nlayout(location = 0) out vec4 fragColor;\n\
            void main() { fragColor = vec4(1.0); }\n";
        horizon_shaders::translate_core(SCREENQUAD, fullbright, &[], &none, &GLUE).unwrap();
    }

    #[test]
    fn the_block_is_std140() {
        let info = LightmapInfo {
            sky_factor: 1.0,
            block_factor: 2.0,
            night_vision: 0.0,
            darkness: 0.0,
            boss_darken: 0.0,
            brightness: 0.5,
            block_light_tint: [0.1, 0.2, 0.3],
            sky_light_color: [1.0; 3],
            ambient_color: [0.0; 3],
        };
        let b = info.bytes();
        let at = |i: usize| f32::from_le_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!((at(0), at(4), at(20)), (1.0, 2.0, 0.5));
        assert_eq!((at(32), at(40), at(48)), (0.1, 0.3, 1.0));
        assert_eq!(at(80), 0.6);
    }

    /// Draws `fragment` into a 16 x 16 lightmap on a real device and reads it back (none
    /// without a GPU).
    fn drawn(fragment: &str) -> Option<Vec<u8>> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle().with_env());
        let adapter = pollster::block_on(instance.request_adapter(&Default::default())).ok()?;
        let (device, queue) = pollster::block_on(adapter.request_device(&Default::default())).ok()?;
        let none = |_: &str| None;
        let program = horizon_shaders::translate_core(SCREENQUAD, fragment, &[], &none, &GLUE).unwrap();
        let mut pack = PackLightmap::new(&device, &program).expect("pipeline");
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let read = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 256 * 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut uploads = crate::gfx::upload::Uploads::new(&device);
        let mut encoder = device.create_command_encoder(&Default::default());
        let info = LightmapInfo {
            sky_factor: 1.0,
            block_factor: 1.0,
            night_vision: 0.0,
            darkness: 0.0,
            boss_darken: 0.0,
            brightness: 0.0,
            block_light_tint: [1.0; 3],
            sky_light_color: [1.0; 3],
            ambient_color: [0.0; 3],
        };
        pack.draw(&mut uploads, &mut encoder, &texture.create_view(&Default::default()), &info);
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &read,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: None,
                },
            },
            wgpu::Extent3d { width: 16, height: 16, depth_or_array_layers: 1 },
        );
        uploads.finish(&encoder);
        queue.submit([encoder.finish()]);
        read.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        let data = read.slice(..).get_mapped_range().ok()?.to_vec();
        Some(data)
    }

    #[test]
    fn a_pack_lightmap_draws_sky_by_row_and_block_by_column() {
        let gradient = "#version 330\nlayout(location = 0) in vec2 texCoord;\n\
            layout(location = 0) out vec4 fragColor;\n\
            void main() { fragColor = vec4(floor(texCoord.x * 16) / 15, floor(texCoord.y * 16) / 15, 1.0, 1.0); }\n";
        let Some(data) = drawn(gradient) else {
            return;
        };
        let px = |row: usize, col: usize| &data[row * 256 + col * 4..row * 256 + col * 4 + 4];
        // Row = sky level (green), column = block level (red), as the CPU lightmap.
        assert_eq!(px(0, 0)[..3], [0, 0, 255]);
        assert_eq!(px(15, 0)[1], 255);
        assert_eq!(px(0, 15)[0], 255);
        assert_eq!(px(5, 10)[..2], [170, 85]);
        let fullbright = "#version 330\nlayout(location = 0) out vec4 fragColor;\nvoid main() { fragColor = vec4(1.0); }\n";
        let data = drawn(fullbright).unwrap();
        assert!((0..16).all(|r| data[r * 256..r * 256 + 64].iter().all(|&b| b == 255)));
    }
}
