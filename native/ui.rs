mod dashboard;
mod logs;
mod renderer;
mod shell;
mod shortcut;
use crate::{
    catalog, intro,
    journal::{self, Journal},
    network,
    store::*,
    strategy,
    updates::{self, Asset, Cancel},
    worker::{self, Event, Request, Task},
};
use anyhow::{Context as _, Result};
use eframe::egui::{self, *};
use shell::Shell;
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        atomic::Ordering,
        mpsc::{Receiver, Sender},
    },
};

const GOLD: Color32 = Color32::from_rgb(255, 194, 71);
const GREEN: Color32 = Color32::from_rgb(82, 218, 162);
const RED: Color32 = Color32::from_rgb(255, 129, 117);
const MUTED: Color32 = Color32::from_rgb(163, 173, 191);
const PAGES: [&str; 7] = [
    "Подключение",
    "Сервисы",
    "Списки и игры",
    "Обновления",
    "Настройки",
    "Журнал",
    "Telegram",
];
fn ink(s: impl Into<String>) -> RichText {
    RichText::new(s).strong().color(Color32::WHITE)
}
fn note(ui: &mut Ui, s: impl Into<String>) {
    ui.label(RichText::new(s).color(MUTED).size(14.));
}
fn title(ui: &mut Ui, s: &str) {
    ui.label(ink(s).size(18.));
}
fn btn(ui: &mut Ui, s: &str) -> bool {
    ui.add(Button::new(ink(s)).min_size(vec2(0., 35.)).corner_radius(9))
        .clicked()
}
fn primary(ui: &mut Ui, s: &str, c: Color32) -> bool {
    ui.add(
        Button::new(
            RichText::new(s)
                .size(16.)
                .strong()
                .color(Color32::from_rgb(21, 24, 32)),
        )
        .fill(c)
        .corner_radius(12)
        .min_size(vec2(170., 48.)),
    )
    .clicked()
}
fn box_ui(ui: &mut Ui, show: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(ui.visuals().panel_fill)
        .stroke((1., ui.visuals().widgets.noninteractive.bg_stroke.color))
        .corner_radius(16)
        .inner_margin(18)
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            show(ui);
        });
}
fn dialog(ctx: &Context, name: &str) -> Modal {
    let id = Id::new(name);
    Modal::new(id)
        .area(Modal::default_area(id).fade_in(false))
        .frame(
            Frame::popup(&ctx.global_style())
                .fill(ctx.global_style().visuals.panel_fill)
                .inner_margin(20)
                .corner_radius(16),
        )
}
fn scheme(ctx: &Context, s: &Settings) {
    // eframe delivers the system theme with the first frame, after App::new.
    // Pin dark mode and give both of egui's style slots the same ByPass palette.
    ctx.set_theme(Theme::Dark);
    let mut visuals = Visuals::dark();
    let (base, panel, button) = match s.visual_theme.as_str() {
        "midnight" | "ocean" => ([9, 17, 32], [17, 31, 53], [34, 54, 78]),
        "black" | "oled" => ([0, 0, 0], [14, 14, 16], [42, 42, 45]),
        _ => ([16, 18, 24], [26, 29, 38], [42, 47, 60]),
    };
    let rgb = |v: [u8; 3]| Color32::from_rgb(v[0], v[1], v[2]);
    visuals.panel_fill = rgb(panel);
    visuals.window_fill = rgb(base);
    visuals.extreme_bg_color = rgb(base);
    visuals.widgets.inactive.weak_bg_fill = rgb(button);
    visuals.widgets.inactive.bg_fill = rgb(button);
    visuals.widgets.inactive.fg_stroke.color = Color32::from_gray(224);
    visuals.widgets.noninteractive.bg_stroke.color = rgb(button);
    visuals.widgets.noninteractive.fg_stroke.color = Color32::from_gray(219);
    visuals.widgets.hovered.weak_bg_fill = rgb(button).gamma_multiply(1.25);
    visuals.selection.bg_fill = Color32::from_rgb(115, 81, 35);
    visuals.selection.stroke = Stroke::new(1.5_f32, GOLD);
    visuals.hyperlink_color = GOLD;
    ctx.all_styles_mut(|v| {
        v.visuals = visuals.clone();
        v.spacing.item_spacing = vec2(10., 10.);
        v.spacing.button_padding = vec2(13., 7.);
        v.spacing.interact_size.y = 26.;
        v.spacing.icon_width = 18.;
        v.animation_time = if s.reduce_motion { 0. } else { 0.12 };
        for id in [TextStyle::Button, TextStyle::Body] {
            v.text_styles.insert(id, FontId::proportional(15.));
        }
    });
}

enum Action {
    Show,
    Toggle,
    Telegram,
    Stop,
    Quit,
}
#[derive(Default)]
struct Editor {
    index: usize,
    text: String,
    mode: String,
    tcp: String,
    udp: String,
    dirty: bool,
}
impl Editor {
    fn load(&mut self, dir: &std::path::Path) -> Result<()> {
        let file = dir.join(LISTS[self.index]);
        let raw = if file.try_exists()? {
            read(&file, 1048576)?
        } else {
            vec![]
        };
        self.text = String::from_utf8(raw)?
            .trim_start_matches('\u{feff}')
            .to_owned();
        (self.mode, self.tcp, self.udp) = strategy::game(dir)?;
        self.dirty = false;
        Ok(())
    }
    fn save(&mut self, dir: &std::path::Path) -> Result<()> {
        anyhow::ensure!(dir.join("service.bat").is_file(), "Ядро не найдено");
        let body = normalize(&self.text, self.index == 2)?;
        anyhow::ensure!(
            strategy::ports(&self.tcp) && strategy::ports(&self.udp),
            "Проверьте диапазоны портов"
        );
        let option = dir.join(OPTIONS[0]);
        if self.mode == "disabled" {
            plain(&option)?;
            if option.is_file() {
                std::fs::remove_file(option)?;
            }
        } else {
            write(
                &option,
                format!(
                    "mode={}\r\ntcp={}\r\nudp={}\r\n",
                    self.mode, self.tcp, self.udp
                )
                .as_bytes(),
            )?;
        }
        write(&dir.join(LISTS[self.index]), body.as_bytes())?;
        self.load(dir)
    }
}
struct App {
    root: PathBuf,
    s: Settings,
    tx: Sender<Request>,
    rx: Receiver<Event>,
    tray: Option<Shell>,
    pending: VecDeque<Task>,
    cancel: Cancel,
    busy: Option<Task>,
    exiting: bool,
    hide: bool,
    page: usize,
    bear: [TextureHandle; 2],
    smoke: Option<usize>,
    owner: Option<bool>,
    base: bool,
    tg: bool,
    auto: bool,
    relay: bool,
    profiles: Vec<String>,
    scores: std::collections::BTreeMap<String, Option<u64>>,
    picker: bool,
    query: String,
    group: usize,
    core_error: Option<String>,
    proxy_ready: bool,
    core: String,
    skip: Vec<String>,
    editor: Editor,
    probes: [Option<Result<u64>>; 5],
    log: Journal,
    feedback_until: f64,
    message: String,
    failed: bool,
    progress: String,
    releases: [Option<Asset>; 2],
    manual: String,
    confirm: Option<(String, Task)>,
}
impl App {
    fn new(
        cc: &eframe::CreationContext<'_>,
        icons: [IconData; 2],
        root: PathBuf,
        s: Settings,
        args: &[String],
        preview: bool,
    ) -> Self {
        let ctx = &cc.egui_ctx;
        scheme(ctx, &s);
        shell::style_frame(ctx, cc);
        let mut log = Journal::default();
        let tray = if preview {
            None
        } else {
            match Shell::new(cc, &icons) {
                Ok(shell) => Some(shell),
                Err(e) => {
                    log.push(format!("Трей · {e:#}"), true);
                    None
                }
            }
        };
        if let Some(shell) = &tray {
            if let Err(e) = shell.setup_shortcut(&icons[1]) {
                log.push(format!("Ярлык «Пуска» · {e:#}"), true);
            }
        }
        let bear = icons.map(|icon| {
            let image = ColorImage::from_rgba_unmultiplied(
                [icon.width as usize, icon.height as usize],
                &icon.rgba,
            );
            ctx.load_texture("ByPass", image, TextureOptions::LINEAR)
        });
        let (tx, rx) = worker::spawn(
            root.clone(),
            ctx.clone(),
            preview,
            tray.as_ref().map(Shell::status_sink),
        );
        let flag = |name: &str| args.iter().any(|a| a == name);
        let hide = flag("--tray") && tray.as_ref().is_some_and(Shell::ready);
        let mut pending = VecDeque::new();
        if !preview {
            if flag("--autoselect") && !s.proxy() {
                pending.push_back(Task::Choose(!flag("--full-scan"), vec![]));
            } else if flag("--connect") || flag("--restore-connect") {
                pending.push_back(Task::Toggle(true));
            }
            if s.auto_app_updates || s.auto_install_shell {
                pending.push_back(Task::Find(true));
            }
            if !s.proxy() && (s.check_updates || s.auto_install_core) {
                pending.push_back(Task::Find(false));
            }
        }
        let mut this = Self {
            root,
            s,
            tx,
            rx,
            tray,
            pending,
            cancel: Default::default(),
            busy: None,
            exiting: false,
            hide,
            page: 0,
            bear,
            smoke: preview.then_some(0),
            owner: None,
            base: false,
            tg: false,
            auto: false,
            relay: false,
            profiles: vec![],
            scores: Default::default(),
            picker: false,
            query: String::new(),
            group: 0,
            core_error: None,
            proxy_ready: false,
            core: String::new(),
            skip: vec![],
            editor: Default::default(),
            probes: Default::default(),
            log,
            feedback_until: 0.,
            message: String::new(),
            failed: false,
            progress: String::new(),
            releases: Default::default(),
            manual: String::new(),
            confirm: None,
        };
        this.reload();
        if preview && (flag("--smoke-stress") || flag("--smoke-small")) {
            this.picker = true;
            for i in 0..10_000 {
                let err = i % 7 == 3;
                let line = if err {
                    format!(
                        "Проверка DNS · нет ответа за 12 секунд\n{}",
                        "ДлиннаяСтрока".repeat(240)
                    )
                } else if i % 2 == 0 {
                    format!(
                        "Проверка {} · ответ за {} мс",
                        network::TARGETS[i % 5].0,
                        i % 193 + 41
                    )
                } else {
                    format!("Подбор · проверена стратегия ALT{}", i % 13 + 1)
                };
                this.log.push(line, err);
            }
        }
        this
    }
    fn reload(&mut self) {
        let dir = self.s.path(&self.root);
        self.proxy_ready = self
            .root
            .join("data/alternatives/byedpi-0.17.3/ciadpi.exe")
            .is_file();
        self.relay = dir.join(OPTIONS[3]).is_file();
        self.profiles = self.s.profiles(&self.root);
        match catalog::inspect(&self.root, &self.s, &self.profiles) {
            Ok(version) => {
                self.core = version;
                self.core_error = None;
            }
            Err(e) => {
                self.core = "недоступно".into();
                let reason = format!("{e:#}");
                if self.core_error.as_ref() != Some(&reason) {
                    self.log.push(format!("Ядро zapret · {reason}"), true);
                }
                self.core_error = Some(reason);
                self.pending.retain(|t| !matches!(t, Task::Find(false)));
            }
        }
        if !self.editor.dirty {
            if let Err(e) = self.editor.load(&dir) {
                self.fail(e);
            }
        }
    }
    fn note(&mut self, text: impl Into<String>, failed: bool) {
        self.log.push(text.into(), failed);
        self.message = self.log.entries[0].summary.clone();
        self.failed = failed;
    }
    fn fail(&mut self, e: anyhow::Error) {
        self.note(format!("{e:#}"), true);
    }
    fn queue(&mut self, task: Task) {
        if self.smoke.is_some() {
            return;
        }
        if self.editor.dirty
            && matches!(
                task,
                Task::Update(..)
                    | Task::Manual(_)
                    | Task::Legacy
                    | Task::ChangeBackend
                    | Task::Restore
            )
        {
            self.note("Сначала сохраните список или отмените правки", true);
            return;
        }
        if !matches!(task, Task::Find(_)) {
            if matches!(self.busy, Some(Task::Find(_))) {
                self.cancel.store(true, Ordering::Release);
            }
            self.pending
                .retain(|t| !matches!(t, Task::Find(_) | Task::Update(_, _, false)));
        }
        if matches!(task, Task::Choose(..)) {
            self.scores.clear();
        }
        self.pending.push_back(task);
    }
    fn quit(&mut self) {
        if matches!(self.busy, Some(Task::Legacy)) {
            return;
        }
        if self.editor.dirty {
            self.confirm = Some(("Выйти без сохранения списка?".into(), Task::Quit));
            return;
        }
        self.cancel.store(true, Ordering::Release);
        self.pending.clear();
        self.queue(Task::Quit);
    }
    fn working(&self) -> bool {
        self.busy
            .as_ref()
            .is_some_and(|t| !matches!(t, Task::Find(_)))
    }
    fn events(&mut self, ctx: &Context) {
        while let Ok(event) = self.rx.try_recv() {
            match event {
                Event::Owner(ok) => self.owner = Some(ok),
                Event::Status(base, tg, auto) => {
                    self.base = base;
                    self.tg = tg;
                    self.auto = auto;
                }
                Event::Progress(p) => {
                    if matches!(self.busy, Some(Task::Choose(..))) {
                        self.log.push(format!("Подбор · {p}"), false);
                    }
                    self.progress = p;
                }
                Event::Message(s) => self.note(s, false),
                Event::Saved(s) => {
                    if self.s.engine != s.engine || self.s.backend != s.backend {
                        self.skip.clear();
                        self.scores.clear();
                    }
                    self.s = s;
                    self.reload();
                }
                Event::Probe(i, result) => {
                    let name = network::TARGETS[i].0;
                    match &result {
                        Ok(ms) => self.log.push(format!("{name} · ответ за {ms} мс"), false),
                        Err(e) => self.log.push(format!("{name} · {e:#}"), true),
                    }
                    self.probes[i] = Some(result)
                }
                Event::Clear => self.probes = Default::default(),
                Event::Score(name, score) => {
                    self.scores.insert(name, score);
                }
                Event::Release(shell, a) => {
                    let auto = if shell {
                        self.s.auto_install_shell
                    } else {
                        self.s.auto_install_core
                    };
                    if auto
                        && a.is_some()
                        && !self.editor.dirty
                        && !self.pending.iter().any(|t| !matches!(t, Task::Find(_)))
                    {
                        self.pending
                            .push_back(Task::Update(shell, a.clone(), false));
                    }
                    self.releases[shell as usize] = a;
                }
                Event::Done(result) => {
                    let background = matches!(self.busy, Some(Task::Find(_)));
                    if matches!(self.busy, Some(Task::Relay(_))) {
                        self.reload();
                    }
                    self.busy = None;
                    if let Err(e) = result {
                        if background && !self.cancel.load(Ordering::Acquire) {
                            self.note(format!("Проверка обновлений · {e:#}"), true);
                        } else if !background {
                            self.fail(e);
                        }
                    }
                }
                Event::Exit => {
                    self.exiting = true;
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
        }
        if self.busy.is_none() && !self.exiting && self.confirm.is_none() {
            if let Some(t) = self.pending.pop_front() {
                // Tray actions and command-line startup share the UI's readiness checks.
                if matches!(t, Task::Toggle(true)) && self.s.proxy() && !self.proxy_ready {
                    self.note("ByeDPI отсутствует. Извлеките весь архив ByPass.", true);
                    return;
                }
                if (matches!(t, Task::Toggle(true)) && !self.s.proxy())
                    || matches!(
                        t,
                        Task::Choose(..)
                            | Task::Apply(_)
                            | Task::Startup(true)
                            | Task::Telegram(true)
                            | Task::Relay(true)
                            | Task::Find(false)
                    )
                {
                    if let Some(reason) = self.core_error.clone() {
                        self.note(reason, true);
                        return;
                    }
                    if matches!(t, Task::Toggle(true) | Task::Startup(true))
                        && !self.profiles.contains(&self.s.strategy)
                    {
                        self.note("Сохранённая стратегия не найдена. Выберите другую.", true);
                        return;
                    }
                }
                self.progress = match &t {
                    Task::Find(_) => "Проверяю обновления",
                    Task::Restore => "Восстанавливаю ядро",
                    Task::Legacy => "Готовлю возврат на ByPass 0.7.1",
                    Task::Update(..) | Task::Manual(_) => "Подготовка обновления",
                    Task::Check => "Проверяю доступность",
                    Task::Choose(..) => "Подбираю стратегию",
                    Task::Toggle(true) => "Подключение",
                    Task::Quit => "Завершение работы",
                    _ => "Применяю настройки",
                }
                .into();
                self.cancel = Default::default();
                if self
                    .tx
                    .send((t.clone(), self.s.clone(), self.cancel.clone()))
                    .is_ok()
                {
                    self.busy = Some(t)
                } else {
                    self.note("Фоновая служба остановилась", true);
                }
            }
        }
    }
    fn can_toggle(&self) -> bool {
        !self.working()
            && self.confirm.is_none()
            && !self.pending.iter().any(|t| !matches!(t, Task::Find(_)))
            && (self.base
                || if self.s.proxy() {
                    self.proxy_ready
                } else {
                    self.core_error.is_none() && self.profiles.contains(&self.s.strategy)
                })
    }
    fn toggle(&mut self) {
        if self.can_toggle() {
            self.queue(Task::Toggle(!self.base));
        }
    }
    fn toggle_text(&self) -> &'static str {
        if self.base {
            "Отключить"
        } else {
            "Подключить"
        }
    }
    fn home(&mut self, ui: &mut Ui) {
        let compact = ui.ctx().content_rect().height() < 690.;
        if compact {
            ui.spacing_mut().item_spacing.y = 4.;
            ui.spacing_mut().interact_size.y = 22.;
        }
        let s = &self.s;
        let proxy = s.proxy();
        let scope = s.scope();
        let sub = match scope {
            (true, true) => "YouTube  +  Discord",
            (true, _) => "YouTube",
            _ => "Discord",
        };
        let label = if self.base {
            "Подключено"
        } else {
            "Отключено"
        };
        let caption = if !proxy && !s.strict_scope {
            "Полный профиль ядра"
        } else {
            sub
        };
        let available = self.can_toggle();
        let tone = if self.base { GREEN } else { GOLD };
        box_ui(ui, |ui| {
            ui.horizontal(|ui| {
                let (area, response) = ui.allocate_exact_size(
                    vec2(76., 84.),
                    if available {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                let active = available && response.hovered();
                let radius = if response.is_pointer_button_down_on() {
                    34.
                } else {
                    36.
                };
                if available
                    && response
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .on_hover_text(self.toggle_text())
                        .clicked()
                {
                    self.toggle();
                }
                let p = ui.painter();
                let mid = area.center();
                p.circle_filled(
                    mid,
                    radius,
                    tone.gamma_multiply(if active { 0.22 } else { 0.10 }),
                );
                p.circle_stroke(
                    mid,
                    radius,
                    (1., tone.gamma_multiply(if active { 0.8 } else { 0.36 })),
                );
                let stroke = Stroke::new(3_f32, tone);
                p.line_segment([mid - vec2(0., 18.), mid - vec2(0., 1.)], stroke);
                p.add(Shape::line(
                    (0..=45)
                        .map(|i| mid + Vec2::angled(-0.99 + i as f32 * 0.114) * 16.)
                        .collect(),
                    stroke,
                ));
                ui.add_space(5.);
                ui.vertical(|ui| {
                    ui.set_width(220.);
                    ui.add_space(9.);
                    ui.label(ink(label).size(27.));
                    note(ui, caption);
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled_ui(available, |ui| primary(ui, self.toggle_text(), tone))
                        .inner
                    {
                        self.toggle();
                    }
                });
            });
            ui.separator();
            self.engine_controls(ui);
        });
        self.compare_results(ui);
        box_ui(ui, |ui| {
            ui.horizontal(|ui| {
                title(ui, "Доступность сервисов");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if btn(ui, "Проверить") {
                        self.queue(Task::Check);
                    }
                });
            });
            for (i, (name, _)) in network::TARGETS.iter().enumerate() {
                if !(if i < 2 { scope.0 } else { scope.1 }) {
                    continue;
                }
                let (tone, text) = match &self.probes[i] {
                    None => (MUTED, "—".to_owned()),
                    Some(Ok(ms)) => (GREEN, format!("{ms} мс")),
                    Some(Err(_)) => (RED, "Нет ответа".to_owned()),
                };
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(
                        vec2(15., if compact { 22. } else { 25. }),
                        Sense::hover(),
                    );
                    ui.painter().circle_filled(r.center(), 4., tone);
                    ui.label(*name);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let response = ui.label(RichText::new(text).color(tone));
                        if let Some(Err(e)) = &self.probes[i] {
                            response.on_hover_text(format!("{e:#}"));
                        }
                    });
                });
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (youtube, show, name) in [
                (true, scope.0, "Открыть YouTube"),
                (false, scope.1, "Открыть Discord"),
            ] {
                if show && btn(ui, name) {
                    self.queue(Task::Open(youtube));
                }
            }
            if btn(ui, "Остановить всё") {
                self.stop_all();
            }
        });
        if proxy {
            note(
                ui,
                "Прокси действует только в окнах браузера, открытых из ByPass.",
            );
        }
    }
    fn stop_all(&mut self) {
        self.confirm = Some((
            "Остановить подключения ByPass, закрыть его окна браузера и выключить автозапуск?"
                .into(),
            Task::StopAll,
        ));
    }
    fn services(&mut self, ui: &mut Ui) {
        let proxy = self.s.proxy();
        box_ui(ui, |ui| {
            title(ui, "Охват подключения");
            if self.base {
                note(ui, "Для изменения охвата отключите основное подключение.");
            }
            ui.add_enabled_ui(!self.base,|ui|{
                if !proxy{
                    ui.checkbox(&mut self.s.strict_scope,"Только выбранные сервисы");
                    if !self.s.strict_scope{ui.colored_label(GOLD,"Полный профиль может затронуть другие приложения и игровые порты.");}
                }
                if proxy||self.s.strict_scope{
                    let s=&mut self.s;
                    let (yt,dc)=if proxy{(&mut s.proxy_youtube,&mut s.proxy_discord)}else{(&mut s.youtube,&mut s.discord)};
                    ui.horizontal_wrapped(|ui|{
                        ui.add_enabled(*dc,Checkbox::new(yt,"YouTube"));ui.add_enabled(*yt,Checkbox::new(dc,"Discord"));
                        if !proxy&&*dc{ui.checkbox(&mut s.voice,"Голос Discord");}
                    });
                    if !proxy&&*dc&&s.voice{note(ui,"Голос использует общие UDP-порты. Это может затронуть другие программы.");}
                }
            });
        });
        box_ui(ui, |ui| {
            title(ui, "Диагностика");
            ui.horizontal_wrapped(|ui| {
                if btn(ui, "Проверить DNS") {
                    self.queue(Task::Dns);
                }
                if btn(ui, "Процессы и драйвер") {
                    self.queue(Task::Inspect);
                }
                if btn(ui, "Остановить всё") {
                    self.stop_all();
                }
            });
        });
    }
    fn lists(&mut self, ui: &mut Ui) {
        if self.s.proxy() || self.s.strict_scope {
            note(
                ui,
                "Пользовательские списки и игровые порты применяются в полном профиле zapret.",
            );
        }
        let dir = self.s.path(&self.root);
        box_ui(ui, |ui| {
            ui.add_enabled_ui(!self.editor.dirty, |ui| {
                ui.horizontal_wrapped(|ui| {
                    for (n, title) in ["Домены", "Исключения", "Исключения IP"].iter().enumerate()
                    {
                        if ui
                            .selectable_value(&mut self.editor.index, n, *title)
                            .changed()
                        {
                            if let Err(e) = self.editor.load(&dir) {
                                self.fail(e);
                            }
                        }
                    }
                });
            });
            note(
                ui,
                "По одному адресу на строку. Для комментария используйте #.",
            );
            ScrollArea::vertical()
                .id_salt("editor")
                .max_height(178.)
                .show(ui, |ui| {
                    self.editor.dirty |= ui
                        .add(
                            TextEdit::multiline(&mut self.editor.text)
                                .desired_rows(7)
                                .desired_width(f32::INFINITY)
                                .font(TextStyle::Monospace),
                        )
                        .changed();
                });
            title(ui, "Игровые порты");
            let e = &mut self.editor;
            ui.horizontal_wrapped(|ui| {
                for (key, value) in [
                    ("disabled", "Выкл."),
                    ("tcp", "TCP"),
                    ("udp", "UDP"),
                    ("all", "TCP + UDP"),
                ] {
                    e.dirty |= ui
                        .selectable_value(&mut e.mode, key.into(), value)
                        .changed();
                }
            });
            for (key, v) in [("tcp", &mut e.tcp), ("udp", &mut e.udp)] {
                if e.mode == "all" || e.mode == key {
                    ui.horizontal(|ui| {
                        ui.label(key.to_uppercase());
                        e.dirty |= ui.text_edit_singleline(v).changed();
                    });
                }
            }
            ui.add_enabled_ui(e.dirty, |ui| {
                ui.horizontal(|ui| {
                    if btn(ui, "Сохранить") {
                        match self.editor.save(&dir) {
                            Ok(()) => {
                                self.note("Сохранено. Изменения применятся при подключении.", false)
                            }
                            Err(e) => self.fail(e),
                        }
                    }
                    if btn(ui, "Отменить") {
                        if let Err(e) = self.editor.load(&dir) {
                            self.fail(e);
                        }
                    }
                });
            });
        });
    }
    fn confirm_legacy(&mut self) {
        self.confirm = Some((
            "Вернуть ByPass 0.7.1 (.NET)? Программа сохранит копию текущей версии и настроек, остановит подключения и отключит автозапуск и обе автоустановки. Ядро, списки и выбранная стратегия сохранятся. Окна браузера ByPass закроются.".into(),
            Task::Legacy,
        ));
    }
    fn updates(&mut self, ui: &mut Ui) {
        for shell in [true, false] {
            box_ui(ui, |ui| {
                ui.horizontal(|ui| {
                    title(
                        ui,
                        &if shell {
                            format!("ByPass  {VERSION}")
                        } else {
                            format!("Ядро zapret  {}", self.core)
                        },
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if let Some(a) = self.releases[shell as usize].clone() {
                            if btn(ui, &format!("Установить {}", a.ver)) {
                                self.confirm = Some((
                                    if shell {
                                        "Установить обновление и перезапустить ByPass?"
                                    } else {
                                        "Установить новое ядро и восстановить подключение?"
                                    }
                                    .into(),
                                    Task::Update(shell, Some(a), false),
                                ));
                            }
                        } else if btn(ui, "Проверить") {
                            self.queue(Task::Find(shell));
                        }
                    });
                });
                if !shell && self.core_error.is_some() {
                    self.recovery(ui);
                    return;
                }
                if shell {
                    note(
                        ui,
                        match self.owner {
                            Some(true) => "Подпись автора подтверждена",
                            Some(false) => "Подпись автора не подтверждена",
                            None => "Проверка подписи…",
                        },
                    );
                }
                let (check, auto) = if shell {
                    (&mut self.s.auto_app_updates, &mut self.s.auto_install_shell)
                } else {
                    (&mut self.s.check_updates, &mut self.s.auto_install_core)
                };
                if ui.checkbox(check, "Проверять при запуске").changed() && !*check
                {
                    *auto = false;
                }
                if ui.checkbox(auto, "Устанавливать автоматически").changed() && *auto
                {
                    *check = true;
                }
                if !shell
                    && !self.s.previous_engine.is_empty()
                    && btn(ui, &format!("Вернуть ядро {}", self.s.previous_engine))
                {
                    self.confirm = Some((
                        "Вернуть предыдущее ядро и выключить его автоустановку?".into(),
                        Task::Update(false, None, true),
                    ));
                }
            });
        }
        if catalog::BUNDLED {
            box_ui(ui, |ui| {
                ui.horizontal(|ui| {
                    title(ui, "Прежняя версия · .NET");
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if btn(ui, "Вернуть ByPass 0.7.1") {
                            self.confirm_legacy();
                        }
                    });
                });
                note(
                    ui,
                    "Работает без интернета. Нужен .NET Framework 4.8. Ядро и списки сохранятся.",
                );
            });
        }
        box_ui(ui, |ui| {
            title(ui, "Выбрать выпуск ByPass");
            note(
                ui,
                "Поддерживаются подписанные выпуски на Rust с версии 0.8.0.",
            );
            ui.horizontal(|ui|{
                ui.add(TextEdit::singleline(&mut self.manual).desired_width(140.).hint_text("0.8.0"));
                if btn(ui,"Установить версию"){
                    let v=self.manual.trim().trim_start_matches('v');
                    if catalog::BUNDLED && v == crate::legacy::VERSION {
                        self.confirm_legacy();
                    } else if updates::version(v).is_ok_and(|ver|ver>=[0,8,0]){
                        self.confirm=Some((format!("Установить ByPass {v}? Подключения, автозапуск и обе автоустановки будут отключены."),Task::Manual(v.into())));
                    }else{self.note("Укажите 0.7.1 или версию Rust от 0.8.0",true);}
                }
            });
        });
    }
    fn preferences(&mut self, ui: &mut Ui) {
        box_ui(ui, |ui| {
            title(ui, "Запуск");
            let mut active = self.auto;
            if ui
                .add_enabled(
                    !self.s.proxy(),
                    Checkbox::new(&mut active, "Подключать zapret при запуске Windows"),
                )
                .changed()
            {
                self.queue(Task::Startup(active));
            }
            note(ui,"Автозапуск использует службу Windows. При закрытии окна ByPass остаётся в трее. Для полного выхода используйте меню в трее.");
        });
        box_ui(ui, |ui| {
            title(ui, "Внешний вид");
            ui.horizontal_wrapped(|ui| {
                for (key, name) in [
                    ("graphite", "Графит"),
                    ("midnight", "Полночь"),
                    ("black", "Чёрная"),
                ] {
                    ui.selectable_value(&mut self.s.visual_theme, key.into(), name);
                }
            });
            ui.checkbox(&mut self.s.reduce_motion, "Уменьшить движение");
            let state = self.tray.as_ref().and_then(Shell::shortcut_state);
            let mut active = state.unwrap_or(false);
            if ui
                .add_enabled(
                    state.is_some(),
                    Checkbox::new(&mut active, "Ярлык ByPass с индикатором в меню «Пуск»"),
                )
                .changed()
            {
                if let Some(shell) = &self.tray {
                    if let Err(e) = shell.toggle_shortcut() {
                        self.fail(e);
                    }
                }
            }
            note(ui, "Создаёт отдельный ярлык «ByPass (статус)». Зелёная точка означает, что основное подключение активно. Windows может обновить значок с задержкой.");
        });
    }
    fn panels(&mut self, root: &mut Ui) {
        let ctx = &root.ctx().clone();
        Panel::left("nav")
            .resizable(false)
            .exact_size(206.)
            .frame(
                Frame::new()
                    .fill(root.visuals().panel_fill)
                    .inner_margin(Margin::symmetric(14, 24)),
            )
            .show_inside(root, |ui| {
                ui.horizontal(|ui| {
                    let available = self.can_toggle();
                    let logo = Image::new((self.bear[self.base as usize].id(), vec2(48., 48.)))
                        .sense(if available {
                            Sense::click()
                        } else {
                            Sense::hover()
                        });
                    let logo = ui.add(logo);
                    if available {
                        if logo.hovered() {
                            ui.painter().rect_stroke(
                                logo.rect.expand(3.),
                                11,
                                (1., if self.base { GREEN } else { GOLD }),
                                StrokeKind::Inside,
                            );
                        }
                        if logo
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .on_hover_text(format!("{} основное соединение", self.toggle_text()))
                            .clicked()
                        {
                            self.toggle();
                        }
                    }
                    ui.label(ink("ByPass").size(25.));
                });
                ui.add_space(14.);
                for i in [0, 1, 6, 2, 3, 4, 5] {
                    let name = &PAGES[i];
                    let active = i == self.page;
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(ui.available_width(), 43.), Sense::click());
                    let p = ui.painter();
                    if active || response.hovered() {
                        p.rect_filled(
                            rect,
                            10,
                            if active {
                                GOLD.gamma_multiply(0.13)
                            } else {
                                ui.visuals().widgets.inactive.weak_bg_fill
                            },
                        );
                    }
                    let color = if active { GOLD } else { MUTED };
                    let mid = rect.left_center() + vec2(22., 0.);
                    let pen = Stroke::new(1.7_f32, color);
                    let line =
                        |x, y, u, v| p.line_segment([mid + vec2(x, y), mid + vec2(u, v)], pen);
                    match i {
                        0 => {
                            p.add(Shape::line(
                                (0..=30)
                                    .map(|k| mid + Vec2::angled(-0.88 + k as f32 * 0.163) * 8.)
                                    .collect(),
                                pen,
                            ));
                            line(0., -9., 0., 0.);
                        }
                        1 => {
                            for x in [-5., 5.] {
                                for y in [-5., 5.] {
                                    p.rect_stroke(
                                        Rect::from_center_size(mid + vec2(x, y), Vec2::splat(6.)),
                                        2,
                                        pen,
                                        StrokeKind::Middle,
                                    );
                                }
                            }
                        }
                        6 => {
                            p.add(Shape::line(
                                vec![
                                    mid + vec2(-9., -1.),
                                    mid + vec2(9., -8.),
                                    mid + vec2(5., 8.),
                                    mid + vec2(-2., 3.),
                                    mid + vec2(3., -2.),
                                    mid + vec2(-4., 2.),
                                    mid + vec2(-9., -1.),
                                ],
                                pen,
                            ));
                        }
                        2 => {
                            for y in [-6., 0., 6.] {
                                line(-4., y, 8., y);
                                p.circle_filled(mid + vec2(-8., y), 1., color);
                            }
                        }
                        3 => {
                            line(0., -9., 0., 3.);
                            line(-5., -1., 0., 4.);
                            line(0., 4., 5., -1.);
                            line(-7., 8., 7., 8.);
                        }
                        4 => {
                            for i in [-1, 0, 1] {
                                let y = 6. * i as f32;
                                line(-8., y, 8., y);
                                p.circle_filled(
                                    mid + vec2(if i == 0 { -4. } else { 3. }, y),
                                    2.6,
                                    color,
                                );
                            }
                        }
                        _ => {
                            line(-8., -6., -2., 0.);
                            line(-2., 0., -8., 6.);
                            line(0., 6., 8., 6.);
                        }
                    }
                    p.text(
                        rect.left_center() + vec2(44., 0.),
                        Align2::LEFT_CENTER,
                        *name,
                        FontId::proportional(16.),
                        color,
                    );
                    if i == 3 && self.releases.iter().any(Option::is_some) {
                        p.circle_filled(rect.right_center() - vec2(9., 0.), 3., GOLD);
                    }
                    if response.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        self.page = i;
                    }
                }
                ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
                    note(ui, format!("ByPass  {VERSION}"));
                });
            });
        Panel::bottom("status")
            .frame(
                Frame::new()
                    .fill(root.visuals().window_fill)
                    .inner_margin(Margin::symmetric(26, 12)),
            )
            .show_inside(root, |ui| {
                ui.horizontal(|ui| {
                    if let Some(task) = &self.busy {
                        ui.spinner();
                        note(ui, &self.progress);
                        if matches!(
                            task,
                            Task::Check
                                | Task::Choose(..)
                                | Task::Find(_)
                                | Task::Manual(_)
                                | Task::Update(..)
                        ) && ui.small_button("Отмена").clicked()
                        {
                            self.cancel.store(true, Ordering::Release);
                        }
                    } else if self.page == 5
                        && !self.log.feedback.is_empty()
                        && ctx.input(|i| i.time) < self.feedback_until
                    {
                        ui.add(
                            Label::new(RichText::new(&self.log.feedback).color(MUTED)).truncate(),
                        )
                        .on_hover_text(&self.log.feedback);
                    } else if self.message.is_empty() {
                        if self.s.proxy() && !self.proxy_ready {
                            ui.colored_label(GOLD, "Для ByeDPI нужен полный архив ByPass");
                        } else if !self.s.proxy() && self.core_error.is_some() {
                            ui.colored_label(
                                GOLD,
                                "Ядро недоступно · проверьте раздел «Подключение»",
                            );
                        } else {
                            note(ui, "Готово к работе");
                        }
                    } else if ui
                        .add(
                            Label::new(RichText::new(&self.message).color(if self.failed {
                                RED
                            } else {
                                MUTED
                            }))
                            .truncate()
                            .sense(Sense::click()),
                        )
                        .on_hover_text(&self.message)
                        .clicked()
                    {
                        self.page = 5;
                    }
                });
            });
        CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(root.visuals().window_fill)
                    .inner_margin(Margin::symmetric(28, 22)),
            )
            .show_inside(root, |ui| {
                ui.horizontal(|ui| {
                    ui.label(ink(PAGES[self.page]).size(28.));
                    if self.page == 0 {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui.link("Выбрать сервисы").clicked() {
                                self.page = 1;
                            }
                        });
                    }
                });
                ui.add_space(6.);
                if self.page == 5 {
                    self.journal(ui);
                } else {
                    ScrollArea::vertical()
                        .id_salt(self.page)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.add_enabled_ui(!self.working(), |ui| match self.page {
                                0 => self.home(ui),
                                1 => self.services(ui),
                                2 => self.lists(ui),
                                3 => self.updates(ui),
                                4 => self.preferences(ui),
                                6 => self.telegram(ui),
                                _ => (),
                            });
                        });
                }
            });
        if self.picker {
            self.strategy_picker(ctx);
        }
        self.log_details(ctx);
        if let Some((text, task)) = self.confirm.clone() {
            dialog(ctx, "ask").show(ctx, |ui| {
                ui.set_width(390.);
                title(ui, "Подтверждение");
                ui.label(text);
                ui.horizontal(|ui| {
                    if btn(ui, "Продолжить") {
                        self.confirm = None;
                        if matches!(task, Task::Quit) {
                            self.editor.dirty = false;
                            self.quit();
                        } else {
                            self.queue(task);
                        }
                    }
                    if btn(ui, "Отмена") || ui.input(|i| i.key_pressed(Key::Escape)) {
                        self.confirm = None;
                    }
                });
            });
        }
    }
    fn capture(&mut self, ctx: &Context, n: usize) {
        if let Some(image) = ctx.input(|i| {
            i.events.iter().find_map(|e| {
                if let egui::Event::Screenshot { image, .. } = e {
                    Some(image.clone())
                } else {
                    None
                }
            })
        }) {
            let bytes = image
                .pixels
                .iter()
                .flat_map(|p| p.to_array())
                .collect::<Vec<_>>();
            image::save_buffer(
                if self.log.selected.is_some() {
                    "ByPass-log-entry.png".to_string()
                } else if self.picker {
                    "ByPass-strategies.png".to_string()
                } else if self.page == 0 && self.base {
                    "ByPass-connected.png".to_string()
                } else {
                    format!("ByPass-preview-{}.png", self.page)
                },
                &bytes,
                image.width() as u32,
                image.height() as u32,
                image::ColorType::Rgba8,
            )
            .unwrap();
            if self.picker {
                self.picker = false;
                self.smoke = Some(0);
            } else if self.page == 0 && !self.base && self.log.dropped > 0 {
                self.base = true;
                self.smoke = Some(0);
            } else if self.page == 5 && self.log.selected.is_none() && !self.log.entries.is_empty()
            {
                self.log.selected = self.log.entries.front().cloned();
                self.smoke = Some(0);
            } else if self.page == PAGES.len() - 1 {
                self.exiting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                self.log.selected = None;
                self.base = false;
                self.page += 1;
                self.smoke = Some(0);
            }
        } else {
            if n == 3 {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
            }
            if n > 180 {
                std::process::exit(2);
            }
            self.smoke = Some(n + 1);
        }
        ctx.request_repaint();
    }
}
impl eframe::App for App {
    fn clear_color(&self, visuals: &Visuals) -> [f32; 4] {
        visuals.window_fill.to_normalized_gamma_f32()
    }
    fn logic(&mut self, ctx: &Context, _: &mut eframe::Frame) {
        if self.exiting {
            return;
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.smoke.is_some() {
                return;
            }
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if matches!(self.busy, Some(Task::Legacy))
                || self.pending.iter().any(|t| matches!(t, Task::Legacy))
            {
                ctx.request_repaint();
            } else if self.tray.as_ref().is_some_and(Shell::ready) {
                self.hide = true;
            } else {
                self.quit();
            }
        }
        // The worker can change state while the window is hidden. Process its
        // notifications before deciding what a tray toggle should do.
        self.events(ctx);
        while let Some(action) = self
            .tray
            .as_ref()
            .and_then(|shell| shell.actions.try_recv().ok())
        {
            self.hide = false;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(ViewportCommand::Focus);
            match action {
                Action::Show => (),
                Action::Toggle => {
                    self.page = 0;
                    self.toggle();
                }
                Action::Telegram => {
                    self.page = 6;
                    if !self.s.proxy() && !self.working() && self.confirm.is_none() {
                        self.queue(Task::Telegram(!self.tg));
                    }
                }
                Action::Stop => self.stop_all(),
                Action::Quit => self.quit(),
            }
        }
        if let Some(warning) = self.tray.as_ref().and_then(Shell::sync) {
            self.note(warning, true);
        }
        // eframe shows the window after first paint. Its logic pass keeps
        // processing worker events even when the UI is hidden.
        if self.hide && ctx.cumulative_pass_nr() == 0 {
            ctx.request_repaint();
        } else if self.hide {
            self.hide = false;
            if let Some(shell) = &self.tray {
                shell.hide();
            }
        }
        self.wake_pending(ctx);
    }
    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        // Windows doesn't always report a hidden HWND as occluded to winit.
        if self.exiting
            || self.hide
            || (ui.ctx().cumulative_pass_nr() != 0 && self.tray.as_ref().is_some_and(Shell::hidden))
        {
            return;
        }
        let before = self.s.clone();
        self.panels(ui);
        if let Some(n) = self.smoke {
            self.capture(ui.ctx(), n);
            return;
        }
        if self.s != before {
            if let Err(e) = self.s.save(&self.root) {
                self.s = before;
                self.fail(e);
            } else {
                if self.s.visual_theme != before.visual_theme
                    || self.s.reduce_motion != before.reduce_motion
                {
                    scheme(ui.ctx(), &self.s);
                    shell::style_frame(ui.ctx(), frame);
                    ui.ctx().request_repaint();
                }
                if self.s.scope() != before.scope()
                    || self.s.voice != before.voice
                    || self.s.strict_scope != before.strict_scope
                {
                    self.scores.clear();
                    self.skip.clear();
                    self.probes = Default::default();
                }
                if self.s.scope() != before.scope()
                    || self.s.strategy != before.strategy
                    || self.s.proxy_strategy != before.proxy_strategy
                {
                    self.probes = Default::default();
                }
            }
        }
        self.wake_pending(ui.ctx());
    }
}
impl App {
    fn wake_pending(&self, ctx: &Context) {
        if !self.pending.is_empty() && self.busy.is_none() && self.confirm.is_none() {
            ctx.request_repaint();
        }
    }
}
pub fn launch(root: PathBuf, s: Settings, args: &[String], preview: bool) -> Result<()> {
    // eframe creates the client hidden. Warm up the renderer while the native
    // overlay plays, then let the first paint reveal the client.
    let splash = crate::splash::enabled(preview, args, s.reduce_motion).then(|| {
        std::thread::Builder::new()
            .name("ByPass intro".into())
            .spawn(crate::splash::show)
    });
    let icon = eframe::icon_data::from_png_bytes(intro::BEAR).context("Ошибка чтения значка")?;
    let icons = shell::bears(icon);
    let options = eframe::NativeOptions {
        centered: true,
        viewport: ViewportBuilder::default()
            .with_inner_size(if preview && args == ["--smoke-small"] {
                [850., 605.]
            } else {
                [1040., 736.]
            })
            .with_min_inner_size([850., 605.])
            .with_icon(icons[0].clone()),
        ..Default::default()
    };
    renderer::run(
        "ByPass",
        options,
        Box::new(move |cc| {
            let result = splash.map_or(Ok(()), |thread| {
                thread?
                    .join()
                    .map_err(|_| anyhow::anyhow!("Поток заставки завершился с ошибкой"))?
            });
            let mut app = App::new(cc, icons, root, s, args, preview);
            if let Err(error) = result {
                app.log.push(format!("Заставка · {error:#}"), true);
            }
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow::anyhow!("{e}"))
}
