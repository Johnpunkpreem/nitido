//! Motor de efectos con wgpu. No depende de cómo se capture el video.

use std::num::NonZeroIsize;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::messages::{NO_OUTPUT, NO_SURFACE, NO_WINDOW};
use crate::settings::{Look, MAX_INTENSITY};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

const MID_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const OUT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Bgra8Unorm;

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub name: String,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Uniforms {
    input: [f32; 2],
    output: [f32; 2],
    origin: [f32; 2],
    intensity: f32,
    denoise: f32,
    compare: f32,
    _pad: [f32; 3],
}

struct Target {
    view: wgpu::TextureView,
    size: (u32, u32),
}

/// Mide cuánto tarda la gráfica en cada fotograma.
struct Timer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// Milisegundos por unidad del contador.
    unit: f64,
    total: f64,
    count: u32,
}

const IDLE: u8 = 0;
const WAITING: u8 = 1;
const READY: u8 = 2;
const FAILED: u8 = 3;

impl Timer {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 16,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: None,
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readback: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            state: Arc::new(AtomicU8::new(IDLE)),
            unit: queue.get_timestamp_period() as f64 / 1e6,
            total: 0.0,
            count: 0,
        }
    }

    /// Recoge la medida anterior si ya llegó. Devuelve si se puede empezar otra.
    fn collect(&mut self, device: &wgpu::Device) -> bool {
        let _ = device.poll(wgpu::PollType::Poll);
        match self.state.load(Ordering::Acquire) {
            IDLE => return true,
            WAITING => return false,
            READY => {
                if let Ok(data) = self.readback.get_mapped_range(..) {
                    let t: [u64; 2] = bytemuck::pod_read_unaligned(&data);
                    let ms = t[1].saturating_sub(t[0]) as f64 * self.unit;
                    // Un cambio de frecuencia del reloj puede dar valores absurdos.
                    if ms > 0.0 && ms < 1000.0 {
                        self.total += ms;
                        self.count += 1;
                    }
                }
                self.readback.unmap();
            }
            _ => {}
        }
        self.state.store(IDLE, Ordering::Release);
        true
    }

    fn read_later(&self) {
        self.state.store(WAITING, Ordering::Release);
        let state = self.state.clone();
        self.readback.map_async(wgpu::MapMode::Read, .., move |r| {
            state.store(if r.is_ok() { READY } else { FAILED }, Ordering::Release);
        });
    }
}

pub struct Renderer {
    pub gpu: Gpu,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    configured: bool,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    uniforms: wgpu::Buffer,
    denoise: wgpu::RenderPipeline,
    bilinear: wgpu::RenderPipeline,
    easu: wgpu::RenderPipeline,
    sharpen: wgpu::RenderPipeline,
    clean: Option<Target>,
    scaled: Option<Target>,
    timer: Option<Timer>,
}

/// Mayor rectángulo con la proporción de `src` que cabe centrado en `dst`: x, y, ancho, alto.
pub fn fit(src: (u32, u32), dst: (u32, u32)) -> (u32, u32, u32, u32) {
    let k = (dst.0 as f64 / src.0 as f64).min(dst.1 as f64 / src.1 as f64);
    let w = ((src.0 as f64 * k).round() as u32).clamp(1, dst.0);
    let h = ((src.1 as f64 * k).round() as u32).clamp(1, dst.1);
    // Una diferencia de un par de píxeles es redondeo: mejor llenar que dejar una línea negra.
    let w = if dst.0 - w <= 2 { dst.0 } else { w };
    let h = if dst.1 - h <= 2 { dst.1 } else { h };
    ((dst.0 - w) / 2, (dst.1 - h) / 2, w, h)
}

impl Renderer {
    /// `hwnd` debe seguir existiendo mientras viva el renderizador.
    /// `luid` es la gráfica preferida, como (parte alta, parte baja).
    pub fn new(hwnd: isize, luid: Option<(i32, u32)>) -> Result<Self> {
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        desc.backends = wgpu::Backends::DX12;
        let instance = wgpu::Instance::new(desc);

        let mut handle = wgpu::rwh::Win32WindowHandle::new(NonZeroIsize::new(hwnd).ok_or(NO_WINDOW)?);
        handle.hinstance = None;
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(wgpu::rwh::RawDisplayHandle::Windows(wgpu::rwh::WindowsDisplayHandle::new())),
                raw_window_handle: wgpu::rwh::RawWindowHandle::Win32(handle),
            })?
        };

        let matches = |a: &wgpu::Adapter| unsafe {
            a.as_hal::<wgpu::hal::api::Dx12>()
                .and_then(|h| h.raw_adapter().GetDesc().ok())
                .is_some_and(|d| Some((d.AdapterLuid.HighPart, d.AdapterLuid.LowPart)) == luid)
        };
        // NITIDO_GPU=intel (o nvidia, amd...) fuerza una gráfica concreta, útil para probar.
        let forced = std::env::var("NITIDO_GPU").ok().map(|v| v.to_lowercase());
        let preferred = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::DX12))
            .into_iter()
            .find(|a| {
                let wanted = match &forced {
                    Some(name) => a.get_info().name.to_lowercase().contains(name),
                    None => matches(a),
                };
                wanted && a.is_surface_supported(&surface)
            });
        let adapter = match preferred {
            Some(a) => a,
            None => pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                compatible_surface: Some(&surface),
                ..Default::default()
            }))?,
        };
        let name = adapter.get_info().name;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))?;

        let mut config =
            surface.get_default_config(&adapter, 16, 16).ok_or(NO_SURFACE)?;
        config.format = OUT_FORMAT;
        config.desired_maximum_frame_latency = 1;
        config.present_mode = if surface
            .get_capabilities(&adapter)
            .present_modes
            .contains(&wgpu::PresentMode::Mailbox)
        {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::Fifo
        };

        let module = device.create_shader_module(wgpu::include_wgsl!("shaders.wgsl"));
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                texture(0),
                texture(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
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
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = |entry: &str, format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let denoise = pipeline("fs_ruido", MID_FORMAT);
        let bilinear = pipeline("fs_bilineal", MID_FORMAT);
        let easu = pipeline("fs_escalar", MID_FORMAT);
        let sharpen = pipeline("fs_nitidez", OUT_FORMAT);

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let timer = device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
            .then(|| Timer::new(&device, &queue));

        Ok(Self {
            gpu: Gpu { adapter, device, queue, name },
            surface,
            config,
            configured: false,
            layout,
            sampler,
            uniforms,
            denoise,
            bilinear,
            easu,
            sharpen,
            clean: None,
            scaled: None,
            timer,
        })
    }

    /// Ajusta el tamaño de la ventana de salida.
    pub fn resize(&mut self, size: (u32, u32)) {
        let size = (size.0.max(1), size.1.max(1));
        if !self.configured || (self.config.width, self.config.height) != size {
            (self.config.width, self.config.height) = size;
            self.surface.configure(&self.gpu.device, &self.config);
            self.configured = true;
        }
    }

    /// Milisegundos de gráfica por fotograma, de media desde la última consulta.
    pub fn take_gpu_time(&mut self) -> Option<f32> {
        let t = self.timer.as_mut()?;
        let average = (t.count > 0).then(|| (t.total / t.count as f64) as f32);
        (t.total, t.count) = (0.0, 0);
        average
    }

    fn target<'a>(
        device: &wgpu::Device,
        slot: &'a mut Option<Target>,
        size: (u32, u32),
    ) -> &'a wgpu::TextureView {
        if slot.as_ref().is_none_or(|t| t.size != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: MID_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            *slot = Some(Target { view: texture.create_view(&Default::default()), size });
        }
        &slot.as_ref().unwrap().view
    }

    /// Procesa y muestra la imagen. Devuelve el tamaño final del video.
    pub fn draw(
        &mut self,
        image: &wgpu::TextureView,
        size: (u32, u32),
        look: Look,
        compare: bool,
    ) -> Result<(u32, u32)> {
        use wgpu::CurrentSurfaceTexture as Frame;
        let frame = match self.surface.get_current_texture() {
            Frame::Success(t) | Frame::Suboptimal(t) => t,
            Frame::Outdated | Frame::Lost => {
                self.configured = false;
                return Ok((self.config.width, self.config.height));
            }
            Frame::Timeout | Frame::Occluded => return Ok((self.config.width, self.config.height)),
            _ => return Err(NO_OUTPUT.into()),
        };
        let out = frame.texture.create_view(&Default::default());

        let (x, y, w, h) = fit(size, (self.config.width, self.config.height));
        let device = &self.gpu.device;
        self.gpu.queue.write_buffer(
            &self.uniforms,
            0,
            bytemuck::bytes_of(&Uniforms {
                input: [size.0 as f32, size.1 as f32],
                output: [w as f32, h as f32],
                origin: [x as f32, y as f32],
                intensity: look.intensity.clamp(0.0, MAX_INTENSITY),
                denoise: look.denoise.clamp(0.0, 1.0),
                compare: compare as u32 as f32,
                _pad: [0.0; 3],
            }),
        );

        let timer = self.timer.as_mut().and_then(|t| t.collect(device).then_some(&*t));
        let denoise = look.denoise > 0.0;
        let resize = (w, h) != size;
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut pass = |pipeline: &wgpu::RenderPipeline,
                        input: &wgpu::TextureView,
                        output: &wgpu::TextureView,
                        viewport: (u32, u32, u32, u32),
                        first: bool,
                        last: bool| {
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(input) },
                    wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(image) },
                    wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                    wgpu::BindGroupEntry { binding: 3, resource: self.uniforms.as_entire_binding() },
                ],
            });
            let mut p = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: output,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: timer.filter(|_| first || last).map(|t| {
                    wgpu::RenderPassTimestampWrites {
                        query_set: &t.queries,
                        beginning_of_pass_write_index: first.then_some(0),
                        end_of_pass_write_index: last.then_some(1),
                    }
                }),
                ..Default::default()
            });
            let (vx, vy, vw, vh) = viewport;
            p.set_viewport(vx as f32, vy as f32, vw as f32, vh as f32, 0.0, 1.0);
            p.set_pipeline(pipeline);
            p.set_bind_group(0, &bind, &[]);
            p.draw(0..3, 0..1);
        };

        let mut input = image;
        if denoise {
            let t = Self::target(device, &mut self.clean, size);
            pass(&self.denoise, input, t, (0, 0, size.0, size.1), true, false);
            input = t;
        }
        if resize {
            let t = Self::target(device, &mut self.scaled, (w, h));
            // EASU es para ampliar; al reducir se usa el filtro normal.
            let enlarge = w > size.0 && look.upscale;
            pass(if enlarge { &self.easu } else { &self.bilinear }, input, t, (0, 0, w, h), !denoise, false);
            input = t;
        }
        pass(&self.sharpen, input, &out, (x, y, w, h), !denoise && !resize, true);

        if let Some(t) = timer {
            encoder.resolve_query_set(&t.queries, 0..2, &t.resolved, 0);
            encoder.copy_buffer_to_buffer(&t.resolved, 0, &t.readback, 0, 16);
        }
        self.gpu.queue.submit([encoder.finish()]);
        if let Some(t) = timer {
            t.read_later();
        }
        self.gpu.queue.present(frame);
        Ok((w, h))
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn conserva_la_proporcion() {
        assert_eq!(fit((854, 480), (1920, 1080)), (0, 0, 1920, 1080));
        assert_eq!(fit((640, 480), (1920, 1080)), (240, 0, 1440, 1080));
        assert_eq!(fit((1920, 800), (1920, 1080)), (0, 140, 1920, 800));
        assert_eq!(fit((3840, 2160), (1920, 1080)), (0, 0, 1920, 1080));
    }
}
