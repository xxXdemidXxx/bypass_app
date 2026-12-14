use crate::{store::*, strategy, telegram, updates, windows};
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    thread,
    time::{Duration, Instant},
};
use windows::wide;
use windows_sys::Win32::{
    Foundation::*,
    Storage::FileSystem::*,
    System::{Pipes::*, Threading::*},
    UI::Shell::*,
};

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
pub enum Op {
    Start,
    Stop,
    Telegram,
    TelegramOff,
    EnableStartup,
    DisableStartup,
    Status,
    Close,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Status {
    pub running: bool,
    pub telegram: bool,
    pub error: String,
}
fn send<T: Serialize>(pipe: &mut File, obj: &T) -> Result<()> {
    let data = serde_json::to_vec(obj)?;
    ensure!(data.len() < 65536, "Слишком большая команда");
    pipe.write_all(&(data.len() as u32).to_le_bytes())?;
    pipe.write_all(&data)?;
    Ok(())
}
fn receive<T: serde::de::DeserializeOwned>(pipe: &mut File) -> Result<T> {
    let mut head = [0; 4];
    pipe.read_exact(&mut head)?;
    let len = u32::from_le_bytes(head) as usize;
    ensure!((1..65536).contains(&len), "Размер сообщения");
    let mut data = vec![0; len];
    pipe.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}
fn channel(id: u128) -> String {
    format!(r"\\.\pipe\ByPass-{id:032x}")
}
pub struct Client {
    pipe: File,
    process: OwnedHandle,
}
impl Client {
    pub fn connect() -> Result<Self> {
        let id = rand::random();
        let name = wide(channel(id));
        let exe = std::env::current_exe()?;
        plain(&exe)?;
        let image = wide(&exe);
        let args = wide(format!("--engine-host {} {id}", std::process::id()));
        let verb = wide("runas");
        unsafe {
            let handle = CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
                1,
                131072,
                131072,
                0,
                null(),
            );
            ensure!(
                handle != INVALID_HANDLE_VALUE,
                "Не удалось открыть локальный канал"
            );
            let pipe = File::from_raw_handle(handle);
            let mut launch: SHELLEXECUTEINFOW = std::mem::zeroed();
            launch.cbSize = std::mem::size_of_val(&launch) as _;
            launch.fMask = SEE_MASK_NOCLOSEPROCESS;
            launch.lpFile = image.as_ptr();
            launch.lpParameters = args.as_ptr();
            launch.lpVerb = verb.as_ptr();
            if ShellExecuteExW(&mut launch) == 0 {
                return Err(std::io::Error::last_os_error()).context("Запуск помощника отменён");
            }
            ensure!(!launch.hProcess.is_null(), "Нет процесса помощника");
            let process = OwnedHandle::from_raw_handle(launch.hProcess);
            let start = Instant::now();
            while ConnectNamedPipe(handle, null_mut()) == 0
                && GetLastError() != ERROR_PIPE_CONNECTED
            {
                ensure!(
                    start.elapsed().as_secs() < 30
                        && WaitForSingleObject(launch.hProcess, 25) == WAIT_TIMEOUT,
                    "Помощник не ответил"
                );
            }
            let mut pid = 0;
            ensure!(
                GetNamedPipeClientProcessId(handle, &mut pid) != 0
                    && pid != 0
                    && pid == GetProcessId(launch.hProcess),
                "Неизвестный клиент"
            );
            ensure!(
                SetNamedPipeHandleState(handle, &PIPE_WAIT, null(), null()) != 0,
                "Не удалось открыть канал"
            );
            Ok(Self { pipe, process })
        }
    }
    pub fn request(&mut self, op: Op, s: &Settings) -> Result<Status> {
        send(&mut self.pipe, &(op, s))?;
        let started = Instant::now();
        loop {
            let mut count = 0;
            unsafe {
                ensure!(
                    PeekNamedPipe(
                        self.pipe.as_raw_handle(),
                        null_mut(),
                        0,
                        null_mut(),
                        &mut count,
                        null_mut()
                    ) != 0,
                    "Связь с помощником потеряна"
                );
                if count >= 4 {
                    break;
                }
                ensure!(
                    started.elapsed().as_secs()
                        < if matches!(op, Op::Status | Op::Close) {
                            30
                        } else {
                            220
                        }
                        && WaitForSingleObject(self.process.as_raw_handle(), 15) == WAIT_TIMEOUT,
                    "Помощник не отвечает"
                );
            }
        }
        let state: Status = receive(&mut self.pipe)?;
        if !state.error.is_empty() {
            bail!("{}", state.error)
        }
        Ok(state)
    }
}
pub struct Owned {
    pub child: Child,
    _job: OwnedHandle,
}
impl Owned {
    pub fn start(cmd: &mut Command) -> Result<Self> {
        use windows_sys::Win32::System::JobObjects::*;
        unsafe {
            let handle = CreateJobObjectW(null(), null());
            ensure!(!handle.is_null(), "Не удалось создать группу процессов");
            let job = OwnedHandle::from_raw_handle(handle);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            ensure!(
                SetInformationJobObject(
                    handle,
                    JobObjectExtendedLimitInformation,
                    &info as *const _ as _,
                    std::mem::size_of_val(&info) as _
                ) != 0,
                "Нет контроля завершения процесса"
            );
            let mut child = cmd.creation_flags(CREATE_NO_WINDOW).spawn()?;
            if AssignProcessToJobObject(handle, child.as_raw_handle()) == 0 {
                let _ = child.kill();
                let _ = child.wait();
                bail!("Не удалось закрепить процесс")
            }
            Ok(Self { child, _job: job })
        }
    }
    pub fn running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Runtime {
    dir: PathBuf,
    engine: String,
}
impl Runtime {
    fn prepare(root: &Path, s: &Settings, parent: &OwnedHandle) -> Result<Self> {
        let src = s.path(root);
        let (archive, version) = windows::as_parent(parent, || {
            Ok((
                updates::trusted_archive(&src)?,
                updates::core_version(&src)?,
            ))
        })?;
        let stage = updates::Scratch::new(&windows::program_files()?)?;
        let dir = updates::extract_engine(&archive, &stage.0, &version)?;
        // A random directory under Program Files inherits Windows' protected ACL.
        let protected = stage
            .0
            .with_file_name(format!("ByPass-{:032x}", rand::random::<u128>()));
        fs::rename(&dir, &protected)?;
        Ok(Self {
            dir: protected,
            engine: s.engine.clone(),
        })
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        if let Ok(false) = windows::in_use(&self.dir) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}
#[derive(Default)]
struct Host {
    base: Option<Owned>,
    bridge: Option<telegram::Bridge>,
    runtime: Option<Runtime>,
    older: Vec<Runtime>,
}
impl Host {
    fn command(&mut self, op: Op, s: &Settings, root: &Path, parent: &OwnedHandle) -> Result<()> {
        s.validate()?;
        match op {
            Op::Status => return Ok(()),
            Op::Close => {
                self.bridge = None;
                self.base = None;
                return windows::unload(self.runtime.as_ref().map(|r| r.dir.as_path()));
            }
            Op::TelegramOff => {
                self.bridge = None;
                return Ok(());
            }
            Op::Stop => {
                self.base = None;
                return windows::stop_service(root, false);
            }
            Op::DisableStartup => return windows::stop_service(root, true),
            _ => (),
        }
        ensure!(!s.proxy(), "Сначала выберите zapret");
        if op != Op::Telegram {
            self.base = None;
        }
        if self.runtime.as_ref().is_none_or(|r| r.engine != s.engine) {
            let next = Runtime::prepare(root, s, parent)?;
            if let Some(old) = self.runtime.replace(next) {
                self.older.push(old);
            }
        }
        let path = &self.runtime.as_ref().unwrap().dir;
        if op == Op::Telegram {
            self.bridge = None;
            let relay =
                windows::as_parent(parent, || Ok(s.path(root).join(OPTIONS[3]).try_exists()?))?;
            self.bridge = Some(telegram::Bridge::start(path, relay)?);
            return Ok(());
        }
        // Mutable inputs only. No user executables, DLLs, scripts or Lua are copied.
        let data = windows::as_parent(parent, || {
            let src = s.path(root);
            let mut data = Vec::new();
            for name in LISTS
                .iter()
                .chain(OPTIONS[..2].iter())
                .chain(["lists/ipset-all.txt"].iter())
            {
                let p = src.join(name);
                data.push((
                    *name,
                    if p.try_exists()? {
                        Some(read(&p, 16 * 1024 * 1024)?)
                    } else {
                        None
                    },
                ));
            }
            Ok(data)
        })?;
        for (name, data) in data {
            let dest = path.join(name);
            if let Some(data) = data {
                write(&dest, &data)?;
            } else if name.starts_with("utils/") && dest.exists() {
                fs::remove_file(dest)?;
            } else if LISTS.contains(&name) {
                write(
                    &dest,
                    if name == LISTS[2] {
                        b"203.0.113.113/32\r\n"
                    } else {
                        b"domain.example.abc\r\n"
                    },
                )?;
            }
        }
        let args = strategy::arguments(path, s)?;
        let bin = path.join("bin");
        let exe = bin.join(if bin.join("winws2.exe").is_file() {
            "winws2.exe"
        } else {
            "winws.exe"
        });
        let service = windows::startup(root)?;
        if service.is_some() || op == Op::EnableStartup {
            return windows::configure(root, &exe, &args, s);
        }
        ensure!(
            !windows::other_engine()?,
            "Обнаружен другой процесс zapret. Сначала остановите его."
        );
        let mut cmd = Command::new(exe);
        cmd.args(args)
            .current_dir(bin)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut proc = Owned::start(&mut cmd)?;
        let (tx, rx) = std::sync::mpsc::channel();
        for output in [
            Box::new(proc.child.stdout.take().unwrap()) as Box<dyn Read + Send>,
            Box::new(proc.child.stderr.take().unwrap()),
        ] {
            let tx = tx.clone();
            thread::spawn(move || {
                for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
                    let text = String::from_utf8_lossy(&line).to_ascii_lowercase();
                    if text.contains("windivert initialized. capture is started.") {
                        let _ = tx.send(true);
                    }
                    if text.contains("windivert: error opening filter:") {
                        let _ = tx.send(false);
                    }
                }
            });
        }
        drop(tx);
        ensure!(
            matches!(rx.recv_timeout(Duration::from_secs(10)), Ok(true)) && proc.running(),
            "Ядро не подтвердило запуск. Проверьте драйвер и выбранную стратегию."
        );
        self.base = Some(proc);
        Ok(())
    }
}
pub fn serve(root: &Path, pid: u32, id: u128) -> Result<()> {
    let parent = windows::same_app(pid)?;
    let mut pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
        .open(channel(id))?;
    let mut peer = 0;
    ensure!(
        unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut peer) } != 0 && peer == pid,
        "Неверный сервер"
    );
    let mut host = Host::default();
    while let Ok((op, settings)) = receive::<(Op, Settings)>(&mut pipe) {
        let res = host.command(op, &settings, root, &parent);
        let state = Status {
            running: host.base.as_mut().is_some_and(Owned::running)
                || windows::startup(root)
                    .ok()
                    .flatten()
                    .is_some_and(|s| s.running),
            telegram: host.bridge.as_ref().is_some_and(telegram::Bridge::running),
            error: res.err().map(|e| format!("{e:#}")).unwrap_or_default(),
        };
        send(&mut pipe, &state)?;
        if op == Op::Close {
            break;
        }
    }
    Ok(())
}
