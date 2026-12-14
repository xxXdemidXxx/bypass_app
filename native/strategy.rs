use crate::store::*;
use anyhow::{bail, ensure, Context, Result};
use std::path::Path;
pub const YOUTUBE:&str="youtube.com,youtu.be,youtube-nocookie.com,googlevideo.com,ytimg.com,yt3.ggpht.com,yt4.ggpht.com,yt3.googleusercontent.com,youtubei.googleapis.com,youtube.googleapis.com,youtubeembeddedplayer.googleapis.com,jnn-pa.googleapis.com,wide-youtube.l.google.com,youtube-ui.l.google.com,yt-video-upload.l.google.com,ytimg.l.google.com";
pub const DISCORD:&str="discord.com,discord.gg,discordapp.com,discordapp.net,discord.media,discordcdn.com,discord.gift,discordstatus.com,dis.gd,discord-attachments-uploads-prd.storage.googleapis.com";
pub const TG:&str="91.108.56.0/22,91.108.4.0/22,91.108.8.0/22,91.108.16.0/22,91.108.12.0/22,149.154.160.0/20,91.105.192.0/23,91.108.20.0/22,185.76.151.0/24,2001:b28:f23d::/48,2001:b28:f23f::/48,2001:67c:4e8::/48,2001:b28:f23c::/48,2a0a:f280::/32,95.161.76.100/32";
pub fn domains(s: &Settings) -> String {
    match s.scope() {
        (true, true) => format!("{YOUTUBE},{DISCORD}"),
        (true, _) => YOUTUBE.into(),
        _ => DISCORD.into(),
    }
}
pub fn ports(list: &str) -> bool {
    list.len() <= 1024
        && list.split(',').all(|v| {
            let (a, b) = v.split_once('-').unwrap_or((v, v));
            [a, b].iter().all(|v| v.bytes().all(|b| b.is_ascii_digit()))
                && matches!((a.parse::<u16>(),b.parse::<u16>()),(Ok(a),Ok(b)) if a!=0 && a<=b)
        })
}
pub fn game(folder: &Path) -> Result<(String, String, String)> {
    let p = folder.join(OPTIONS[0]);
    let (mut mode, mut tcp, mut udp) = ("disabled", "1024-65535", "1024-65535");
    let text = if p.try_exists()? {
        String::from_utf8(read(&p, 4096)?)?
    } else {
        String::new()
    };
    for line in text.lines().map(str::trim) {
        match line.split_once('=').unwrap_or(("mode", line)) {
            ("mode", v @ ("all" | "tcp" | "udp" | "disabled")) => mode = v,
            ("tcp", v) => tcp = v,
            ("udp", v) => udp = v,
            _ => (),
        }
    }
    ensure!(ports(tcp) && ports(udp), "Проверьте игровые порты");
    Ok((mode.into(), tcp.into(), udp.into()))
}
fn tokenize(s: &str) -> Result<Vec<String>> {
    let mut quoted = false;
    let mut part = String::new();
    let mut result = Vec::new();
    for c in s.chars() {
        if c == '"' {
            quoted = !quoted;
        } else if !quoted && c.is_whitespace() {
            if !part.is_empty() {
                result.push(std::mem::take(&mut part));
            }
        } else {
            part.push(c)
        }
    }
    if !part.is_empty() {
        result.push(part);
    }
    ensure!(
        !quoted
            && !result.is_empty()
            && result
                .iter()
                .all(|t| t.starts_with("--") && !t.contains(['\0', '^', '%'])),
        "Неизвестный формат стратегии"
    );
    Ok(result)
}
fn youtube_ws(cmd: String, dir: &Path) -> Result<String> {
    let file = dir.join(OPTIONS[1]);
    let saved = if file.try_exists()? {
        String::from_utf8(read(&file, 2048)?)?
    } else {
        "mode=ws-disorder".to_owned()
    };
    let mode = saved
        .lines()
        .filter_map(|s| s.strip_prefix("mode="))
        .next_back()
        .unwrap_or("");
    let action=match mode{
        "ws-disorder"=>"--lua-desync=multidisorder:pos=1,midsld-1:ip_id=zero",
        "ws-disorder2"=>"--lua-desync=multidisorder:pos=1,sld+2,midsld+2,endhost-3:ip_id=zero",
        "ws-fake"=>"--lua-desync=fake:blob=gz:tcp_seq=-10000:tcp_ack=-66000:ip_id=zero:repeats=5 --lua-desync=multidisorder:pos=1,midsld:ip_id=zero",
        _=>return Ok(cmd.replace("%YoutubeWSOptions%","").replace("%YoutubeWSProfile%",""))
    };
    let extra = if mode == "ws-fake" {
        " --blob=gz:0x00000000"
    } else {
        ""
    };
    Ok(cmd.replace("%YoutubeWSOptions%",&format!("--wf-tcp-empty=1 --ipcache-hostname=1 --lua-init=@\"%LUA%wssize-compensate.lua\" --lua-init=@\"%LUA%wssize-retry.lua\"{extra}"))
        .replace("%YoutubeWSProfile%",&format!("--name=GooglevideoWS --filter-tcp=443 --hostlist-domains=googlevideo.com --payload=all --in-range=-s1 --lua-desync=wssize_first_retry --lua-desync=wssize_compensate --in-range=x --lua-desync=wssize:wsize=1:scale=1 --payload=tls_client_hello {action} --new")))
}
fn scoped_option(arg: &str) -> Option<String> {
    if arg.starts_with("--lua-desync=") {
        return Some(
            arg.split(':')
                .filter(|v| !v.starts_with("tcp_ts="))
                .collect::<Vec<_>>()
                .join(":"),
        );
    }
    if let Some(fields) = arg.strip_prefix("--dpi-desync-fooling=") {
        let joined = fields
            .split(',')
            .filter(|v| *v != "ts")
            .collect::<Vec<_>>()
            .join(",");
        return (!joined.is_empty()).then(|| format!("--dpi-desync-fooling={joined}"));
    }
    Some(arg.into())
}
fn restrict(tokens: &[String], s: &Settings, modern: bool) -> Result<Vec<String>> {
    let first = tokens
        .iter()
        .position(|v| v.starts_with(if modern { "--template=" } else { "--filter-" }))
        .context("Нет профиля для выбранного ядра")?;
    let tcp = if modern { "--wf-tcp-out=" } else { "--wf-tcp=" };
    let udp = if modern { "--wf-udp-out=" } else { "--wf-udp=" };
    let mut result = tokens[..first].to_vec();
    ensure!(
        !tokens.iter().any(|v| v.starts_with("--wf-raw")),
        "Неподдерживаемый тип профиля"
    );
    for arg in &mut result {
        if arg.starts_with(tcp) {
            if s.strict_scope {
                *arg = format!(
                    "{tcp}80,443{}",
                    if s.discord {
                        ",2053,2083,2087,2096,8443"
                    } else {
                        ""
                    }
                );
            }
            arg.push_str(",80,443,5222");
        }
        if s.strict_scope && arg.starts_with(udp) {
            *arg = format!(
                "{udp}443{}",
                if s.discord && s.voice {
                    ",19294-19344,50000-50100"
                } else {
                    ""
                }
            );
        }
    }
    result.extend([
        "--filter-tcp=80,443,5222".into(),
        format!("--ipset-ip={TG}"),
    ]);
    if !s.strict_scope {
        result.push("--new".into());
        result.extend_from_slice(&tokens[first..]);
        return Ok(result);
    }
    let mut kept = 0;
    for group in tokens[first..].split(|v| v == "--new") {
        let has = |p: &str| group.iter().any(|v| v.starts_with(p));
        if modern && has("--template=") {
            result.push("--new".into());
            result.extend_from_slice(group);
            continue;
        }
        let voice = has("--filter-l7=discord");
        let media = has("--hostlist-domains=discord.media");
        let video = modern && has("--hostlist-domains=googlevideo.com");
        let list = |part: &str| {
            group
                .iter()
                .any(|v| v.starts_with("--hostlist=") && v.contains(part))
        };
        let google = video || list("list-google.txt");
        if has("--ipset=")
            || (voice && !(s.discord && s.voice))
            || (google && !s.youtube)
            || (media && !s.discord)
            || !(voice || media || google || list("list-general"))
        {
            continue;
        }
        kept += 1;
        result.push("--new".into());
        result.extend(
            group
                .iter()
                .filter(|v| !v.starts_with("--hostlist=") && !v.starts_with("--hostlist-domains="))
                .cloned(),
        );
        if !voice {
            let hosts = if media {
                "discord.media".into()
            } else if video {
                "googlevideo.com".into()
            } else if google {
                YOUTUBE.into()
            } else {
                domains(s)
            };
            result.push(format!("--hostlist-domains={hosts}"));
        }
    }
    ensure!(kept > 0, "В профиле нет выбранных сервисов");
    let args: Vec<_> = result.iter().filter_map(|v| scoped_option(v)).collect();
    ensure!(
        !args.iter().any(|v| v.contains(":tcp_ts=")
            || v.strip_prefix("--dpi-desync-fooling=")
                .is_some_and(|text| text.split(',').any(|i| i == "ts"))),
        "Профиль требует изменения глобальной настройки TCP"
    );
    Ok(args)
}
// The batch file is parsed as text only. Never hand a strategy to a command interpreter.
pub fn arguments(dir: &Path, s: &Settings) -> Result<Vec<String>> {
    s.validate()?;
    let modern = dir.join("bin/winws2.exe").is_file();
    let exe = if modern { "winws2.exe" } else { "winws.exe" };
    let text = String::from_utf8(read(&dir.join(&s.strategy), 1024 * 1024)?)?;
    let mut lines = text.lines();
    let header = lines
        .find(|line| line.to_ascii_lowercase().starts_with("start ") && line.contains(exe))
        .context("В стратегии не найден запуск ядра")?;
    let mut command = String::new();
    let first = header.split_once(exe).unwrap().1.trim_start_matches('"');
    for line in std::iter::once(first).chain(lines).map(str::trim) {
        if modern && line.is_empty() {
            continue;
        }
        command.push_str(line.trim_end_matches('^'));
        command.push(' ');
        if !line.ends_with('^') {
            break;
        }
    }
    let (mode, t, u) = game(dir)?;
    let tcp = if matches!(mode.as_str(), "all" | "tcp") {
        t.as_str()
    } else {
        "12"
    };
    let udp = if matches!(mode.as_str(), "all" | "udp") {
        u.as_str()
    } else {
        "12"
    };
    if modern {
        command = youtube_ws(command, dir)?
    }
    for (name, folder) in [("%BIN%", "bin"), ("%LISTS%", "lists"), ("%LUA%", "lua")] {
        command = command.replace(name, &format!("{}\\", dir.join(folder).display()));
    }
    let mut args = tokenize(
        &command
            .replace("%GameFilterTCP%", tcp)
            .replace("%GameFilterUDP%", udp)
            .replace("%GameFilter%", if tcp == "12" { udp } else { tcp })
            .replace("^!", "!"),
    )?;
    if modern {
        args.insert(0, "--chdir".into());
    }
    if args.iter().any(|s| s.contains('\0')) {
        bail!("Недопустимый параметр")
    }
    restrict(&args, s, modern)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ranges() {
        assert!(ports("1,2-65535"));
        for p in ["0", "-1", "1-0", "65536", "1,", "1;2", "2-1"] {
            assert!(!ports(p));
        }
    }
    #[test]
    fn quoted() {
        assert_eq!(tokenize("--a=\"b c\" --d").unwrap(), ["--a=b c", "--d"]);
        assert!(tokenize("--a=\"b").is_err());
    }
    #[test]
    fn scoped_profiles() -> Result<()> {
        for (ver, count) in [("1.10.3", 22), ("1.10.4", 22), ("2.0.0", 24)] {
            let root =
                Path::new("downloads").join(format!("official-{ver}/zapret-discord-youtube-{ver}"));
            let mut profiles = 0;
            for file in std::fs::read_dir(&root)? {
                let name = file?.file_name().to_string_lossy().to_string();
                if !profile(&name) {
                    continue;
                }
                profiles += 1;
                for (youtube, discord, voice) in [
                    (true, true, false),
                    (true, false, false),
                    (false, true, false),
                    (false, true, true),
                ] {
                    let s = Settings {
                        strategy: name.clone(),
                        youtube,
                        discord,
                        voice,
                        ..Settings::default()
                    };
                    let args = arguments(&root, &s)?.join(" ");
                    assert!(
                        !args.contains(":tcp_ts=")
                            && !args.contains("--ipset=")
                            && !args.contains("--hostlist="),
                        "{name}"
                    );
                    assert!(voice || !args.contains("--filter-l7=discord"));
                    assert!(youtube || !args.contains("googlevideo.com"));
                    assert!(discord || !args.contains("discord.com"));
                }
            }
            assert_eq!(profiles, count);
        }
        Ok(())
    }
}
