use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::arena::{ArenaServer, SERVER_TICK_HZ};
use super::config::MatchMode;
use super::protocol::{ClientMsg, ServerMsg, DEFAULT_GAME_PORT};

#[derive(Debug, Clone)]
pub struct HostMatchConfig {
    pub server_name: String,
    pub active_map: String,
    pub mode: MatchMode,
    pub frag_limit: i32,
    pub max_players: usize,
    pub bot_count: usize,
    pub port: u16,
    pub allow_custom_models: bool,
    pub enable_upnp: bool,
}

impl Default for HostMatchConfig {
    fn default() -> Self {
        Self {
            server_name: "Moja Arena".to_string(),
            active_map: "arena.json".to_string(),
            mode: MatchMode::Deathmatch,
            frag_limit: 20,
            max_players: 8,
            bot_count: 0,
            port: DEFAULT_GAME_PORT,
            allow_custom_models: true,
            enable_upnp: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HostNetStatus {
    pub lan_ip: Option<String>,
    pub public_ip: Option<String>,
    pub upnp_status: String,
}

#[derive(Debug, Clone)]
struct UpnpLease {
    control_url: String,
    service_type: String,
    external_port: u16,
}

pub struct HostedServerHandle {
    pub port: u16,
    pub server_name: String,
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    net_status: Arc<Mutex<HostNetStatus>>,
    upnp_lease: Arc<Mutex<Option<UpnpLease>>>,
}

impl HostedServerHandle {
    pub fn start(
        cfg: HostMatchConfig,
        data_dir: &Path,
        levels_seed_dir: Option<&Path>,
    ) -> Result<Self, String> {
        let _ = fs::create_dir_all(data_dir);
        let maps_dir = data_dir.join("maps");
        let _ = fs::create_dir_all(&maps_dir);
        if let Some(seed) = levels_seed_dir {
            if let Ok(rd) = fs::read_dir(seed) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
                    {
                        if let Some(fname) = p.file_name() {
                            let _ = fs::copy(&p, maps_dir.join(fname));
                        }
                    }
                }
            }
        }

        let mut srv = ArenaServer::new(data_dir, levels_seed_dir)?;
        let map_name = if cfg.active_map.trim().is_empty() {
            "arena.json".to_string()
        } else {
            cfg.active_map.clone()
        };
        srv.config.server_name = if cfg.server_name.trim().is_empty() {
            "Giertka Host".to_string()
        } else {
            cfg.server_name.trim().to_string()
        };
        srv.config.mode = cfg.mode;
        srv.config.frag_limit = cfg.frag_limit.clamp(0, 200);
        srv.config.max_players = cfg.max_players.clamp(2, 32);
        srv.config.bot_count = cfg.bot_count.min(srv.config.max_players.saturating_sub(1)).min(11);
        srv.config.allow_custom_models = cfg.allow_custom_models;
        srv.config.active_map = map_name.clone();
        srv.config.map_rotation = vec![map_name.clone()];
        srv.config.rounds_per_map = 1;
        srv.config.sanitize();
        let _ = srv.config.save(&srv.config_path);
        let _ = srv.switch_map(&map_name);

        let bind_addr = format!("0.0.0.0:{}", cfg.port);
        let sock = UdpSocket::bind(&bind_addr)
            .map_err(|e| format!("Nie można uruchomić serwera na porcie UDP {}: {e}", cfg.port))?;
        sock.set_nonblocking(true)
            .map_err(|e| format!("Błąd konfiguracji socketu UDP: {e}"))?;
        let actual_port = sock.local_addr().map(|a| a.port()).unwrap_or(cfg.port);

        let stop = Arc::new(AtomicBool::new(false));
        let stop_loop = Arc::clone(&stop);
        let server_name = srv.config.server_name.clone();

        let join = thread::Builder::new()
            .name("giertka-local-host".to_string())
            .spawn(move || {
                run_hosted_loop(srv, sock, stop_loop);
            })
            .map_err(|e| format!("Nie można utworzyć wątku serwera: {e}"))?;

        let lan_ip = detect_lan_ip();
        let net_status = Arc::new(Mutex::new(HostNetStatus {
            lan_ip: lan_ip.clone(),
            public_ip: None,
            upnp_status: if cfg.enable_upnp {
                "Próba otwarcia portu UPnP na routerze...".to_string()
            } else {
                format!("UPnP wyłączone (ręczne przekierowanie UDP {actual_port})")
            },
        }));
        let upnp_lease = Arc::new(Mutex::new(None));

        let status_bg = Arc::clone(&net_status);
        let lease_bg = Arc::clone(&upnp_lease);
        let stop_bg = Arc::clone(&stop);
        let do_upnp = cfg.enable_upnp;

        let _ = thread::Builder::new()
            .name("giertka-upnp".to_string())
            .spawn(move || {
                if stop_bg.load(Ordering::Relaxed) {
                    return;
                }
                let mut ext_ip: Option<String> = None;
                let upnp_msg: String;
                if do_upnp {
                    match upnp_discover_and_map(actual_port, lan_ip.as_deref()) {
                        Ok((lease, ip)) => {
                            ext_ip = ip;
                            if let Ok(mut g) = lease_bg.lock() {
                                *g = Some(lease);
                            }
                            upnp_msg = format!("UPnP: port UDP {actual_port} otwarty");
                        }
                        Err(err) => {
                            upnp_msg = format!(
                                "UPnP niedostępne ({err}) — w sieci lokalnej działa bez zmian, z internetu wymaga UDP {actual_port}"
                            );
                        }
                    }
                } else {
                    upnp_msg = format!("Tryb LAN / przekieruj ręcznie UDP {actual_port}");
                }

                if ext_ip.is_none() && !stop_bg.load(Ordering::Relaxed) {
                    ext_ip = fetch_public_ip_quick();
                }

                if let Ok(mut st) = status_bg.lock() {
                    st.public_ip = ext_ip;
                    st.upnp_status = upnp_msg;
                }
            });

        Ok(Self {
            port: actual_port,
            server_name,
            stop,
            join: Some(join),
            net_status,
            upnp_lease,
        })
    }

    pub fn net_status(&self) -> HostNetStatus {
        self.net_status
            .lock()
            .map(|g| g.clone())
            .unwrap_or(HostNetStatus {
                lan_ip: None,
                public_ip: None,
                upnp_status: String::new(),
            })
    }

    pub fn stop_now(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
        if let Ok(mut lease_guard) = self.upnp_lease.lock() {
            if let Some(lease) = lease_guard.take() {
                let _ = upnp_delete_mapping(&lease);
            }
        }
    }
}

impl Drop for HostedServerHandle {
    fn drop(&mut self) {
        self.stop_now();
    }
}

fn send_reply(sock: &UdpSocket, dst: SocketAddr, msg: &ServerMsg) {
    if let Ok(bytes) = serde_json::to_vec(msg) {
        let _ = sock.send_to(&bytes, dst);
    }
}

fn run_hosted_loop(mut srv: ArenaServer, sock: UdpSocket, stop: Arc<AtomicBool>) {
    let tick_dt = 1.0 / SERVER_TICK_HZ;
    let tick_dur = Duration::from_secs_f32(tick_dt);
    let mut next_tick = Instant::now() + tick_dur;
    let mut recv_buf = [0u8; 65536];

    while !stop.load(Ordering::Relaxed) {
        loop {
            match sock.recv_from(&mut recv_buf) {
                Ok((len, src)) => {
                    if let Ok(msg) = serde_json::from_slice::<ClientMsg>(&recv_buf[..len]) {
                        for (dst, reply) in srv.handle_packet(src, msg) {
                            send_reply(&sock, dst, &reply);
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }

        let now = Instant::now();
        if now >= next_tick {
            let mut steps = 0;
            while Instant::now() >= next_tick && steps < 4 {
                for (dst, pkt) in srv.tick(tick_dt) {
                    send_reply(&sock, dst, &pkt);
                }
                next_tick += tick_dur;
                steps += 1;
            }
            if steps == 4 {
                next_tick = Instant::now() + tick_dur;
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
}

pub fn detect_lan_ip() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    // Connect on UDP without sending traffic to learn the primary outbound LAN interface IP
    if sock.connect("1.1.1.1:80").is_ok() {
        if let Ok(local) = sock.local_addr() {
            if !local.ip().is_loopback() {
                return Some(local.ip().to_string());
            }
        }
    }
    None
}

fn fetch_public_ip_quick() -> Option<String> {
    let out = Command::new("curl")
        .args([
            "-4fsSL",
            "--connect-timeout",
            "3",
            "--max-time",
            "4",
            "https://api.ipify.org",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.parse::<std::net::Ipv4Addr>().is_ok() {
        Some(s)
    } else {
        None
    }
}

fn upnp_discover_and_map(
    port: u16,
    lan_ip_hint: Option<&str>,
) -> Result<(UpnpLease, Option<String>), String> {
    let sock = UdpSocket::bind("0.0.0.0:0").map_err(|e| format!("UDP bind: {e}"))?;
    let _ = sock.set_read_timeout(Some(Duration::from_millis(900)));

    let location = ["urn:schemas-upnp-org:device:InternetGatewayDevice:1", "urn:schemas-upnp-org:service:WANIPConnection:1"]
        .into_iter()
        .find_map(|st| {
            let msearch = format!(
                "M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: {st}\r\n\r\n"
            );
            let _ = sock.send_to(msearch.as_bytes(), "239.255.255.250:1900");
            let mut buf = [0u8; 2048];
            let deadline = Instant::now() + Duration::from_millis(900);
            while Instant::now() < deadline {
                if let Ok((n, _)) = sock.recv_from(&mut buf) {
                    let resp = String::from_utf8_lossy(&buf[..n]);
                    if let Some(loc) = extract_http_header(&resp, "LOCATION") {
                        return Some(loc);
                    }
                } else {
                    break;
                }
            }
            None
        })
        .ok_or_else(|| "brak odpowiedzi IGD".to_string())?;

    let xml = http_get_text(&location)?;
    let (service_type, raw_ctrl) = extract_wan_control_url(&xml)
        .ok_or_else(|| "brak WANIPConnection w XML".to_string())?;
    let control_url = resolve_url(&location, &raw_ctrl);
    let internal_ip = lan_ip_hint
        .map(str::to_string)
        .or_else(detect_lan_ip)
        .ok_or_else(|| "brak lokalnego IP".to_string())?;

    let soap_add = format!(
        "<?xml version=\"1.0\"?>\
        <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
        s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
        <s:Body><u:AddPortMapping xmlns:u=\"{service_type}\">\
        <NewRemoteHost></NewRemoteHost>\
        <NewExternalPort>{port}</NewExternalPort>\
        <NewProtocol>UDP</NewProtocol>\
        <NewInternalPort>{port}</NewInternalPort>\
        <NewInternalClient>{internal_ip}</NewInternalClient>\
        <NewEnabled>1</NewEnabled>\
        <NewPortMappingDescription>Giertka Arena</NewPortMappingDescription>\
        <NewLeaseDuration>0</NewLeaseDuration>\
        </u:AddPortMapping></s:Body></s:Envelope>"
    );
    http_post_soap(
        &control_url,
        &format!("{service_type}#AddPortMapping"),
        &soap_add,
    )?;

    let ext_ip = upnp_get_external_ip(&control_url, &service_type).ok();
    Ok((
        UpnpLease {
            control_url,
            service_type,
            external_port: port,
        },
        ext_ip,
    ))
}

fn upnp_delete_mapping(lease: &UpnpLease) -> Result<(), String> {
    let soap = format!(
        "<?xml version=\"1.0\"?>\
        <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
        s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
        <s:Body><u:DeletePortMapping xmlns:u=\"{}\">\
        <NewRemoteHost></NewRemoteHost>\
        <NewExternalPort>{}</NewExternalPort>\
        <NewProtocol>UDP</NewProtocol>\
        </u:DeletePortMapping></s:Body></s:Envelope>",
        lease.service_type, lease.external_port
    );
    let _ = http_post_soap(
        &lease.control_url,
        &format!("{}#DeletePortMapping", lease.service_type),
        &soap,
    )?;
    Ok(())
}

fn upnp_get_external_ip(control_url: &str, service_type: &str) -> Result<String, String> {
    let soap = format!(
        "<?xml version=\"1.0\"?>\
        <s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" \
        s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\">\
        <s:Body><u:GetExternalIPAddress xmlns:u=\"{service_type}\"></u:GetExternalIPAddress></s:Body></s:Envelope>"
    );
    let body = http_post_soap(
        control_url,
        &format!("{service_type}#GetExternalIPAddress"),
        &soap,
    )?;
    extract_xml_tag(&body, "NewExternalIPAddress")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "brak NewExternalIPAddress".into())
}

fn extract_http_header(text: &str, key: &str) -> Option<String> {
    let key_l = key.to_ascii_lowercase();
    for line in text.lines() {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().to_ascii_lowercase() == key_l {
                return Some(v.trim().to_string());
            }
        }
    }
    None
}

fn parse_http_url(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host_port, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    Some((host_port.to_string(), path.to_string()))
}

fn resolve_url(base_url: &str, rel_or_abs: &str) -> String {
    if rel_or_abs.starts_with("http://") {
        return rel_or_abs.to_string();
    }
    if let Some((host_port, _)) = parse_http_url(base_url) {
        if rel_or_abs.starts_with('/') {
            return format!("http://{host_port}{rel_or_abs}");
        }
        return format!("http://{host_port}/{rel_or_abs}");
    }
    rel_or_abs.to_string()
}

fn http_get_text(url: &str) -> Result<String, String> {
    let (host_port, path) = parse_http_url(url).ok_or_else(|| "nieobsługiwany URL".to_string())?;
    let mut stream = TcpStream::connect(&host_port).map_err(|e| format!("TCP connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let req = format!("GET {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\n\r\n");
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    Ok(resp)
}

fn http_post_soap(url: &str, soap_action: &str, xml_body: &str) -> Result<String, String> {
    let (host_port, path) = parse_http_url(url).ok_or_else(|| "nieobsługiwany URL".to_string())?;
    let mut stream = TcpStream::connect(&host_port).map_err(|e| format!("TCP connect: {e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1200)));
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nSOAPACTION: \"{soap_action}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        xml_body.len(),
        xml_body
    );
    stream.write_all(req.as_bytes()).map_err(|e| e.to_string())?;
    let mut resp = String::new();
    let _ = stream.read_to_string(&mut resp);
    if !resp.starts_with("HTTP/1.") || !(resp.contains(" 200 ") || resp.contains(" 200\r")) {
        return Err("router odrzucił żądanie UPnP".into());
    }
    Ok(resp)
}

fn extract_xml_tag(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let a = xml.find(&open)? + open.len();
    let b = xml[a..].find(&close)?;
    Some(xml[a..a + b].trim().to_string())
}

fn extract_wan_control_url(xml: &str) -> Option<(String, String)> {
    for target in [
        "urn:schemas-upnp-org:service:WANIPConnection:1",
        "urn:schemas-upnp-org:service:WANPPPConnection:1",
    ] {
        let mut cursor = xml;
        while let Some(pos) = cursor.find("<service>") {
            let chunk = &cursor[pos..];
            let end = chunk.find("</service>").unwrap_or(chunk.len());
            let svc = &chunk[..end];
            if svc.contains(target) {
                if let Some(ctrl) = extract_xml_tag(svc, "controlURL") {
                    return Some((target.to_string(), ctrl));
                }
            }
            cursor = &chunk[end.min(chunk.len())..];
        }
    }
    None
}

pub fn default_host_data_dir() -> PathBuf {
    PathBuf::from("assets/.host_server_data")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_upnp_igd_control_url_and_external_ip() {
        let igd_xml = r#"<root><device><serviceList>
            <service>
                <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType>
                <controlURL>/ctl/IPConn</controlURL>
            </service>
        </serviceList></device></root>"#;
        let (st, ctrl) = extract_wan_control_url(igd_xml).expect("find controlURL");
        assert_eq!(st, "urn:schemas-upnp-org:service:WANIPConnection:1");
        assert_eq!(ctrl, "/ctl/IPConn");
        assert_eq!(
            resolve_url("http://192.168.1.1:5000/rootDesc.xml", &ctrl),
            "http://192.168.1.1:5000/ctl/IPConn"
        );
    }

    #[test]
    fn local_hosted_server_accepts_ping_and_stops_cleanly() {
        let dir = std::env::temp_dir().join("giertka_local_host_test");
        let _ = fs::remove_dir_all(&dir);
        let cfg = HostMatchConfig {
            server_name: "Test Local Host".to_string(),
            active_map: "arena.json".to_string(),
            port: 0, // ephemeral free UDP port
            enable_upnp: false,
            ..HostMatchConfig::default()
        };
        let mut host = HostedServerHandle::start(cfg, &dir, None).expect("start hosted server");
        let addr = format!("127.0.0.1:{}", host.port);
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let _ = sock.set_read_timeout(Some(Duration::from_secs(2)));
        let ping = serde_json::to_vec(&ClientMsg::Ping { nonce: 42 }).unwrap();
        sock.send_to(&ping, &addr).unwrap();
        let mut buf = [0u8; 4096];
        let (n, _) = sock.recv_from(&mut buf).unwrap();
        let pong: ServerMsg = serde_json::from_slice(&buf[..n]).unwrap();
        match pong {
            ServerMsg::Pong { nonce, info } => {
                assert_eq!(nonce, 42);
                assert_eq!(info.server_name, "Test Local Host");
            }
            other => panic!("expected Pong, got {other:?}"),
        }
        host.stop_now();
        let _ = fs::remove_dir_all(&dir);
    }
}
