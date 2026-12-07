use std::io::BufRead;
use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use giertka::net::arena::{ArenaServer, SERVER_TICK_HZ};
use giertka::net::protocol::{ClientMsg, DEFAULT_GAME_PORT, DEFAULT_HTTP_PORT};
use giertka::net::web::{send_udp_msg, spawn_web_admin};

fn handle_console_line(line: &str, shared: &Arc<Mutex<ArenaServer>>, udp_sock: &UdpSocket) {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return;
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower == "help" || lower == "/help" {
        println!("Komendy konsoli serwera:");
        println!("  <wiadomość>           - wyślij komunikat na czat jako [SERWER]");
        println!("  say <wiadomość>       - wyślij komunikat na czat jako [SERWER]");
        println!("  players / status      - lista graczy i stan meczu");
        println!("  kick <id|nick>        - wyrzuć gracza");
        println!("  map <plik.json>       - zmień aktywną mapę");
        return;
    }

    if lower == "players" || lower == "/players" || lower == "status" || lower == "/status" {
        let guard = shared.lock().unwrap();
        println!(
            "Stan: mapa='{}' ({}) | runda {}/{} | tryb={} | gracze={}/{}",
            guard.level.name,
            guard.config.active_map,
            guard.current_round,
            guard.config.rounds_per_map,
            guard.config.mode.label(),
            guard.players.len(),
            guard.config.max_players
        );
        for p in guard.players.values() {
            println!(
                "  #{} {} | fragi={} zgony={} | ping={}ms | {}",
                p.id, p.name, p.frags, p.deaths, p.ping_ms, p.addr
            );
        }
        return;
    }

    if let Some(rest) = trimmed
        .strip_prefix("kick ")
        .or_else(|| trimmed.strip_prefix("/kick "))
    {
        let target = rest.trim();
        let kick_pkt = {
            let mut guard = shared.lock().unwrap();
            let pid = target.parse::<u32>().ok().or_else(|| {
                guard
                    .players
                    .values()
                    .find(|p| p.name.eq_ignore_ascii_case(target))
                    .map(|p| p.id)
            });
            pid.and_then(|id| guard.kick_player(id))
        };
        match kick_pkt {
            Some((dst, pkt)) => {
                send_udp_msg(udp_sock, dst, &pkt);
                println!("Wyrzucono gracza '{target}'.");
            }
            None => println!("Nie znaleziono gracza '{target}'."),
        }
        return;
    }

    if let Some(rest) = trimmed
        .strip_prefix("map ")
        .or_else(|| trimmed.strip_prefix("/map "))
    {
        let fname = rest.trim();
        let res = shared.lock().unwrap().switch_map(fname);
        match res {
            Ok(()) => println!("Zmieniono mapę na: {fname}"),
            Err(e) => println!("Błąd zmiany mapy: {e}"),
        }
        return;
    }

    let msg = trimmed
        .strip_prefix("say ")
        .or_else(|| trimmed.strip_prefix("/say "))
        .or_else(|| trimmed.strip_prefix("/chat "))
        .unwrap_or(trimmed);

    if shared.lock().unwrap().broadcast_chat("SERWER", msg, None, true) {
        println!("[SERWER]: {msg}");
    }
}

fn spawn_console_thread(shared: Arc<Mutex<ArenaServer>>, udp_sock: UdpSocket) {
    let _ = std::thread::Builder::new()
        .name("server-console".into())
        .spawn(move || {
            let stdin = std::io::stdin();
            let mut lock = stdin.lock();
            let mut line = String::new();
            loop {
                line.clear();
                match lock.read_line(&mut line) {
                    Ok(0) => break, // EOF (np. uruchomienie w tle bez stdin)
                    Ok(_) => handle_console_line(&line, &shared, &udp_sock),
                    Err(e) => {
                        eprintln!("Błąd odczytu konsoli serwera: {e}");
                        break;
                    }
                }
            }
        });
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let data_dir = std::env::var("GIERTKA_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from("server_data"));
    let udp_port: u16 = std::env::var("GIERTKA_UDP_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_GAME_PORT);
    let http_port: u16 = std::env::var("GIERTKA_HTTP_PORT")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(DEFAULT_HTTP_PORT);
    let seed_dir = std::env::var("GIERTKA_SEED_DIR")
        .map(PathBuf::from)
        .ok()
        .or_else(|| {
            let local = Path::new("assets/levels");
            if local.exists() {
                Some(local.to_path_buf())
            } else {
                None
            }
        });

    let mut srv = ArenaServer::new(&data_dir, seed_dir.as_deref())
        .expect("Nie udało się uruchomić ArenaServer");
    if let Ok(pass) = std::env::var("GIERTKA_ADMIN_PASS") {
        if !pass.trim().is_empty() && srv.config.admin_password.is_empty() {
            srv.config.admin_password = pass.trim().to_string();
            let _ = srv.config.save(&srv.config_path);
        }
    }
    let has_admin_pass = !srv.config.admin_password.is_empty();

    let udp_addr = format!("0.0.0.0:{udp_port}");
    let udp_sock = UdpSocket::bind(&udp_addr)
        .unwrap_or_else(|e| panic!("Nie można zbindować portu UDP {udp_addr}: {e}"));
    udp_sock
        .set_nonblocking(true)
        .expect("set_nonblocking failed");

    let shared = Arc::new(Mutex::new(srv));
    match spawn_web_admin(http_port, udp_port, shared.clone(), udp_sock.try_clone().unwrap()) {
        Ok(()) => println!(
            "Panel WWW admina: http://0.0.0.0:{http_port} ({})  |  UDP Arena: 0.0.0.0:{udp_port}  |  Dane: {}",
            if has_admin_pass { "hasło aktywne" } else { "brak hasła" },
            data_dir.display()
        ),
        Err(e) => eprintln!("Ostrzeżenie: nie uruchomiono panelu WWW na porcie {http_port}: {e}"),
    }
    println!("Konsola serwera: wpisz komunikat (Enter) aby wysłać na czat, lub 'help' po komendy.");
    spawn_console_thread(shared.clone(), udp_sock.try_clone().unwrap());

    let tick_dt = 1.0 / SERVER_TICK_HZ;
    let tick_dur = Duration::from_secs_f32(tick_dt);
    let mut next_tick = Instant::now() + tick_dur;
    let mut recv_buf = [0u8; 65536];

    loop {
        // Drain incoming UDP datagrams
        loop {
            match udp_sock.recv_from(&mut recv_buf) {
                Ok((len, src)) => {
                    if let Ok(msg) = serde_json::from_slice::<ClientMsg>(&recv_buf[..len]) {
                        let replies = shared.lock().unwrap().handle_packet(src, msg);
                        for (dst, reply) in replies {
                            send_udp_msg(&udp_sock, dst, &reply);
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => {
                    eprintln!("UDP recv error: {e}");
                    break;
                }
            }
        }

        let now = Instant::now();
        if now >= next_tick {
            let mut steps = 0;
            while Instant::now() >= next_tick && steps < 4 {
                let packets = shared.lock().unwrap().tick(tick_dt);
                for (dst, pkt) in packets {
                    send_udp_msg(&udp_sock, dst, &pkt);
                }
                next_tick += tick_dur;
                steps += 1;
            }
            if steps == 4 {
                next_tick = Instant::now() + tick_dur;
            }
        }

        std::thread::sleep(Duration::from_millis(2));
    }
}
