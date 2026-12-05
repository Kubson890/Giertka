use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::arena::ArenaServer;
use super::config::{MapSummaryInfo, ServerConfig};
use super::protocol::{MatchState, ServerMsg};

const ADMIN_HTML: &str = include_str!("admin.html");
const MAX_UPLOAD_BYTES: usize = 4 * 1024 * 1024;

#[derive(Serialize)]
struct StatusPlayerRow {
    id: u32,
    name: String,
    frags: i32,
    deaths: i32,
}

#[derive(Serialize)]
struct StatusPayload {
    udp_port: u16,
    config: ServerConfig,
    map_name: String,
    match_state: MatchState,
    current_round: u32,
    time_remaining: f32,
    players: Vec<StatusPlayerRow>,
    maps: Vec<MapSummaryInfo>,
    event_log: Vec<String>,
}

#[derive(Deserialize)]
struct MapNameReq {
    filename: String,
}

#[derive(Deserialize)]
struct KickReq {
    player_id: u32,
}

pub fn spawn_web_admin(
    http_port: u16,
    udp_port: u16,
    server: Arc<Mutex<ArenaServer>>,
    udp_sock: UdpSocket,
) -> std::io::Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", http_port))?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let srv = server.clone();
            let sock = udp_sock.try_clone().ok();
            std::thread::spawn(move || handle_http_conn(stream, udp_port, srv, sock));
        }
    });
    Ok(())
}

fn handle_http_conn(
    mut stream: TcpStream,
    udp_port: u16,
    server: Arc<Mutex<ArenaServer>>,
    udp_sock: Option<UdpSocket>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let Some((method, target, headers, body)) = read_http_request(&mut stream) else {
        return;
    };

    let (path, query) = target.split_once('?').unwrap_or((&target, ""));

    if method == "GET" && path == "/" {
        write_http_response(&mut stream, 200, "text/html; charset=utf-8", ADMIN_HTML.as_bytes());
        return;
    }

    if method == "GET" && path == "/api/status" {
        let srv = server.lock().unwrap();
        let mut players: Vec<StatusPlayerRow> = srv
            .players
            .values()
            .map(|p| StatusPlayerRow {
                id: p.id,
                name: p.name.clone(),
                frags: p.frags,
                deaths: p.deaths,
            })
            .collect();
        players.sort_by(|a, b| b.frags.cmp(&a.frags));
        let mut public_cfg = srv.config.clone();
        if !public_cfg.admin_password.is_empty() {
            public_cfg.admin_password = "********".to_string();
        }
        let payload = StatusPayload {
            udp_port,
            config: public_cfg,
            map_name: srv.level.name.clone(),
            match_state: srv.match_state,
            current_round: srv.current_round,
            time_remaining: srv.time_remaining,
            players,
            maps: srv.list_maps(),
            event_log: srv.event_log.iter().cloned().collect(),
        };
        let json = serde_json::to_vec(&payload).unwrap_or_default();
        write_http_response(&mut stream, 200, "application/json; charset=utf-8", &json);
        return;
    }

    if method == "GET" && path == "/api/maps/active" {
        let bytes = server.lock().unwrap().map_bytes.clone();
        write_http_response(&mut stream, 200, "application/json; charset=utf-8", &bytes);
        return;
    }

    // Mutating admin endpoints: check optional admin password
    if method == "POST" {
        let pass_req = {
            let srv = server.lock().unwrap();
            if srv.config.admin_password.is_empty() {
                None
            } else {
                Some(srv.config.admin_password.clone())
            }
        };
        if let Some(expected) = pass_req {
            let provided = headers
                .get("x-admin-pass")
                .map(String::as_str)
                .unwrap_or("");
            if provided != expected {
                write_json_msg(&mut stream, 403, "Nieprawidłowe hasło administratora");
                return;
            }
        }
    }

    match (method.as_str(), path) {
        ("POST", "/api/maps/upload") => {
            let raw_name = parse_query_param(query, "name").unwrap_or_else(|| "uploaded.json".to_string());
            let mut srv = server.lock().unwrap();
            match srv.save_uploaded_map(&raw_name, &body) {
                Ok(info) => {
                    write_json_msg(
                        &mut stream,
                        200,
                        &format!("Wgrano mapę: {} ({})", info.filename, info.level_name),
                    );
                }
                Err(err) => write_json_msg(&mut stream, 400, &err),
            }
        }
        ("POST", "/api/maps/activate") => {
            let Ok(req) = serde_json::from_slice::<MapNameReq>(&body) else {
                write_json_msg(&mut stream, 400, "Błędny JSON żądania");
                return;
            };
            let mut srv = server.lock().unwrap();
            match srv.switch_map(&req.filename) {
                Ok(()) => write_json_msg(&mut stream, 200, &format!("Uruchomiono mapę {}", req.filename)),
                Err(err) => write_json_msg(&mut stream, 400, &err),
            }
        }
        ("POST", "/api/maps/delete") => {
            let Ok(req) = serde_json::from_slice::<MapNameReq>(&body) else {
                write_json_msg(&mut stream, 400, "Błędny JSON żądania");
                return;
            };
            let mut srv = server.lock().unwrap();
            match srv.delete_map(&req.filename) {
                Ok(()) => write_json_msg(&mut stream, 200, &format!("Usunięto mapę {}", req.filename)),
                Err(err) => write_json_msg(&mut stream, 400, &err),
            }
        }
        ("POST", "/api/config") => {
            let Ok(mut next_cfg) = serde_json::from_slice::<ServerConfig>(&body) else {
                write_json_msg(&mut stream, 400, "Nieprawidłowa konfiguracja JSON");
                return;
            };
            let mut srv = server.lock().unwrap();
            if next_cfg.admin_password == "********" {
                next_cfg.admin_password = srv.config.admin_password.clone();
            }
            match srv.apply_config(next_cfg) {
                Ok(()) => write_json_msg(&mut stream, 200, "Zapisano i zastosowano konfigurację"),
                Err(err) => write_json_msg(&mut stream, 500, &err),
            }
        }
        ("POST", "/api/match/restart") => {
            server.lock().unwrap().restart_match();
            write_json_msg(&mut stream, 200, "Zrestartowano mecz");
        }
        ("POST", "/api/match/next_map") => {
            server.lock().unwrap().next_map();
            write_json_msg(&mut stream, 200, "Przełączono na następną mapę");
        }
        ("POST", "/api/kick") => {
            let Ok(req) = serde_json::from_slice::<KickReq>(&body) else {
                write_json_msg(&mut stream, 400, "Błędny JSON żądania");
                return;
            };
            let kicked = server.lock().unwrap().kick_player(req.player_id);
            if let Some((addr, msg)) = kicked {
                if let Some(sock) = &udp_sock {
                    send_udp_msg(sock, addr, &msg);
                }
                write_json_msg(&mut stream, 200, "Wyrzucono gracza");
            } else {
                write_json_msg(&mut stream, 404, "Nie znaleziono gracza");
            }
        }
        _ => write_json_msg(&mut stream, 404, "Nieznany endpoint"),
    }
}

pub fn send_udp_msg(sock: &UdpSocket, addr: SocketAddr, msg: &ServerMsg) {
    if let Ok(bytes) = serde_json::to_vec(msg) {
        let _ = sock.send_to(&bytes, addr);
    }
}

fn read_http_request(
    stream: &mut TcpStream,
) -> Option<(String, String, HashMap<String, String>, Vec<u8>)> {
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            header_end = pos + 4;
            break;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    }

    let head_str = std::str::from_utf8(&buf[..header_end]).ok()?;
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_string();
    let target = parts.next()?.to_string();

    let mut headers = HashMap::new();
    let mut content_len = 0_usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_len = val.parse::<usize>().unwrap_or(0).min(MAX_UPLOAD_BYTES);
            }
            headers.insert(key, val);
        }
    }

    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut tmp).ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
        if body.len() > MAX_UPLOAD_BYTES {
            return None;
        }
    }
    body.truncate(content_len);
    Some((method, target, headers, body))
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            if k == key {
                return Some(url_decode(v));
            }
        }
    }
    None
}

fn url_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn write_json_msg(stream: &mut TcpStream, status: u16, msg: &str) {
    #[derive(Serialize)]
    struct Msg<'a> {
        message: &'a str,
    }
    let body = serde_json::to_vec(&Msg { message: msg }).unwrap_or_default();
    write_http_response(stream, status, "application/json; charset=utf-8", &body);
}

fn write_http_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
}
