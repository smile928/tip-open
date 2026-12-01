//! Warm DXGI Desktop Duplication for each output.
//!
//! The duplication objects are created once and kept. A capture tries
//! `AcquireNextFrame(0)`: a changed desktop returns immediately, an unchanged
//! one reuses the last frame. `DXGI_ERROR_ACCESS_LOST` rebuilds the output.
//! Callers that get `None` use BitBlt.

use std::sync::{OnceLock, mpsc};
use std::time::Duration;

use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO,
    IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows::core::Interface;

struct Output {
    duplication: IDXGIOutputDuplication,
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    staging: Option<ID3D11Texture2D>,
    staging_w: u32,
    staging_h: u32,
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
    rotation: i32,
    cached: Option<Vec<u8>>,
    /// Region-sized staging texture for 录屏 (`Crop` jobs).
    crop: Option<(ID3D11Texture2D, u32, u32)>,
}

/// Result of a `Crop` job.
/// The caller's buffer comes back in both cases, so no frame-sized
/// allocation happens per call.
pub enum Crop {
    /// The desktop changed: the buffer holds new region pixels, top-down BGRA.
    Fresh(Vec<u8>),
    /// No new desktop frame since the last call; the buffer is untouched.
    Unchanged(Vec<u8>),
}

enum Job {
    Warm(mpsc::Sender<()>),
    Grab {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        reply: mpsc::Sender<Option<Vec<u8>>>,
    },
    /// Copy only `region` on the GPU, then map just that. Used by 录屏, where
    /// copying the whole 4K desktop every frame is too slow.
    Crop {
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        region: (u32, u32, u32, u32),
        into: Vec<u8>,
        reply: mpsc::Sender<Option<Crop>>,
    },
}

static JOBS: OnceLock<mpsc::Sender<Job>> = OnceLock::new();

fn jobs() -> &'static mpsc::Sender<Job> {
    JOBS.get_or_init(|| {
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("tip-dxgi".into())
            .spawn(move || worker(rx))
            .ok();
        tx
    })
}

fn worker(rx: mpsc::Receiver<Job>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
    let mut outputs = Vec::new();
    while let Ok(job) = rx.recv() {
        match job {
            Job::Warm(done) => {
                outputs = enumerate().unwrap_or_default();
                for output in &mut outputs {
                    if let Pull::Frame(frame) = pull(output, 80) {
                        output.cached = Some(frame);
                    }
                }
                eprintln!("[tip] dxgi outputs={}", outputs.len());
                let _ = done.send(());
            }
            Job::Grab {
                x,
                y,
                width,
                height,
                reply,
            } => {
                let _ = reply.send(grab(&mut outputs, x, y, width, height));
            }
            Job::Crop {
                x,
                y,
                width,
                height,
                region,
                into,
                reply,
            } => {
                let _ = reply.send(crop(&mut outputs, x, y, width, height, region, into));
            }
        }
    }
}

enum Pull {
    Frame(Vec<u8>),
    Timeout,
    Lost,
}

/// Build the duplication objects and take one frame so the first hotkey is warm.
///
/// The device, immediate context, and duplication stay on one thread. DXGI
/// desktop duplication is not safe to call from the hotkey thread and the
/// warmup thread at once.
pub fn warm() {
    let (done_tx, done_rx) = mpsc::channel();
    if jobs().send(Job::Warm(done_tx)).is_err() {
        return;
    }
    let _ = done_rx.recv_timeout(Duration::from_secs(2));
}

/// Latest upright BGRA for this monitor, or `None` when BitBlt should run.
pub fn try_grab(origin_x: i32, origin_y: i32, width: u32, height: u32) -> Option<Vec<u8>> {
    let (reply_tx, reply_rx) = mpsc::channel();
    jobs()
        .send(Job::Grab {
            x: origin_x,
            y: origin_y,
            width,
            height,
            reply: reply_tx,
        })
        .ok()?;
    reply_rx.recv_timeout(Duration::from_millis(150)).ok()?
}

/// New pixels of `region` (monitor-relative x, y, w, h) when the desktop
/// changed, `Unchanged` when it did not, `None` when DXGI cannot serve it
/// (rotated output, lost device): the caller falls back to BitBlt.
pub fn try_crop(
    origin_x: i32,
    origin_y: i32,
    width: u32,
    height: u32,
    region: (u32, u32, u32, u32),
    into: Vec<u8>,
) -> Option<Crop> {
    let (reply_tx, reply_rx) = mpsc::channel();
    jobs()
        .send(Job::Crop {
            x: origin_x,
            y: origin_y,
            width,
            height,
            region,
            into,
            reply: reply_tx,
        })
        .ok()?;
    reply_rx.recv_timeout(Duration::from_millis(150)).ok()?
}

fn crop(
    outputs: &mut Vec<Output>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    region: (u32, u32, u32, u32),
    mut into: Vec<u8>,
) -> Option<Crop> {
    let mut index = find(outputs, x, y, width, height);
    if index.is_none() {
        *outputs = enumerate().unwrap_or_default();
        index = find(outputs, x, y, width, height);
    }
    let output = &mut outputs[index?];
    // Rotated outputs need the full-frame path.
    if output.rotation > 1 {
        return None;
    }
    let (rx, ry, rw, rh) = region;
    if rw == 0 || rh == 0 || rx + rw > output.width || ry + rh > output.height {
        return None;
    }
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    match unsafe { output.duplication.AcquireNextFrame(0, &mut info, &mut resource) } {
        Ok(()) => {}
        Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => return Some(Crop::Unchanged(into)),
        Err(_) => {
            *outputs = enumerate().unwrap_or_default();
            return None;
        }
    }
    let copied = crop_frame(output, resource, region, &mut into);
    let _ = unsafe { output.duplication.ReleaseFrame() };
    // The full-frame cache no longer matches the screen; screenshots re-pull.
    output.cached = None;
    copied.map(|()| Crop::Fresh(into))
}

fn crop_frame(
    output: &mut Output,
    resource: Option<IDXGIResource>,
    region: (u32, u32, u32, u32),
    out: &mut Vec<u8>,
) -> Option<()> {
    use windows::Win32::Graphics::Direct3D11::D3D11_BOX;
    let texture: ID3D11Texture2D = resource?.cast().ok()?;
    let (rx, ry, rw, rh) = region;
    let reuse = matches!(&output.crop, Some((_, w, h)) if *w == rw && *h == rh);
    if !reuse {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: rw,
            Height: rh,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        unsafe { output.device.CreateTexture2D(&desc, None, Some(&mut staging)).ok()? };
        output.crop = Some((staging?, rw, rh));
    }
    let staging = output.crop.as_ref()?.0.clone();
    let area = D3D11_BOX { left: rx, top: ry, front: 0, right: rx + rw, bottom: ry + rh, back: 1 };
    unsafe { output.context.CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&area)) };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if unsafe { output.context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped)) }.is_err() || mapped.pData.is_null() {
        return None;
    }
    let pitch = mapped.RowPitch as usize;
    let stride = rw as usize * 4;
    let src = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), pitch * rh as usize) };
    out.resize(stride * rh as usize, 0);
    for row in 0..rh as usize {
        out[row * stride..(row + 1) * stride].copy_from_slice(&src[row * pitch..row * pitch + stride]);
    }
    unsafe { output.context.Unmap(&staging, 0) };
    Some(())
}

fn grab(outputs: &mut Vec<Output>, x: i32, y: i32, width: u32, height: u32) -> Option<Vec<u8>> {
    if let Some(index) = find(outputs, x, y, width, height) {
        match pull(&mut outputs[index], 0) {
            Pull::Frame(frame) => {
                outputs[index].cached = Some(frame.clone());
                return Some(frame);
            }
            Pull::Timeout => return outputs[index].cached.clone(),
            Pull::Lost => {}
        }
    } else if !outputs.is_empty() {
        return None;
    }
    *outputs = enumerate().unwrap_or_default();
    let index = find(outputs, x, y, width, height)?;
    match pull(&mut outputs[index], 50) {
        Pull::Frame(frame) => {
            outputs[index].cached = Some(frame.clone());
            Some(frame)
        }
        Pull::Timeout | Pull::Lost => outputs[index].cached.clone(),
    }
}

fn find(outputs: &[Output], x: i32, y: i32, width: u32, height: u32) -> Option<usize> {
    outputs.iter().position(|output| {
        output.origin_x == x
            && output.origin_y == y
            && output.width == width
            && output.height == height
    })
}

fn enumerate() -> Result<Vec<Output>, String> {
    let factory: IDXGIFactory1 =
        unsafe { CreateDXGIFactory1() }.map_err(|err| format!("DXGI 工厂: {err}"))?;
    let mut outputs = Vec::new();
    for adapter_index in 0..8u32 {
        let adapter: IDXGIAdapter1 = match unsafe { factory.EnumAdapters1(adapter_index) } {
            Ok(adapter) => adapter,
            Err(_) => break,
        };
        if let Ok(desc) = unsafe { adapter.GetDesc1() } {
            // DXGI_ADAPTER_FLAG_SOFTWARE
            if desc.Flags & 2 != 0 {
                continue;
            }
        }
        let mut device_slot = None;
        let mut context_slot = None;
        let created = unsafe {
            D3D11CreateDevice(
                &adapter,
                D3D_DRIVER_TYPE_UNKNOWN,
                windows::Win32::Foundation::HMODULE(std::ptr::null_mut()),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device_slot),
                None,
                Some(&mut context_slot),
            )
        };
        if created.is_err() {
            continue;
        }
        let Some(device) = device_slot else { continue };
        let Some(context) = context_slot else {
            continue;
        };
        for output_index in 0..8u32 {
            let output = match unsafe { adapter.EnumOutputs(output_index) } {
                Ok(output) => output,
                Err(_) => break,
            };
            let Ok(desc) = (unsafe { output.GetDesc() }) else {
                continue;
            };
            if !desc.AttachedToDesktop.as_bool() {
                continue;
            }
            let width = desc.DesktopCoordinates.right - desc.DesktopCoordinates.left;
            let height = desc.DesktopCoordinates.bottom - desc.DesktopCoordinates.top;
            if width <= 0 || height <= 0 {
                continue;
            }
            let Ok(output1): Result<IDXGIOutput1, _> = output.cast() else {
                continue;
            };
            let Ok(duplication) = (unsafe { output1.DuplicateOutput(&device) }) else {
                continue;
            };
            outputs.push(Output {
                duplication,
                device: device.clone(),
                context: context.clone(),
                staging: None,
                staging_w: 0,
                staging_h: 0,
                origin_x: desc.DesktopCoordinates.left,
                origin_y: desc.DesktopCoordinates.top,
                width: width as u32,
                height: height as u32,
                rotation: desc.Rotation.0,
                cached: None,
                crop: None,
            });
        }
    }
    Ok(outputs)
}

fn pull(output: &mut Output, timeout_ms: u32) -> Pull {
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource: Option<IDXGIResource> = None;
    let acquired = unsafe {
        output
            .duplication
            .AcquireNextFrame(timeout_ms, &mut info, &mut resource)
    };
    let acquired = match acquired {
        Ok(()) => true,
        Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => return Pull::Timeout,
        Err(err) if err.code() == DXGI_ERROR_ACCESS_LOST => return Pull::Lost,
        Err(_) => return Pull::Lost,
    };
    let copied = if acquired {
        copy_frame(output, resource)
    } else {
        None
    };
    let _ = unsafe { output.duplication.ReleaseFrame() };
    match copied {
        Some(frame) => Pull::Frame(frame),
        // A format or size miss is not a lost duplication. The next acquire
        // reports ACCESS_LOST when the device itself is gone.
        None => Pull::Timeout,
    }
}

fn copy_frame(output: &mut Output, resource: Option<IDXGIResource>) -> Option<Vec<u8>> {
    let resource = resource?;
    let texture: ID3D11Texture2D = resource.cast().ok()?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };
    let bgra =
        desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM || desc.Format == DXGI_FORMAT_B8G8R8A8_UNORM_SRGB;
    if !bgra || desc.Width == 0 || desc.Height == 0 {
        return None;
    }
    let staging = staging(output, desc.Width, desc.Height)?;
    unsafe { output.context.CopyResource(&staging, &texture) };
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    if unsafe {
        output
            .context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
    }
    .is_err()
        || mapped.pData.is_null()
    {
        return None;
    }
    let pitch = mapped.RowPitch as usize;
    let bytes = pitch * desc.Height as usize;
    let src = unsafe { std::slice::from_raw_parts(mapped.pData.cast::<u8>(), bytes) };
    let (rotated_w, rotated_h) = match output.rotation {
        2 | 4 => (desc.Height, desc.Width),
        _ => (desc.Width, desc.Height),
    };
    // Some drivers already return the desktop orientation and still set a
    // non-identity rotation. Copy before Unmap; the pointer is only valid then.
    let rotation = if rotated_w == output.width && rotated_h == output.height {
        output.rotation
    } else if desc.Width == output.width && desc.Height == output.height {
        1
    } else {
        unsafe { output.context.Unmap(&staging, 0) };
        return None;
    };
    let oriented = crate::pixels::orient_bgra(src, desc.Width, desc.Height, pitch, rotation);
    unsafe { output.context.Unmap(&staging, 0) };
    oriented.map(|(pixels, _, _)| pixels)
}

fn staging(output: &mut Output, width: u32, height: u32) -> Option<ID3D11Texture2D> {
    if output.staging_w == width && output.staging_h == height {
        if let Some(existing) = &output.staging {
            return Some(existing.clone());
        }
    }
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        output
            .device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .ok()?;
    }
    let texture = texture?;
    output.staging = Some(texture.clone());
    output.staging_w = width;
    output.staging_h = height;
    Some(texture)
}
