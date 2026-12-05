use std::net::UdpSocket;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use giertka::net::arena::{ArenaServer, SERVER_TICK_HZ};
use giertka::net::protocol::{ClientMsg, DEFAULT_GAME_PORT, DEFAULT_HTTP_PORT};
use giertka::net::web::{send_udp_msg, spawn_web_admin};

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
