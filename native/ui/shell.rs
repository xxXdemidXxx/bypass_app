//! Windows delivers tray callbacks even when the main window has stopped painting.
#[cfg(test)]
mod tests;
use super::{shortcut::Shortcut, Action, GREEN};
use crate::windows::wide;
use anyhow::{ensure, Result};
use eframe::egui::{Color32, Context, IconData, SystemTheme, ViewportCommand};
use image::{codecs::png::PngEncoder, ImageEncoder};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    ptr::null_mut,
    sync::mpsc::{channel, Receiver, Sender},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::InvalidateRect},
    UI::{Shell::*, WindowsAndMessaging::*},
};

const TRAY: u32 = WM_APP + 0x425;
const STATUS: u32 = TRAY + 1;
const ID: u32 = 1;
const KEY_SELECT: u32 = NIN_SELECT + 1;

fn window_handle(window: &impl HasWindowHandle) -> Result<HWND> {
    let RawWindowHandle::Win32(win) = window
        .window_handle()
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .as_raw()
    else {
        anyhow::bail!("Нет окна Windows")
    };
    Ok(win.hwnd.get() as HWND)
}

pub(super) fn style_frame(ctx: &Context, window: &impl HasWindowHandle) {
    if let Ok(hwnd) = window_handle(window) {
        dark_frame(ctx, hwnd);
    }
}

fn dark_frame(ctx: &Context, hwnd: HWND) {
    apply_frame_colors(ctx, |attribute, value| unsafe {
        DwmSetWindowAttribute(
            hwnd,
            attribute as u32,
            (&value as *const u32).cast(),
            size_of::<u32>() as u32,
        ) >= 0
    });
}

fn apply_frame_colors(ctx: &Context, mut set: impl FnMut(DWMWINDOWATTRIBUTE, u32) -> bool) {
    // Set the native frame before first show. Older Windows 10 builds used 19.
    if !set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1) {
        set(19, 1);
    }
    let rgb = |c: Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    let style = ctx.global_style();
    let v = &style.visuals;
    if set(DWMWA_CAPTION_COLOR, rgb(v.window_fill)) {
        set(DWMWA_TEXT_COLOR, rgb(Color32::WHITE));
        set(
            DWMWA_BORDER_COLOR,
            rgb(v.widgets.noninteractive.bg_stroke.color),
        );
    } else {
        // Windows 10 has no per-window caption colors. Let winit apply its
        // dark non-client theme as well, including the system buttons.
        ctx.send_viewport_cmd(ViewportCommand::SetTheme(SystemTheme::Dark));
    }
}

// The same two images are used for the app, both sizes of window icon and the tray.
pub(super) fn bears(source: IconData) -> [IconData; 2] {
    const SIZE: u32 = 128;
    let original = image::RgbaImage::from_raw(source.width, source.height, source.rgba)
        .expect("decoded icon dimensions");
    let rgba =
        image::imageops::resize(&original, SIZE, SIZE, image::imageops::FilterType::Triangle)
            .into_raw();
    let idle = IconData {
        width: SIZE,
        height: SIZE,
        rgba,
    };
    let mut online = idle.clone();
    for (i, pixel) in online.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let x = (i as u32 % SIZE) as f32 + 0.5;
        let y = (i as u32 / SIZE) as f32 + 0.5;
        let distance = (x - 102.).hypot(y - 102.);
        for (radius, rgb) in [
            (25., [15, 20, 27]),
            (20., [GREEN.r(), GREEN.g(), GREEN.b()]),
        ] {
            let a = (radius + 0.5 - distance).clamp(0., 1.);
            if a == 0. {
                continue;
            }
            let old = pixel[3] as f32 / 255. * (1. - a);
            for j in 0..3 {
                pixel[j] = ((rgb[j] as f32 * a + pixel[j] as f32 * old) / (a + old)).round() as u8;
            }
            pixel[3] = ((a + old) * 255.).round() as u8;
        }
    }
    [idle, online]
}
pub(super) fn png(data: &IconData) -> Result<Vec<u8>> {
    let mut bytes = vec![];
    PngEncoder::new(&mut bytes).write_image(
        &data.rgba,
        data.width,
        data.height,
        image::ExtendedColorType::Rgba8,
    )?;
    Ok(bytes)
}
struct Icon(HICON);
impl Icon {
    fn new(data: &IconData) -> Result<Self> {
        let bytes = png(data)?;
        let h = unsafe {
            CreateIconFromResourceEx(bytes.as_ptr(), bytes.len() as u32, 1, 0x30000, 64, 64, 0)
        };
        ensure!(!h.is_null(), "Не удалось создать значок ByPass");
        Ok(Self(h))
    }
}
impl Drop for Icon {
    fn drop(&mut self) {
        unsafe {
            DestroyIcon(self.0);
        }
    }
}

struct Hook {
    hwnd: HWND,
    ctx: Context,
    sender: Sender<Action>,
    status: Receiver<bool>,
    shortcut: RefCell<Option<Shortcut>>,
    warning: RefCell<Option<String>>,
    icons: [Icon; 2],
    online: Cell<bool>,
    reset_icons: Cell<bool>,
    reset_frame: Cell<bool>,
    registered: Cell<bool>,
    taskbar_created: u32,
}
impl Hook {
    fn icon(&self) -> HICON {
        self.icons[self.online.get() as usize].0
    }
    fn notify(&self, command: NOTIFY_ICON_MESSAGE) -> bool {
        unsafe {
            let mut data = NOTIFYICONDATAW {
                cbSize: size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd,
                uID: ID,
                uCallbackMessage: TRAY,
                uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
                hIcon: self.icon(),
                ..std::mem::zeroed()
            };
            let tip = wide(if self.online.get() {
                "ByPass · Подключено"
            } else {
                "ByPass · Отключено"
            });
            data.szTip[..tip.len()].copy_from_slice(&tip);
            if Shell_NotifyIconW(command, &data) == 0 {
                return false;
            }
            if command == NIM_ADD {
                data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
                Shell_NotifyIconW(NIM_SETVERSION, &data);
            }
            true
        }
    }
    fn window_icons(&self) {
        unsafe {
            for size in [ICON_SMALL, ICON_BIG] {
                SendMessageW(self.hwnd, WM_SETICON, size as usize, self.icon() as isize);
            }
        }
        self.reset_icons.set(false);
    }
    fn refresh(&self) {
        self.window_icons();
        let ok = (self.registered.get() && self.notify(NIM_MODIFY)) || self.notify(NIM_ADD);
        self.registered.set(ok);
        if !ok {
            // A hidden window must stay reachable if Explorer cannot accept the icon.
            unsafe {
                if IsWindowVisible(self.hwnd) == 0 {
                    self.dispatch(Action::Show);
                }
            }
        }
    }
    fn dispatch(&self, action: Action) {
        if self.sender.send(action).is_err() {
            return;
        }
        // Wake the HWND before asking egui for a frame. A hidden viewport may not repaint.
        unsafe {
            let mode = if IsIconic(self.hwnd) != 0 {
                SW_RESTORE
            } else {
                SW_SHOW
            };
            ShowWindow(self.hwnd, mode);
            SetForegroundWindow(self.hwnd);
            InvalidateRect(self.hwnd, null_mut(), 0);
        }
        self.ctx.request_repaint();
    }
    fn menu(&self, point: usize) {
        unsafe {
            let menu = CreatePopupMenu();
            if menu.is_null() {
                return;
            }
            let toggle = if self.online.get() {
                "Отключить"
            } else {
                "Подключить"
            };
            for (id, name) in [
                (1, "Открыть ByPass"),
                (2, toggle),
                (3, "Telegram · подключить / отключить"),
                (4, "Остановить всё"),
                (0, ""),
                (5, "Выйти"),
            ] {
                AppendMenuW(
                    menu,
                    if id == 0 { MF_SEPARATOR } else { MF_STRING },
                    id,
                    wide(name).as_ptr(),
                );
            }
            let mut pos = POINT {
                x: point as i16 as i32,
                y: (point >> 16) as i16 as i32,
            };
            if point <= ID as usize || (pos.x == -1 && pos.y == -1) {
                GetCursorPos(&mut pos);
            }
            SetForegroundWindow(self.hwnd);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_NONOTIFY,
                pos.x,
                pos.y,
                0,
                self.hwnd,
                null_mut(),
            );
            DestroyMenu(menu);
            PostMessageW(self.hwnd, WM_NULL, 0, 0);
            let action = match id {
                1 => Action::Show,
                2 => Action::Toggle,
                3 => Action::Telegram,
                4 => Action::Stop,
                5 => Action::Quit,
                _ => return,
            };
            self.dispatch(action);
        }
    }
}

// Hook has a stable address, is accessed only on the owning UI thread and
// is detached before its Box is released (or when Windows destroys the HWND).
unsafe extern "system" fn proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    data: usize,
) -> LRESULT {
    let hook = &*(data as *const Hook);
    if msg == STATUS {
        // A message wakes us up, only the local worker supplies the status.
        if let Some(online) = hook.status.try_iter().last() {
            if hook.online.replace(online) != online {
                hook.refresh();
            }
            if let Ok(mut link) = hook.shortcut.try_borrow_mut() {
                if let Some(link) = link.as_mut() {
                    if let Err(e) = link.update(online) {
                        hook.warning.replace(Some(format!("Ярлык «Пуска» · {e:#}")));
                    }
                }
            }
        }
        return 0;
    }
    // eframe sets its initial icons on first focus, which can be much later
    // than startup for --tray. Reapply the current status on the next paint.
    if msg == WM_SETICON && lp != hook.icon() as isize {
        hook.reset_icons.set(true);
        hook.ctx.request_repaint();
    }
    // winit reapplies the system preference while handling WM_SETTINGCHANGE.
    // Restore the frame afterwards, outside the native message handler.
    if matches!(msg, WM_SETTINGCHANGE | WM_DWMCOMPOSITIONCHANGED) {
        hook.reset_frame.set(true);
        hook.ctx.request_repaint();
    }
    if msg == TRAY {
        match lp as u32 & 0xffff {
            WM_LBUTTONUP | WM_LBUTTONDBLCLK | NIN_SELECT | KEY_SELECT => {
                hook.dispatch(Action::Show)
            }
            WM_CONTEXTMENU => hook.menu(wp),
            WM_RBUTTONUP if lp as u32 >> 16 == 0 => hook.menu(wp),
            _ => (),
        }
        return 0;
    }
    if msg == hook.taskbar_created && msg != 0 {
        hook.registered.set(false);
        hook.refresh();
    }
    if msg == WM_NCDESTROY {
        RemoveWindowSubclass(hwnd, Some(proc), id);
        if hook.registered.replace(false) {
            hook.notify(NIM_DELETE);
        }
    }
    DefSubclassProc(hwnd, msg, wp, lp)
}
pub(super) struct Shell {
    hook: Box<Hook>,
    status: Sender<bool>,
    pub actions: Receiver<Action>,
}
impl Shell {
    pub fn new(cc: &eframe::CreationContext<'_>, images: &[IconData; 2]) -> Result<Self> {
        let hwnd = window_handle(cc)?;
        let (sender, actions) = channel();
        let (status, inbox) = channel();
        let hook = Box::new(Hook {
            hwnd,
            ctx: cc.egui_ctx.clone(),
            sender,
            status: inbox,
            shortcut: RefCell::new(None),
            warning: RefCell::new(None),
            icons: [Icon::new(&images[0])?, Icon::new(&images[1])?],
            online: Cell::new(false),
            reset_icons: Cell::new(false),
            reset_frame: Cell::new(false),
            registered: Cell::new(false),
            taskbar_created: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
        });
        unsafe {
            ensure!(
                SetWindowSubclass(
                    hwnd,
                    Some(proc),
                    TRAY as usize,
                    (&*hook as *const Hook) as usize
                ) != 0,
                "Не удалось подключить обработчик трея"
            );
        }
        let shell = Self {
            hook,
            actions,
            status,
        };
        shell.hook.refresh();
        Ok(shell)
    }
    pub fn ready(&self) -> bool {
        self.hook.registered.get()
    }
    pub fn hidden(&self) -> bool {
        unsafe { IsWindowVisible(self.hook.hwnd) == 0 || IsIconic(self.hook.hwnd) != 0 }
    }
    pub fn hide(&self) {
        // A second launch can call SW_RESTORE while winit still thinks we are
        // hidden. Hide the HWND directly and keep the viewport in sync.
        unsafe { ShowWindow(self.hook.hwnd, SW_HIDE) };
        self.hook
            .ctx
            .send_viewport_cmd(eframe::egui::ViewportCommand::Visible(false));
    }
    pub fn setup_shortcut(&self, icon: &IconData) -> Result<()> {
        self.hook.shortcut.replace(Some(Shortcut::new(icon)?));
        Ok(())
    }
    pub fn shortcut_state(&self) -> Option<bool> {
        self.hook
            .shortcut
            .borrow()
            .as_ref()
            .map(|link| link.enabled)
    }
    pub fn toggle_shortcut(&self) -> Result<()> {
        if let Some(link) = self.hook.shortcut.borrow_mut().as_mut() {
            link.toggle(self.hook.online.get())?;
        }
        Ok(())
    }
    pub fn status_sink(&self) -> crate::worker::StatusSink {
        let hwnd = self.hook.hwnd as usize;
        let tx = self.status.clone();
        let mut last = None;
        Box::new(move |active| {
            if last != Some(active)
                && tx.send(active).is_ok()
                && unsafe { PostMessageW(hwnd as HWND, STATUS, 0, 0) } != 0
            {
                last = Some(active);
            }
        })
    }
    pub fn sync(&self) -> Option<String> {
        if self.hook.reset_frame.replace(false) {
            dark_frame(&self.hook.ctx, self.hook.hwnd);
        }
        if self.hook.reset_icons.get() {
            self.hook.window_icons();
        }
        self.hook.warning.take()
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        unsafe {
            if RemoveWindowSubclass(self.hook.hwnd, Some(proc), TRAY as usize) != 0 {
                if self.hook.registered.replace(false) {
                    self.hook.notify(NIM_DELETE);
                }
                for size in [ICON_SMALL, ICON_BIG] {
                    SendMessageW(self.hook.hwnd, WM_SETICON, size as usize, 0);
                }
            }
        }
    }
}
