//! Multi-pass GPU Liquid Glass renderer ported from MasterKPG/rust-glass (MIT/Apache-2.0).
//!
//! For each `PrimitiveBatch::LiquidGlass(range)`:
//! 1. Copies the current frame texture into `backdrop_texture` mip 0.
//! 2. Runs the tent-filter downsample chain (`liquid_glass_blur.wgsl`) for mip 1..mip_count.
//! 3. Uploads `GpuGlobals`, `GpuGlass`, and `GpuGShape` buffers.
//! 4. Renders the glass SDF refraction / dispersion / rim / shadow shader (`liquid_glass.wgsl`)
//!    back onto `frame_view` using `BlendState::PREMULTIPLIED_ALPHA_BLENDING`.

use bytemuck::{Pod, Zeroable};
use gpui::LiquidGlass;

const MAX_MIPS: u32 = 6;
/// Default virtual light direction (unit vector pointing toward top-left).
const DEFAULT_LIGHT_DIR: [f32; 2] = [-0.6, -0.8];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuGlobals {
    size: [f32; 2],
    tex_size: [f32; 2],
    light: [f32; 2],
    ppp: f32,
    is_srgb: u32,
    max_lod: f32,
    quality: f32,
    pad0: f32,
    pad1: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuGlass {
    bounds: [f32; 4],
    clip: [f32; 4],
    tint: [f32; 4],
    shape_start: u32,
    shape_count: u32,
    dark: u32,
    fuse: f32,

    inner_amount: f32,
    inner_height: f32,
    outer_amount: f32,
    outer_height: f32,

    dispersion: f32,
    blur: f32,
    magnify: f32,
    opacity: f32,

    face_lo: f32,
    face_hi: f32,
    saturation: f32,
    light_bend: f32,

    rim: f32,
    rim_width: f32,
    dark_edge: f32,
    light_spill: f32,

    inner_glow: f32,
    inner_shadow: f32,
    brightness: f32,
    rim_base: f32,

    pinch: f32,
    pinch_width: f32,
    origin: [f32; 2],

    shadow: f32,
    shadow_radius: f32,
    shadow_y: f32,
    shadow_tint: f32,

    glow_pos: [f32; 2],
    glow: f32,
    glow_radius: f32,

    interior: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuGShape {
    center: [f32; 2],
    half: [f32; 2],
    radius: [f32; 2],
    power: f32,
    tint_a: f32,
    tint: [f32; 4],
}

struct BackdropTarget {
    width: u32,
    height: u32,
    mip_count: u32,
    texture: wgpu::Texture,
    mip_views: Vec<wgpu::TextureView>,
    mip_bind_groups: Vec<wgpu::BindGroup>,
    glass_bind_group: wgpu::BindGroup,
}

pub(crate) struct LiquidGlassResources {
    format: wgpu::TextureFormat,
    blur_pipeline: wgpu::RenderPipeline,
    blur_layout: wgpu::BindGroupLayout,
    glass_pipeline: wgpu::RenderPipeline,
    glass_layout: wgpu::BindGroupLayout,
    backdrop_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    globals_buffer: wgpu::Buffer,
    glasses_buffer: wgpu::Buffer,
    shapes_buffer: wgpu::Buffer,
    glass_bind_group: wgpu::BindGroup,
    backdrop: Option<BackdropTarget>,
    gpu_glasses: Vec<GpuGlass>,
    gpu_shapes: Vec<GpuGShape>,
}

fn max_mip_levels(width: u32, height: u32) -> u32 {
    let max_dim = width.max(height).max(1);
    (u32::BITS - max_dim.leading_zeros()).clamp(1, MAX_MIPS)
}

impl LiquidGlassResources {
    pub(crate) fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let blur_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("liquid_glass_blur_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("liquid_glass_blur.wgsl").into()),
        });
        let glass_module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("liquid_glass_shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("liquid_glass.wgsl").into()),
        });

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("liquid_glass_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });

        let blur_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("liquid_glass_blur_layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let glass_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("liquid_glass_layout"),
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
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let backdrop_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("liquid_glass_backdrop_layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });

        let blur_pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("liquid_glass_blur_pipeline_layout"),
            bind_group_layouts: &[Some(&blur_layout)],
            immediate_size: 0,
        });
        let blur_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("liquid_glass_blur_pipeline"),
            layout: Some(&blur_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &blur_module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &blur_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let glass_pipeline_layout =
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("liquid_glass_pipeline_layout"),
                bind_group_layouts: &[Some(&glass_layout), Some(&backdrop_layout)],
                immediate_size: 0,
            });
        // Matches rust-glass: PREMULTIPLIED_ALPHA_BLENDING over the scene target.
        let glass_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("liquid_glass_pipeline"),
            layout: Some(&glass_pipeline_layout),
            vertex: wgpu::VertexState {
                module: &glass_module,
                entry_point: Some("vs"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &glass_module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });

        let globals_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("liquid_glass_globals"),
            size: std::mem::size_of::<GpuGlobals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let glasses_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("liquid_glass_instances"),
            size: (64 * std::mem::size_of::<GpuGlass>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shapes_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("liquid_glass_shapes"),
            size: (128 * std::mem::size_of::<GpuGShape>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let glass_bind_group = Self::create_glass_bind_group(
            device,
            &glass_layout,
            &globals_buffer,
            &glasses_buffer,
            &shapes_buffer,
            &sampler,
        );

        Self {
            format,
            blur_pipeline,
            blur_layout,
            glass_pipeline,
            glass_layout,
            backdrop_layout,
            sampler,
            globals_buffer,
            glasses_buffer,
            shapes_buffer,
            glass_bind_group,
            backdrop: None,
            gpu_glasses: Vec::new(),
            gpu_shapes: Vec::new(),
        }
    }

    fn create_glass_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        globals_buffer: &wgpu::Buffer,
        glasses_buffer: &wgpu::Buffer,
        shapes_buffer: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("liquid_glass_bind_group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: glasses_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: shapes_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    pub(crate) fn invalidate_backdrop(&mut self) {
        self.backdrop = None;
    }

    fn ensure_backdrop(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        if self
            .backdrop
            .as_ref()
            .is_some_and(|b| b.width == width && b.height == height)
        {
            return;
        }
        let mip_count = max_mip_levels(width, height);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("liquid_glass_backdrop"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: mip_count,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let all_mips_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mip_views: Vec<wgpu::TextureView> = (0..mip_count)
            .map(|mip| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let mip_bind_groups: Vec<wgpu::BindGroup> = mip_views
            .iter()
            .map(|view| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("liquid_glass_blur_bind_group"),
                    layout: &self.blur_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            })
            .collect();
        let glass_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("liquid_glass_backdrop_bind_group"),
            layout: &self.backdrop_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&all_mips_view),
            }],
        });
        self.backdrop = Some(BackdropTarget {
            width,
            height,
            mip_count,
            texture,
            mip_views,
            mip_bind_groups,
            glass_bind_group,
        });
    }

    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        items: &[LiquidGlass],
    ) {
        if items.is_empty() || width == 0 || height == 0 {
            return;
        }

        self.ensure_backdrop(device, width, height);

        self.gpu_glasses.clear();
        self.gpu_shapes.clear();
        let mut scale = 1.0f32;

        for g in items {
            scale = g.scale.max(0.5);
            let shape_start = self.gpu_shapes.len() as u32;
            for s in &g.shapes {
                self.gpu_shapes.push(GpuGShape {
                    center: s.center,
                    half: s.half,
                    radius: s.radius,
                    power: s.power,
                    tint_a: s.tint_a,
                    tint: s.tint,
                });
            }
            let shape_count = g.shapes.len() as u32;

            let pad = if g.shadow > 0.001 {
                (g.shadow_radius * 2.5 + g.shadow_y.abs()).max(4.0 * g.scale)
            } else {
                4.0 * g.scale
            };
            let bounds = [
                g.bounds.origin.x.0 - pad,
                g.bounds.origin.y.0 - pad,
                g.bounds.origin.x.0 + g.bounds.size.width.0 + pad,
                g.bounds.origin.y.0 + g.bounds.size.height.0 + pad,
            ];
            let clip = [
                g.content_mask.bounds.origin.x.0,
                g.content_mask.bounds.origin.y.0,
                g.content_mask.bounds.origin.x.0 + g.content_mask.bounds.size.width.0,
                g.content_mask.bounds.origin.y.0 + g.content_mask.bounds.size.height.0,
            ];

            self.gpu_glasses.push(GpuGlass {
                bounds,
                clip,
                tint: g.tint,
                shape_start,
                shape_count,
                dark: g.dark as u32,
                fuse: g.fuse,
                inner_amount: g.inner_amount,
                inner_height: g.inner_height,
                outer_amount: g.outer_amount,
                outer_height: g.outer_height,
                dispersion: g.dispersion,
                blur: g.blur,
                magnify: g.magnify,
                opacity: g.opacity,
                face_lo: g.face_lo,
                face_hi: g.face_hi,
                saturation: g.saturation,
                light_bend: g.light_bend,
                rim: g.rim,
                rim_width: g.rim_width,
                dark_edge: g.dark_edge,
                light_spill: g.light_spill,
                inner_glow: g.inner_glow,
                inner_shadow: g.inner_shadow,
                brightness: g.brightness,
                rim_base: g.rim_base,
                pinch: g.pinch,
                pinch_width: g.pinch_width,
                origin: g.origin,
                shadow: g.shadow,
                shadow_radius: g.shadow_radius,
                shadow_y: g.shadow_y,
                shadow_tint: g.shadow_tint,
                glow_pos: g.glow_pos,
                glow: g.glow,
                glow_radius: g.glow_radius,
                interior: [0.0; 4],
            });
        }

        // Ensure shapes buffer binding is never empty even if every glass had 0 shapes.
        if self.gpu_shapes.is_empty() {
            self.gpu_shapes.push(GpuGShape::zeroed());
        }

        let mut bind_group_dirty = false;
        let glass_bytes: &[u8] = bytemuck::cast_slice(&self.gpu_glasses);
        if glass_bytes.len() as u64 > self.glasses_buffer.size() {
            self.glasses_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("liquid_glass_instances"),
                size: (glass_bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            bind_group_dirty = true;
        }
        let shape_bytes: &[u8] = bytemuck::cast_slice(&self.gpu_shapes);
        if shape_bytes.len() as u64 > self.shapes_buffer.size() {
            self.shapes_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("liquid_glass_shapes"),
                size: (shape_bytes.len() as u64).next_power_of_two(),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            bind_group_dirty = true;
        }
        if bind_group_dirty {
            self.glass_bind_group = Self::create_glass_bind_group(
                device,
                &self.glass_layout,
                &self.globals_buffer,
                &self.glasses_buffer,
                &self.shapes_buffer,
                &self.sampler,
            );
        }

        let backdrop = self.backdrop.as_ref().expect("backdrop initialized");
        let globals = GpuGlobals {
            size: [width as f32, height as f32],
            tex_size: [width as f32, height as f32],
            light: DEFAULT_LIGHT_DIR,
            ppp: scale,
            is_srgb: self.format.is_srgb() as u32,
            max_lod: (backdrop.mip_count.saturating_sub(1)) as f32,
            quality: 0.0,
            pad0: 0.0,
            pad1: 0.0,
        };
        queue.write_buffer(&self.globals_buffer, 0, bytemuck::bytes_of(&globals));
        queue.write_buffer(&self.glasses_buffer, 0, glass_bytes);
        queue.write_buffer(&self.shapes_buffer, 0, shape_bytes);
    }

    pub(crate) fn draw_range(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame_texture: &wgpu::Texture,
        frame_view: &wgpu::TextureView,
        range: std::ops::Range<usize>,
    ) {
        if range.is_empty() {
            return;
        }
        if !frame_texture
            .usage()
            .contains(wgpu::TextureUsages::COPY_SRC)
        {
            return;
        }
        let Some(backdrop) = self.backdrop.as_ref() else {
            return;
        };
        let width = frame_texture.width();
        let height = frame_texture.height();
        if width != backdrop.width || height != backdrop.height {
            return;
        }

        // 1. Copy current frame texture into backdrop mip 0.
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture: frame_texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &backdrop.texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        // 2. Tent-filter downsample chain: mip[i-1] -> mip[i].
        for mip in 1..backdrop.mip_count {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("liquid_glass_blur_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &backdrop.mip_views[mip as usize],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                ..Default::default()
            });
            pass.set_pipeline(&self.blur_pipeline);
            pass.set_bind_group(0, &backdrop.mip_bind_groups[(mip - 1) as usize], &[]);
            pass.draw(0..3, 0..1);
        }

        // 3. Draw glass instances in this batch onto frame_view.
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("liquid_glass_pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: frame_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: None,
            ..Default::default()
        });
        pass.set_pipeline(&self.glass_pipeline);
        pass.set_bind_group(0, &self.glass_bind_group, &[]);
        pass.set_bind_group(1, &backdrop.glass_bind_group, &[]);
        pass.draw(0..4, range.start as u32..range.end as u32);
    }
}
