//! Userspace WireGuard client + local SOCKS5 proxy. Browser traffic pointed at
//! `127.0.0.1:port` goes through the tunnel only; the rest of the PC is untouched.
//! One thread runs everything: UDP <-> boringtun <-> smoltcp <-> SOCKS5 connections.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use boringtun::noise::{Tunn, TunnResult};
use boringtun::x25519::{PublicKey, StaticSecret};
use smoltcp::iface::{Config, Interface, SocketHandle, SocketSet};
use smoltcp::phy::{Device, DeviceCapabilities, Medium, RxToken, TxToken};
use smoltcp::socket::{dns, tcp};
use smoltcp::time::Instant as SInstant;
use smoltcp::wire::{DnsQueryType, HardwareAddress, IpAddress, IpCidr, IpEndpoint, Ipv4Address};

const DNS_SERVER: Ipv4Address = Ipv4Address::new(10, 64, 0, 1);
const WG_PORT: u16 = 51820;
const MTU: usize = 1280;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Connected,
    Failed(String),
}

pub struct Job {
    tun: Tunn,
    udp: UdpSocket,
    relay_ip: Ipv4Addr,
    address: Ipv4Addr,
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
}

static DIRECT_THREADS: AtomicUsize = AtomicUsize::new(0);
const MAX_DIRECT_THREADS: usize = 256;

static GATEWAY: std::sync::OnceLock<Option<(u16, flume::Sender<Job>)>> = std::sync::OnceLock::new();

/// Fixed local SOCKS5 port the browser always uses. Connections go direct while no tunnel is
/// up and through WireGuard while one is, so switching needs no browser reconfiguration.
pub fn gateway_port() -> Option<u16> {
    GATEWAY
        .get_or_init(|| {
            let listener = TcpListener::bind("127.0.0.1:0").ok()?;
            listener.set_nonblocking(true).ok()?;
            let port = listener.local_addr().ok()?.port();
            let (tx, rx) = flume::unbounded::<Job>();
            std::thread::Builder::new()
                .name("arona-gateway".into())
                .spawn(move || loop {
                    if let Ok(j) = rx.try_recv() {
                        run(j.tun, j.udp, &listener, j.relay_ip, j.address, &j.status, &j.stop);
                        let mut s = j.status.lock().unwrap();
                        if !matches!(*s, Status::Failed(_)) {
                            *s = Status::Failed("Stopped".into());
                        }
                        continue;
                    }
                    while let Ok((c, _)) = listener.accept() {
                        // Cap concurrent direct-connection threads; drop the connection beyond it.
                        if DIRECT_THREADS.fetch_add(1, Ordering::AcqRel) >= MAX_DIRECT_THREADS {
                            DIRECT_THREADS.fetch_sub(1, Ordering::AcqRel);
                            continue;
                        }
                        let spawned = std::thread::Builder::new().name("arona-direct".into()).spawn(move || {
                            direct(c);
                            DIRECT_THREADS.fetch_sub(1, Ordering::AcqRel);
                        });
                        if spawned.is_err() {
                            DIRECT_THREADS.fetch_sub(1, Ordering::AcqRel);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(20));
                })
                .ok()?;
            Some((port, tx))
        })
        .as_ref()
        .map(|g| g.0)
}

/// Port of the gateway if it was already started (never starts it).
pub fn gateway_port_started() -> Option<u16> {
    GATEWAY.get().and_then(|g| g.as_ref()).map(|g| g.0)
}

pub struct Vpn {
    status: Arc<Mutex<Status>>,
    stop: Arc<AtomicBool>,
}

impl Vpn {
    pub fn start(
        relay_ip: Ipv4Addr,
        relay_key: [u8; 32],
        private_key: [u8; 32],
        address: Ipv4Addr,
    ) -> Result<Vpn, String> {
        gateway_port().ok_or("Local proxy unavailable")?;
        let udp = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
        udp.connect((relay_ip, WG_PORT)).map_err(|e| e.to_string())?;
        udp.set_nonblocking(true).map_err(|e| e.to_string())?;
        let status = Arc::new(Mutex::new(Status::Connecting));
        let stop = Arc::new(AtomicBool::new(false));
        let tun = Tunn::new(
            StaticSecret::from(private_key),
            PublicKey::from(relay_key),
            None,
            Some(25),
            0,
            None,
        );
        let job = Job { tun, udp, relay_ip, address, status: status.clone(), stop: stop.clone() };
        GATEWAY.get().and_then(|g| g.as_ref()).ok_or("Local proxy unavailable")?.1.send(job).map_err(|e| e.to_string())?;
        Ok(Vpn { status, stop })
    }

    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
}

impl Drop for Vpn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

// ---- smoltcp device: queues of raw IP packets ----

#[derive(Default)]
struct Dev {
    rx: VecDeque<Vec<u8>>,
    tx: VecDeque<Vec<u8>>,
}
struct Rx(Vec<u8>);
struct Tx<'a>(&'a mut VecDeque<Vec<u8>>);

impl RxToken for Rx {
    fn consume<R, F: FnOnce(&[u8]) -> R>(self, f: F) -> R {
        f(&self.0)
    }
}
impl TxToken for Tx<'_> {
    fn consume<R, F: FnOnce(&mut [u8]) -> R>(self, len: usize, f: F) -> R {
        let mut buf = vec![0u8; len];
        let r = f(&mut buf);
        self.0.push_back(buf);
        r
    }
}
impl Device for Dev {
    type RxToken<'a> = Rx;
    type TxToken<'a> = Tx<'a>;
    fn receive(&mut self, _: SInstant) -> Option<(Rx, Tx<'_>)> {
        let p = self.rx.pop_front()?;
        Some((Rx(p), Tx(&mut self.tx)))
    }
    fn transmit(&mut self, _: SInstant) -> Option<Tx<'_>> {
        Some(Tx(&mut self.tx))
    }
    fn capabilities(&self) -> DeviceCapabilities {
        let mut c = DeviceCapabilities::default();
        c.medium = Medium::Ip;
        c.max_transmission_unit = MTU;
        c
    }
}

// ---- SOCKS5 connections ----

enum State {
    /// Accumulating the SOCKS greeting + request.
    Handshake,
    Resolving(dns::QueryHandle, u16),
    Connecting(SocketHandle),
    Piping(SocketHandle),
    /// Terminal state after a DNS query handle has already been freed by `get_query_result`.
    Closed,
}

struct Conn {
    client: TcpStream,
    state: State,
    buf: Vec<u8>,
    greeted: bool,
    up: Vec<u8>,
    down: Vec<u8>,
}

fn reply(c: &mut TcpStream, code: u8) {
    let _ = c.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]);
}

fn run(
    mut tun: Tunn,
    udp: UdpSocket,
    listener: &TcpListener,
    relay_ip: Ipv4Addr,
    address: Ipv4Addr,
    status: &Mutex<Status>,
    stop: &AtomicBool,
) {
    let start = Instant::now();
    let now = || SInstant::from_millis(start.elapsed().as_millis() as i64);
    let mut dev = Dev::default();
    let mut cfg = Config::new(HardwareAddress::Ip);
    cfg.random_seed = start.elapsed().as_nanos() as u64 ^ u64::from(std::process::id()) << 20;
    let mut iface = Interface::new(cfg, &mut dev, now());
    iface.update_ip_addrs(|a| {
        let _ = a.push(IpCidr::new(IpAddress::Ipv4(address), 32));
    });
    let _ = iface.routes_mut().add_default_ipv4_route(DNS_SERVER);
    let mut sockets = SocketSet::new(Vec::new());
    let dns_h = sockets.add(dns::Socket::new(
        &[IpAddress::Ipv4(DNS_SERVER)],
        vec![None, None, None, None, None, None, None, None],
    ));
    let mut conns: Vec<Conn> = Vec::new();
    let mut next_port: u16 = 49152;
    let (mut dgram, mut out) = (vec![0u8; 65536], vec![0u8; 65536 + 64]);
    let mut last_timer = Instant::now();
    let relay = IpAddr::V4(relay_ip);

    let send = |b: &[u8]| {
        let _ = udp.send(b);
    };
    if let TunnResult::WriteToNetwork(b) = tun.format_handshake_initiation(&mut out, false) {
        send(b);
    }

    while !stop.load(Ordering::Relaxed) {
        let mut busy = false;

        // WireGuard datagrams in.
        while let Ok(n) = udp.recv(&mut dgram) {
            busy = true;
            let mut res = tun.decapsulate(Some(relay), &dgram[..n], &mut out);
            loop {
                match res {
                    TunnResult::WriteToNetwork(b) => {
                        send(b);
                        res = tun.decapsulate(None, &[], &mut out);
                    }
                    TunnResult::WriteToTunnelV4(b, _) => {
                        dev.rx.push_back(b.to_vec());
                        break;
                    }
                    _ => break,
                }
            }
        }

        if last_timer.elapsed() >= Duration::from_millis(250) {
            last_timer = Instant::now();
            if let TunnResult::WriteToNetwork(b) = tun.update_timers(&mut out) {
                send(b);
            }
            let mut s = status.lock().unwrap();
            match tun.time_since_last_handshake() {
                Some(_) => *s = Status::Connected,
                None if start.elapsed() > Duration::from_secs(20) => {
                    *s = Status::Failed("No response from server".into());
                }
                None => {}
            }
        }

        // New browser connections.
        while let Ok((client, _)) = listener.accept() {
            let _ = client.set_nonblocking(true);
            let _ = client.set_nodelay(true);
            conns.push(Conn {
                client,
                state: State::Handshake,
                buf: Vec::new(),
                greeted: false,
                up: Vec::new(),
                down: Vec::new(),
            });
            busy = true;
        }

        iface.poll(now(), &mut dev, &mut sockets);

        // Step every connection; drop the dead ones.
        conns.retain_mut(|c| {
            let alive = step(c, &mut iface, &mut sockets, dns_h, &mut next_port, &mut busy);
            if !alive {
                match c.state {
                    State::Resolving(h, _) => {
                        sockets.get_mut::<dns::Socket>(dns_h).cancel_query(h);
                    }
                    State::Connecting(h) | State::Piping(h) => {
                        sockets.get_mut::<tcp::Socket>(h).abort();
                        sockets.remove(h);
                    }
                    State::Handshake | State::Closed => {}
                }
            }
            alive
        });

        iface.poll(now(), &mut dev, &mut sockets);

        // Tunnel packets out.
        while let Some(p) = dev.tx.pop_front() {
            busy = true;
            if let TunnResult::WriteToNetwork(b) = tun.encapsulate(&p, &mut out) {
                send(b);
            }
        }

        if !busy {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

/// Advances one connection. Returns false when it should be torn down.
fn step(
    c: &mut Conn,
    iface: &mut Interface,
    sockets: &mut SocketSet<'_>,
    dns_h: SocketHandle,
    next_port: &mut u16,
    busy: &mut bool,
) -> bool {
    match c.state {
        State::Handshake => {
            let mut tmp = [0u8; 512];
            match c.client.read(&mut tmp) {
                Ok(0) => return false,
                Ok(n) => {
                    c.buf.extend_from_slice(&tmp[..n]);
                    *busy = true;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                Err(_) => return false,
            }
            if !c.greeted {
                if c.buf.len() < 2 {
                    return true;
                }
                let need = 2 + c.buf[1] as usize;
                if c.buf[0] != 5 || c.buf.len() < need {
                    return c.buf[0] == 5;
                }
                c.buf.drain(..need);
                let _ = c.client.write_all(&[5, 0]);
                c.greeted = true;
            }
            // Request: ver cmd rsv atyp addr port
            if c.buf.len() < 5 {
                return true;
            }
            let (host_len, atyp) = match c.buf[3] {
                1 => (4, 1),
                3 => (c.buf[4] as usize + 1, 3),
                _ => {
                    reply(&mut c.client, 8);
                    return false;
                }
            };
            let total = 4 + host_len + 2;
            if c.buf.len() < total {
                return true;
            }
            if c.buf[1] != 1 {
                reply(&mut c.client, 7);
                return false;
            }
            let port = u16::from_be_bytes([c.buf[total - 2], c.buf[total - 1]]);
            if atyp == 1 {
                let ip = Ipv4Address::new(c.buf[4], c.buf[5], c.buf[6], c.buf[7]);
                return connect(c, iface, sockets, ip, port, next_port);
            }
            let name = String::from_utf8_lossy(&c.buf[5..4 + host_len]).into_owned();
            let dns = sockets.get_mut::<dns::Socket>(dns_h);
            match dns.start_query(iface.context(), &name, DnsQueryType::A) {
                Ok(h) => c.state = State::Resolving(h, port),
                Err(_) => {
                    reply(&mut c.client, 4);
                    return false;
                }
            }
            true
        }
        State::Resolving(h, port) => {
            let dns = sockets.get_mut::<dns::Socket>(dns_h);
            match dns.get_query_result(h) {
                Err(dns::GetQueryResultError::Pending) => {
                    let mut tmp = [0u8; 1];
                    match c.client.peek(&mut tmp) {
                        Ok(0) => false,
                        Err(e)
                            if e.kind() == ErrorKind::WouldBlock
                                || e.kind() == ErrorKind::Interrupted =>
                        {
                            true
                        }
                        Err(_) => false,
                        Ok(_) => true,
                    }
                }
                Err(_) => {
                    // `get_query_result` already freed the DNS query slot.
                    c.state = State::Closed;
                    reply(&mut c.client, 4);
                    false
                }
                Ok(addrs) => {
                    // `get_query_result` already freed the DNS query slot; leave `Resolving`
                    // before any failure path so `retain_mut` never double-cancels `h`.
                    c.state = State::Closed;
                    let ip = addrs.iter().find_map(|a| match a {
                        IpAddress::Ipv4(v4) => Some(*v4),
                    });
                    match ip {
                        Some(ip) => connect(c, iface, sockets, ip, port, next_port),
                        None => {
                            reply(&mut c.client, 4);
                            false
                        }
                    }
                }
            }
        }
        State::Connecting(h) => {
            let s = sockets.get_mut::<tcp::Socket>(h);
            match s.state() {
                tcp::State::Established => {
                    reply(&mut c.client, 0);
                    c.state = State::Piping(h);
                    *busy = true;
                    true
                }
                tcp::State::Closed => {
                    reply(&mut c.client, 5);
                    false
                }
                _ => true,
            }
        }
        State::Piping(h) => {
            let s = sockets.get_mut::<tcp::Socket>(h);
            // browser -> tunnel
            if c.up.is_empty() {
                let mut tmp = [0u8; 16384];
                match c.client.read(&mut tmp) {
                    Ok(0) => s.close(),
                    Ok(n) => c.up.extend_from_slice(&tmp[..n]),
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(_) => return false,
                }
            }
            if !c.up.is_empty() && s.can_send() {
                if let Ok(n) = s.send_slice(&c.up) {
                    c.up.drain(..n);
                    *busy = true;
                }
            }
            // tunnel -> browser
            if c.down.is_empty() && s.can_recv() {
                let _ = s.recv(|b| {
                    c.down.extend_from_slice(b);
                    (b.len(), ())
                });
            }
            if !c.down.is_empty() {
                match c.client.write(&c.down) {
                    Ok(n) => {
                        c.down.drain(..n);
                        *busy = true;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {}
                    Err(_) => return false,
                }
            }
            if c.down.is_empty() && !s.may_recv() && !s.can_recv() {
                return false;
            }
            true
        }
        State::Closed => false,
    }
}

fn connect(
    c: &mut Conn,
    iface: &mut Interface,
    sockets: &mut SocketSet<'_>,
    ip: Ipv4Address,
    port: u16,
    next_port: &mut u16,
) -> bool {
    let mut s = tcp::Socket::new(
        tcp::SocketBuffer::new(vec![0; 65536]),
        tcp::SocketBuffer::new(vec![0; 65536]),
    );
    let local = *next_port;
    *next_port = if local == 65534 { 49152 } else { local + 1 };
    if s.connect(iface.context(), IpEndpoint::new(IpAddress::Ipv4(ip), port), local).is_err() {
        reply(&mut c.client, 1);
        return false;
    }
    c.state = State::Connecting(sockets.add(s));
    true
}

/// WireGuard public key (base never leaves memory) for a private key.
pub fn public_key(private: [u8; 32]) -> [u8; 32] {
    PublicKey::from(&StaticSecret::from(private)).to_bytes()
}

/// Direct (no-VPN) SOCKS5 handler: blocking, one thread per connection.
fn direct(mut c: TcpStream) {
    let _ = direct_inner(&mut c);
}

fn direct_inner(c: &mut TcpStream) -> std::io::Result<()> {
    use std::net::ToSocketAddrs;
    c.set_nonblocking(false)?;
    c.set_nodelay(true)?;
    c.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut h = [0u8; 2];
    c.read_exact(&mut h)?;
    let mut m = vec![0u8; h[1] as usize];
    c.read_exact(&mut m)?;
    c.write_all(&[5, 0])?;
    let mut r = [0u8; 4];
    c.read_exact(&mut r)?;
    let addr = match r[3] {
        1 => {
            let mut a = [0u8; 4];
            c.read_exact(&mut a)?;
            Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut l = [0u8; 1];
            c.read_exact(&mut l)?;
            let mut n = vec![0u8; l[0] as usize];
            c.read_exact(&mut n)?;
            String::from_utf8_lossy(&n).into_owned()
        }
        4 => {
            let mut a = [0u8; 16];
            c.read_exact(&mut a)?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => return reply_err(c, 8),
    };
    let mut p = [0u8; 2];
    c.read_exact(&mut p)?;
    let port = u16::from_be_bytes(p);
    if r[1] != 1 {
        return reply_err(c, 7);
    }
    // IPv4 first with a short timeout: an unreachable IPv6 address must not stall the click for 10s.
    let mut addrs: Vec<_> = (addr.as_str(), port).to_socket_addrs().map(|i| i.collect()).unwrap_or_default();
    addrs.sort_by_key(|a| a.is_ipv6());
    let upstream = addrs.iter().find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(4)).ok());
    let Some(up) = upstream else { return reply_err(c, 5) };
    let _ = up.set_nodelay(true);
    c.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])?;
    c.set_read_timeout(None)?;
    let (mut c2, mut up2) = (c.try_clone()?, up.try_clone()?);
    let mut up = up;
    let rx_thread = std::thread::Builder::new()
        .name("arona-direct-rx".into())
        .spawn(move || {
            let _ = std::io::copy(&mut up2, &mut c2);
            let _ = c2.shutdown(std::net::Shutdown::Both);
        })?;
    let _ = std::io::copy(c, &mut up);
    let _ = up.shutdown(std::net::Shutdown::Both);
    let _ = c.shutdown(std::net::Shutdown::Both);
    let _ = rx_thread.join();
    Ok(())
}

fn reply_err(c: &mut TcpStream, code: u8) -> std::io::Result<()> {
    c.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0])
}
