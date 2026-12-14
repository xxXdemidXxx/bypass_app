use crate::{store::*, updates::*};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::{self, OpenOptions},
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::*};
fn validate(dir: &Path) -> Result<String> {
    let proof = read(&dir.join(PROOF), 1048576)?;
    let release = verified(&read(&dir.join("release-proof.json"), 1048576)?)?;
    let ver = release["tag_name"]
        .as_str()
        .and_then(|v| v.strip_prefix('v'))
        .context("Нет версии")?;
    version(ver)?;
    let id = identity(&proof, &read(&dir.join("ByPass.exe"), 128 << 20)?, ver)?;
    ensure!(
        release["source_commit"] == id["source_commit"]
            && id["shell_files"] == release["shell_files"]
            && release["draft"] == false
            && release["prerelease"] == false,
        "Подписи пакета не совпадают"
    );
    Ok(ver.to_owned())
}
pub fn stage(root: &Path, a: &Asset, bytes: &[u8]) -> Result<PathBuf> {
    ensure!(
        digest(bytes) == a.hash && bytes.len() as u64 == a.size,
        "Файл обновления повреждён"
    );
    let stage = Scratch::new(&root.join("data/app-updates"))?;
    unpack(bytes, &stage.0)?;
    let sub = stage.0.join("ByPass");
    write(&sub.join("release-proof.json"), &a.proof)?;
    ensure!(validate(&sub)? == a.ver, "Не совпадает версия");
    let ready = stage
        .0
        .with_file_name(format!("{:032x}", rand::random::<u128>()));
    fs::create_dir(&ready)?;
    for name in ["ByPass.exe", PROOF, "release-proof.json"] {
        fs::rename(sub.join(name), ready.join(name))?;
    }
    Ok(ready)
}
pub fn launch(dir: &Path, reconnect: bool, tray: bool) -> Result<()> {
    let source = dir.join("ByPass.exe");
    let _locked = OpenOptions::new().read(true).share_mode(1).open(&source)?;
    validate(dir)?;
    launch_helper(dir, &source, "--apply-native", reconnect, tray)
}
pub(super) fn launch_helper(
    dir: &Path,
    source: &Path,
    mode: &str,
    reconnect: bool,
    tray: bool,
) -> Result<()> {
    ensure!(
        !dir.join("ready").try_exists()?,
        "Установщик уже запускался"
    );
    let mut cmd = Command::new(source);
    cmd.arg(mode)
        .arg(std::process::id().to_string())
        .arg(std::env::current_exe()?);
    if reconnect {
        cmd.arg("--connect");
    }
    if tray {
        cmd.arg("--tray");
    }
    let mut child = cmd.spawn()?;
    let start = Instant::now();
    while !dir.join("ready").is_file() {
        ensure!(
            child.try_wait()?.is_none(),
            "Установщик завершился до подтверждения"
        );
        if start.elapsed().as_secs() > 10 {
            let _ = child.kill();
            bail!("Установщик не ответил")
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    Ok(())
}
pub fn apply(dir: &Path, pid: u32, target: &Path, args: &[String]) -> Result<()> {
    ensure!(validate(dir)? == VERSION, "Версия установщика отличается");
    let root = wait_for_parent(dir, pid, target)?;
    replace_native(dir, target, root, args)
}
// The .NET updater also accepted versioned portable filenames. The suffix
// refers to the first download and can differ from the installed version.
pub(super) fn check_target(target: &Path) -> Result<()> {
    let name = target
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    let allowed = name.strip_suffix(".exe").is_some_and(|stem| {
        let (base, valid) = match stem.split_once('-') {
            None => (stem, true),
            Some((base, suffix)) => (
                base,
                (2..=4).contains(&suffix.split('.').count())
                    && suffix
                        .split('.')
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())),
            ),
        };
        valid && matches!(base, "bypass" | "obhod")
    });
    ensure!(allowed, "Запустите ByPass.exe из папки приложения");
    plain(target)
}
pub(super) fn wait_for_parent<'a>(dir: &Path, pid: u32, target: &'a Path) -> Result<&'a Path> {
    plain(dir)?;
    check_target(target)?;
    let root = target.parent().context("Нет папки установки")?;
    ensure!(
        dir.parent() == Some(root.join("data/app-updates").as_path()),
        "Неправильный путь установки"
    );
    let raw = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    ensure!(!raw.is_null(), "Нет родительского процесса");
    let parent = unsafe { std::os::windows::io::OwnedHandle::from_raw_handle(raw) };
    let mut buf = [0; 32768];
    let mut len = 32768;
    ensure!(
        unsafe { QueryFullProcessImageNameW(raw, 0, buf.as_mut_ptr(), &mut len) } != 0
            && Path::new(&String::from_utf16(&buf[..len as usize])?) == target,
        "Неизвестный процесс"
    );
    write(&dir.join("ready"), b"1")?;
    ensure!(
        unsafe { WaitForSingleObject(parent.as_raw_handle(), 30000) } == WAIT_OBJECT_0,
        "Приложение не завершилось"
    );
    Ok(root)
}
fn replace_native(dir: &Path, target: &Path, root: &Path, args: &[String]) -> Result<()> {
    let identity = root.join(PROOF);
    let old = if identity.is_file() {
        Some(read(&identity, 1048576)?)
    } else {
        None
    };
    let backup = target.with_extension("exe.previous");
    write(&backup, &read(target, 128 << 20)?)?;
    let start = || {
        Command::new(target)
            .current_dir(root)
            .args(
                args.iter()
                    .filter(|a| matches!(a.as_str(), "--tray" | "--connect")),
            )
            .spawn()
    };
    let result = (|| -> Result<()> {
        validate(dir)?;
        write(target, &read(&dir.join("ByPass.exe"), 128 << 20)?)?;
        write(&identity, &read(&dir.join(PROOF), 1048576)?)?;
        crate::updates::identity(
            &read(&identity, 1048576)?,
            &read(target, 128 << 20)?,
            VERSION,
        )?;
        start()?;
        Ok(())
    })();
    if let Err(e) = result {
        write(target, &read(&backup, 128 << 20)?)?;
        if let Some(old) = old {
            write(&identity, &old)?;
        } else if identity.is_file() {
            fs::remove_file(identity)?;
        }
        start()?;
        return Err(e);
    }
    Ok(())
}
