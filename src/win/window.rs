//! Per-pixel transparent windows. DirectComposition when possible, because such a window can be left out of
//! screen captures (and so the glass can see what is behind it); a classic layered window otherwise.
use super::{pw, wide};
use crate::ui::canvas::Canvas;
use windows::core::{Interface, Result};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

pub const CLASS: &str = "NubiIsland";

pub fn register(class: &str, proc: WNDPROC) {
    let name = wide(class);
    unsafe {
        let inst = GetModuleHandleW(None).unwrap_or_default().into();
        RegisterClassExW(&WNDCLASSEXW { cbSize: size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: proc, hInstance: inst, lpszClassName: pw(&name), hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(), ..Default::default() });
    }
}

pub fn create(class: &str, ex: WINDOW_EX_STYLE) -> Result<HWND> {
    let (c, t) = (wide(class), wide("NUBI"));
    unsafe { CreateWindowExW(ex | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE, pw(&c), pw(&t), WS_POPUP, 0, 0, 10, 10, None, None, Some(GetModuleHandleW(None)?.into()), None) }
}

/// A 32-bit bitmap that GDI and we can both write to.
pub struct Dib {
    pub dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Dib {
    pub fn new(w: i32, h: i32) -> Option<Dib> {
        let (w, h) = (w.max(1), h.max(1));
        unsafe {
            let dc = CreateCompatibleDC(None);
            let info = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            let Ok(bmp) = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
                let _ = DeleteDC(dc);
                return None;
            };
            let old = SelectObject(dc, bmp.into());
            Some(Dib { dc, bmp, old, bits: bits as *mut u32, w, h })
        }
    }
    pub fn pixels(&mut self) -> &mut [u32] {
        unsafe {
            let _ = GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize)
        }
    }
    /// Opaque RGBA copy of what was drawn.
    pub fn rgba(&mut self) -> Vec<[u8; 4]> {
        self.pixels().iter().map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]).collect()
    }
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            let _ = DeleteObject(self.bmp.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

struct Comp {
    ctx: ID3D11DeviceContext,
    swap: IDXGISwapChain1,
    _device: IDCompositionDevice,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
}

enum How {
    Comp(Comp),
    Layered(Dib),
}

pub struct Surface {
    pub hwnd: HWND,
    pub w: i32,
    pub h: i32,
    how: How,
}

fn compose(hwnd: HWND, w: i32, h: i32) -> Result<Comp> {
    unsafe {
        let (mut dev, mut ctx) = (None, None);
        let make = |kind, dev: &mut Option<ID3D11Device>, ctx: &mut Option<ID3D11DeviceContext>| D3D11CreateDevice(None, kind, HMODULE::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(dev), None, Some(ctx));
        make(D3D_DRIVER_TYPE_HARDWARE, &mut dev, &mut ctx).or_else(|_| make(D3D_DRIVER_TYPE_WARP, &mut dev, &mut ctx))?;
        let (dev, ctx) = (dev.ok_or(E_FAIL)?, ctx.ok_or(E_FAIL)?);
        let dxgi: IDXGIDevice1 = dev.cast()?;
        let _ = dxgi.SetMaximumFrameLatency(1);
        let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: w as u32, Height: h as u32, Format: DXGI_FORMAT_R8G8B8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
            AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default()
        };
        let swap = factory.CreateSwapChainForComposition(&dev, &desc, None)?;
        let device: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
        let target = device.CreateTargetForHwnd(hwnd, true)?;
        let visual = device.CreateVisual()?;
        visual.SetContent(&swap)?;
        target.SetRoot(&visual)?;
        device.Commit()?;
        Ok(Comp { ctx, swap, _device: device, _target: target, _visual: visual })
    }
}

impl Surface {
    /// The island: composition first, layered as a fallback. The bool says which one it became.
    pub fn island(w: i32, h: i32, simple: bool) -> Result<(Surface, bool)> {
        if !simple {
            let hwnd = create(CLASS, WS_EX_NOREDIRECTIONBITMAP)?;
            match compose(hwnd, w, h) {
                Ok(c) => return Ok((Surface { hwnd, w, h, how: How::Comp(c) }, true)),
                Err(e) => {
                    super::log(&format!("no composition: {e}"));
                    let _ = unsafe { DestroyWindow(hwnd) };
                }
            }
        }
        Ok((Self::layered(CLASS, w, h)?, false))
    }
    pub fn layered(class: &str, w: i32, h: i32) -> Result<Surface> {
        let hwnd = create(class, WS_EX_LAYERED | WS_EX_TRANSPARENT)?;
        Ok(Surface { hwnd, w, h, how: How::Layered(Dib::new(w, h).ok_or(E_OUTOFMEMORY)?) })
    }
    pub fn resize(&mut self, w: i32, h: i32) -> Result<()> {
        if (w, h) == (self.w, self.h) {
            return Ok(());
        }
        match &mut self.how {
            How::Comp(c) => unsafe { c.swap.ResizeBuffers(0, w as u32, h as u32, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG(0))? },
            How::Layered(d) => *d = Dib::new(w, h).ok_or(E_OUTOFMEMORY)?,
        }
        (self.w, self.h) = (w, h);
        Ok(())
    }
    /// Show the canvas at a screen position.
    pub fn present(&mut self, c: &Canvas, x: i32, y: i32) -> Result<()> {
        unsafe {
            match &mut self.how {
                How::Comp(k) => {
                    SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, self.w, self.h, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
                    let tex: ID3D11Texture2D = k.swap.GetBuffer(0)?;
                    k.ctx.UpdateSubresource(&tex, 0, None, c.px.as_ptr() as *const _, c.w as u32 * 4, 0);
                    k.swap.Present(1, DXGI_PRESENT(0)).ok()
                }
                How::Layered(d) => {
                    for (o, p) in d.pixels().iter_mut().zip(&c.px) {
                        *o = u32::from_le_bytes([p[2], p[1], p[0], p[3]]);
                    }
                    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                    let (at, size, zero) = (POINT { x, y }, SIZE { cx: self.w, cy: self.h }, POINT::default());
                    UpdateLayeredWindow(self.hwnd, None, Some(&at), Some(&size), Some(d.dc), Some(&zero), COLORREF(0), Some(&blend), ULW_ALPHA)?;
                    if !IsWindowVisible(self.hwnd).as_bool() {
                        let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                    }
                    Ok(())
                }
            }
        }
    }
    /// Other always-on-top windows push in front from time to time.
    pub fn raise(&self) {
        let _ = unsafe { SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
    pub fn hide(&self) {
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
    }
    /// Let clicks through (or not).
    pub fn see_through(&self, on: bool) {
        unsafe {
            let old = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let layered = matches!(self.how, How::Layered(_));
            let flags = (WS_EX_TRANSPARENT.0 | if layered { 0 } else { WS_EX_LAYERED.0 }) as isize;
            let new = if on { old | flags } else { old & !flags };
            if new != old {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, new);
                let _ = SetWindowPos(self.hwnd, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
    }
    /// Leave the window out of screen captures. False when Windows refuses.
    pub fn exclude(&self, on: bool) -> bool {
        let want = if on { WDA_EXCLUDEFROMCAPTURE } else { WDA_NONE };
        unsafe {
            // some builds refuse while the click-through styles are set
            let old = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            if matches!(self.how, How::Comp(_)) {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, old & !((WS_EX_TRANSPARENT.0 | WS_EX_LAYERED.0) as isize));
            }
            let ok = SetWindowDisplayAffinity(self.hwnd, want).is_ok();
            SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, old);
            let mut now = 0;
            let _ = GetWindowDisplayAffinity(self.hwnd, &mut now);
            ok && now == want.0
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.hwnd) };
    }
}
