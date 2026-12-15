use super::*;
use crate::{
    intro,
    store::Settings,
    ui::App,
    worker::{Event, Task},
};
use eframe::egui::{self, pos2, vec2, Rect};
use std::time::{Duration, Instant};

fn images() -> [IconData; 2] {
    bears(eframe::icon_data::from_png_bytes(intro::BEAR).unwrap())
}

#[test]
fn palette_survives_first_frame_and_system_theme_changes() {
    use egui::{Color32, Theme};
    let ctx = Context::default();
    for (name, base, panel, button) in [
        ("graphite", [16, 18, 24], [26, 29, 38], [42, 47, 60]),
        ("midnight", [9, 17, 32], [17, 31, 53], [34, 54, 78]),
        ("black", [0, 0, 0], [14, 14, 16], [42, 42, 45]),
        ("light", [16, 18, 24], [26, 29, 38], [42, 47, 60]),
    ] {
        let settings = Settings {
            visual_theme: name.into(),
            ..Default::default()
        };
        crate::ui::scheme(&ctx, &settings);
        assert!(ctx.style_of(Theme::Light).visuals.dark_mode);
        assert_eq!(
            ctx.style_of(Theme::Light).visuals,
            ctx.style_of(Theme::Dark).visuals
        );
        for system in [
            Some(Theme::Light),
            Some(Theme::Dark),
            None,
            Some(Theme::Light),
        ] {
            let input = egui::RawInput {
                system_theme: system,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                assert_eq!(ui.ctx().system_theme(), system);
                assert_eq!(ui.ctx().theme(), Theme::Dark);
                let v = ui.visuals();
                let rgb = |[r, g, b]: [u8; 3]| Color32::from_rgb(r, g, b);
                assert_eq!(v.window_fill, rgb(base));
                assert_eq!(v.panel_fill, rgb(panel));
                assert_eq!(v.widgets.inactive.weak_bg_fill, rgb(button));
                assert_eq!(v.hyperlink_color, crate::ui::GOLD);
            });
        }
    }
}

#[test]
fn windows_10_frame_without_custom_caption_colors() {
    for supported in [19, DWMWA_USE_IMMERSIVE_DARK_MODE] {
        let ctx = Context::default();
        let mut dark = false;
        apply_frame_colors(&ctx, |attr, value| {
            if attr == supported {
                dark = value == 1;
                true
            } else {
                assert!(matches!(
                    attr,
                    DWMWA_USE_IMMERSIVE_DARK_MODE | DWMWA_CAPTION_COLOR
                ));
                false
            }
        });
        assert!(dark);
        let output = ctx.run_ui(Default::default(), |_| {});
        assert!(output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|cmd| matches!(cmd, ViewportCommand::SetTheme(SystemTheme::Dark))));
    }
}

#[test]
fn three_connection_controls() {
    let dir = crate::test_dir();
    let ctx = Context::default();
    let cc = eframe::CreationContext::_new_kittest(ctx.clone());
    let mut app = App::new(&cc, images(), dir.clone(), Settings::default(), &[], true);
    app.smoke = None;
    app.core_error = None;
    app.profiles = vec![app.s.strategy.clone()];
    let frame = |app: &mut App, events| {
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(pos2(0., 0.), vec2(1040., 736.))),
            events,
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.panels(ui));
    };
    let click = |app: &mut App, pos| {
        frame(app, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame(
                app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                }],
            );
        }
    };
    for (page, pos) in [
        (0, pos2(290., 130.)),
        (0, pos2(906., 130.)),
        (5, pos2(38., 48.)),
    ] {
        app.page = page;
        for connected in [false, true] {
            app.base = connected;
            click(&mut app, pos);
            click(&mut app, pos);
            assert_eq!(app.pending.len(), 1, "control {pos:?}");
            assert!(matches!(app.pending.pop_front(),Some(Task::Toggle(on)) if on != connected));
        }
        app.base = false;
        app.busy = Some(Task::Toggle(true));
        click(&mut app, pos);
        assert!(app.pending.is_empty());
        app.busy = None;
        app.core_error = Some("missing".into());
        click(&mut app, pos);
        assert!(app.pending.is_empty());
        app.core_error = None;
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn wait_for(name: &str, check: impl Fn() -> bool) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !check() {
        ensure!(Instant::now() < deadline, "timed out: {name}");
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

fn cpu_time() -> Duration {
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let mut times = [FILETIME {
        dwLowDateTime: 0,
        dwHighDateTime: 0,
    }; 4];
    unsafe {
        let [start, end, kernel, user] = &mut times;
        assert_ne!(
            GetProcessTimes(GetCurrentProcess(), start, end, kernel, user),
            0
        );
    }
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    Duration::from_nanos((ticks(times[2]) + ticks(times[3])) * 100)
}

fn check_idle(ctx: &Context, phase: &str) -> Result<()> {
    std::thread::sleep(Duration::from_millis(300));
    let passes = ctx.cumulative_pass_nr();
    let start = cpu_time();
    std::thread::sleep(Duration::from_secs(1));
    let used = cpu_time() - start;
    let frames = ctx.cumulative_pass_nr() - passes;
    eprintln!("{phase}: {frames} passes, {used:?} CPU in 1 s");
    ensure!(frames <= 2, "{phase}: hidden window kept animating");
    ensure!(
        used < Duration::from_millis(150),
        "{phase}: hidden window used {used:?} CPU"
    );
    Ok(())
}

fn check_frame_refresh(hwnd: HWND) -> Result<()> {
    // DWM exposes the dark-mode flag for reading, but not the RGB attributes.
    let dark_mode = || unsafe {
        let mut dark = 0u32;
        let result = DwmGetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
            (&mut dark as *mut u32).cast(),
            size_of::<u32>() as u32,
        );
        (result >= 0).then_some(dark != 0)
    };
    if let Some(dark) = dark_mode() {
        ensure!(dark, "initial frame uses the light theme");
        unsafe {
            let off = 0u32;
            ensure!(
                DwmSetWindowAttribute(
                    hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE as u32,
                    (&off as *const u32).cast(),
                    size_of::<u32>() as u32,
                ) >= 0,
                "could not simulate a light caption"
            );
            ensure!(dark_mode() == Some(false), "expected light frame");
            // WM_SETTINGCHANGE can carry a string pointer and must be sent synchronously.
            SendMessageW(hwnd, WM_SETTINGCHANGE, 0, 0);
        }
        wait_for("dark caption after settings change", || {
            dark_mode() == Some(true)
        })?;
        eprintln!("Dark frame restored after WM_SETTINGCHANGE");
    }
    Ok(())
}

#[test]
#[ignore = "opens only a dedicated test window and tray icon on an interactive Windows desktop"]
fn restore_from_tray() {
    use winit::platform::windows::EventLoopBuilderExtWindows;
    let dir = crate::test_dir();
    let root = dir.clone();
    let (result, report) = channel();
    let opts = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(|builder| {
            builder.with_any_thread(true);
        })),
        viewport: egui::ViewportBuilder::default().with_inner_size([850., 605.]),
        ..Default::default()
    };
    crate::ui::renderer::run(
        "ByPass tray test",
        opts,
        Box::new(move |cc| {
            let icons = images();
            let shell = Shell::new(cc, &icons)?;
            if !shell.ready() {
                return Err("tray registration failed".into());
            }
            let hwnd = shell.hook.hwnd as usize;
            let idle = shell.hook.icons[0].0 as isize;
            let online = shell.hook.icons[1].0 as isize;
            let mut publish = shell.status_sink();
            // The preview worker exits immediately, so no task can launch an engine.
            let mut app = App::new(cc, icons, root, Settings::default(), &[], true);
            app.tray = Some(shell);
            app.smoke = None;
            app.hide = true;
            // A visible update check animates a spinner. A hidden one must go idle.
            app.busy = Some(Task::Find(true));
            let (tx, rx) = channel();
            app.rx = rx;
            let ctx = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                let hwnd = hwnd as HWND;
                let post =
                    |msg: u32| unsafe { PostMessageW(hwnd, TRAY, 0, ((ID << 16) | msg) as isize) };
                let visible = || unsafe { IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0 };
                let icon = |size: u32| unsafe { SendMessageW(hwnd, WM_GETICON, size as _, 0) };
                let outcome = (|| -> Result<()> {
                    std::thread::sleep(Duration::from_millis(700));
                    wait_for("startup hidden", || !visible())?;
                    check_frame_refresh(hwnd)?;
                    check_idle(&ctx, "tray startup")?;
                    let before = ctx.cumulative_pass_nr();
                    tx.send(Event::Done(Ok(())))?;
                    ctx.request_repaint();
                    wait_for("worker wakeup", || ctx.cumulative_pass_nr() > before)?;
                    check_idle(&ctx, "worker finished while hidden")?;
                    for msg in [WM_LBUTTONUP, WM_LBUTTONDBLCLK, KEY_SELECT] {
                        post(msg);
                        wait_for("restored", visible)?;
                        std::thread::sleep(Duration::from_millis(150));
                        ensure!(visible(), "immediately hidden after restore");
                        ensure!(
                            icon(ICON_BIG as _) == idle && icon(ICON_SMALL as _) == idle,
                            "idle icons expected {idle:?} · big {:?}, small {:?}",
                            icon(ICON_BIG as _),
                            icon(ICON_SMALL as _)
                        );
                        unsafe {
                            PostMessageW(hwnd, WM_CLOSE, 0, 0);
                        }
                        wait_for("hide on close", || !visible())?;
                        check_idle(&ctx, "after close")?;
                    }
                    let before = ctx.cumulative_pass_nr();
                    ctx.request_repaint_after(Duration::from_millis(100));
                    wait_for("delayed wakeup", || ctx.cumulative_pass_nr() > before)?;
                    check_idle(&ctx, "delayed redraw")?;
                    // Launching a second copy uses SW_RESTORE without a tray callback.
                    unsafe { ShowWindow(hwnd, SW_RESTORE) };
                    wait_for("direct restore", visible)?;
                    unsafe { ShowWindow(hwnd, SW_MINIMIZE) };
                    wait_for("minimize", || unsafe { IsIconic(hwnd) != 0 })?;
                    check_idle(&ctx, "minimized")?;
                    unsafe { ShowWindow(hwnd, SW_RESTORE) };
                    wait_for("restore after minimize", visible)?;
                    unsafe { PostMessageW(hwnd, WM_CLOSE, 0, 0) };
                    wait_for("hide after direct restore", || !visible())?;
                    tx.send(Event::Status(true, false, false))?;
                    publish(true);
                    ctx.request_repaint();
                    wait_for("update icons while hidden", || {
                        icon(ICON_BIG as _) == online && icon(ICON_SMALL as _) == online
                    })?;
                    check_idle(&ctx, "tray with active connection")?;
                    post(NIN_SELECT);
                    wait_for("restore with active connection", visible)?;
                    tx.send(Event::Status(false, false, false))?;
                    publish(false);
                    ctx.request_repaint();
                    wait_for("reset both icons", || {
                        icon(ICON_BIG as _) == idle && icon(ICON_SMALL as _) == idle
                    })?;
                    Ok(())
                })();
                let _ = result.send(outcome);
                post(NIN_SELECT);
                let _ = tx.send(Event::Exit);
                ctx.request_repaint();
            });
            Ok(Box::new(app))
        }),
    )
    .unwrap();
    std::fs::remove_dir_all(dir).unwrap();
    report
        .recv_timeout(Duration::from_secs(2))
        .unwrap()
        .unwrap();
}
