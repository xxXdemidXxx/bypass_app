//! Offline downgrade to the last public .NET client. Never execute .previous
//! or trust a loose EXE, local config or proof as the source of the downgrade.
use crate::{
    catalog, install,
    store::{plain, read, write, Settings},
    updates::{digest, verified, Scratch, PROOF},
};
use anyhow::{bail, ensure, Context, Result};
use std::{
    fs::{self, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};
use winreg::{enums::*, RegKey};
#[cfg(all(test, feature = "bundled-core"))]
mod tests;

pub const VERSION: &str = "0.7.1";
const COMMIT: &str = "e58b27d11803f954d8325c8829e245a2f6c9e27a";
const HELPER: &str = "rollback-helper.exe";
const SETTINGS: &str = "data/settings.json";
const OUTCOME: &str = "data/app-update-result.json";
const LIMIT: u64 = 128 << 20;
const SMALL: u64 = 1 << 20;

#[cfg(feature = "bundled-core")]
const FILES: Package = Package {
    exe: include_bytes!("../downloads/legacy-0.7.1/Obhod.exe"),
    config: include_bytes!("../downloads/legacy-0.7.1/Obhod.exe.config"),
    proof: include_bytes!("../downloads/legacy-0.7.1/build-proof.json"),
    release: include_bytes!("../downloads/legacy-0.7.1/update.json"),
};
#[cfg(not(feature = "bundled-core"))]
const FILES: Package = Package {
    exe: &[],
    config: &[],
    proof: &[],
    release: &[],
};

#[derive(Clone, Copy)]
struct Package<'a> {
    exe: &'a [u8],
    config: &'a [u8],
    proof: &'a [u8],
    release: &'a [u8],
}
impl Package<'_> {
    fn verify(&self) -> Result<()> {
        ensure!(catalog::BUNDLED, "В этой сборке нет пакета 0.7.1");
        let release = verified(self.release)?;
        let build = verified(self.proof)?;
        let files = &build["shell_files"];
        ensure!(
            release["tag_name"] == "v0.7.1"
                && release["draft"] == false
                && release["prerelease"] == false
                && release["source_commit"] == COMMIT
                && build["source_commit"] == COMMIT
                && build["version"] == VERSION
                && build["owner"] == "xxXdemidXxx"
                && build["kind"] == "ByPass-build"
                && release["shell_files"] == *files
                && files["exe"] == digest(self.exe)
                && files["config"] == digest(self.config),
            "Пакет 0.7.1 не соответствует подписанному выпуску"
        );
        Ok(())
    }
}

fn framework() -> Result<()> {
    let release = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(
            r"SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full",
            KEY_READ | KEY_WOW64_32KEY,
        )
        .and_then(|key| key.get_value::<u32, _>("Release"))
        .unwrap_or(0);
    ensure!(
        release >= 528040,
        "Для ByPass 0.7.1 нужен .NET Framework 4.8 или новее"
    );
    Ok(())
}

fn legacy_settings(root: &Path) -> Result<Vec<u8>> {
    let mut s = Settings::load(root)?;
    let profiles = s.profiles(root);
    catalog::inspect(root, &s, &profiles).context("Сначала восстановите ядро в «Подключении»")?;
    ensure!(
        profiles.contains(&s.strategy),
        "Сначала выберите доступную стратегию"
    );
    s.start_with_windows = false;
    s.auto_install_shell = false;
    s.auto_install_core = false;
    // JavaScriptSerializer matches property names without regard to case.
    s.extra.retain(|name, _| {
        !["StartWithWindows", "AutoInstallShell", "AutoInstallCore"]
            .iter()
            .any(|key| name.eq_ignore_ascii_case(key))
    });
    Ok(serde_json::to_vec_pretty(&s)?)
}

fn config(target: &Path) -> PathBuf {
    let mut name = target.as_os_str().to_owned();
    name.push(".config");
    name.into()
}

pub fn prepare(root: &Path) -> Result<Scratch> {
    let target = std::env::current_exe()?;
    install::check_target(&target)?;
    FILES.verify()?;
    framework()?;
    legacy_settings(root)?;
    for path in [config(&target), root.join(PROOF), root.join(OUTCOME)] {
        plain(&path)?;
        if path.try_exists()? {
            read(&path, SMALL)?;
        }
    }
    let stage = Scratch::new(&root.join("data/app-updates"))?;
    let settings = root.join(SETTINGS);
    if settings.try_exists()? {
        write(
            &stage.0.join("settings-before-install.json"),
            &read(&settings, SMALL)?,
        )?;
    }
    write(&stage.0.join(HELPER), &read(&target, LIMIT)?)?;
    Ok(stage)
}

pub fn launch(stage: Scratch) -> Result<()> {
    let dir = stage
        .0
        .with_file_name(format!("legacy-{:032x}", rand::random::<u128>()));
    fs::rename(&stage.0, &dir)?;
    let source = dir.join(HELPER);
    let _locked = OpenOptions::new().read(true).share_mode(1).open(&source)?;
    ensure!(
        read(&source, LIMIT)? == read(&std::env::current_exe()?, LIMIT)?,
        "Копия установщика повреждена"
    );
    install::launch_helper(&dir, &source, "--apply-legacy", false, false)
}

struct Previous {
    path: PathBuf,
    bytes: Option<Vec<u8>>,
}
impl Previous {
    fn save(path: PathBuf, backup: &Path, max: u64) -> Result<Self> {
        plain(&path)?;
        let bytes = if path.try_exists()? {
            let bytes = read(&path, max)?;
            write(&backup.join(path.file_name().unwrap()), &bytes)?;
            Some(bytes)
        } else {
            None
        };
        Ok(Self { path, bytes })
    }
    fn restore(&self) -> Result<()> {
        if let Some(bytes) = &self.bytes {
            write(&self.path, bytes)?;
        } else if self.path.try_exists()? {
            plain(&self.path)?;
            fs::remove_file(&self.path)?;
        }
        Ok(())
    }
}

fn replace(
    root: &Path,
    target: &Path,
    dir: &Path,
    start: impl FnOnce() -> Result<()>,
) -> Result<()> {
    FILES.verify()?;
    let settings = legacy_settings(root)?;
    let cfg = config(target);
    let backup = dir.join("backup");
    plain(&backup)?;
    fs::create_dir(&backup)?;
    let originals = [
        Previous::save(root.join(SETTINGS), &backup, SMALL)?,
        Previous::save(root.join(OUTCOME), &backup, SMALL)?,
        Previous::save(root.join(PROOF), &backup, SMALL)?,
        Previous::save(cfg.clone(), &backup, SMALL)?,
        Previous::save(target.to_owned(), &backup, LIMIT)?,
    ];
    let changes = [
        settings.as_slice(),
        br#"{"Success":true,"Version":"0.7.1","Error":""}"#,
        FILES.proof,
        FILES.config,
        FILES.exe,
    ];
    let mut written = 0;
    let result = (|| -> Result<()> {
        // The EXE is switched last. Keep the verified .NET configuration and
        // executable read-locked while Windows starts the legacy process.
        for (old, bytes) in originals.iter().zip(changes) {
            write(&old.path, bytes)?;
            written += 1;
        }
        let lock = |path: &Path| OpenOptions::new().read(true).share_mode(1).open(path);
        let (_exe, _config, _proof) = (lock(target)?, lock(&cfg)?, lock(&root.join(PROOF))?);
        Package {
            exe: &read(target, LIMIT)?,
            config: &read(&cfg, SMALL)?,
            proof: &read(&root.join(PROOF), SMALL)?,
            ..FILES
        }
        .verify()?;
        start()
    })();
    if let Err(error) = result {
        let mut failed = Vec::new();
        for old in originals[..written].iter().rev() {
            if let Err(e) = old.restore() {
                failed.push(format!("{} · {e}", old.path.display()));
            }
        }
        ensure!(
            failed.is_empty(),
            "Сбой восстановления. Копия в {}. {}",
            backup.display(),
            failed.join(", ")
        );
        return Err(error.context("Не удалось запустить 0.7.1. Файлы текущей версии восстановлены"));
    }
    Ok(())
}

pub fn apply(dir: &Path, pid: u32, target: &Path) -> Result<()> {
    install::check_target(target)?;
    FILES.verify()?;
    framework()?;
    let me = std::env::current_exe()?;
    let current = read(&me, LIMIT)?;
    ensure!(
        me == dir.join(HELPER) && current == read(target, LIMIT)?,
        "Установщик не совпадает с текущей программой"
    );
    let root = install::wait_for_parent(dir, pid, target)?;
    ensure!(current == read(target, LIMIT)?, "Файл приложения изменился");
    let result = replace(root, target, dir, || {
        let mut child = Command::new(target).current_dir(root).spawn()?;
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(2) {
            if let Some(code) = child.try_wait()? {
                bail!("ByPass 0.7.1 завершился при запуске ({code})");
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        Ok(())
    });
    if result.is_err() && read(target, LIMIT)? == current {
        let _ = Command::new(target).current_dir(root).spawn();
    }
    result
}
