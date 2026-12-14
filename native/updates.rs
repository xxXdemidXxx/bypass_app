use crate::store::*;
use anyhow::{anyhow, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use rsa::{pkcs1v15::Pkcs1v15Sign, BigUint, RsaPublicKey};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
pub type Cancel = Arc<AtomicBool>;
pub const ARCHIVE: &str = ".upstream-archive.zip";
pub const PROOF: &str = "build-proof.json";
const MAX: u64 = 64 * 1024 * 1024;
const FLOW: &str = "Flowseal/zapret-discord-youtube";
const REPO: &str = "xxXdemidXxx/bypass_app";
const KEY: &str = include_str!("../security/update-public.xml");
pub fn digest(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn verified(bytes: &[u8]) -> Result<Value> {
    let obj: Value = serde_json::from_slice(bytes)?;
    let dec = |s: &str| STANDARD.decode(s);
    let data = dec(obj["signed_payload"]
        .as_str()
        .context("Нет подписанных данных")?)?;
    let signature = dec(obj["signature"].as_str().context("Нет подписи")?)?;
    let integer = |field: &str| -> Result<BigUint> {
        let part = KEY
            .split_once(&format!("<{field}>"))
            .context("Ошибка ключа")?
            .1
            .split_once('<')
            .context("Ошибка ключа")?
            .0;
        Ok(BigUint::from_bytes_be(&dec(part)?))
    };
    let key = RsaPublicKey::new(integer("Modulus")?, integer("Exponent")?)?;
    key.verify(
        Pkcs1v15Sign::new::<Sha256>(),
        &Sha256::digest(&data),
        &signature,
    )
    .context("Подпись автора не подтверждена")?;
    let val: Value = serde_json::from_slice(&data)?;
    ensure!(val["schema"] == 1, "Неподдерживаемая версия манифеста");
    Ok(val)
}
pub fn identity(proof: &[u8], exe: &[u8], version: &str) -> Result<Value> {
    let id = verified(proof)?;
    ensure!(
        id["kind"] == "ByPass-build"
            && id["owner"] == "xxXdemidXxx"
            && id["version"] == version
            && id["shell_files"]["native"] == digest(exe),
        "Файлы отличаются от сборки автора"
    );
    Ok(id)
}
pub fn version(v: &str) -> Result<[u32; 3]> {
    ensure!(
        v.bytes().all(|b| b.is_ascii_digit() || b == b'.') && v.len() <= 32,
        "Некорректная версия"
    );
    v.split('.')
        .map(str::parse)
        .collect::<Result<Vec<_>, _>>()?
        .try_into()
        .map_err(|_| anyhow!("Неверная версия"))
}
pub fn core_version(path: &Path) -> Result<String> {
    let body = String::from_utf8_lossy(&read(&path.join("service.bat"), 1024 * 1024)?).into_owned();
    let v = body
        .split_once("LOCAL_VERSION=")
        .context("Не найдена версия ядра")?
        .1
        .split(['"', '\r', '\n'])
        .next()
        .unwrap_or_default();
    version(v)?;
    Ok(v.into())
}
pub fn check_cancel(c: &Cancel) -> Result<()> {
    ensure!(!c.load(Ordering::Acquire), "Загрузка отменена");
    Ok(())
}
// Poll cancellation while waiting for DNS, response headers and each chunk.
// The entire future is dropped on cancel, including a stalled response body.
fn cancellable<T>(
    c: &Cancel,
    operation: impl std::future::Future<Output = Result<T>>,
) -> Result<T> {
    check_cancel(c)?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let mut operation = std::pin::pin!(operation);
        loop {
            check_cancel(c)?;
            if let Ok(result) =
                tokio::time::timeout(Duration::from_millis(60), operation.as_mut()).await
            {
                check_cancel(c)?;
                return result;
            }
        }
    })
}
fn get(url: &str, limit: u64, c: &Cancel, report: &dyn Fn(u8)) -> Result<Vec<u8>> {
    cancellable(c, async {
        let client = reqwest::Client::builder()
            .user_agent(format!("ByPass/{VERSION}"))
            .https_only(true)
            .no_proxy()
            .connect_timeout(Duration::from_secs(8))
            .timeout(Duration::from_secs(if limit <= 1048576 { 15 } else { 180 }))
            .build()?;
        let mut res = client.get(url).send().await?.error_for_status()?;
        let size = res.content_length().unwrap_or(0);
        ensure!(size <= limit, "Слишком большой файл");
        let mut out = Vec::new();
        let mut last = 0;
        while let Some(chunk) = res.chunk().await? {
            check_cancel(c)?;
            ensure!(
                out.len() + chunk.len() <= limit as usize,
                "Превышен размер загрузки"
            );
            out.extend_from_slice(&chunk);
            if let Some(percent) = (out.len() as u64 * 100).checked_div(size) {
                let progress = percent.min(100) as u8;
                if progress != last {
                    report(progress);
                    last = progress;
                }
            }
        }
        Ok(out)
    })
}
#[derive(Clone, Debug)]
pub struct Asset {
    pub ver: String,
    pub url: String,
    pub hash: String,
    pub size: u64,
    pub proof: Vec<u8>,
}
impl Asset {
    pub fn fetch(&self, c: &Cancel, progress: &dyn Fn(u8)) -> Result<Vec<u8>> {
        let data = get(&self.url, self.size, c, progress)?;
        ensure!(
            data.len() as u64 == self.size && digest(&data) == self.hash,
            "Размер или SHA-256 архива не совпадает"
        );
        Ok(data)
    }
}
pub fn latest(shell: bool, tag: Option<&str>, c: &Cancel) -> Result<Option<Asset>> {
    if let Some(t) = tag {
        version(t)?;
    }
    let link = if shell {
        let part = tag.map_or_else(|| "latest/download".into(), |v| format!("download/v{v}"));
        format!("https://github.com/{REPO}/releases/{part}/update.json")
    } else {
        let part = tag.map_or_else(|| "latest".into(), |v| format!("tags/{v}"));
        format!("https://api.github.com/repos/{FLOW}/releases/{part}")
    };
    let proof = get(&link, 1048576, c, &|_| {})?;
    let m: Value = if shell {
        verified(&proof)?
    } else {
        serde_json::from_slice(&proof)?
    };
    ensure!(
        m["draft"] == false && m["prerelease"] == false,
        "Нужен стабильный выпуск"
    );
    let raw = m["tag_name"].as_str().context("Нет версии")?;
    let ver = if shell {
        raw.strip_prefix('v').context("Неверный тег")?
    } else {
        raw
    };
    // Signed legacy releases only offered the .NET archive. Do not look for
    // a native payload (or treat its absence as an error) when already ahead.
    if shell && tag.is_none() && version(ver)? <= version(VERSION)? {
        return Ok(None);
    }
    version(ver)?;
    ensure!(tag.is_none_or(|t| t == ver), "Тег не соответствует версии");
    let (repo, name) = if shell {
        (REPO, "ByPass-win-x64.zip".to_owned())
    } else {
        (FLOW, format!("zapret-discord-youtube-{ver}.zip"))
    };
    let url = format!("https://github.com/{repo}/releases/download/{raw}/{name}");
    let assets: Vec<_> = m["assets"]
        .as_array()
        .context("Нет файлов")?
        .iter()
        .filter(|a| a["name"] == name)
        .collect();
    ensure!(
        assets.len() == 1 && assets[0]["browser_download_url"] == url,
        "Проверьте источник архива"
    );
    let a = assets[0];
    let hash = a["digest"]
        .as_str()
        .and_then(|v| v.strip_prefix("sha256:"))
        .context("Нет SHA-256")?
        .to_ascii_lowercase();
    let size = a["size"].as_u64().unwrap_or(0);
    ensure!(
        hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
            && (1..=MAX).contains(&size),
        "Недопустимый размер или SHA-256"
    );
    Ok(Some(Asset {
        ver: ver.to_owned(),
        url,
        hash,
        size,
        proof,
    }))
}
pub fn trusted_archive(root: &Path) -> Result<Vec<u8>> {
    let ver = core_version(root)?;
    let hash = match ver.as_str() {
        "1.10.3" => "244314ae1c24538a0d751601da8e0c925c843371eec4456eb15f14c4fd6b7058".into(),
        "1.10.4" => "291af673bd0238506f9548e0e94ca0abf244000f4c9a06960544fb01c5f97b34".into(),
        "2.0.0" => crate::catalog::HASH.into(),
        _ => {
            latest(false, Some(&ver), &Cancel::default())?
                .context("Нет версии ядра")?
                .hash
        }
    };
    let file = root.join(ARCHIVE);
    let data = if file.try_exists()? {
        read(&file, MAX)?
    } else {
        get(&format!("https://github.com/{FLOW}/releases/download/{ver}/zapret-discord-youtube-{ver}.zip"),MAX,&Cancel::default(),&|_|{})?
    };
    ensure!(digest(&data) == hash, "SHA-256 ядра не совпадает");
    Ok(data)
}
pub struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new(parent: &Path) -> Result<Self> {
        plain(parent)?;
        fs::create_dir_all(parent)?;
        let dir = parent.join(format!("staging-{:032x}", rand::random::<u128>()));
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
pub fn unpack(bytes: &[u8], dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
    ensure!(zip.len() <= 2000, "Слишком много файлов");
    let mut left = 200 * 1024 * 1024u64;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        ensure!(
            entry.unix_mode().is_none_or(|m| m & 0o170000 != 0o120000),
            "Ссылки в архиве запрещены"
        );
        let name = entry.enclosed_name().context("Опасный путь в ZIP")?;
        ensure!(
            name.components()
                .all(|c| matches!(c, std::path::Component::Normal(_)))
                && !entry.name().contains(':')
                && !entry.name().contains('\\'),
            "Недопустимый путь ZIP"
        );
        let dest = dir.join(name);
        plain(&dest)?;
        if entry.is_dir() {
            fs::create_dir_all(dest)?;
            continue;
        }
        left = left
            .checked_sub(entry.size())
            .context("Архив слишком большой")?;
        fs::create_dir_all(dest.parent().unwrap())?;
        let mut f = fs::File::create_new(dest)?;
        let size = entry.size();
        ensure!(
            std::io::copy(&mut entry.by_ref().take(size + 1), &mut f)? == size,
            "Неверная длина файла"
        );
    }
    Ok(())
}
pub fn extract_engine(bytes: &[u8], dir: &Path, ver: &str) -> Result<PathBuf> {
    version(ver)?;
    unpack(bytes, dir)?;
    let folder = dir.join(format!("zapret-discord-youtube-{ver}"));
    ensure!(
        core_version(&folder)? == ver
            && folder.join("bin/winws.exe").is_file() != folder.join("bin/winws2.exe").is_file()
            && folder.join("general.bat").is_file(),
        "Некорректный архив ядра"
    );
    Ok(folder)
}
pub fn preserve(from: &Path, to: &Path) -> Result<()> {
    for name in LISTS.iter().chain(OPTIONS.iter()) {
        let src = from.join(name);
        let dst = to.join(name);
        if src.try_exists()? {
            write(&dst, &read(&src, 4 * 1024 * 1024)?)?;
        } else if OPTIONS.contains(name) && dst.is_file() {
            fs::remove_file(dst)?;
        }
    }
    let ip = from.join("lists/ipset-all.txt");
    if ip.try_exists()? {
        let data = read(&ip, 16 * 1024 * 1024)?;
        let before = read(&from.join(".upstream-ipset.sha256"), 256).unwrap_or_default();
        if digest(&data) != String::from_utf8_lossy(&before).trim() {
            write(&to.join("lists/ipset-all.txt"), &data)?;
        }
    }
    Ok(())
}
// Both directions use the same staged replacement. Only the two selected engines
// are retained; unrelated folders, even old-looking ones, are never enumerated for deletion.
pub fn switch(
    root: &Path,
    settings: &Settings,
    download: Option<(&Asset, &[u8])>,
    c: &Cancel,
) -> Result<Settings> {
    let engines = root.join("data/engines");
    let stage = Scratch::new(&root.join("data"))?;
    let mut next = settings.clone();
    let prev = engines.join(&settings.previous_engine);
    let old = settings.path(root);
    let (ver, bytes) = if let Some((a, data)) = download {
        ensure!(
            digest(data) == a.hash && version(&a.ver)? > version(&core_version(&old)?)?,
            "Недопустимая версия обновления"
        );
        next.engine = format!("{}-{:08x}", a.ver, rand::random::<u32>());
        (a.ver.clone(), data.to_vec())
    } else {
        ensure!(
            !settings.previous_engine.is_empty(),
            "Нет сохранённого ядра"
        );
        next.engine = settings.previous_engine.clone();
        next.auto_install_core = false;
        (core_version(&prev)?, trusted_archive(&prev)?)
    };
    next.previous_engine = settings.engine.clone();
    let prepared = extract_engine(&bytes, &stage.0, &ver)?;
    write(&prepared.join(ARCHIVE), &bytes)?;
    let hash = digest(&bytes);
    write(
        &prepared.join(".upstream-release.json"),
        &serde_json::to_vec(
            &serde_json::json!({"version":ver,"archive_sha256":hash,"archive_size":bytes.len()}),
        )?,
    )?;
    write(
        &prepared.join(".upstream-ipset.sha256"),
        digest(&read(
            &prepared.join("lists/ipset-all.txt"),
            16 * 1024 * 1024,
        )?)
        .as_bytes(),
    )?;
    preserve(&old, &prepared)?;
    if !prepared.join(&next.strategy).is_file() {
        next.strategy = "general.bat".into();
    }
    crate::strategy::arguments(&prepared, &next)?;
    check_cancel(c)?;
    let dest = next.path(root);
    // Keep the recovery copy outside Scratch so even a failed restore cannot
    // cause the last usable copy to be removed during unwinding.
    let backup = engines.join(format!(".restore-{:032x}", rand::random::<u128>()));
    if download.is_none() {
        fs::rename(&prev, &backup)?;
    }
    if let Err(e) = fs::rename(&prepared, &dest) {
        if backup.exists() {
            fs::rename(backup, prev)?;
        }
        return Err(e.into());
    }
    if let Err(e) = next.save(root) {
        fs::rename(&dest, &prepared)?;
        if backup.exists() {
            fs::rename(backup, prev)?;
        }
        return Err(e);
    }
    if download.is_none() {
        let _ = fs::remove_dir_all(backup);
    }
    Ok(next)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stalled_download_can_be_cancelled() {
        let c = Cancel::default();
        let flag = c.clone();
        let start = std::time::Instant::now();
        let res = cancellable(&c, async move {
            flag.store(true, Ordering::Release);
            tokio::time::sleep(Duration::from_secs(5)).await;
            Ok(())
        });
        assert!(res.is_err() && start.elapsed() < Duration::from_secs(2));
    }
    #[test]
    fn authority() -> Result<()> {
        assert_eq!(
            digest(KEY.as_bytes()),
            "813c22d95ae9b8e82d7776a5c8c87acb47c05bf3d0cfa6137ceeeb915b4e125f"
        );
        let mut bytes = include_bytes!("../security/engine-trust.json").to_vec();
        verified(&bytes)?;
        let i = bytes.len() / 2;
        bytes[i] ^= 1;
        assert!(verified(&bytes).is_err());
        Ok(())
    }
    #[test]
    fn versions() {
        assert!(version("1.10.10").unwrap() > version("1.10.9").unwrap());
        assert!(version("../dev").is_err());
    }
    #[test]
    fn archive_checks() -> Result<()> {
        let root = crate::test_dir();
        let s = Settings {
            engine: "1.10.4".into(),
            ..Default::default()
        };
        let raw = |v: &str| fs::read(format!("downloads/zapret-discord-youtube-{v}.zip")).unwrap();
        let data = raw("1.10.4");
        let folder = extract_engine(&data, &root, "1.10.4")?;
        fs::create_dir_all(root.join("data/engines"))?;
        fs::rename(folder, s.path(&root))?;
        write(&s.path(&root).join(ARCHIVE), &data)?;
        write(&s.path(&root).join(LISTS[0]), b"test.example")?;
        s.save(&root)?;
        let data = raw("2.0.0");
        let a = Asset {
            ver: "2.0.0".into(),
            hash: digest(&data),
            size: data.len() as u64,
            url: String::new(),
            proof: vec![],
        };
        let off = Cancel::default();
        off.store(true, Ordering::Release);
        assert!(switch(&root, &s, Some((&a, &data)), &off).is_err());
        assert_eq!(Settings::load(&root)?, s);
        let c = Cancel::default();
        let mut state = switch(&root, &s, Some((&a, &data)), &c)?;
        for _ in 0..3 {
            state = switch(&root, &state, None, &c)?;
            assert_eq!(
                read(&state.path(&root).join(LISTS[0]), 1024)?,
                b"test.example"
            );
        }
        assert_eq!(fs::read_dir(root.join("data/engines"))?.count(), 2);
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
