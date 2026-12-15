use crate::{
    host::{Client, Op},
    install,
    network::{self, Proxy},
    store::*,
    updates::*,
    windows,
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    path::PathBuf,
    sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
};
#[derive(Clone)]
pub enum Task {
    Legacy,
    Restore,
    Apply(String),
    Toggle(bool),
    Telegram(bool),
    Relay(bool),
    Startup(bool),
    StopAll,
    ChangeBackend,
    Check,
    Choose(bool, Vec<String>),
    Find(bool),
    Update(bool, Option<Asset>, bool),
    Manual(String),
    Open(bool),
    Dns,
    Inspect,
    Quit,
}
pub enum Event {
    Status(bool, bool, bool),
    Message(String),
    Progress(String),
    Probe(usize, Result<u64>),
    Score(String, Option<u64>),
    Clear,
    Release(bool, Option<Asset>),
    Saved(Settings),
    Owner(bool),
    Exit,
    Done(Result<()>),
}
pub type Request = (Task, Settings, Cancel);
pub type StatusSink = Box<dyn FnMut(bool) + Send>;
struct Worker {
    status: Option<StatusSink>,
    root: PathBuf,
    events: Sender<Event>,
    ctx: eframe::egui::Context,
    helper: Option<Client>,
    proxy: Option<Proxy>,
    browsers: Vec<network::Browser>,
    base: bool,
    tg: bool,
    automatic: bool,
    prior: (bool, bool, bool),
}
pub fn spawn(
    root: PathBuf,
    ctx: eframe::egui::Context,
    preview: bool,
    status: Option<StatusSink>,
) -> (Sender<Request>, Receiver<Event>) {
    let (tx, rx) = channel::<Request>();
    let (events, inbox) = channel();
    thread::spawn(move || {
        let mut w = Worker {
            status,
            root,
            events,
            ctx,
            helper: None,
            proxy: None,
            browsers: vec![],
            base: false,
            tg: false,
            automatic: false,
            prior: (false, false, false),
        };
        if preview {
            return;
        }
        let owner = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                identity(
                    &read(&w.root.join(PROOF), 1048576).ok()?,
                    &read(&exe, 128 << 20).ok()?,
                    VERSION,
                )
                .ok()
            })
            .is_some();
        w.emit(Event::Owner(owner));
        let mut last = Settings::load(&w.root).unwrap_or_default();
        w.poll(&last);
        loop {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok((task, mut s, c)) => {
                    let end = matches!(task, Task::Quit);
                    let result = w.run(task, &mut s, &c);
                    w.poll(&s);
                    last = s;
                    w.emit(Event::Done(result));
                    if end {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => w.poll(&last),
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    (tx, inbox)
}
impl Worker {
    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
        self.ctx.request_repaint();
    }
    fn msg(&self, s: impl Into<String>) {
        self.emit(Event::Message(s.into()));
    }
    fn update(&self, s: &Settings) -> Result<()> {
        s.save(&self.root)?;
        self.emit(Event::Saved(s.clone()));
        Ok(())
    }
    fn report(&mut self) {
        let now = (self.base, self.tg, self.automatic);
        if self.prior != now {
            self.prior = now;
            self.emit(Event::Status(self.base, self.tg, self.automatic));
        }
    }
    fn ask(&mut self, op: Op, s: &Settings) -> Result<()> {
        if self.helper.is_none() {
            self.helper = Some(Client::connect()?);
        }
        let reply = self.helper.as_mut().unwrap().request(op, s);
        if op == Op::Close {
            self.helper = None;
        }
        let status = reply?;
        self.base = status.running;
        self.tg = status.telegram;
        self.report();
        Ok(())
    }
    fn poll(&mut self, s: &Settings) {
        self.browsers.retain_mut(network::Browser::running);
        if let Some(p) = self.proxy.as_mut() {
            if !p.running() {
                self.proxy = None;
                self.browsers.clear();
                self.base = false;
                self.msg("ByeDPI завершил работу");
            }
        } else if self.helper.is_some() && self.ask(Op::Status, s).is_err() {
            self.helper = None;
            self.base = false;
            self.tg = false;
            self.msg("Связь с помощником прервалась");
        }
        if let Ok(service) = windows::startup(&self.root) {
            self.automatic = service.is_some();
            if let Some(status) = service {
                self.base = status.running;
            }
        }
        self.report();
        // Publish the settled state, skipping short-lived selection probes.
        if let Some(status) = &mut self.status {
            status(self.base);
        }
    }
    fn idle(&mut self, s: &Settings) -> Result<()> {
        if self.helper.is_some() && !self.base && !self.tg && !self.automatic {
            self.ask(Op::Close, s)?;
        }
        Ok(())
    }
    fn start(&mut self, s: &Settings) -> Result<()> {
        if s.proxy() {
            ensure!(
                !self.automatic && !self.tg && !windows::other_engine()?,
                "Обнаружено другое подключение"
            );
            self.proxy = Some(Proxy::start(&self.root, s)?);
            self.base = true;
        } else {
            self.ask(Op::Start, s)?;
        }
        self.report();
        Ok(())
    }
    fn stop(&mut self, s: &Settings) -> Result<()> {
        self.browsers.clear();
        if self.proxy.take().is_some() {
            self.base = false;
        } else if self.base {
            self.ask(Op::Stop, s)?;
        }
        self.report();
        Ok(())
    }
    fn all(&mut self, s: &mut Settings) -> Result<()> {
        self.stop(s)?;
        if self.tg {
            self.ask(Op::TelegramOff, s)?;
        }
        if self.automatic {
            self.ask(Op::DisableStartup, s)?;
            self.automatic = false;
            windows::logon(false)?;
            s.start_with_windows = false;
        }
        let flag = s.path(&self.root).join(OPTIONS[2]);
        plain(&flag)?;
        if flag.try_exists()? {
            std::fs::remove_file(flag)?;
        }
        self.update(s)?;
        self.idle(s)
    }
    fn checks(&self, s: &Settings, quick: bool, c: &Cancel) -> Result<Option<u64>> {
        self.emit(Event::Clear);
        network::batch(
            s,
            self.proxy.as_ref().map(|p| p.port),
            quick,
            c,
            |i, result| self.emit(Event::Probe(i, result)),
        )
    }
    fn score(&self, s: &Settings, quick: bool, c: &Cancel) -> Result<Option<u64>> {
        let score = self.checks(s, quick, c)?;
        self.emit(Event::Score(s.strategy.clone(), score));
        Ok(score)
    }
    fn choose(
        &mut self,
        s: &mut Settings,
        quick: bool,
        skip: Vec<String>,
        c: &Cancel,
    ) -> Result<()> {
        let mut profiles = s.profiles(&self.root);
        profiles.retain(|p| !skip.contains(p));
        profiles.sort_by_key(|name| {
            if *name == s.working_strategy && s.working_strategy_engine == s.engine {
                0
            } else if *name == s.strategy {
                1
            } else {
                2
            }
        });
        let old = s.strategy.clone();
        let reconnect = self.base && !skip.contains(&old);
        let result = (|| -> Result<()> {
            self.stop(s)?;
            let mut passed = Vec::new();
            for (i, p) in profiles.iter().enumerate() {
                check_cancel(c)?;
                s.strategy = p.clone();
                self.emit(Event::Progress(format!(
                    "{} / {}    ·    {}",
                    i + 1,
                    profiles.len(),
                    p.trim_end_matches(".bat")
                )));
                self.start(s)?;
                let score = self.score(s, quick, c)?;
                self.stop(s)?;
                if let Some(ms) = score {
                    if quick {
                        self.start(s)?;
                        if self.score(s, false, c)?.is_some() {
                            return self.update(s);
                        }
                        self.stop(s)?;
                    } else {
                        passed.push((ms, p.clone()));
                    }
                }
            }
            passed.sort();
            for (_, p) in passed {
                check_cancel(c)?;
                s.strategy = p;
                self.start(s)?;
                if self.score(s, false, c)?.is_some() {
                    return self.update(s);
                }
                self.stop(s)?;
            }
            bail!("Все проверки не прошла ни одна стратегия")
        })();
        if result.is_err() {
            let _ = self.stop(s);
            s.strategy = old;
            if reconnect {
                self.start(s)?;
            } else {
                self.idle(s)?;
            }
        }
        result
    }
    fn run(&mut self, task: Task, s: &mut Settings, c: &Cancel) -> Result<()> {
        match task {
            Task::Restore => {
                ensure!(
                    !self.base && !self.tg && !self.automatic,
                    "Сначала остановите подключения и автозапуск"
                );
                *s = crate::catalog::restore(&self.root, s)?;
                self.emit(Event::Saved(s.clone()));
                self.emit(Event::Clear);
                self.msg("Подготовлено ядро zapret 2.0.0. Прежняя папка сохранена.");
            }
            Task::Apply(name) => {
                ensure!(
                    !s.proxy() && s.profiles(&self.root).contains(&name),
                    "Стратегия не найдена"
                );
                let old = s.clone();
                let reconnect = self.base;
                let mut next = old.clone();
                next.strategy = name;
                let result = (|| -> Result<()> {
                    if reconnect {
                        self.stop(s)?;
                        self.start(&next)?;
                    }
                    self.update(&next)
                })();
                if let Err(e) = result {
                    if reconnect {
                        if self.base {
                            self.stop(&next)?;
                        }
                        self.start(&old)
                            .context("Не удалось вернуть прошлую стратегию")?;
                    }
                    return Err(e);
                }
                *s = next;
                self.emit(Event::Clear);
                self.msg(format!(
                    "Выбрана стратегия {}",
                    s.strategy.trim_end_matches(".bat")
                ));
            }
            Task::Toggle(on) => {
                self.emit(Event::Clear);
                if on {
                    self.stop(s)?;
                    self.start(s)?;
                    self.msg("Подключение запущено");
                } else {
                    self.stop(s)?;
                    if !self.tg && self.automatic {
                        self.all(s)?;
                    } else {
                        self.idle(s)?;
                    }
                    self.msg("Основное подключение остановлено");
                }
            }
            Task::Telegram(on) | Task::Relay(on) => {
                ensure!(!s.proxy(), "Для Telegram нужен zapret");
                let relay = matches!(task, Task::Relay(_));
                let path = s.path(&self.root).join(OPTIONS[if relay { 3 } else { 2 }]);
                plain(&path)?;
                let old = if path.try_exists()? {
                    Some(read(&path, 4096)?)
                } else {
                    None
                };
                if on {
                    write(
                        &path,
                        if relay {
                            b"flowseal-relay-opt-in-v1\r\n"
                        } else {
                            b"telegram-tcp-split-v1\r\n"
                        },
                    )?;
                } else if old.is_some() {
                    std::fs::remove_file(&path)?;
                }
                if !relay || self.tg {
                    if let Err(e) = self.ask(
                        if on || relay {
                            Op::Telegram
                        } else {
                            Op::TelegramOff
                        },
                        s,
                    ) {
                        if let Some(old) = old {
                            write(&path, &old)?;
                        } else if path.is_file() {
                            std::fs::remove_file(path)?;
                        }
                        return Err(e);
                    }
                }
                self.idle(s)?;
            }
            Task::Startup(enabled) => {
                let reconnect = self.base;
                if enabled {
                    if reconnect {
                        self.stop(s)?;
                    }
                    self.ask(Op::EnableStartup, s)?;
                    if let Err(e) = windows::logon(true) {
                        self.ask(Op::DisableStartup, s)?;
                        return Err(e);
                    }
                } else {
                    self.ask(Op::DisableStartup, s)?;
                    windows::logon(false)?;
                }
                self.automatic = enabled;
                s.start_with_windows = enabled;
                self.update(s)?;
                if reconnect && !enabled {
                    self.start(s)?;
                }
                self.idle(s)?;
            }
            Task::StopAll | Task::ChangeBackend => {
                self.all(s)?;
                self.emit(Event::Clear);
                if matches!(task, Task::ChangeBackend) {
                    s.backend = if s.proxy() { "zapret" } else { "byedpi" }.into();
                    self.update(s)?;
                } else {
                    self.msg(if windows::driver_active()? {
                        "Подключения остановлены. Осталась регистрация WinDivert"
                    } else {
                        "Подключения и автозапуск выключены"
                    });
                }
            }
            Task::Check => {
                if self.checks(s, false, c)?.is_some() {
                    self.msg("Все выбранные сервисы ответили");
                } else {
                    self.msg("Часть проверок не пройдена. Подробности в журнале.");
                }
            }
            Task::Choose(quick, skip) => {
                self.choose(s, quick, skip, c)?;
                self.msg(format!("Выбрана стратегия {}", s.strategy));
            }
            Task::Dns => self.msg(network::dns()?),
            Task::Open(youtube) => {
                if s.proxy() {
                    ensure!(self.proxy.is_some(), "Включите ByeDPI");
                }
                self.browsers.push(network::browser(
                    &self.root,
                    self.proxy.as_ref().map(|p| p.port),
                    youtube,
                )?);
            }
            Task::Inspect => self.msg(format!(
                "winws {}  ·  WinDivert {}  ·  Автозапуск {}",
                if windows::other_engine()? {
                    "работает"
                } else {
                    "остановлен"
                },
                if windows::driver_active()? {
                    "зарегистрирован"
                } else {
                    "не найден"
                },
                if windows::startup(&self.root)?.is_some() {
                    "включён"
                } else {
                    "выключен"
                }
            )),
            Task::Find(shell) => {
                if shell {
                    drop(install::lock_current()?);
                }
                let Some(a) = latest(shell, None, c)? else {
                    self.msg("Нет более новой версии ByPass");
                    self.emit(Event::Release(shell, None));
                    return Ok(());
                };
                let installed = if shell {
                    VERSION.into()
                } else {
                    core_version(&s.path(&self.root))?
                };
                if version(&a.ver)? > version(&installed)? {
                    self.msg(format!("Доступна версия {}", a.ver));
                    self.emit(Event::Release(shell, Some(a)));
                } else {
                    self.msg(if shell {
                        "Установлена последняя версия ByPass"
                    } else {
                        "Установлена последняя версия ядра"
                    });
                    self.emit(Event::Release(shell, None));
                }
            }
            Task::Manual(v) => {
                let a = latest(true, Some(&v), c)?.context("Нет выбранного выпуска")?;
                self.run(Task::Update(true, Some(a), true), s, c)?;
            }
            Task::Legacy => {
                let _target = install::lock_current()?;
                self.emit(Event::Progress(
                    "Проверяю подпись ByPass 0.7.1 и .NET Framework".into(),
                ));
                let stage = crate::legacy::prepare(&self.root)?;
                check_cancel(c)?;
                self.emit(Event::Progress(
                    "Сохраняю настройки и останавливаю подключения".into(),
                ));
                self.all(s)?;
                if self.helper.is_some() {
                    self.ask(Op::Close, s)?;
                }
                crate::legacy::launch(stage)?;
                self.emit(Event::Exit);
            }
            Task::Update(shell, asset, manual) => {
                let _target = shell.then(install::lock_current).transpose()?;
                let data = asset
                    .as_ref()
                    .map(|a| {
                        a.fetch(c, &|p| {
                            self.emit(Event::Progress(format!("Загрузка    {p} %")))
                        })
                    })
                    .transpose()?;
                check_cancel(c)?;
                if shell {
                    self.emit(Event::Progress("Проверяю подпись обновления ByPass".into()));
                    let dir = install::stage(
                        &self.root,
                        asset.as_ref().context("Нет выпуска")?,
                        data.as_deref().context("Нет пакета")?,
                    )?;
                    check_cancel(c)?;
                    let reconnect = self.base && !self.automatic && !manual;
                    if manual {
                        write(
                            &dir.join("settings-before-install.json"),
                            &serde_json::to_vec(s)?,
                        )?;
                        self.all(s)?;
                        s.auto_install_core = false;
                        s.auto_install_shell = false;
                        self.update(s)?;
                    }
                    if !self.automatic {
                        self.stop(s)?;
                    }
                    if let Err(e) = install::launch(&dir, reconnect, false) {
                        if reconnect {
                            self.start(s)?;
                        }
                        return Err(e);
                    }
                    if self.helper.is_some() {
                        let _ = self.ask(Op::Close, s);
                    }
                    self.emit(Event::Exit);
                } else {
                    ensure!(!s.proxy(), "Сначала выберите zapret");
                    let old = s.clone();
                    let reconnect = self.base;
                    let next = switch(&self.root, s, asset.as_ref().zip(data.as_deref()), c)?;
                    if reconnect {
                        if let Err(e) = self.stop(s).and_then(|_| self.start(&next)) {
                            old.save(&self.root)?;
                            if !self.base {
                                self.start(&old)?
                            }
                            return Err(e);
                        }
                    }
                    *s = next;
                    self.emit(Event::Saved(s.clone()));
                    self.emit(Event::Release(false, None));
                    self.msg("Ядро переключено");
                }
            }
            Task::Quit => {
                self.browsers.clear();
                if !self.automatic {
                    let _ = self.stop(s);
                }
                if self.helper.is_some() {
                    let _ = self.ask(Op::Close, s);
                }
                self.emit(Event::Exit)
            }
        }
        Ok(())
    }
}
