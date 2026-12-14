// The client and Telegram retain the account keys. Only the transport header is decoded.
use anyhow::{bail, ensure, Result};
use ctr::cipher::{KeyIvInit, StreamCipher};
use libloading::Library;
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    collections::HashSet,
    ffi::CString,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::Path,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::*},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
use tungstenite::{client::IntoClientRequest, Message, WebSocket};

type Open = unsafe extern "C" fn(*const i8, i32, i16, u64) -> isize;
type Recv = unsafe extern "C" fn(isize, *mut u8, u32, *mut u32, *mut u8) -> i32;
type SendPacket = unsafe extern "C" fn(isize, *const u8, u32, *mut u32, *const u8) -> i32;
type Sum = unsafe extern "C" fn(*mut u8, u32, *mut u8, u64) -> i32;
type Shutdown = unsafe extern "C" fn(isize, i32) -> i32;
type Close = unsafe extern "C" fn(isize) -> i32;
struct Driver {
    handle: isize,
    rx: Recv,
    tx: SendPacket,
    sum: Sum,
    stop: Shutdown,
    close: Close,
    _lib: Library,
}
impl Driver {
    fn new(dir: &Path, filter: &str, observe: bool) -> Result<Self> {
        let filter = CString::new(filter)?;
        unsafe {
            let lib = Library::new(dir.join("bin/WinDivert.dll"))?;
            let open: Open = *lib.get(b"WinDivertOpen")?;
            let mut d = Driver {
                handle: -1,
                rx: *lib.get(b"WinDivertRecv")?,
                tx: *lib.get(b"WinDivertSend")?,
                sum: *lib.get(b"WinDivertHelperCalcChecksums")?,
                stop: *lib.get(b"WinDivertShutdown")?,
                close: *lib.get(b"WinDivertClose")?,
                _lib: lib,
            };
            d.handle = if observe {
                open(filter.as_ptr(), 4, 0, 0x15)
            } else {
                open(filter.as_ptr(), 0, 200, 0)
            };
            if d.handle == -1 {
                return Err(io::Error::last_os_error().into());
            }
            Ok(d)
        }
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        if self.handle != -1 {
            unsafe {
                (self.close)(self.handle);
            }
        }
    }
}
pub fn consumers(dir: &Path) -> Result<bool> {
    let d = Driver::new(dir, "true", true)?;
    let mut addr = [0; 80];
    let mut bytes = [0; 65535];
    let mut len = 0;
    unsafe {
        ensure!((d.stop)(d.handle, 3) != 0, "Не удалось проверить WinDivert");
        if (d.rx)(
            d.handle,
            bytes.as_mut_ptr(),
            65535,
            &mut len,
            addr.as_mut_ptr(),
        ) != 0
        {
            return Ok(true);
        }
    }
    ensure!(
        io::Error::last_os_error().raw_os_error() == Some(232),
        "Нет подтверждения остановки"
    );
    Ok(false)
}
fn ranges() -> Vec<(IpAddr, IpAddr)> {
    crate::strategy::TG
        .split(',')
        .map(|s| {
            let (addr, bits) = s.split_once('/').unwrap();
            let prefix: u32 = bits.parse().unwrap();
            match addr.parse().unwrap() {
                IpAddr::V4(a) => {
                    let mask = u32::MAX << (32 - prefix);
                    (
                        IpAddr::V4((u32::from(a) & mask).into()),
                        IpAddr::V4((u32::from(a) | !mask).into()),
                    )
                }
                IpAddr::V6(a) => {
                    let mask = u128::MAX << (128 - prefix);
                    (
                        IpAddr::V6((u128::from(a) & mask).into()),
                        IpAddr::V6((u128::from(a) | !mask).into()),
                    )
                }
            }
        })
        .collect()
}
fn reflect(data: &mut [u8], ports: &[(u16, u16)], skip: &Mutex<HashSet<u16>>) -> bool {
    if data.len() < 40 {
        return false;
    }
    let (a, b, len, offset) = match data[0] >> 4 {
        4 if data[9] == 6 && data[6] & 63 == 0 && data[7] == 0 => {
            (12, 16, 4, (data[0] & 15) as usize * 4)
        }
        6 if data[6] == 6 => (8, 24, 16, 40),
        _ => return false,
    };
    if offset < 20 || offset + 20 > data.len() {
        return false;
    }
    let src = u16::from_be_bytes([data[offset], data[offset + 1]]);
    let dst = u16::from_be_bytes([data[offset + 2], data[offset + 3]]);
    if let Some((_, target)) = ports.iter().find(|p| p.0 == src) {
        data[offset..offset + 2].copy_from_slice(&target.to_be_bytes())
    } else if let Some((local, _)) = ports.iter().find(|p| p.1 == dst) {
        if skip.lock().unwrap().contains(&src) {
            return false;
        }
        data[offset + 2..offset + 4].copy_from_slice(&local.to_be_bytes());
    } else {
        return false;
    }
    for i in 0..len {
        data.swap(a + i, b + i)
    }
    true
}
fn destination(mut header: [u8; 64]) -> Option<(u16, bool)> {
    let mut aes =
        ctr::Ctr128BE::<aes::Aes256>::new_from_slices(&header[8..40], &header[40..56]).ok()?;
    aes.apply_keystream(&mut header);
    if !matches!(
        &header[56..60],
        [0xef, 0xef, 0xef, 0xef] | [0xee, 0xee, 0xee, 0xee] | [0xdd, 0xdd, 0xdd, 0xdd]
    ) {
        return None;
    }
    let id = i16::from_le_bytes([header[60], header[61]]);
    matches!(id.unsigned_abs(), 1..=5 | 203).then_some((id.unsigned_abs(), id < 0))
}
#[derive(Default)]
struct State {
    stop: AtomicBool,
    ports: Mutex<HashSet<u16>>,
    active: AtomicUsize,
}
struct Port(Arc<State>, u16);
impl Drop for Port {
    fn drop(&mut self) {
        self.0.ports.lock().unwrap().remove(&self.1);
    }
}
fn connect(addr: SocketAddr, state: &Arc<State>) -> Result<(TcpStream, Port)> {
    let socket = Socket::new(Domain::for_address(addr), Type::STREAM, Some(Protocol::TCP))?;
    socket.bind(
        &if addr.is_ipv4() {
            SocketAddr::from(([0; 4], 0))
        } else {
            SocketAddr::from(([0; 16], 0))
        }
        .into(),
    )?;
    let port = socket.local_addr()?.as_socket().unwrap().port();
    state.ports.lock().unwrap().insert(port);
    let guard = Port(state.clone(), port);
    socket.connect_timeout(&addr.into(), Duration::from_secs(3))?;
    let tcp: TcpStream = socket.into();
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(4)))?;
    tcp.set_write_timeout(Some(Duration::from_secs(6)))?;
    Ok((tcp, guard))
}
type Wss = WebSocket<native_tls::TlsStream<TcpStream>>;
fn endpoint(host: &str, addr: SocketAddr, state: &Arc<State>) -> Result<(Wss, Port)> {
    let (stream, port) = connect(addr, state)?;
    let tls = native_tls::TlsConnector::new()?.connect(host, stream)?;
    let mut request = format!("wss://{host}/apiws").into_client_request()?;
    request
        .headers_mut()
        .insert("Sec-WebSocket-Protocol", "binary".parse()?);
    let (ws, _) = tungstenite::client(request, tls).map_err(|_| anyhow::anyhow!("Ошибка WSS"))?;
    ws.get_ref()
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(28)))?;
    Ok((ws, port))
}
fn route(dc: u16, media: bool, relay: bool, state: &Arc<State>) -> Result<(Wss, Port)> {
    let mut hosts = Vec::new();
    if dc != 203 {
        if media {
            hosts.push(format!("kws{dc}-1.web.telegram.org"))
        }
        hosts.push(format!("kws{dc}.web.telegram.org"));
    }
    if relay {
        for domain in [
            "pclead.co.uk",
            "offshor.co.uk",
            "cakeisalie.co.uk",
            "noskomnadzor.co.uk",
        ] {
            hosts.push(format!("kws{dc}.{domain}"));
        }
    }
    for host in hosts {
        let mut list = Vec::new();
        if host.ends_with(".telegram.org") && (dc == 4 || dc == 2 && !media) {
            list.push(SocketAddr::from(([149, 154, 167, 220], 443)))
        }
        if let Ok(addrs) = (host.as_str(), 443).to_socket_addrs() {
            list.extend(addrs.filter(|a|matches!(a.ip(),IpAddr::V4(ip) if !ip.is_private()&&!ip.is_loopback()&&!ip.is_link_local()&&!ip.is_unspecified()&&!ip.is_multicast())).take(2));
        }
        for addr in list {
            ensure!(!state.stop.load(Acquire), "Остановлено");
            if let Ok(ws) = endpoint(&host, addr, state) {
                return Ok(ws);
            }
        }
    }
    bail!("Маршрут Telegram недоступен")
}
fn pending(e: &io::Error) -> bool {
    matches!(
        e.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}
fn forward(
    mut client: TcpStream,
    mut peer: SocketAddr,
    port: u16,
    relay: bool,
    state: &Arc<State>,
) -> Result<()> {
    let addr = peer.ip().to_canonical();
    ensure!(
        ranges().iter().any(|(a, b)| *a <= addr && addr <= *b),
        "Чужой адрес"
    );
    peer.set_ip(addr);
    peer.set_port(port);
    client.set_read_timeout(Some(Duration::from_secs(8)))?;
    client.set_write_timeout(Some(Duration::from_secs(6)))?;
    let mut header = [0; 64];
    client.read_exact(&mut header)?;
    client.set_read_timeout(Some(Duration::from_millis(12)))?;
    let mut bytes = [0; 65536];
    if let Some((dc, media)) = destination(header).filter(|(dc, _)| *dc != 203 || relay) {
        let (mut ws, _port) = route(dc, media, relay, state)?;
        ws.send(Message::binary(header.to_vec()))?;
        while !state.stop.load(Acquire) {
            match client.read(&mut bytes) {
                Ok(0) => break,
                Ok(n) => ws.send(Message::binary(bytes[..n].to_vec()))?,
                Err(e) if pending(&e) => (),
                Err(e) => return Err(e.into()),
            }
            loop {
                match ws.read() {
                    Ok(Message::Binary(data)) => client.write_all(&data)?,
                    Ok(Message::Ping(_)) => ws.flush()?,
                    Ok(Message::Pong(_)) => (),
                    Ok(_) => return Ok(()),
                    Err(tungstenite::Error::Io(e)) if pending(&e) => break,
                    Err(e) => return Err(e.into()),
                }
            }
        }
    } else {
        let (mut direct, _port) = connect(peer, state)?;
        direct.write_all(&header)?;
        direct.set_read_timeout(Some(Duration::from_millis(25)))?;
        while !state.stop.load(Acquire) {
            match client.read(&mut bytes) {
                Ok(0) => break,
                Ok(n) => direct.write_all(&bytes[..n])?,
                Err(e) if pending(&e) => (),
                Err(e) => return Err(e.into()),
            }
            match direct.read(&mut bytes) {
                Ok(0) => break,
                Ok(n) => client.write_all(&bytes[..n])?,
                Err(e) if pending(&e) => (),
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}
pub struct Bridge {
    state: Arc<State>,
    driver: Arc<Driver>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Bridge {
    pub fn running(&self) -> bool {
        !self.state.stop.load(Acquire)
    }
    pub fn start(dir: &Path, relay: bool) -> Result<Self> {
        let state = Arc::new(State::default());
        let mut ports = Vec::new();
        let mut listeners = Vec::new();
        for port in [80, 443, 5222] {
            let socket = Socket::new(Domain::IPV6, Type::STREAM, Some(Protocol::TCP))?;
            socket.set_only_v6(false)?;
            socket.bind(&SocketAddr::from(([0; 16], 0)).into())?;
            socket.listen(128)?;
            let tcp: TcpListener = socket.into();
            tcp.set_nonblocking(true)?;
            ports.push((tcp.local_addr()?.port(), port));
            listeners.push((tcp, port));
        }
        let src = ports
            .iter()
            .map(|(p, _)| format!("tcp.SrcPort == {p}"))
            .collect::<Vec<_>>()
            .join(" or ");
        let dst = ranges()
            .iter()
            .map(|(a, b)| {
                let ip = if a.is_ipv4() { "ip" } else { "ipv6" };
                format!("({ip}.DstAddr >= {a} and {ip}.DstAddr <= {b})")
            })
            .collect::<Vec<_>>()
            .join(" or ");
        let filter=format!("outbound and !loopback and tcp and (({src}) or ((tcp.DstPort == 80 or tcp.DstPort == 443 or tcp.DstPort == 5222) and ({dst})))");
        let driver = Arc::new(Driver::new(dir, &filter, false)?);
        let shared = state.clone();
        thread::spawn(move || {
            while !shared.stop.load(Acquire) {
                for (listener, port) in &listeners {
                    if let Ok((client, peer)) = listener.accept() {
                        let state = shared.clone();
                        let port = *port;
                        if state.active.load(Acquire) < 128 {
                            state.active.fetch_add(1, AcqRel);
                            thread::spawn(move || {
                                let _ = forward(client, peer, port, relay, &state);
                                state.active.fetch_sub(1, AcqRel);
                            });
                        }
                    }
                }
                thread::sleep(Duration::from_millis(12));
            }
        });
        let shared = state.clone();
        let d = driver.clone();
        let worker = thread::spawn(move || {
            let mut pkt = [0; 65575];
            let mut addr = [0; 80];
            let mut len = 0;
            let mut sent = 0;
            unsafe {
                while !shared.stop.load(Acquire) {
                    if (d.rx)(
                        d.handle,
                        pkt.as_mut_ptr(),
                        65575,
                        &mut len,
                        addr.as_mut_ptr(),
                    ) == 0
                    {
                        break;
                    }
                    if reflect(&mut pkt[..len as usize], &ports, &shared.ports) {
                        addr[10] &= 0xfd;
                        (d.sum)(pkt.as_mut_ptr(), len, addr.as_mut_ptr(), 0);
                    }
                    if (d.tx)(d.handle, pkt.as_ptr(), len, &mut sent, addr.as_ptr()) == 0 {
                        break;
                    }
                }
            }
            shared.stop.store(true, Release);
        });
        Ok(Self {
            driver,
            state,
            worker: Some(worker),
        })
    }
}
impl Drop for Bridge {
    fn drop(&mut self) {
        self.state.stop.store(true, Release);
        unsafe {
            (self.driver.stop)(self.driver.handle, 1);
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn transport() {
        assert_eq!(destination([0; 64]), None);
        let mut h = [0; 64];
        h[56..60].fill(0xdd);
        h[60..62].copy_from_slice(&(-2i16).to_le_bytes());
        let mut c = ctr::Ctr128BE::<aes::Aes256>::new_from_slices(&[0; 32], &[0; 16]).unwrap();
        let mut buf = h;
        c.apply_keystream(&mut buf);
        h[56..].copy_from_slice(&buf[56..]);
        assert_eq!(destination(h), Some((2, true)));
    }
    #[test]
    fn short_packets() {
        for size in 0..64 {
            assert!(!reflect(&mut vec![0; size], &[], &Mutex::default()));
        }
    }
}
