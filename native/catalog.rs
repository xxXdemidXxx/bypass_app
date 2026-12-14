//! Discovery uses local files only. A packaged EXE can unpack a fresh,
//! hash-pinned snapshot without relying on the working directory or a network.
use crate::{store::*, updates::*};
use anyhow::{ensure, Result};
use std::{fs, path::Path};

pub const BUNDLED: bool = cfg!(feature = "bundled-core");
pub const HASH: &str = "d684dd566ff286a4c4fc5615e06455058859f01e98142e2853468a9509ac3d70";
#[cfg(feature = "bundled-core")]
const ZIP: &[u8] = include_bytes!("../downloads/zapret-discord-youtube-2.0.0.zip");
#[cfg(not(feature = "bundled-core"))]
const ZIP: &[u8] = &[];

pub const GROUPS: [&str; 6] = [
    "Все",
    "Основная",
    "ALT",
    "FAKE TLS AUTO",
    "SIMPLE FAKE",
    "EXP",
];
pub fn category(name: &str) -> usize {
    if name == "general.bat" {
        1
    } else if name.starts_with("general (ALT") {
        2
    } else if name.contains("(FAKE TLS AUTO") {
        3
    } else if name.contains("(SIMPLE FAKE") {
        4
    } else {
        5
    }
}
pub fn label(profile: &str) -> &str {
    let name = profile.trim_end_matches(".bat");
    name.strip_prefix("general (")
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or(name)
}
pub fn inspect(root: &Path, s: &Settings, profiles: &[String]) -> Result<String> {
    let dir = s.path(root);
    plain(&dir)?;
    ensure!(
        dir.is_dir(),
        "Папка ядра data/engines/{} не найдена",
        s.engine
    );
    ensure!(
        dir.join("service.bat").is_file(),
        "В папке ядра нет service.bat"
    );
    let version = core_version(&dir)?;
    let exe = dir.join(if version.starts_with("2.") {
        "bin/winws2.exe"
    } else {
        "bin/winws.exe"
    });
    plain(&exe)?;
    ensure!(exe.is_file(), "Отсутствует исполняемый файл ядра {version}");
    ensure!(!profiles.is_empty(), "В папке ядра нет стратегий");
    let expected = match version.as_str() {
        "1.10.3" | "1.10.4" => 22,
        "2.0.0" => 24,
        _ => 0,
    };
    ensure!(
        profiles.len() >= expected,
        "Найдено {} из {expected} стратегий ядра {version}",
        profiles.len()
    );
    Ok(version)
}
pub fn restore(root: &Path, s: &Settings) -> Result<Settings> {
    s.validate()?;
    ensure!(
        BUNDLED && digest(ZIP) == HASH,
        "Нет проверенного встроенного ядра. Извлеките весь архив ByPass."
    );
    let dir = s.path(root);
    plain(&dir)?;
    let stage = Scratch::new(&root.join("data"))?;
    let prepared = extract_engine(ZIP, &stage.0, "2.0.0")?;
    write(&prepared.join(ARCHIVE), ZIP)?;
    write(
        &prepared.join(".upstream-release.json"),
        &serde_json::to_vec(
            &serde_json::json!({"version":"2.0.0","archive_sha256":HASH,"archive_size":ZIP.len()}),
        )?,
    )?;
    let ip = read(&prepared.join("lists/ipset-all.txt"), 16 << 20)?;
    write(
        &prepared.join(".upstream-ipset.sha256"),
        digest(&ip).as_bytes(),
    )?;
    preserve(&dir, &prepared)?;
    let mut next = s.clone();
    next.engine = "2.0.0".into();
    if next.path(root).try_exists()? || next.previous_engine == next.engine {
        next.engine = format!("2.0.0-{:08x}", rand::random::<u32>());
    }
    if !prepared.join(&next.strategy).is_file() {
        next.strategy = "general.bat".into();
    }
    crate::strategy::arguments(&prepared, &next)?;
    let dest = next.path(root);
    plain(&dest)?;
    fs::create_dir_all(dest.parent().unwrap())?;
    fs::rename(&prepared, &dest)?;
    if let Err(e) = next.save(root) {
        fs::rename(dest, prepared)?;
        return Err(e);
    }
    Ok(next)
}
#[cfg(all(test, feature = "bundled-core"))]
mod tests {
    use super::*;
    #[test]
    fn standalone_and_repair() -> Result<()> {
        let d = crate::test_dir();
        let s = Settings::default();
        assert!(inspect(&d, &s, &[]).is_err());
        let installed = restore(&d, &s)?;
        let profiles = installed.profiles(&d);
        assert_eq!(profiles.len(), 24);
        assert_eq!(inspect(&d, &installed, &profiles)?, "2.0.0");
        assert_eq!(profiles[0], "general.bat");
        assert_eq!(profiles[2], "general (ALT2).bat");
        assert_eq!(label(&profiles[2]), "ALT2");
        assert!((1..6).all(|group| profiles.iter().any(|name| category(name) == group)));
        assert_eq!(digest(&trusted_archive(&installed.path(&d))?), HASH);
        let old = installed.path(&d);
        write(&old.join(LISTS[0]), b"test.example")?;
        fs::remove_file(old.join(&profiles[2]))?;
        assert!(inspect(&d, &installed, &installed.profiles(&d)).is_err());
        let repaired = restore(&d, &installed)?;
        assert_ne!(repaired.path(&d), old);
        assert_eq!(repaired.profiles(&d).len(), 24);
        for p in [old, repaired.path(&d)] {
            assert_eq!(read(&p.join(LISTS[0]), 128)?, b"test.example");
        }
        fs::remove_dir_all(d)?;
        Ok(())
    }
}
