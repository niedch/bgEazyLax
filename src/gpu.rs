use std::collections::HashMap;

use anyhow::{Context, Result};
use crate::render::LoadedImage;

pub struct GpuDeviceState {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub shader_module: wgpu::ShaderModule,
    pub sampler: wgpu::Sampler,
    pub bind_group_layout: wgpu::BindGroupLayout,
    pub pipeline_layout: wgpu::PipelineLayout,
    pub pipelines: HashMap<wgpu::TextureFormat, wgpu::RenderPipeline>,
    pub wallpaper_texture: Option<wgpu::Texture>,
    pub wallpaper_bind_group: Option<wgpu::BindGroup>,
}

pub struct GpuContext {
    pub instance: wgpu::Instance,
    pub device_state: Option<GpuDeviceState>,
}

impl Default for GpuContext {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuContext {
    pub fn new() -> Self {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::VULKAN;
        let desc = desc.with_env();
        let instance = wgpu::Instance::new(desc);
        Self {
            instance,
            device_state: None,
        }
    }

    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    pub fn adapter(&self) -> Option<&wgpu::Adapter> {
        self.device_state.as_ref().map(|s| &s.adapter)
    }

    pub fn device(&self) -> Option<&wgpu::Device> {
        self.device_state.as_ref().map(|s| &s.device)
    }

    pub fn queue(&self) -> Option<&wgpu::Queue> {
        self.device_state.as_ref().map(|s| &s.queue)
    }

    pub fn ensure_initialized(
        &mut self,
        compatible_surface: &wgpu::Surface<'_>,
        image: &LoadedImage,
    ) -> Result<()> {
        if self.device_state.is_some() {
            return Ok(());
        }

        let adapter = pollster::block_on(self.instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: Some(compatible_surface),
            apply_limit_buckets: false,
        }))
        .context("Failed to find a suitable GPU adapter")?;

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("hyprlachs_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            default_queue: wgpu::QueueDescriptor {
                label: Some("hyprlachs_queue"),
            },
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            trace: wgpu::Trace::default(),
        }))
        .context("Failed to request GPU device and queue")?;

        let shader_module = device.create_shader_module(wgpu::include_wgsl!("shader.wgsl"));

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("wallpaper_sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("wallpaper_bind_group_layout"),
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

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("wallpaper_pipeline_layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });

        self.device_state = Some(GpuDeviceState {
            adapter,
            device,
            queue,
            shader_module,
            sampler,
            bind_group_layout,
            pipeline_layout,
            pipelines: HashMap::new(),
            wallpaper_texture: None,
            wallpaper_bind_group: None,
        });

        self.set_image(image)?;

        Ok(())
    }

    pub fn set_image(&mut self, image: &LoadedImage) -> Result<()> {
        let state = self
            .device_state
            .as_mut()
            .context("GPU device state not initialized")?;

        let size = wgpu::Extent3d {
            width: image.width,
            height: image.height,
            depth_or_array_layers: 1,
        };

        let texture = state.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wallpaper_texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        state.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            image.as_raw(),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * image.width),
                rows_per_image: Some(image.height),
            },
            size,
        );

        state.queue.submit(std::iter::empty());
        state
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .context("Failed to poll GPU device after texture upload")?;

        let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());

        let bind_group = state.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("wallpaper_bind_group"),
            layout: &state.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&state.sampler),
                },
            ],
        });

        state.wallpaper_texture = Some(texture);
        state.wallpaper_bind_group = Some(bind_group);

        Ok(())
    }

    pub fn render(
        &mut self,
        surface_view: &wgpu::TextureView,
        format: wgpu::TextureFormat,
    ) -> Result<()> {
        let state = self
            .device_state
            .as_mut()
            .context("GPU device state not initialized")?;

        let bind_group = state
            .wallpaper_bind_group
            .as_ref()
            .context("Wallpaper texture not uploaded")?;

        if !state.pipelines.contains_key(&format) {
            let pipeline = state
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("wallpaper_render_pipeline"),
                    layout: Some(&state.pipeline_layout),
                    vertex: wgpu::VertexState {
                        module: &state.shader_module,
                        entry_point: Some("vs_main"),
                        buffers: &[],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: &state.shader_module,
                        entry_point: Some("fs_main"),
                        targets: &[Some(wgpu::ColorTargetState {
                            format,
                            blend: Some(wgpu::BlendState::REPLACE),
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                        compilation_options: wgpu::PipelineCompilationOptions::default(),
                    }),
                    primitive: wgpu::PrimitiveState {
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        strip_index_format: None,
                        front_face: wgpu::FrontFace::Ccw,
                        cull_mode: None,
                        unclipped_depth: false,
                        polygon_mode: wgpu::PolygonMode::Fill,
                        conservative: false,
                    },
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState {
                        count: 1,
                        mask: !0,
                        alpha_to_coverage_enabled: false,
                    },
                    multiview_mask: None,
                    cache: None,
                });
            state.pipelines.insert(format, pipeline);
        }

        let pipeline = &state.pipelines[&format];

        let mut encoder = state
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("wallpaper_render_encoder"),
            });

        {
            let mut render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wallpaper_render_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: surface_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });

            render_pass.set_pipeline(pipeline);
            render_pass.set_bind_group(0, bind_group, &[]);
            render_pass.draw(0..3, 0..1);
        }

        state.queue.submit(std::iter::once(encoder.finish()));
        let _ = state.device.poll(wgpu::PollType::Poll);

        Ok(())
    }
}
