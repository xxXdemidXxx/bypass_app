use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const LISTS: [&str; 3] = [
    "lists/list-general-user.txt",
    "lists/list-exclude-user.txt",
    "lists/ipset-exclude-user.txt",
];
pub const OPTIONS: [&str; 7] = [
    "utils/game_filter.enabled",
    "utils/youtube_ws.enabled",
    "utils/telegram_filter.enabled",
    "utils/telegram_relay.enabled",
    "utils/discord_filter.disabled",
    "utils/service-scope.json",
    "lists/ipset-all.txt.backup",
];

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "PascalCase")]
pub struct Settings {
    pub engine: String,
    pub previous_engine: String,
    pub strategy: String,
    pub working_strategy: String,
    pub working_strategy_engine: String,
    pub check_updates: bool,
    pub auto_app_updates: bool,
    pub auto_install_core: bool,
    pub auto_install_shell: bool,
    pub start_with_windows: bool,
    pub visual_theme: String,
    pub backend: String,
    pub proxy_strategy: String,
    pub strict_scope: bool,
    #[serde(rename = "ScopeYouTube")]
    pub youtube: bool,
    #[serde(rename = "ScopeDiscord")]
    pub discord: bool,
    #[serde(rename = "ScopeVoice")]
    pub voice: bool,
    #[serde(rename = "ProxyScopeYouTube")]
    pub proxy_youtube: bool,
    #[serde(rename = "ProxyScopeDiscord")]
    pub proxy_discord: bool,
    pub reduce_motion: bool,
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            engine: "2.0.0".into(),
            previous_engine: String::new(),
            strategy: "general.bat".into(),
            working_strategy: String::new(),
            working_strategy_engine: String::new(),
            auto_app_updates: true,
            check_updates: true,
            auto_install_core: false,
            auto_install_shell: false,
            start_with_windows: false,
            visual_theme: "graphite".into(),
            backend: "zapret".into(),
            proxy_strategy: "split".into(),
            strict_scope: true,
            youtube: true,
            discord: true,
            voice: false,
            proxy_youtube: true,
            proxy_discord: true,
            reduce_motion: false,
            extra: Default::default(),
        }
    }
}
impl Settings {
    pub fn proxy(&self) -> bool {
        self.backend == "byedpi"
    }
    pub fn scope(&self) -> (bool, bool) {
        if self.proxy() {
            (self.proxy_youtube, self.proxy_discord)
        } else if self.strict_scope {
            (self.youtube, self.discord)
        } else {
            (true, true)
        }
    }
    pub fn load(root: &Path) -> Result<Self> {
        let file = root.join("data/settings.json");
        plain(&file)?;
        if !file.try_exists()? {
            return Ok(Self::default());
        }
        let body = read(&file, 1024 * 1024)?;
        let value: Self =
            serde_json::from_slice(body.strip_prefix(&[239, 187, 191]).unwrap_or(&body))
                .context("Не удалось прочитать data/settings.json. Исходный файл сохранён.")?;
        value.validate()?;
        Ok(value)
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            safe_id(&self.engine)
                && (self.previous_engine.is_empty()
                    || (safe_id(&self.previous_engine)
                        && !self.previous_engine.eq_ignore_ascii_case(&self.engine))),
            "Некорректная папка ядра"
        );
        ensure!(profile(&self.strategy), "Неверное имя стратегии");
        ensure!(
            (self.youtube || self.discord) && (self.proxy_youtube || self.proxy_discord),
            "Выберите хотя бы один сервис"
        );
        ensure!(
            matches!(self.backend.as_str(), "zapret" | "byedpi"),
            "Неизвестный движок"
        );
        Ok(())
    }
    pub fn save(&self, root: &Path) -> Result<()> {
        self.validate()?;
        let file = root.join("data/settings.json");
        let body = serde_json::to_vec_pretty(self)?;
        if file.try_exists()? {
            let old = read(&file, 1024 * 1024)?;
            if old == body {
                return Ok(());
            }
            write(&file.with_extension("json.bak"), &old)?;
        }
        write(&file, &body)
    }
    pub fn path(&self, root: &Path) -> PathBuf {
        root.join("data/engines").join(&self.engine)
    }
    pub fn profiles(&self, root: &Path) -> Vec<String> {
        let path = self.path(root);
        if plain(&path).is_err() {
            return vec![];
        }
        let mut files: Vec<_> = fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|file| file.file_type().is_ok_and(|t| t.is_file()))
            .filter_map(|file| file.file_name().into_string().ok())
            .filter(|name| profile(name))
            .collect();
        files.sort_by_key(|item| (crate::catalog::category(item), item.len(), item.clone()));
        files
    }
}
pub fn safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 80
        && s.as_bytes()[0].is_ascii_alphanumeric()
        && !s.contains("..")
        && !s.ends_with('.')
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
pub fn profile(s: &str) -> bool {
    s.starts_with("general")
        && s.ends_with(".bat")
        && s.len() <= 140
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b" ()._-+".contains(&b))
}
pub fn plain(path: &Path) -> Result<()> {
    for p in path.ancestors().filter(|p| !p.as_os_str().is_empty()) {
        match fs::symlink_metadata(p) {
            Ok(m) => ensure!(
                m.file_attributes() & 0x400 == 0,
                "Файловые ссылки не поддерживаются"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}
pub fn read(path: &Path, max: u64) -> Result<Vec<u8>> {
    use std::io::Read;
    plain(path)?;
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(max + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= max, "Слишком большой файл");
    Ok(bytes)
}
pub fn write(path: &Path, bytes: &[u8]) -> Result<()> {
    plain(path)?;
    let dir = path.parent().context("Нет родительской папки")?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".bp-{:032x}.tmp", rand::random::<u128>()));
    let mut file = fs::File::create_new(&tmp)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn normalize(text: &str, ip: bool) -> Result<String> {
    ensure!(text.len() < 1024 * 1024, "Слишком большой список");
    let mut seen = std::collections::HashSet::new();
    let mut output = String::new();
    for (n, item) in text.lines().enumerate() {
        let line = item.trim().to_ascii_lowercase();
        if line.is_empty() {
            continue;
        }
        if item.trim().starts_with('#') {
            output.push_str(item.trim());
            output.push_str("\r\n");
            continue;
        }
        let valid = if ip {
            let (addr, bits) = line
                .split_once('/')
                .map_or((line.as_str(), None), |(a, b)| (a, Some(b)));
            addr.parse::<std::net::IpAddr>().is_ok_and(|a| {
                bits.is_none_or(|b| {
                    b.parse::<u8>()
                        .is_ok_and(|b| b <= if a.is_ipv4() { 32 } else { 128 })
                })
            })
        } else {
            line.len() <= 253
                && line.contains('.')
                && line.split('.').all(|part| {
                    !part.is_empty()
                        && part.len() <= 63
                        && !part.starts_with('-')
                        && !part.ends_with('-')
                        && part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
        };
        if !valid {
            bail!("Проверьте строку {}", n + 1)
        }
        if seen.insert(line.clone()) {
            output.push_str(&line);
            output.push_str("\r\n");
        }
    }
    if seen.is_empty() {
        output.push_str(if ip {
            "203.0.113.113/32\r\n"
        } else {
            "domain.example.abc\r\n"
        });
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_roundtrip() -> Result<()> {
        let d = crate::test_dir();
        let data="\u{feff}{\"Engine\":\"1.10.4-00112233\",\"ScopeYouTube\":false,\"WorkingStrategy\":\"general.bat\",\"Custom\":42}";
        write(&d.join("data/settings.json"), data.as_bytes())?;
        let s = Settings::load(&d)?;
        assert!(!s.youtube && s.discord && s.strict_scope);
        s.save(&d)?;
        assert_eq!(Settings::load(&d)?.extra["Custom"], 42);
        assert_eq!(fs::read_to_string(d.join("data/settings.json.bak"))?, data);
        fs::remove_dir_all(d)?;
        Ok(())
    }
    #[test]
    fn names() {
        for bad in ["..", "x:y", "a\\b", "/x", "x.", ""] {
            assert!(!safe_id(bad))
        }
        assert!(!profile("general../a.bat"));
    }
    #[test]
    fn lists() {
        assert!(normalize("127.0.0.1/35", true).is_err());
        assert!(normalize("http://x.com", false).is_err());
        assert_eq!(normalize("OK.ru\nok.ru", false).unwrap(), "ok.ru\r\n");
    }
}
