//! `centerDepthSmooth` (Iris's `CenterDepthSampler`): the depth at the middle of the screen
//! just before the hand draws, eased toward each frame's value with `centerDepthHalflife`
//! (tenths of a second). It stays on the GPU: a one-thread dispatch keeps the smoothed value in
//! a small buffer, and copies put it into the uniform blocks of the passes that read it.

/// The dispatch: `depth` at the middle texel (Iris samples `vec2(0.5)` nearest), mixed into the
/// last value by `1 - exp(-decay * frameTime)`; a NaN (the first frame) takes the new depth.
const SHADER: &str = "
@group(0) @binding(0) var depth: texture_depth_2d;
@group(0) @binding(1) var<storage, read_write> smoothed: array<f32, 2>;
@group(0) @binding(2) var<uniform> params: vec4<f32>;

@compute @workgroup_size(1)
fn main() {
    let size = textureDimensions(depth);
    let current = textureLoad(depth, vec2<i32>(size / 2u), 0);
    let mix_by = 1.0 - exp(-params.x * params.y);
    var old = smoothed[0];
    if (old != old) {
        old = current;
    }
    smoothed[0] = mix(old, current, mix_by);
}
";

pub(super) struct CenterDepth {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    /// The smoothed depth (and a pad), copied into the passes' uniform blocks.
    pub buffer: wgpu::Buffer,
    params: wgpu::Buffer,
    group: Option<(wgpu::TextureView, wgpu::BindGroup)>,
    /// `decay`: one over the half-life in seconds, times ln 2.
    decay: f32,
}

impl CenterDepth {
    pub fn new(device: &wgpu::Device, half_life: f32) -> Self {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Shader pack centerDepthSmooth"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Shader pack centerDepthSmooth"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Shader pack centerDepthSmooth"),
            bind_group_layouts: &[Some(&layout)],
            ..Default::default()
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Shader pack centerDepthSmooth"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = wgpu::util::DeviceExt::create_buffer_init(
            device,
            &wgpu::util::BufferInitDescriptor {
                label: Some("Shader pack centerDepthSmooth"),
                contents: bytemuck::cast_slice(&[f32::NAN, 0.0]),
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            },
        );
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Shader pack centerDepthSmooth"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            layout,
            buffer,
            params,
            group: None,
            decay: std::f32::consts::LN_2 / (half_life * 0.1).max(1e-6),
        }
    }

    /// Samples `depth` (its view is kept to bind it again while it is the same) into the
    /// smoothed value, `frame_time` seconds after the last frame.
    pub fn sample(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        frame_time: f32,
    ) {
        queue.write_buffer(
            &self.params,
            0,
            bytemuck::cast_slice(&[self.decay, frame_time, 0.0, 0.0]),
        );
        if self.group.as_ref().is_none_or(|(view, _)| view != depth) {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Shader pack centerDepthSmooth"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.params.as_entire_binding(),
                    },
                ],
            });
            self.group = Some((depth.clone(), group));
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Shader pack centerDepthSmooth"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, self.group.as_ref().map(|g| &g.1), &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// Copies the smoothed depth into `ubo` at `offset` (the pass's `centerDepthSmooth`).
    pub fn copy_into(&self, encoder: &mut wgpu::CommandEncoder, ubo: &wgpu::Buffer, offset: u32) {
        encoder.copy_buffer_to_buffer(&self.buffer, 0, ubo, u64::from(offset), 4);
    }
}
