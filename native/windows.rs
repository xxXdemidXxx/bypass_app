use crate::store::*;
use anyhow::{bail, ensure, Context, Result};
use std::{
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    Security::*,
    System::{Com::CoTaskMemFree, Diagnostics::ToolHelp::*, Services::*, Threading::*},
    UI::{Shell::*, WindowsAndMessaging::*},
};
use winreg::{enums::*, RegKey};
pub fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}
fn last() -> io::Error {
    io::Error::last_os_error()
}
pub fn error(e: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(e).as_ptr(),
            wide("ByPass").as_ptr(),
            MB_ICONERROR,
        );
    }
}
pub fn instance() -> Option<OwnedHandle> {
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide("Local\\ZapretDesktop-Flowseal").as_ptr());
        let existing = GetLastError() == ERROR_ALREADY_EXISTS;
        if mutex.is_null() {
            return None;
        }
        let guard = OwnedHandle::from_raw_handle(mutex);
        if existing {
            let hwnd = FindWindowW(null(), wide("ByPass").as_ptr());
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
            None
        } else {
            Some(guard)
        }
    }
}
pub fn program_files() -> Result<PathBuf> {
    unsafe {
        let mut ptr = null_mut();
        ensure!(
            SHGetKnownFolderPath(&FOLDERID_ProgramFiles, 0, null_mut(), &mut ptr) == 0,
            "Нет системной папки"
        );
        let mut n = 0;
        while *ptr.add(n) != 0 {
            n += 1;
        }
        let dir = PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(ptr, n)));
        CoTaskMemFree(ptr.cast());
        plain(&dir)?;
        Ok(dir)
    }
}
pub fn same_app(pid: u32) -> Result<OwnedHandle> {
    unsafe {
        let raw = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        ensure!(!raw.is_null(), "Процесс приложения недоступен");
        let parent = OwnedHandle::from_raw_handle(raw);
        let mut buf = [0u16; 32768];
        let mut len = 32768;
        ensure!(
            QueryFullProcessImageNameW(raw, 0, buf.as_mut_ptr(), &mut len) != 0
                && Path::new(&OsString::from_wide(&buf[..len as usize]))
                    == std::env::current_exe()?,
            "Неизвестный процесс"
        );
        Ok(parent)
    }
}
pub fn as_parent<T>(parent: &OwnedHandle, action: impl FnOnce() -> Result<T>) -> Result<T> {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            unsafe {
                if RevertToSelf() == 0 {
                    std::process::abort()
                }
            }
        }
    }
    unsafe {
        let mut token = null_mut();
        if OpenProcessToken(
            parent.as_raw_handle(),
            TOKEN_DUPLICATE | TOKEN_QUERY,
            &mut token,
        ) == 0
        {
            return Err(last().into());
        }
        let _owned = OwnedHandle::from_raw_handle(token);
        if ImpersonateLoggedOnUser(token) == 0 {
            return Err(last().into());
        }
        let _reset = Reset;
        action()
    }
}
pub fn other_engine() -> Result<bool> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        ensure!(
            snap != INVALID_HANDLE_VALUE,
            "Не удалось получить список процессов"
        );
        let _handle = OwnedHandle::from_raw_handle(snap);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of_val(&entry) as _;
        ensure!(
            Process32FirstW(snap, &mut entry) != 0,
            "Не удалось прочитать список процессов"
        );
        loop {
            let len = entry.szExeFile.iter().position(|v| *v == 0).unwrap_or(260);
            if matches!(
                String::from_utf16_lossy(&entry.szExeFile[..len])
                    .to_ascii_lowercase()
                    .as_str(),
                "winws.exe" | "winws2.exe"
            ) {
                return Ok(true);
            }
            if Process32NextW(snap, &mut entry) == 0 {
                break;
            }
        }
        Ok(false)
    }
}
pub fn logon(enable: bool) -> Result<()> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run")?
        .0;
    let cmd = format!("\"{}\" --tray", std::env::current_exe()?.display());
    if let Ok(value) = key.get_value::<String, _>("ByPass") {
        ensure!(
            value.eq_ignore_ascii_case(&cmd),
            "Автозапуск принадлежит другой папке"
        );
    }
    if enable {
        key.set_value("ByPass", &cmd)?;
    } else if key.get_value::<String, _>("ByPass").is_ok() {
        key.delete_value("ByPass")?;
    }
    Ok(())
}
const SERVICE: &str = "ByPass.Startup";
struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}
fn scm(create: bool) -> Result<Sc> {
    let h = unsafe {
        OpenSCManagerW(
            null(),
            null(),
            if create {
                SC_MANAGER_CONNECT | SC_MANAGER_CREATE_SERVICE
            } else {
                SC_MANAGER_CONNECT
            },
        )
    };
    if h.is_null() {
        return Err(last().into());
    }
    Ok(Sc(h))
}
fn open(name: &str, rights: u32) -> Result<Option<Sc>> {
    let mgr = scm(false)?;
    let h = unsafe { OpenServiceW(mgr.0, wide(name).as_ptr(), rights | SERVICE_QUERY_STATUS) };
    if h.is_null() {
        let e = last();
        if e.raw_os_error() == Some(1060) {
            return Ok(None);
        }
        return Err(e.into());
    }
    Ok(Some(Sc(h)))
}
fn state(service: &Sc) -> Result<u32> {
    unsafe {
        let mut s = std::mem::zeroed();
        if QueryServiceStatus(service.0, &mut s) == 0 {
            return Err(last().into());
        }
        Ok(s.dwCurrentState)
    }
}
fn wait(service: &Sc, expected: u32) -> Result<()> {
    let now = Instant::now();
    while state(service)? != expected {
        ensure!(now.elapsed().as_secs() < 10, "Служба не ответила вовремя");
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}
fn stop(service: &Sc) -> Result<()> {
    if state(service)? != SERVICE_STOPPED {
        let mut s = unsafe { std::mem::zeroed() };
        if unsafe { ControlService(service.0, SERVICE_CONTROL_STOP, &mut s) } == 0 {
            return Err(last().into());
        }
        wait(service, SERVICE_STOPPED)?;
    }
    Ok(())
}
fn image(name: &str) -> Result<String> {
    Ok(RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey(format!(r"SYSTEM\CurrentControlSet\Services\{name}"))?
        .get_value("ImagePath")?)
}
pub fn in_use(folder: &Path) -> Result<bool> {
    for name in [SERVICE, "WinDivert"] {
        if open(name, 0)?.is_some()
            && image(name)?
                .to_lowercase()
                .contains(&folder.to_string_lossy().to_lowercase())
        {
            return Ok(true);
        }
    }
    Ok(false)
}
pub struct Startup {
    pub running: bool,
    pub image: String,
}
pub fn startup(root: &Path) -> Result<Option<Startup>> {
    let Some(s) = open(SERVICE, 0)? else {
        return Ok(None);
    };
    let image = image(SERVICE)?;
    let exe = PathBuf::from(
        image
            .strip_prefix('"')
            .and_then(|v| v.split_once('"'))
            .context("Неизвестная служба автозапуска")?
            .0,
    );
    let snap = exe
        .parent()
        .and_then(Path::parent)
        .context("Неизвестная служба")?;
    let record = if snap.parent() == Some(program_files()?.as_path())
        && snap
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .starts_with("ByPass-")
    {
        snap.join("startup.json")
    } else {
        let data =
            PathBuf::from(std::env::var_os("ProgramData").context("ProgramData")?).join("ByPass");
        ensure!(snap.parent() == Some(&data), "Обнаружена чужая служба");
        data.join("startup.json")
    };
    let v: serde_json::Value = serde_json::from_slice(&read(&record, 1048576)?)?;
    ensure!(
        v["Image"] == image
            && v["Installation"]
                .as_str()
                .is_some_and(|s| Path::new(s) == root),
        "Автозапуск принадлежит другой установке"
    );
    Ok(Some(Startup {
        running: state(&s)? == SERVICE_RUNNING,
        image,
    }))
}
pub fn stop_service(root: &Path, remove: bool) -> Result<()> {
    let Some(owned) = startup(root)? else {
        return Ok(());
    };
    let s =
        open(SERVICE, SERVICE_STOP | if remove { 0x10000 } else { 0 })?.context("Нет службы")?;
    ensure!(
        image(SERVICE)? == owned.image,
        "Параметры службы изменились"
    );
    stop(&s)?;
    if remove && unsafe { DeleteService(s.0) } == 0 {
        return Err(last().into());
    }
    Ok(())
}
fn change(service: &Sc, cmd: &str) -> Result<()> {
    if unsafe {
        ChangeServiceConfigW(
            service.0,
            SERVICE_NO_CHANGE,
            SERVICE_NO_CHANGE,
            SERVICE_NO_CHANGE,
            wide(cmd).as_ptr(),
            null(),
            null_mut(),
            null(),
            null(),
            null(),
            null(),
        )
    } == 0
    {
        return Err(last().into());
    }
    Ok(())
}
fn start(s: &Sc) -> Result<()> {
    if unsafe { StartServiceW(s.0, 0, null()) } == 0 {
        return Err(last().into());
    }
    wait(s, SERVICE_RUNNING)
}
pub fn configure(root: &Path, exe: &Path, args: &[String], settings: &Settings) -> Result<()> {
    let old = startup(root)?;
    ensure!(
        !args.iter().any(|a| a.contains('"') || a.ends_with('\\')),
        "Некорректный аргумент"
    );
    let cmd = format!(
        "\"{}\" {}",
        exe.display(),
        args.iter()
            .map(|s| if s.contains(' ') {
                format!("\"{s}\"")
            } else {
                s.clone()
            })
            .collect::<Vec<_>>()
            .join(" ")
    );
    let dir = exe.parent().unwrap().parent().unwrap();
    let record = dir.join("startup.json");
    let value = serde_json::json!({"Image":cmd,"Installation":root,"Engine":settings.engine,"Strategy":settings.strategy,"Snapshot":dir});
    let previous = fs::read(&record).ok();
    let rights =
        SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS | SERVICE_CHANGE_CONFIG | 0x10000;
    let service = if let Some(prev) = &old {
        let s = open(SERVICE, rights)?.context("Служба недоступна")?;
        ensure!(image(SERVICE)? == prev.image, "Команда службы изменена");
        stop(&s)?;
        if let Err(e) = change(&s, &cmd) {
            if prev.running {
                let _ = start(&s);
            }
            return Err(e);
        }
        s
    } else {
        ensure!(!other_engine()?, "Обнаружен сторонний процесс zapret");
        let manager = scm(true)?;
        let h = unsafe {
            CreateServiceW(
                manager.0,
                wide(SERVICE).as_ptr(),
                wide("ByPass").as_ptr(),
                rights,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                wide(&cmd).as_ptr(),
                null(),
                null_mut(),
                null(),
                null(),
                null(),
            )
        };
        if h.is_null() {
            return Err(last().into());
        }
        Sc(h)
    };
    let res = write(&record, &serde_json::to_vec(&value)?).and_then(|_| start(&service));
    if res.is_err() {
        let _ = stop(&service);
        if let Some(old) = old {
            change(&service, &old.image)?;
            if let Some(data) = previous {
                write(&record, &data)?;
            }
            if old.running {
                start(&service)?;
            }
        } else {
            unsafe {
                DeleteService(service.0);
            }
        }
    }
    res
}
pub fn driver_active() -> Result<bool> {
    Ok(open("WinDivert", 0)?.is_some())
}
pub fn unload(folder: Option<&Path>) -> Result<()> {
    let Some(service) = open("WinDivert", SERVICE_STOP | 0x10000)? else {
        return Ok(());
    };
    let Some(dir) = folder else {
        bail!("Выгрузка драйвера не подтверждена")
    };
    let path = image("WinDivert")?;
    let sys = Path::new(path.trim_matches('"').trim_start_matches(r"\??\"));
    ensure!(
        sys == dir.join("bin/WinDivert64.sys") || sys == dir.join("bin/WinDivert32.sys"),
        "Драйвер другой программы оставлен без изменений"
    );
    if state(&service)? != SERVICE_STOPPED {
        ensure!(
            !other_engine()? && !crate::telegram::consumers(dir)?,
            "Драйвер ещё используется"
        );
        ensure!(
            image("WinDivert")? == path && !crate::telegram::consumers(dir)?,
            "Драйвер занят"
        );
        stop(&service)?;
    }
    ensure!(
        state(&service)? == SERVICE_STOPPED && image("WinDivert")? == path,
        "Остановка драйвера не подтверждена"
    );
    if unsafe { DeleteService(service.0) } == 0 {
        return Err(last().into());
    }
    drop(service);
    ensure!(!driver_active()?, "Windows ещё завершает выгрузку");
    Ok(())
}
