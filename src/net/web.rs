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

#[derive(Deserialize)]
struct ChatReq {
    message: String,
    #[serde(default)]
    sender: String,
}

#[derive(Deserialize)]
struct AuthPassReq {
    password: String,
}

#[derive(Serialize)]
struct AuthStatePayload {
    password_set: bool,
    authenticated: bool,
}

#[derive(Serialize)]
struct AuthMsgPayload<'a> {
    message: &'a str,
    authenticated: bool,
    auth_required: bool,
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
    let (status, content_type, resp_body) =
        dispatch_http_request(&method, &target, &headers, &body, udp_port, &server, udp_sock.as_ref());
    write_http_response(&mut stream, status, content_type, &resp_body);
}

fn is_request_authorized(srv: &ArenaServer, headers: &HashMap<String, String>) -> bool {
    if srv.config.admin_password.is_empty() {
        return true;
    }
    headers
        .get("x-admin-pass")
        .map(String::as_str)
        .is_some_and(|p| p == srv.config.admin_password)
}

fn json_msg_bytes(msg: &str) -> Vec<u8> {
    #[derive(Serialize)]
    struct Msg<'a> {
        message: &'a str,
    }
    serde_json::to_vec(&Msg { message: msg }).unwrap_or_default()
}

fn dispatch_http_request(
    method: &str,
    target: &str,
    headers: &HashMap<String, String>,
    body: &[u8],
    udp_port: u16,
    server: &Arc<Mutex<ArenaServer>>,
    udp_sock: Option<&UdpSocket>,
) -> (u16, &'static str, Vec<u8>) {
    if method == "OPTIONS" {
        return (200, "text/plain; charset=utf-8", Vec::new());
    }

    let (path, query) = target.split_once('?').unwrap_or((target, ""));

    if method == "GET" && path == "/" {
        return (200, "text/html; charset=utf-8", ADMIN_HTML.as_bytes().to_vec());
    }

    if method == "GET" && path == "/api/auth/state" {
        let srv = server.lock().unwrap();
        let password_set = !srv.config.admin_password.is_empty();
        let authenticated = is_request_authorized(&srv, headers);
        let bytes = serde_json::to_vec(&AuthStatePayload {
            password_set,
            authenticated,
        })
        .unwrap_or_default();
        return (200, "application/json; charset=utf-8", bytes);
    }

    if method == "POST" && path == "/api/auth/login" {
        let Ok(req) = serde_json::from_slice::<AuthPassReq>(body) else {
            return (400, "application/json; charset=utf-8", json_msg_bytes("Błędny JSON żądania"));
        };
        let srv = server.lock().unwrap();
        if srv.config.admin_password.is_empty() || req.password == srv.config.admin_password {
            let bytes = serde_json::to_vec(&AuthMsgPayload {
                message: "Zalogowano pomyślnie",
                authenticated: true,
                auth_required: false,
            })
            .unwrap_or_default();
            return (200, "application/json; charset=utf-8", bytes);
        }
        let bytes = serde_json::to_vec(&AuthMsgPayload {
            message: "Nieprawidłowe hasło administratora",
            authenticated: false,
            auth_required: true,
        })
        .unwrap_or_default();
        return (403, "application/json; charset=utf-8", bytes);
    }

    if method == "POST" && path == "/api/auth/setup" {
        let Ok(req) = serde_json::from_slice::<AuthPassReq>(body) else {
            return (400, "application/json; charset=utf-8", json_msg_bytes("Błędny JSON żądania"));
        };
        let new_pass = req.password.trim();
        if new_pass.len() < 3 {
            return (
                400,
                "application/json; charset=utf-8",
                json_msg_bytes("Hasło musi mieć co najmniej 3 znaki"),
            );
        }
        let mut srv = server.lock().unwrap();
        if !is_request_authorized(&srv, headers) {
            return (
                401,
                "application/json; charset=utf-8",
                json_msg_bytes("Brak uprawnień do zmiany hasła"),
            );
        }
        let mut next_cfg = srv.config.clone();
        next_cfg.admin_password = new_pass.to_string();
        return match srv.apply_config(next_cfg) {
            Ok(()) => (200, "application/json; charset=utf-8", json_msg_bytes("Ustawiono hasło panelu admina")),
            Err(err) => (500, "application/json; charset=utf-8", json_msg_bytes(&err)),
        };
    }

    // All remaining API endpoints require admin password if configured
    {
        let srv = server.lock().unwrap();
        if !is_request_authorized(&srv, headers) {
            let bytes = serde_json::to_vec(&AuthMsgPayload {
                message: "Wymagane hasło administratora",
                authenticated: false,
                auth_required: true,
            })
            .unwrap_or_default();
            return (401, "application/json; charset=utf-8", bytes);
        }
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
        return (200, "application/json; charset=utf-8", json);
    }

    if method == "GET" && path == "/api/maps/active" {
        let bytes = server.lock().unwrap().map_bytes.clone();
        return (200, "application/json; charset=utf-8", bytes);
    }

    match (method, path) {
        ("POST", "/api/maps/upload") => {
            let raw_name =
                parse_query_param(query, "name").unwrap_or_else(|| "uploaded.json".to_string());
            let mut srv = server.lock().unwrap();
            match srv.save_uploaded_map(&raw_name, body) {
                Ok(info) => (
                    200,
                    "application/json; charset=utf-8",
                    json_msg_bytes(&format!("Wgrano mapę: {} ({})", info.filename, info.level_name)),
                ),
                Err(err) => (400, "application/json; charset=utf-8", json_msg_bytes(&err)),
            }
        }
        ("POST", "/api/maps/activate") => {
            let Ok(req) = serde_json::from_slice::<MapNameReq>(body) else {
                return (400, "application/json; charset=utf-8", json_msg_bytes("Błędny JSON żądania"));
            };
            let mut srv = server.lock().unwrap();
            match srv.switch_map(&req.filename) {
                Ok(()) => (
                    200,
                    "application/json; charset=utf-8",
                    json_msg_bytes(&format!("Uruchomiono mapę {}", req.filename)),
                ),
                Err(err) => (400, "application/json; charset=utf-8", json_msg_bytes(&err)),
            }
        }
        ("POST", "/api/maps/delete") => {
            let Ok(req) = serde_json::from_slice::<MapNameReq>(body) else {
                return (400, "application/json; charset=utf-8", json_msg_bytes("Błędny JSON żądania"));
            };
            let mut srv = server.lock().unwrap();
            match srv.delete_map(&req.filename) {
                Ok(()) => (
                    200,
                    "application/json; charset=utf-8",
                    json_msg_bytes(&format!("Usunięto mapę {}", req.filename)),
                ),
                Err(err) => (400, "application/json; charset=utf-8", json_msg_bytes(&err)),
            }
        }
        ("POST", "/api/config") => {
            let Ok(mut next_cfg) = serde_json::from_slice::<ServerConfig>(body) else {
                return (
                    400,
                    "application/json; charset=utf-8",
                    json_msg_bytes("Nieprawidłowa konfiguracja JSON"),
                );
            };
            let mut srv = server.lock().unwrap();
            if next_cfg.admin_password == "********" {
                next_cfg.admin_password = srv.config.admin_password.clone();
            } else {
                next_cfg.admin_password = next_cfg.admin_password.trim().to_string();
            }
            match srv.apply_config(next_cfg) {
                Ok(()) => (
                    200,
                    "application/json; charset=utf-8",
                    json_msg_bytes("Zapisano i zastosowano konfigurację"),
                ),
                Err(err) => (500, "application/json; charset=utf-8", json_msg_bytes(&err)),
            }
        }
        ("POST", "/api/match/restart") => {
            server.lock().unwrap().restart_match();
            (200, "application/json; charset=utf-8", json_msg_bytes("Zrestartowano mecz"))
        }
        ("POST", "/api/match/next_map") => {
            server.lock().unwrap().next_map();
            (
                200,
                "application/json; charset=utf-8",
                json_msg_bytes("Przełączono na następną mapę"),
            )
        }
        ("POST", "/api/chat") => {
            let Ok(req) = serde_json::from_slice::<ChatReq>(body) else {
                return (400, "application/json; charset=utf-8", json_msg_bytes("Błędny JSON żądania"));
            };
            let sender = if req.sender.trim().is_empty() {
                "SERWER"
            } else {
                req.sender.trim()
            };
            if server.lock().unwrap().broadcast_chat(sender, &req.message, None, true) {
                (200, "application/json; charset=utf-8", json_msg_bytes("Wysłano komunikat na czat"))
            } else {
                (400, "application/json; charset=utf-8", json_msg_bytes("Wiadomość nie może być pusta"))
            }
        }
        ("POST", "/api/kick") => {
            let Ok(req) = serde_json::from_slice::<KickReq>(body) else {
                return (400, "application/json; charset=utf-8", json_msg_bytes("Błędny JSON żądania"));
            };
            let kicked = server.lock().unwrap().kick_player(req.player_id);
            if let Some((addr, msg)) = kicked {
                if let Some(sock) = udp_sock {
                    send_udp_msg(sock, addr, &msg);
                }
                (200, "application/json; charset=utf-8", json_msg_bytes("Wyrzucono gracza"))
            } else {
                (404, "application/json; charset=utf-8", json_msg_bytes("Nie znaleziono gracza"))
            }
        }
        _ => (404, "application/json; charset=utf-8", json_msg_bytes("Nieznany endpoint")),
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

fn write_http_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let header = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\nAccess-Control-Allow-Origin: *\r\nAccess-Control-Allow-Headers: Content-Type, X-Admin-Pass\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(body);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_admin_password_protects_status_and_mutations() {
        let dir = std::env::temp_dir().join(format!("giertka_web_auth_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut arena = ArenaServer::new(&dir, None).expect("init server");
        arena.config.admin_password = "tajne".to_string();
        let shared = Arc::new(Mutex::new(arena));
        let empty_hdrs = HashMap::new();

        // Status and mutations blocked without header
        let (st_unauth, _, _) =
            dispatch_http_request("GET", "/api/status", &empty_hdrs, &[], 27960, &shared, None);
        assert_eq!(st_unauth, 401);
        let (post_unauth, _, _) =
            dispatch_http_request("POST", "/api/match/restart", &empty_hdrs, b"{}", 27960, &shared, None);
        assert_eq!(post_unauth, 401);

        // Wrong login fails with 403, valid login succeeds with 200
        let (login_bad, _, _) = dispatch_http_request(
            "POST",
            "/api/auth/login",
            &empty_hdrs,
            br#"{"password":"zle"}"#,
            27960,
            &shared,
            None,
        );
        assert_eq!(login_bad, 403);
        let (login_ok, _, _) = dispatch_http_request(
            "POST",
            "/api/auth/login",
            &empty_hdrs,
            br#"{"password":"tajne"}"#,
            27960,
            &shared,
            None,
        );
        assert_eq!(login_ok, 200);

        // Authorized status & config update succeed
        let mut auth_hdrs = HashMap::new();
        auth_hdrs.insert("x-admin-pass".to_string(), "tajne".to_string());
        let (st_ok, _, st_body) =
            dispatch_http_request("GET", "/api/status", &auth_hdrs, &[], 27960, &shared, None);
        assert_eq!(st_ok, 200);
        let txt = String::from_utf8_lossy(&st_body);
        assert!(!txt.contains("tajne"));
        assert!(txt.contains("********"));

        let (chat_bad, _, _) = dispatch_http_request(
            "POST",
            "/api/chat",
            &empty_hdrs,
            br#"{"message":"Uwaga"}"#,
            27960,
            &shared,
            None,
        );
        assert_eq!(chat_bad, 401);

        let (chat_ok, _, _) = dispatch_http_request(
            "POST",
            "/api/chat",
            &auth_hdrs,
            br#"{"message":"Restart za 5 min"}"#,
            27960,
            &shared,
            None,
        );
        assert_eq!(chat_ok, 200);
        {
            let guard = shared.lock().unwrap();
            assert!(guard
                .event_log
                .iter()
                .any(|l| l.contains("[SERWER]: Restart za 5 min")));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
