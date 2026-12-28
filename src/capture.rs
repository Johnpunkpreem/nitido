//! Captura una ventana con Windows Graphics Capture y entrega el video como textura de wgpu.
//!
//! La captura llega en Direct3D 11 y wgpu trabaja en Direct3D 12. Se copia solo la zona del
//! video a una textura compartida y una valla (fence) ordena ambas GPU sin pasar por la CPU.

use std::time::{Duration, Instant};

use windows::Foundation::{TimeSpan, TypedEventHandler};
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Direct3D12::{ID3D12Fence, ID3D12Resource};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{
    DXGI_SHARED_RESOURCE_READ, IDXGIAdapter, IDXGIDevice, IDXGIResource1,
};
use windows::Win32::System::Threading::SetEvent;
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{Interface, PCWSTR, factory};

use crate::bars::{self, Trimmer};
use crate::messages::{NO_D3D11, NO_DX12, NO_SHARING};
use crate::render::{Gpu, Result};

type Dx12 = wgpu::hal::api::Dx12;

/// Texturas en rotación, para no escribir en la que aún se está mostrando.
const RING: usize = 3;
/// Cada cuánto se buscan franjas negras.
const TRIM_EVERY: Duration = Duration::from_millis(500);

struct Slot {
    d3d11: ID3D11Texture2D,
    view: wgpu::TextureView,
}

pub struct Capture {
    device: ID3D11Device5,
    context: ID3D11DeviceContext4,
    winrt: IDirect3DDevice,
    pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    pool_size: SizeInt32,
    fence11: ID3D11Fence,
    fence12: ID3D12Fence,
    fence_value: u64,
    ring: Vec<Slot>,
    ring_size: (u32, u32),
    current: Option<usize>,
    trim: Option<Trim>,
}

/// Copia de lectura para medir las franjas; se lee en el siguiente turno, sin frenar la GPU.
struct Trim {
    trimmer: Trimmer,
    staging: ID3D11Texture2D,
    size: (u32, u32),
    copied: Option<Instant>,
}

impl Capture {
    /// `event` se activa cada vez que hay un fotograma nuevo.
    pub fn new(gpu: &Gpu, window: HWND, event: HANDLE) -> Result<Self> {
        unsafe {
            let adapter: IDXGIAdapter = {
                let hal = gpu.adapter.as_hal::<Dx12>().ok_or(NO_DX12)?;
                hal.raw_adapter().cast()?
            };
            let mut device = None;
            let mut context = None;
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device: ID3D11Device5 = device.ok_or(NO_D3D11)?.cast()?;
            let context: ID3D11DeviceContext4 = context.ok_or(NO_D3D11)?.cast()?;

            let mut fence11: Option<ID3D11Fence> = None;
            device.CreateFence(0, D3D11_FENCE_FLAG_SHARED, &mut fence11)?;
            let fence11 = fence11.ok_or(NO_SHARING)?;
            let handle = fence11.CreateSharedHandle(None, GENERIC_ALL.0, PCWSTR::null())?;
            let mut fence12: Option<ID3D12Fence> = None;
            let opened = gpu
                .device
                .as_hal::<Dx12>()
                .ok_or(NO_DX12)?
                .raw_device()
                .OpenSharedHandle(handle, &mut fence12);
            let _ = CloseHandle(handle);
            opened?;

            let dxgi: IDXGIDevice = device.cast()?;
            let winrt: IDirect3DDevice = CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?;
            let item: GraphicsCaptureItem =
                factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?
                    .CreateForWindow(window)?;
            let pool_size = item.Size()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &winrt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                pool_size,
            )?;
            let raw_event = event.0 as isize;
            pool.FrameArrived(&TypedEventHandler::new(move |_, _| {
                SetEvent(HANDLE(raw_event as *mut _))
            }))?;
            let session = pool.CreateCaptureSession(&item)?;
            // No existen en Windows 10 antiguo: allí solo quedan el cursor o el borde amarillo.
            let _ = session.SetIsCursorCaptureEnabled(false);
            let _ = session.SetIsBorderRequired(false);
            // El límite normal (unos 16 ms) pierde fotogramas en monitores que no van a 60 Hz.
            let _ = session.SetMinUpdateInterval(TimeSpan { Duration: 10_000 });
            session.StartCapture()?;

            Ok(Self {
                device,
                context,
                winrt,
                pool,
                session,
                pool_size,
                fence11,
                fence12: fence12.ok_or(NO_SHARING)?,
                fence_value: 0,
                ring: Vec::new(),
                ring_size: (0, 0),
                current: None,
                trim: None,
            })
        }
    }

    /// Copia el último fotograma disponible. `region` es relativa a la ventana capturada.
    /// Con `trim` se recortan las franjas negras. Devuelve `true` si hay imagen nueva.
    pub fn update(&mut self, gpu: &Gpu, region: RECT, trim: bool) -> Result<bool> {
        let mut latest = None;
        while let Ok(frame) = self.pool.TryGetNextFrame() {
            latest = Some(frame);
        }
        let Some(frame) = latest else { return Ok(false) };

        let content = frame.ContentSize()?;
        if content != self.pool_size && content.Width > 0 && content.Height > 0 {
            // La ventana cambió de tamaño: el siguiente fotograma ya llegará completo.
            self.pool_size = content;
            drop(frame);
            self.pool.Recreate(
                &self.winrt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                content,
            )?;
            return Ok(false);
        }

        let mut left = region.left.clamp(0, content.Width) as u32;
        let mut top = region.top.clamp(0, content.Height) as u32;
        let mut right = region.right.clamp(0, content.Width) as u32;
        let mut bottom = region.bottom.clamp(0, content.Height) as u32;
        if right <= left + 8 || bottom <= top + 8 {
            return Ok(false);
        }
        let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
        let source: ID3D11Texture2D = unsafe { access.GetInterface()? };
        if trim {
            let area = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
            let bars = self.find_bars(&source, area)?;
            left += bars.x;
            right -= bars.x;
            top += bars.y;
            bottom -= bars.y;
        } else {
            self.trim = None;
        }
        let size = (right - left, bottom - top);
        if size != self.ring_size {
            self.current = None;
            self.ring = (0..RING).map(|_| self.slot(gpu, size)).collect::<Result<_>>()?;
            self.ring_size = size;
        }

        let next = self.current.map_or(0, |c| (c + 1) % RING);
        unsafe {
            let area = D3D11_BOX { left, top, front: 0, right, bottom, back: 1 };
            self.context.CopySubresourceRegion(
                &self.ring[next].d3d11, 0, 0, 0, 0, &source, 0, Some(&area),
            );
            self.fence_value += 1;
            self.context.Signal(&self.fence11, self.fence_value)?;
            self.context.Flush();
            gpu.queue
                .as_hal::<Dx12>()
                .ok_or(NO_DX12)?
                .add_wait_fence(self.fence12.clone(), self.fence_value);
        }
        self.current = Some(next);
        Ok(true)
    }

    fn find_bars(&mut self, source: &ID3D11Texture2D, area: D3D11_BOX) -> Result<bars::Bars> {
        let size = (area.right - area.left, area.bottom - area.top);
        if self.trim.as_ref().is_none_or(|t| t.size != size) {
            let desc = D3D11_TEXTURE2D_DESC {
                Width: size.0,
                Height: size.1,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                Usage: D3D11_USAGE_STAGING,
                BindFlags: 0,
                CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
                MiscFlags: 0,
            };
            let mut texture = None;
            unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture))? };
            self.trim = Some(Trim {
                trimmer: Trimmer::default(),
                staging: texture.ok_or(NO_SHARING)?,
                size,
                copied: None,
            });
        }
        let trim = self.trim.as_mut().unwrap();
        if trim.copied.is_none_or(|t| t.elapsed() >= TRIM_EVERY) {
            unsafe {
                if trim.copied.is_some() {
                    let mut map = D3D11_MAPPED_SUBRESOURCE::default();
                    self.context.Map(&trim.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
                    let (w, h, pitch) = (size.0 as usize, size.1 as usize, map.RowPitch as usize);
                    let data = std::slice::from_raw_parts(
                        map.pData.cast::<u8>(),
                        pitch * (h - 1) + w * 4,
                    );
                    let seen = bars::measure(data, pitch, w, h);
                    self.context.Unmap(&trim.staging, 0);
                    trim.trimmer.observe(seen);
                }
                self.context.CopySubresourceRegion(
                    &trim.staging, 0, 0, 0, 0, source, 0, Some(&area),
                );
            }
            trim.copied = Some(Instant::now());
        }
        Ok(trim.trimmer.current)
    }

    pub fn image(&self) -> Option<(&wgpu::TextureView, (u32, u32))> {
        Some((&self.ring[self.current?].view, self.ring_size))
    }

    fn slot(&self, gpu: &Gpu, (width, height): (u32, u32)) -> Result<Slot> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: (D3D11_RESOURCE_MISC_SHARED.0 | D3D11_RESOURCE_MISC_SHARED_NTHANDLE.0) as u32,
        };
        let extent = wgpu::Extent3d { width, height, depth_or_array_layers: 1 };
        let format = wgpu::TextureFormat::Bgra8Unorm;
        unsafe {
            let mut texture = None;
            self.device.CreateTexture2D(&desc, None, Some(&mut texture))?;
            let d3d11: ID3D11Texture2D = texture.ok_or(NO_SHARING)?;
            let handle = d3d11.cast::<IDXGIResource1>()?.CreateSharedHandle(
                None,
                DXGI_SHARED_RESOURCE_READ.0,
                PCWSTR::null(),
            )?;
            let mut resource: Option<ID3D12Resource> = None;
            let opened = gpu
                .device
                .as_hal::<Dx12>()
                .ok_or(NO_DX12)?
                .raw_device()
                .OpenSharedHandle(handle, &mut resource);
            let _ = CloseHandle(handle);
            opened?;
            let hal = wgpu::hal::dx12::Device::texture_from_raw(
                resource.ok_or(NO_SHARING)?,
                format,
                wgpu::TextureDimension::D2,
                extent,
                1,
                1,
                None,
            );
            let texture = gpu.device.create_texture_from_hal::<Dx12>(
                hal,
                &wgpu::TextureDescriptor {
                    label: Some("video"),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                },
                wgpu::TextureUses::RESOURCE,
                true,
            );
            Ok(Slot { d3d11, view: texture.create_view(&Default::default()) })
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        // Si el reproductor acaba de cerrarse, Windows puede no responder nunca a este cierre.
        // En un hilo aparte, el motor sigue funcionando.
        let (session, pool) = (self.session.clone(), self.pool.clone());
        std::thread::spawn(move || {
            let _ = session.Close();
            let _ = pool.Close();
        });
    }
}
