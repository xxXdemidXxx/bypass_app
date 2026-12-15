//! A short-lived, per-pixel alpha window. Never belongs to the client or tray.
use crate::intro::{Intro, H, LENGTH};
use anyhow::{ensure, Result};
use std::{
    mem::{size_of, zeroed},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use tiny_skia::Pixmap;
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::Gdi::*,
    UI::{
        HiDpi::*,
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_ESCAPE},
        WindowsAndMessaging::*,
    },
};

const FPS: f32 = 50.;
pub fn enabled(preview: bool, args: &[String], reduce_motion: bool) -> bool {
    !preview && !reduce_motion && !args.iter().any(|a| a == "--tray")
}

struct Layer {
    window: HWND,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    pixels: *mut u8,
    size: SIZE,
    origin: POINT,
}
impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
            if !self.window.is_null() {
                DestroyWindow(self.window);
            }
        }
    }
}
impl Layer {
    fn new() -> Result<Self> {
        // This thread owns the window and DC for their entire lifetimes.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let sw = GetSystemMetrics(SM_CXSCREEN);
            let sh = GetSystemMetrics(SM_CYSCREEN);
            ensure!(sw > 0 && sh > 0, "Не определён размер экрана");
            let scale = (GetDpiForSystem() as f32 / 120.)
                .clamp(0.75, 1.35)
                .min(sw as f32 / 800.)
                .min(sh as f32 * 0.8 / H as f32);
            let size = SIZE {
                cx: sw,
                cy: (H as f32 * scale).round() as i32,
            };
            let origin = POINT {
                x: (sw - size.cx) / 2,
                y: (sh - size.cy) / 2,
            };
            let window = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                windows_sys::w!("STATIC"),
                null(),
                WS_POPUP,
                origin.x,
                origin.y,
                size.cx,
                size.cy,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            ensure!(
                !window.is_null(),
                "Нет окна заставки · {}",
                std::io::Error::last_os_error()
            );
            let mut layer = Self {
                window,
                dc: CreateCompatibleDC(null_mut()),
                bitmap: null_mut(),
                previous: null_mut(),
                pixels: null_mut(),
                size,
                origin,
            };
            ensure!(!layer.dc.is_null(), "Нет контекста рисования");
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size.cx,
                biHeight: -size.cy,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..zeroed()
            };
            let mut bits = null_mut();
            layer.bitmap =
                CreateDIBSection(layer.dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            ensure!(
                !layer.bitmap.is_null() && !bits.is_null(),
                "Нет буфера кадра"
            );
            layer.pixels = bits.cast();
            layer.previous = SelectObject(layer.dc, layer.bitmap);
            ensure!(!layer.previous.is_null(), "Не удалось выбрать изображение");
            Ok(layer)
        }
    }
    fn paint(&mut self, mut frame: Pixmap) -> Result<()> {
        ensure!(
            frame.width() == self.size.cx as u32 && frame.height() == self.size.cy as u32,
            "Размер кадра"
        );
        // tiny-skia already supplies premultiplied RGBA. A top-down Windows
        // DIB needs the same alpha and reversed red/blue channels.
        for px in frame.data_mut().as_chunks_mut::<4>().0 {
            px.swap(0, 2);
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            std::ptr::copy_nonoverlapping(frame.data().as_ptr(), self.pixels, frame.data().len());
            ensure!(
                UpdateLayeredWindow(
                    self.window,
                    null_mut(),
                    &self.origin,
                    &self.size,
                    self.dc,
                    &POINT { x: 0, y: 0 },
                    0,
                    &blend,
                    ULW_ALPHA
                ) != 0,
                "Не удалось показать кадр · {}",
                std::io::Error::last_os_error()
            );
        }
        Ok(())
    }
}
pub fn show() -> Result<()> {
    let scene = Intro::new();
    let mut layer = Layer::new()?;
    // The first layered update can block during graphics initialization.
    // Don't spend the animation's time budget showing a transparent frame.
    let mut start: Option<Instant> = None;
    loop {
        let t = start.map_or(0., |start| start.elapsed().as_secs_f32());
        if t >= LENGTH {
            break;
        }
        unsafe {
            let mut msg: MSG = zeroed();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if matches!(msg.message, WM_QUIT | WM_CLOSE | WM_LBUTTONDOWN) {
                    return Ok(());
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if GetAsyncKeyState(VK_ESCAPE as i32) < 0 {
                return Ok(());
            }
        }
        layer.paint(scene.frame(t, layer.size.cx as u32, layer.size.cy as u32))?;
        unsafe {
            if IsWindowVisible(layer.window) == 0 {
                ensure!(
                    SetWindowPos(
                        layer.window,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW
                    ) != 0,
                    "Заставка недоступна · {}",
                    std::io::Error::last_os_error()
                );
                ensure!(
                    IsWindowVisible(layer.window) != 0,
                    "Окно заставки осталось скрытым"
                );
            }
        }
        let start = start.get_or_insert_with(Instant::now);
        let next = Duration::from_secs_f32(((t * FPS).floor() + 1.) / FPS);
        std::thread::sleep(next.saturating_sub(start.elapsed()));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    const W: u32 = 1120;
    #[test]
    fn desktop_intro_only_on_visible_launch() {
        assert!(enabled(false, &[], false));
        assert!(enabled(false, &["--connect".into()], false));
        assert!(!enabled(
            false,
            &["--connect".into(), "--tray".into()],
            false
        ));
        assert!(!enabled(true, &[], false));
        assert!(!enabled(false, &[], true));
    }

    #[test]
    fn standalone_fade() {
        let scene = Intro::new();
        for t in [0., LENGTH] {
            assert!(scene.frame(t, W, H).pixels().iter().all(|p| p.alpha() == 0));
        }
        for t in [0.1, 1.14, 2.22] {
            let pix = scene.frame(t, W, H);
            assert_eq!(pix.pixel(0, 0).unwrap().alpha(), 0);
            let max = pix.pixels().iter().map(|p| p.alpha()).max().unwrap();
            if t == 1.14 {
                assert_eq!(max, 255)
            } else {
                assert!((1..255).contains(&max))
            }
        }
    }
    #[test]
    #[ignore = "uses the interactive desktop, no driver or network"]
    fn desktop() {
        let start = Instant::now();
        show().unwrap();
        println!("Overlay duration {:?}", start.elapsed());
    }
    #[test]
    #[ignore = "export transparent launch sequence"]
    fn export() {
        let scene = Intro::new();
        std::fs::create_dir_all("dist").unwrap();
        let file = std::fs::File::create("dist/ByPass-start.png").unwrap();
        let mut png = png::Encoder::new(std::io::BufWriter::new(file), W, H);
        png.set_color(png::ColorType::Rgba);
        png.set_depth(png::BitDepth::Eight);
        png.set_animated(118, 1).unwrap();
        png.set_frame_delay(1, 50).unwrap();
        png.set_blend_op(png::BlendOp::Source).unwrap();
        let mut out = png.write_header().unwrap();
        let gif_file = std::fs::File::create("dist/ByPass-kick.gif").unwrap();
        let mut gif = gif::Encoder::new(gif_file, W as u16, H as u16, &[]).unwrap();
        gif.set_repeat(gif::Repeat::Infinite).unwrap();
        for n in 0..118 {
            let pic = scene.frame(n as f32 / FPS, W, H);
            if [22, 34, 41, 46, 49, 53, 55, 56, 58, 66, 72, 81, 98].contains(&n) {
                pic.save_png(format!("dist/kick-{n}.png")).unwrap();
            }
            let mut rgba: Vec<u8> = pic
                .pixels()
                .iter()
                .flat_map(|p| {
                    let v = p.demultiply();
                    [v.red(), v.green(), v.blue(), v.alpha()]
                })
                .collect();
            out.write_image_data(&rgba).unwrap();
            if n % 2 == 0 {
                for px in rgba.as_chunks_mut::<4>().0 {
                    if px[3] < 100 {
                        px.fill(0);
                    }
                }
                let mut frame = gif::Frame::from_rgba_speed(W as u16, H as u16, &mut rgba, 12);
                frame.dispose = gif::DisposalMethod::Background;
                frame.delay = if n == 116 { 32 } else { 4 };
                gif.write_frame(&frame).unwrap();
            }
        }
        out.finish().unwrap();
    }
}
