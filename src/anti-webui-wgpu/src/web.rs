//! Drawing on the `<canvas>` of a page. A canvas doesn't keep what was drawn on it, so what each
//! surface shows is kept here, where only what changed is drawn, and put together on the canvas: the
//! window, its popups and what is dragged. See "描画" in `docs/design/42-platform-web.md`.

use crate::{Gpu, GpuError, Renderer, device_limits, video_features};
use anti_webui_core::damage::{self, Damage};
use anti_webui_core::geometry::PointI;
use anti_webui_core::scene::Scene;
use std::future::Future;
use std::pin::pin;
use std::task::{Context, Poll, Waker};
use web_sys::HtmlCanvasElement;

/// The error of a scope if it is known by now, as on WebGL. With WebGPU it comes later, and is
/// logged as `what`.
pub(crate) fn error_now_or_logged(
    error: impl Future<Output = Option<wgpu::Error>> + 'static,
    what: String,
) -> Option<wgpu::Error> {
    let mut error = Box::pin(error);
    match error.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(e) => e,
        Poll::Pending => {
            wasm_bindgen_futures::spawn_local(async move {
                if let Some(e) = pin!(error).await {
                    log::error!("{what}: {e}");
                }
            });
            None
        }
    }
}

/// What one surface shows.
struct Kept {
    target: u64,
    at: PointI,
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
    place: wgpu::Buffer,
    scene: Scene,
}

/// A surface in a frame, in the order they go over each other.
pub struct Layer {
    /// Tells the surfaces apart. The window is 0.
    pub target: u64,
    /// Where its corner is on the canvas.
    pub at: PointI,
    pub scene: Scene,
}

/// Draws on a canvas.
pub struct CanvasRenderer {
    canvas: HtmlCanvasElement,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: Renderer,
    layout: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    kept: Vec<Kept>,
    /// The canvas doesn't show what is kept.
    stale: bool,
}

/// What a frame came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Drawn {
    /// Nothing changed if not.
    pub presented: bool,
    /// The canvas wasn't ready: the frame should be tried again.
    pub retry: bool,
    /// How many pixels were drawn again, of all surfaces.
    pub pixels: i64,
}

impl Gpu {
    /// The GPU that draws on a canvas, through WebGPU if the browser has it and WebGL 2 if not.
    pub async fn with_canvas(
        canvas: HtmlCanvasElement,
        webgl: bool,
    ) -> Result<(Gpu, CanvasRenderer), GpuError> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        if webgl {
            desc.backends = wgpu::Backends::GL;
        }
        // A browser can have WebGPU and no GPU for it: that is found out before the canvas is
        // taken by one of the two, which is for good.
        let instance = wgpu::util::new_instance_with_webgpu_detection(desc).await;
        let surface = instance
            .create_surface(wgpu::SurfaceTarget::Canvas(canvas.clone()))
            .map_err(GpuError::Surface)?;
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                compatible_surface: Some(&surface),
                ..Default::default()
            })
            .await
            .map_err(GpuError::Adapter)?;
        let (device, queue) = adapter
            .request_device(&wgpu::DeviceDescriptor {
                label: Some("anti-webui"),
                required_features: video_features(&adapter),
                required_limits: device_limits(&adapter),
                ..Default::default()
            })
            .await
            .map_err(GpuError::Device)?;
        let gpu = Gpu {
            instance,
            adapter,
            device,
            queue,
            shader_cache: None,
        };
        let renderer = CanvasRenderer::new(&gpu, surface, canvas);
        Ok((gpu, renderer))
    }
}

impl CanvasRenderer {
    fn new(gpu: &Gpu, surface: wgpu::Surface<'static>, canvas: HtmlCanvasElement) -> Self {
        let caps = surface.get_capabilities(&gpu.adapter);
        let plain = |f: &wgpu::TextureFormat| {
            matches!(
                f,
                wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Rgba8Unorm
            )
        };
        // Blending is in gamma space, like browsers do.
        let format = caps.formats.iter().copied().find(plain);
        let format = format.unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: canvas.width().max(1),
            height: canvas.height().max(1),
            present_mode: wgpu::PresentMode::Fifo,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            color_space: Default::default(),
        };
        surface.configure(&gpu.device, &config);
        let mut renderer = Renderer::new(&gpu.device, format);
        renderer.set_release_picture_pixels(true);
        let (layout, pipeline) = compositor(&gpu.device, format);
        Self {
            canvas,
            surface,
            config,
            renderer,
            layout,
            pipeline,
            kept: Vec::new(),
            stale: true,
        }
    }

    pub fn renderer(&mut self) -> &mut Renderer {
        &mut self.renderer
    }

    /// Draws what changed since the last frame. The window comes first in `layers`, and what isn't
    /// there any more is gone.
    pub fn draw(&mut self, gpu: &Gpu, layers: Vec<Layer>) -> Drawn {
        let mut drawn = Drawn::default();
        let Some(window) = layers.first() else {
            return drawn;
        };
        let size = (window.scene.width.max(1), window.scene.height.max(1));
        let clear = window.scene.clear;
        for k in &self.kept {
            if !layers.iter().any(|l| l.target == k.target) {
                self.renderer.forget_target(k.target);
                self.stale = true;
            }
        }
        if (self.config.width, self.config.height) != size {
            (self.config.width, self.config.height) = size;
            // Together with the first frame of that size: changing it empties the canvas.
            self.canvas.set_width(size.0);
            self.canvas.set_height(size.1);
            self.surface.configure(&gpu.device, &self.config);
            self.stale = true;
        }
        let mut before = std::mem::take(&mut self.kept);
        for layer in layers {
            let Layer { target, at, scene } = layer;
            let old = before.iter().position(|k| k.target == target);
            let old = old.map(|i| before.swap_remove(i));
            let same_size =
                |k: &Kept| (k.scene.width, k.scene.height) == (scene.width, scene.height);
            let (mut kept, damage) = match old {
                Some(k) if same_size(&k) => {
                    let damage = damage::diff(&k.scene, &scene);
                    (k, damage)
                }
                _ => {
                    let damage = Damage::full(scene.width, scene.height);
                    (self.keep(gpu, target, &scene), damage)
                }
            };
            if !damage.is_empty() {
                self.renderer.set_target(target);
                // Each is submitted by itself: the renderer writes the next one's data to the same
                // buffers, which happens before any of what is submitted together.
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                self.renderer.render_damaged(
                    &gpu.device,
                    &gpu.queue,
                    &mut encoder,
                    &kept.view,
                    &scene,
                    &damage,
                );
                gpu.queue.submit([encoder.finish()]);
                drawn.pixels += damage.area();
                self.stale = true;
            }
            if kept.at != at {
                kept.at = at;
                self.stale = true;
            }
            kept.scene = scene;
            self.kept.push(kept);
        }
        if !self.stale {
            return drawn;
        }
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            _ => {
                // What was drawn is kept.
                self.surface.configure(&gpu.device, &self.config);
                drawn.retry = true;
                return drawn;
            }
        };
        for k in &self.kept {
            let place = [
                k.at.x as f32,
                k.at.y as f32,
                k.scene.width as f32,
                k.scene.height as f32,
                size.0 as f32,
                size.1 as f32,
                0.0,
                0.0,
            ];
            gpu.queue
                .write_buffer(&k.place, 0, bytemuck::cast_slice(&place));
        }
        let view = frame.texture.create_view(&Default::default());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("canvas"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: clear.r as f64,
                            g: clear.g as f64,
                            b: clear.b as f64,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            for k in &self.kept {
                pass.set_bind_group(0, &k.bind, &[]);
                pass.draw(0..4, 0..1);
            }
        }
        gpu.queue.submit([encoder.finish()]);
        gpu.queue.present(frame);
        self.stale = false;
        drawn.presented = true;
        drawn
    }

    fn keep(&self, gpu: &Gpu, target: u64, scene: &Scene) -> Kept {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("surface"),
            size: wgpu::Extent3d {
                width: scene.width.max(1),
                height: scene.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let place = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("place"),
            size: 32,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("surface"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: place.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
            ],
        });
        Kept {
            target,
            at: PointI::default(),
            view,
            bind,
            place,
            scene: scene.clone(),
        }
    }
}

/// Puts a surface on the canvas, pixel by pixel.
fn compositor(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> (wgpu::BindGroupLayout, wgpu::RenderPipeline) {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("canvas"),
        source: wgpu::ShaderSource::Wgsl(include_str!("canvas.wgsl").into()),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("canvas"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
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
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ],
    });
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("canvas"),
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("canvas"),
        layout: Some(&pipeline_layout),
        vertex: wgpu::VertexState {
            module: &module,
            entry_point: Some("vs"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &module,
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
    (layout, pipeline)
}
