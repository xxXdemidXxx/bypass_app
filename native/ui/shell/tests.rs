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
        let _ = ctx.run(input, |ctx| app.panels(ctx));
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
    eframe::run_native(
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
                    }
                    tx.send(Event::Status(true, false, false))?;
                    publish(true);
                    ctx.request_repaint();
                    wait_for("update icons while hidden", || {
                        icon(ICON_BIG as _) == online && icon(ICON_SMALL as _) == online
                    })?;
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
