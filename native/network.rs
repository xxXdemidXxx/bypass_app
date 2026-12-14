use crate::{host::Owned, store::*, strategy, updates::*};
use anyhow::{bail, ensure, Context, Result};
use reqwest::blocking::Client;
use serde_json::Value;
use std::{
    fs::OpenOptions,
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    os::windows::fs::OpenOptionsExt,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
pub const TARGETS:[(&str,&str);5]=[
    ("YouTube","https://www.youtube.com/"),("Изображения","https://i.ytimg.com/vi/jNQXAC9IVRw/hqdefault.jpg"),
    ("Discord","https://discord.com/app"),("Gateway","https://discord.com/api/v10/gateway"),("Обновления Discord","https://updates.discord.com/distributions/app/manifests/latest?platform=win&channel=stable&arch=x64")];
pub const MODES: [&str; 3] = ["split", "disorder", "tlsrec"];
pub struct Proxy {
    child: Owned,
    pub port: u16,
    _lock: std::fs::File,
}
impl Proxy {
    pub fn start(root: &Path, s: &Settings) -> Result<Self> {
        let file = root.join("data/alternatives/byedpi-0.17.3/ciadpi.exe");
        plain(&file)?;
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&file)
            .context("Не найден ByeDPI. Распакуйте полный пакет.")?;
        ensure!(
            digest(&read(&file, 1048576)?)
                == "eb53ceeeb981cc6735ac24bb1e51e725280b86630e80fdf19ddc4ee4a5b54ef4",
            "Файл ByeDPI изменён"
        );
        let port = TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port();
        let mut cmd = Command::new(&file);
        cmd.current_dir(file.parent().unwrap()).args([
            "--ip",
            "127.0.0.1",
            "--port",
            &port.to_string(),
            "--no-udp",
            "--proto",
            "tls,http",
            "--hosts",
            &format!(":{}", strategy::domains(s).replace(',', " ")),
        ]);
        match s.proxy_strategy.as_str() {
            "split" => cmd.args(["--split", "1+s"]),
            "disorder" => cmd.args(["--split", "1+s", "--disorder", "3+s"]),
            "tlsrec" => cmd.args(["--tlsrec", "1+s"]),
            _ => bail!("Неизвестный режим ByeDPI"),
        }
        .arg("--auto=none");
        let mut child = Owned::start(&mut cmd)?;
        for _ in 0..60 {
            ensure!(child.running(), "ByeDPI завершился во время запуска");
            if TcpStream::connect_timeout(
                &SocketAddr::from(([127, 0, 0, 1], port)),
                Duration::from_millis(80),
            )
            .is_ok()
            {
                return Ok(Self {
                    child,
                    port,
                    _lock: lock,
                });
            }
            thread::sleep(Duration::from_millis(35));
        }
        bail!("Прокси не ответил")
    }
    pub fn running(&mut self) -> bool {
        self.child.running()
    }
}
pub struct Browser {
    // Terminate our isolated process tree before discarding its temporary profile.
    process: Owned,
    _profile: Scratch,
}
impl Browser {
    pub fn running(&mut self) -> bool {
        self.process.running()
    }
}
pub fn browser(root: &Path, proxy: Option<u16>, youtube: bool) -> Result<Browser> {
    let program = ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .flat_map(|base| {
            [
                r"Microsoft\Edge\Application\msedge.exe",
                r"Google\Chrome\Application\chrome.exe",
            ]
            .map(|p| Path::new(&base).join(p))
        })
        .find(|p| p.is_file())
        .context("Нужен Edge или Chrome")?;
    let profile = Scratch::new(&root.join("data/browser"))?;
    let mut cmd = Command::new(program);
    cmd.arg(format!("--user-data-dir={}", profile.0.display()))
        .args([
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-quic",
            "--new-window",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
        ]);
    if let Some(port) = proxy {
        cmd.arg(format!("--proxy-server=socks5://127.0.0.1:{port}"))
            .args([
                "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
                "--proxy-bypass-list=<-loopback>",
            ]);
    } else {
        cmd.args([
            "--dns-over-https-mode=secure",
            "--dns-over-https-templates=https://dns.google/dns-query{?dns}",
        ]);
    }
    cmd.arg(TARGETS[if youtube { 0 } else { 2 }].1);
    Ok(Browser {
        process: Owned::start(&mut cmd)?,
        _profile: profile,
    })
}
pub fn dns() -> Result<String> {
    let normal = ("www.youtube.com", 443)
        .to_socket_addrs()
        .ok()
        .and_then(|mut iter| iter.next())
        .map(|ip| ip.ip().to_string())
        .unwrap_or("нет ответа".into());
    let json: Value = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(7))
        .build()?
        .get("https://dns.google/resolve?name=www.youtube.com&type=A")
        .send()?
        .error_for_status()?
        .json()?;
    let doh = json["Answer"]
        .as_array()
        .and_then(|v| v.iter().find(|a| a["type"] == 1))
        .and_then(|v| v["data"].as_str())
        .context("DNS через HTTPS не ответил")?;
    Ok(format!(
        "DNS Windows · {normal}     DNS через HTTPS · {doh}"
    ))
}
fn gateway(proxy: Option<u16>, timeout: Duration) -> Result<()> {
    let host = "gateway.discord.gg";
    let address = if let Some(port) = proxy {
        SocketAddr::from(([127, 0, 0, 1], port))
    } else {
        (host, 443)
            .to_socket_addrs()?
            .next()
            .context("DNS Gateway")?
    };
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    if proxy.is_some() {
        stream.write_all(&[5, 1, 0])?;
        let mut ok = [0; 2];
        stream.read_exact(&mut ok)?;
        ensure!(ok == [5, 0], "SOCKS5 недоступен");
        stream.write_all(&[5, 1, 0, 3, host.len() as u8])?;
        stream.write_all(host.as_bytes())?;
        stream.write_all(&443u16.to_be_bytes())?;
        let mut head = [0; 4];
        stream.read_exact(&mut head)?;
        ensure!(head[1] == 0, "Прокси не подключился");
        let n = match head[3] {
            1 => 4,
            4 => 16,
            3 => {
                let mut n = [0];
                stream.read_exact(&mut n)?;
                n[0] as usize
            }
            _ => bail!("Неверный ответ SOCKS5"),
        };
        stream.read_exact(&mut vec![0; n + 2])?;
    }
    let tls = native_tls::TlsConnector::new()?.connect(host, stream)?;
    let (mut socket, _) = tungstenite::client("wss://gateway.discord.gg/?v=10&encoding=json", tls)
        .map_err(|_| anyhow::anyhow!("Нет соединения с Gateway"))?;
    let hello: Value = serde_json::from_slice(&socket.read()?.into_data())?;
    ensure!(hello["op"] == 10, "Нет приветствия Gateway");
    socket.send(tungstenite::Message::text(r#"{"op":1,"d":null}"#))?;
    let ack: Value = serde_json::from_slice(&socket.read()?.into_data())?;
    ensure!(ack["op"] == 11, "Нет ответа Gateway");
    Ok(())
}
fn check(client: &Client, index: usize, proxy: Option<u16>, timeout: Duration) -> Result<()> {
    let response = client.get(TARGETS[index].1).send()?.error_for_status()?;
    let mut data = Vec::new();
    response.take(524288).read_to_end(&mut data)?;
    ensure!(!data.is_empty(), "Пустой ответ");
    match index {
        1 => ensure!(data.starts_with(&[255, 216]), "Нет изображения"),
        3 => {
            let json: Value = serde_json::from_slice(&data)?;
            ensure!(
                matches!(
                    json["url"].as_str(),
                    Some("wss://gateway.discord.gg" | "wss://gateway.discord.gg/")
                ),
                "Неизвестный Gateway"
            );
            gateway(proxy, timeout)?;
        }
        4 => {
            let json: Value = serde_json::from_slice(&data)?;
            let url = reqwest::Url::parse(
                json["full"]["url"]
                    .as_str()
                    .context("Нет адреса обновления Discord")?,
            )?;
            let host = url.host_str().unwrap_or("");
            ensure!(
                url.scheme() == "https"
                    && url.port_or_known_default() == Some(443)
                    && ["discord.com", "discordapp.com", "discordapp.net"]
                        .iter()
                        .any(|d| host == *d || host.ends_with(&format!(".{d}"))),
                "Неизвестный CDN Discord"
            );
            let mut r = client
                .get(url)
                .header("Range", "bytes=0-63")
                .send()?
                .error_for_status()?;
            r.read_exact(&mut [0; 16])?;
        }
        _ => ensure!(
            String::from_utf8_lossy(&data)
                .to_ascii_lowercase()
                .contains(if index == 0 { "youtube" } else { "discord" }),
            "Неожиданная страница"
        ),
    }
    Ok(())
}
pub fn batch(
    s: &Settings,
    proxy: Option<u16>,
    quick: bool,
    c: &Cancel,
    report: impl Fn(usize, Result<u64>),
) -> Result<Option<u64>> {
    let timeout = Duration::from_secs(if quick { 6 } else { 12 });
    let mut builder = Client::builder()
        .no_proxy()
        .timeout(timeout)
        .user_agent("Mozilla/5.0 ByPass");
    if let Some(port) = proxy {
        builder = builder.proxy(reqwest::Proxy::all(format!("socks5h://127.0.0.1:{port}"))?)
    }
    let client = builder.build()?;
    let mut count = 0;
    let mut total = 0;
    let mut passed = true;
    let (tx, rx) = std::sync::mpsc::channel();
    for i in 0..5 {
        if !(if i < 2 { s.scope().0 } else { s.scope().1 }) {
            continue;
        }
        count += 1;
        let tx = tx.clone();
        let client = client.clone();
        thread::spawn(move || {
            let time = Instant::now();
            let res = check(&client, i, proxy, timeout).map(|_| time.elapsed().as_millis() as u64);
            let _ = tx.send((i, res));
        });
    }
    let start = Instant::now();
    while count > 0 {
        check_cancel(c)?;
        if let Ok((i, res)) = rx.recv_timeout(Duration::from_millis(60)) {
            if let Ok(ms) = res {
                total += ms
            } else {
                passed = false
            }
            report(i, res);
            count -= 1;
        }
        if start.elapsed() > timeout + Duration::from_millis(500) {
            return Ok(None);
        }
    }
    Ok(passed.then_some(total))
}
