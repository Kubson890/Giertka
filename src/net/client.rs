use std::collections::{HashMap, HashSet, VecDeque};
use std::net::{SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use glam::{Quat, Vec3};

use super::config::{hash_bytes_fnv1a, MatchMode};
use super::protocol::*;
use crate::game::{
    push_quat_unit_uv_box, push_rotated_unit_uv_box, push_textured_box, push_weapon_model_parts,
    BeamEffect, GameWorld, WeaponKind,
};
use crate::level::textures::TextureKind;
use crate::level::{Level, PointLight};
use crate::physics::PlayerInput;

#[derive(Debug, Clone)]
pub struct ServerBrowserEntry {
    pub address: String,
    pub latency_ms: Option<u32>,
    pub info: Option<ServerInfo>,
    pub last_ping_sent: Option<Instant>,
    pub pending_nonce: u64,
    pub is_discovered: bool,
}

impl ServerBrowserEntry {
    pub fn new(address: impl Into<String>) -> Self {
        Self {
            address: address.into(),
            latency_ms: None,
            info: None,
            last_ping_sent: None,
            pending_nonce: 0,
            is_discovered: false,
        }
    }
}

pub struct ServerBrowser {
    socket: Option<UdpSocket>,
    next_nonce: u64,
    broadcast_nonce: u64,
    last_broadcast_sent: Option<Instant>,
}

impl ServerBrowser {
    pub fn new() -> Self {
        let socket = UdpSocket::bind("0.0.0.0:0").ok();
        if let Some(s) = &socket {
            let _ = s.set_nonblocking(true);
            let _ = s.set_broadcast(true);
        }
        Self {
            socket,
            next_nonce: 1,
            broadcast_nonce: 0,
            last_broadcast_sent: None,
        }
    }

    pub fn ping_all(&mut self, entries: &mut Vec<ServerBrowserEntry>) {
        let Some(sock) = &self.socket else {
            return;
        };
        entries.retain(|e| !e.is_discovered);
        let now = Instant::now();
        for e in entries.iter_mut() {
            let nonce = self.next_nonce;
            self.next_nonce += 1;
            e.pending_nonce = nonce;
            e.last_ping_sent = Some(now);
            let msg = ClientMsg::Ping { nonce };
            if let Ok(bytes) = serde_json::to_vec(&msg) {
                let _ = sock.send_to(&bytes, &e.address);
            }
        }
        let b_nonce = self.next_nonce;
        self.next_nonce += 1;
        self.broadcast_nonce = b_nonce;
        self.last_broadcast_sent = Some(now);
        if let Ok(bytes) = serde_json::to_vec(&ClientMsg::Ping { nonce: b_nonce }) {
            let bcast = format!("255.255.255.255:{DEFAULT_GAME_PORT}");
            let _ = sock.send_to(&bytes, &bcast);
        }
    }

    pub fn poll(&mut self, entries: &mut Vec<ServerBrowserEntry>) {
        let Some(sock) = &self.socket else {
            return;
        };
        let mut buf = [0u8; 8192];
        loop {
            match sock.recv_from(&mut buf) {
                Ok((len, src)) => {
                    if let Ok(ServerMsg::Pong { nonce, info }) =
                        serde_json::from_slice::<ServerMsg>(&buf[..len])
                    {
                        let mut matched = false;
                        for e in entries.iter_mut() {
                            let resolved_match = e.address == src.to_string()
                                || e.pending_nonce == nonce;
                            if resolved_match && e.pending_nonce == nonce {
                                let ms = e
                                    .last_ping_sent
                                    .map(|t| t.elapsed().as_millis() as u32)
                                    .unwrap_or(1);
                                e.latency_ms = Some(ms.max(1));
                                e.info = Some(info.clone());
                                matched = true;
                                break;
                            }
                        }
                        if !matched && nonce == self.broadcast_nonce && self.broadcast_nonce != 0 {
                            let src_addr = src.to_string();
                            let ms = self
                                .last_broadcast_sent
                                .map(|t| t.elapsed().as_millis() as u32)
                                .unwrap_or(1)
                                .max(1);
                            if let Some(existing) = entries
                                .iter_mut()
                                .find(|e| e.address == src_addr)
                            {
                                existing.latency_ms = Some(ms);
                                existing.info = Some(info);
                            } else {
                                let mut disc = ServerBrowserEntry::new(src_addr);
                                disc.is_discovered = true;
                                disc.latency_ms = Some(ms);
                                disc.info = Some(info);
                                entries.push(disc);
                            }
                        }
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct ChatLine {
    pub sender: String,
    pub text: String,
    pub color_idx: Option<u8>,
    pub is_server: bool,
    pub ttl: f32,
}

#[derive(Debug, Default)]
pub struct MpAudioEvents {
    pub fired_weapon: Option<u8>,
    pub explosion: bool,
    pub jumped: bool,
    pub landed: bool,
    pub impact_speed: f32,
    pub started_slide: bool,
    pub entered_water: bool,
    pub player_hurt: bool,
    pub picked_up: bool,
    pub kill_scored: bool,
    pub hit_enemy: bool,
    pub frag_scored: bool,
    pub picked_backpack: bool,
    pub gib_burst: bool,
    pub fish_alerted: bool,
    pub fish_bit: bool,
    pub fish_killed: bool,
    pub map_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MpConnStatus {
    Connecting,
    DownloadingMap { received: usize, total: usize },
    Ready,
    Disconnected(String),
}

pub struct ChunkDownloadState {
    pub hash: u64,
    pub name: String,
    pub total_len: usize,
    pub chunk_size: usize,
    pub received_chunks: HashMap<usize, Vec<u8>>,
    pub last_request_at: Instant,
}

impl ChunkDownloadState {
    pub fn received_bytes(&self) -> usize {
        self.received_chunks.values().map(|v| v.len()).sum()
    }

    pub fn missing_offsets(&self, limit: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut off = 0;
        while off < self.total_len && out.len() < limit {
            if !self.received_chunks.contains_key(&off) {
                out.push(off);
            }
            off += self.chunk_size;
        }
        out
    }

    pub fn try_assemble(&self) -> Option<Vec<u8>> {
        let mut buf = Vec::with_capacity(self.total_len);
        let mut off = 0;
        while off < self.total_len {
            let chunk = self.received_chunks.get(&off)?;
            buf.extend_from_slice(chunk);
            off += self.chunk_size;
        }
        if buf.len() > self.total_len {
            buf.truncate(self.total_len);
        }
        Some(buf)
    }
}

#[derive(Debug, Clone, Default)]
pub struct RemoteAnimState {
    pub last_center: Option<Vec3>,
    pub speed_est: f32,
    pub since_move: f32,
    pub walk_phase: f32,
    pub walk_amp: f32,
    pub grounded: bool,
}

pub struct MpClient {
    pub server_addr: SocketAddr,
    pub socket: UdpSocket,
    pub status: MpConnStatus,
    pub player_id: u32,
    pub player_name: String,
    pub color_idx: u8,
    pub use_glb_model: bool,
    pub match_info: PublicMatchInfo,
    pub match_state: MatchState,
    pub current_round: u32,
    pub rounds_per_map: u32,
    pub ping_ms: Option<u16>,
    pub time_remaining: f32,
    pub frag_limit: i32,
    pub map_file: String,
    pub map_name: String,
    pub map_hash: u64,
    pub level: Level,
    pub level_mesh_dirty: bool,
    pub textures_need_reload: bool,
    pub world: GameWorld,
    pub level_solid_blocks: Vec<crate::level::Block>,

    pub remote_players: Vec<RemotePlayerState>,
    pub remote_anim: HashMap<u32, RemoteAnimState>,
    pub net_projectiles: Vec<NetProjectile>,
    pub kill_feed: VecDeque<(String, f32)>,
    pub chat_history: VecDeque<ChatLine>,
    pub respawn_timer: f32,
    pub killed_by: String,
    pub killed_by_id: Option<u32>,
    pub local_team: u8,
    pub my_vote: Option<u8>,
    pub alive: bool,
    pub local_frags: i32,
    pub local_deaths: i32,
    pub backpacks: Vec<NetBackpackDrop>,
    pub flags: Vec<NetFlagState>,
    pub team_scores: [i32; 2],
    pub vote_options: Vec<MapVoteOption>,
    pub medal_banner: Option<(String, f32)>,

    seen_events: HashSet<u64>,
    map_download: Option<ChunkDownloadState>,
    local_model_bundle: Option<(u64, String, Vec<u8>)>,
    pending_model_upload_offset: Option<(u64, usize)>,
    pending_upload_retry_offsets: VecDeque<usize>,
    model_downloads: HashMap<u64, ChunkDownloadState>,
    input_seq: u32,
    send_accum: f32,
    ping_accum: f32,
    ping_seq: u64,
    last_ping_sent: Option<(u64, Instant)>,
    last_packet_at: Instant,
    last_join_retry: Instant,
    prev_hp: i32,
    prev_frags: i32,
}

impl MpClient {
    pub fn connect(
        addr_str: &str,
        name: String,
        color_idx: u8,
        use_glb_model: bool,
    ) -> Result<Self, String> {
        use std::net::ToSocketAddrs;
        let server_addr = addr_str
            .trim()
            .to_socket_addrs()
            .map_err(|e| format!("Błędny adres serwera '{addr_str}': {e}"))?
            .next()
            .ok_or_else(|| format!("Nie można rozwiązać adresu '{addr_str}'"))?;
        let socket = UdpSocket::bind("0.0.0.0:0").map_err(|e| e.to_string())?;
        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
        socket.connect(server_addr).map_err(|e| e.to_string())?;

        #[cfg(feature = "client")]
        let local_model_bundle = if use_glb_model {
            crate::level::glb::build_active_model_bundle()
        } else {
            None
        };
        #[cfg(not(feature = "client"))]
        let local_model_bundle: Option<(u64, String, Vec<u8>)> = None;

        let placeholder = Level::empty("Łączenie...");
        let world = GameWorld::from_level(&placeholder, Vec3::ZERO);

        let mut client = Self {
            server_addr,
            socket,
            status: MpConnStatus::Connecting,
            player_id: 0,
            player_name: name,
            color_idx,
            use_glb_model,
            match_info: PublicMatchInfo {
                server_name: addr_str.to_string(),
                motd: String::new(),
                mode: MatchMode::Deathmatch,
                frag_limit: 20,
                time_limit_secs: 300.0,
                gravity_scale: 1.0,
                allow_custom_models: true,
                rounds_per_map: 1,
                max_players: 12,
            },
            match_state: MatchState::Playing,
            current_round: 1,
            rounds_per_map: 1,
            ping_ms: None,
            time_remaining: 300.0,
            frag_limit: 20,
            map_file: String::new(),
            map_name: String::new(),
            map_hash: 0,
            level: placeholder,
            level_mesh_dirty: false,
            textures_need_reload: false,
            world,
            level_solid_blocks: Vec::new(),
            remote_players: Vec::new(),
            remote_anim: HashMap::new(),
            net_projectiles: Vec::new(),
            kill_feed: VecDeque::new(),
            chat_history: VecDeque::new(),
            respawn_timer: 0.0,
            killed_by: String::new(),
            killed_by_id: None,
            local_team: 0,
            my_vote: None,
            alive: true,
            local_frags: 0,
            local_deaths: 0,
            backpacks: Vec::new(),
            flags: Vec::new(),
            team_scores: [0, 0],
            vote_options: Vec::new(),
            medal_banner: None,
            seen_events: HashSet::new(),
            map_download: None,
            local_model_bundle,
            pending_model_upload_offset: None,
            pending_upload_retry_offsets: VecDeque::new(),
            model_downloads: HashMap::new(),
            input_seq: 1,
            send_accum: 0.0,
            ping_accum: 0.0,
            ping_seq: 1,
            last_ping_sent: None,
            last_packet_at: Instant::now(),
            last_join_retry: Instant::now() - Duration::from_secs(5),
            prev_hp: 100,
            prev_frags: 0,
        };
        client.send_join();
        Ok(client)
    }

    pub fn send_chat(&self, text: &str) {
        let cleaned: String = text
            .replace(['\r', '\n', '\0'], " ")
            .trim()
            .chars()
            .take(180)
            .collect();
        if cleaned.is_empty() {
            return;
        }
        self.send(&ClientMsg::Chat { text: cleaned });
    }

    pub fn send_vote_map(&self, option_idx: u8) {
        self.send(&ClientMsg::VoteMap { option_idx });
    }

    fn send(&self, msg: &ClientMsg) {
        if let Ok(bytes) = serde_json::to_vec(msg) {
            let _ = self.socket.send(&bytes);
        }
    }

    fn send_join(&mut self) {
        self.last_join_retry = Instant::now();
        let (model_hash, model_name, model_bytes) = if let Some((h, n, b)) = &self.local_model_bundle
        {
            (*h, n.clone(), b.len())
        } else {
            (0, String::new(), 0)
        };
        self.send(&ClientMsg::Join {
            protocol: PROTOCOL_VERSION,
            name: self.player_name.clone(),
            color_idx: self.color_idx,
            model_hash,
            model_name,
            model_bytes,
        });
    }

    pub fn disconnect(&self) {
        self.send(&ClientMsg::Disconnect);
    }

    fn begin_map_download(&mut self, map_hash: u64, map_name: String, total_len: usize) {
        if self.map_hash == map_hash && !self.level.blocks.is_empty() {
            self.status = MpConnStatus::Ready;
            return;
        }
        self.map_download = Some(ChunkDownloadState {
            hash: map_hash,
            name: map_name,
            total_len,
            chunk_size: MAP_CHUNK_SIZE,
            received_chunks: HashMap::new(),
            last_request_at: Instant::now() - Duration::from_secs(1),
        });
        self.status = MpConnStatus::DownloadingMap {
            received: 0,
            total: total_len,
        };
    }

    pub fn step(
        &mut self,
        input: PlayerInput,
        pitch: f32,
        firing: bool,
        reload: bool,
        dash: bool,
        use_pressed: bool,
        dt: f32,
    ) -> MpAudioEvents {
        let mut audio_ev = MpAudioEvents::default();

        // Decay local visual effects
        self.world.weapon_recoil = (self.world.weapon_recoil - dt * 5.0).max(0.0);
        self.world.muzzle_flash = (self.world.muzzle_flash - dt * 10.0).max(0.0);
        self.world.damage_flash = (self.world.damage_flash - dt * 2.2).max(0.0);
        self.world.hit_marker_timer = (self.world.hit_marker_timer - dt).max(0.0);
        self.world.screen_shake = (self.world.screen_shake - dt * 2.4).max(0.0);

        // Update particles & beams & flash lights & lava fireballs locally
        let mut pi = 0;
        while pi < self.world.particles.len() {
            self.world.particles[pi].life -= dt;
            if self.world.particles[pi].life <= 0.0 {
                self.world.particles.swap_remove(pi);
                continue;
            }
            self.world.particles[pi].velocity.y -= 14.0 * dt;
            let v = self.world.particles[pi].velocity;
            self.world.particles[pi].position += v * dt;
            pi += 1;
        }
        let mut bi = 0;
        while bi < self.world.beams.len() {
            self.world.beams[bi].ttl -= dt;
            if self.world.beams[bi].ttl <= 0.0 {
                self.world.beams.swap_remove(bi);
            } else {
                bi += 1;
            }
        }
        let mut fi = 0;
        while fi < self.world.flash_lights.len() {
            self.world.flash_lights[fi].ttl -= dt;
            if self.world.flash_lights[fi].ttl <= 0.0 {
                self.world.flash_lights.swap_remove(fi);
            } else {
                fi += 1;
            }
        }
        let mut ki = 0;
        while ki < self.kill_feed.len() {
            self.kill_feed[ki].1 -= dt;
            if self.kill_feed[ki].1 <= 0.0 {
                self.kill_feed.remove(ki);
            } else {
                ki += 1;
            }
        }
        for ch in &mut self.chat_history {
            if ch.ttl > 0.0 {
                ch.ttl = (ch.ttl - dt).max(0.0);
            }
        }
        if let Some((_, ttl)) = &mut self.medal_banner {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.medal_banner = None;
            }
        }
        let mut hi = 0;
        while hi < self.world.hud_feed.len() {
            self.world.hud_feed[hi].1 -= dt;
            if self.world.hud_feed[hi].1 <= 0.0 {
                self.world.hud_feed.remove(hi);
            } else {
                hi += 1;
            }
        }
        for d in &mut self.world.destructibles {
            d.hit_flash = (d.hit_flash - dt * 6.0).max(0.0);
        }
        for e in &mut self.world.enemies {
            e.hit_flash = (e.hit_flash - dt * 4.5).max(0.0);
            e.attack_anim_timer = (e.attack_anim_timer - dt).max(0.0);
            if e.alive && (e.velocity.x.abs() + e.velocity.z.abs() > 0.25) {
                e.walk_phase = (e.walk_phase + dt * 7.2) % std::f32::consts::TAU;
            } else if e.alive && e.kind == crate::level::EnemyKind::Fish {
                e.walk_phase = (e.walk_phase + dt * 2.6) % std::f32::consts::TAU;
            }
        }

        // Poll incoming UDP packets
        self.poll_packets(&mut audio_ev);

        // Handle connecting / map chunk fetching
        match &self.status {
            MpConnStatus::Connecting => {
                if self.last_join_retry.elapsed() > Duration::from_millis(600) {
                    self.send_join();
                }
                return audio_ev;
            }
            MpConnStatus::DownloadingMap { .. } => {
                if let Some(dl) = &mut self.map_download {
                    if dl.last_request_at.elapsed() > Duration::from_millis(90) {
                        dl.last_request_at = Instant::now();
                        let hash = dl.hash;
                        let missing = dl.missing_offsets(8);
                        for off in missing {
                            self.send(&ClientMsg::RequestMapChunk {
                                map_hash: hash,
                                offset: off,
                            });
                        }
                    }
                }
                return audio_ev;
            }
            MpConnStatus::Disconnected(_) => return audio_ev,
            MpConnStatus::Ready => {}
        }

        if self.last_packet_at.elapsed() > Duration::from_secs(10) {
            self.status =
                MpConnStatus::Disconnected("Przekroczono czas oczekiwania na serwer".to_string());
            return audio_ev;
        }

        // Advance local predicted player movement cleanly between snapshots
        if self.alive {
            let prev_grounded = self.world.player.grounded;
            let step_ev = self.world.player.step(input, dt, &self.level_solid_blocks);
            if step_ev.jumped {
                audio_ev.jumped = true;
            }
            if step_ev.landed && !prev_grounded {
                audio_ev.landed = true;
                audio_ev.impact_speed = step_ev.impact_speed;
            }
            if step_ev.started_slide {
                audio_ev.started_slide = true;
            }
            if step_ev.entered_water {
                audio_ev.entered_water = true;
            }
        }

        // Send inputs to server @ 60 Hz (or immediately on fire/dash/use)
        self.send_accum += dt;
        if self.send_accum >= 1.0 / 60.0 || firing || dash || use_pressed || reload {
            self.send_accum = 0.0;
            self.input_seq = self.input_seq.wrapping_add(1);
            let w_idx = match self.world.weapon {
                WeaponKind::Shotgun => 0,
                WeaponKind::Nailgun => 1,
                WeaponKind::RocketLauncher => 2,
                WeaponKind::Railgun => 3,
            };
            self.send(&ClientMsg::Input(ClientInputPacket {
                seq: self.input_seq,
                forward: input.forward,
                right: input.right,
                jump_held: input.jump_held,
                crouch_held: input.crouch_held,
                yaw: input.yaw,
                pitch,
                weapon: w_idx,
                firing,
                reload,
                dash,
                use_pressed,
            }));
        }

        // Advance remote player locomotion phases cleanly from snapshot deltas
        let safe_dt = dt.max(0.0001);
        for rp in &self.remote_players {
            if rp.id == self.player_id || !rp.alive {
                continue;
            }
            let c = Vec3::from_array(rp.center);
            let anim = self.remote_anim.entry(rp.id).or_default();
            if let Some(prev) = anim.last_center {
                let d = c - prev;
                let horiz = Vec3::new(d.x, 0.0, d.z).length();
                if d.length_squared() > 1e-6 {
                    let step_dt = (safe_dt + anim.since_move).max(0.012);
                    let inst_speed = (horiz / step_dt).min(14.0);
                    anim.speed_est = anim.speed_est * 0.45 + inst_speed * 0.55;
                    anim.grounded = (d.y.abs() / step_dt) < 2.2 || rp.crouching;
                    anim.since_move = 0.0;
                } else {
                    anim.since_move += safe_dt;
                    if anim.since_move > 0.09 {
                        anim.speed_est *= (1.0 - safe_dt * 12.0).clamp(0.0, 1.0);
                    }
                }
            } else {
                anim.grounded = true;
            }
            anim.last_center = Some(c);
            anim.walk_amp = (anim.speed_est / 5.8).clamp(0.0, 1.0);
            if anim.walk_amp > 0.03 {
                anim.walk_phase =
                    (anim.walk_phase + anim.speed_est * safe_dt * 2.15) % std::f32::consts::TAU;
            } else {
                anim.walk_phase = 0.0;
            }
        }

        // Stream custom player model upload (and retry lost WAN UDP chunks) to server (<= 10 MB)
        if self.match_info.allow_custom_models {
            if let Some((h, name, bundle)) = &self.local_model_bundle {
                let mut sent = 0;
                while sent < 6 {
                    let Some(off) = self.pending_upload_retry_offsets.pop_front() else {
                        break;
                    };
                    if off < bundle.len() {
                        let end = (off + MODEL_CHUNK_SIZE).min(bundle.len());
                        let pkt = ClientMsg::ModelUploadChunk {
                            model_hash: *h,
                            model_name: name.clone(),
                            offset: off,
                            total_len: bundle.len(),
                            data: bundle[off..end].to_vec(),
                        };
                        if let Ok(bytes) = serde_json::to_vec(&pkt) {
                            let _ = self.socket.send(&bytes);
                        }
                        sent += 1;
                    }
                }
                if let Some((up_hash, ref mut up_off)) = self.pending_model_upload_offset {
                    if *h == up_hash {
                        while *up_off < bundle.len() && sent < 6 {
                            let end = (*up_off + MODEL_CHUNK_SIZE).min(bundle.len());
                            let pkt = ClientMsg::ModelUploadChunk {
                                model_hash: up_hash,
                                model_name: name.clone(),
                                offset: *up_off,
                                total_len: bundle.len(),
                                data: bundle[*up_off..end].to_vec(),
                            };
                            if let Ok(bytes) = serde_json::to_vec(&pkt) {
                                let _ = self.socket.send(&bytes);
                            }
                            *up_off = end;
                            sent += 1;
                        }
                        if *up_off >= bundle.len() {
                            self.pending_model_upload_offset = None;
                        }
                    } else {
                        self.pending_model_upload_offset = None;
                    }
                }
            } else {
                self.pending_model_upload_offset = None;
                self.pending_upload_retry_offsets.clear();
            }
        } else {
            self.pending_model_upload_offset = None;
            self.pending_upload_retry_offsets.clear();
        }

        // Pull missing chunks for other players' custom models (<= 10 MB)
        if self.match_info.allow_custom_models && !self.model_downloads.is_empty() {
            let mut to_req = Vec::new();
            for (&mh, dl) in &mut self.model_downloads {
                if dl.last_request_at.elapsed() > Duration::from_millis(85) {
                    dl.last_request_at = Instant::now();
                    for off in dl.missing_offsets(12) {
                        to_req.push((mh, off));
                    }
                }
            }
            for (mh, off) in to_req {
                self.send(&ClientMsg::RequestModelChunk {
                    model_hash: mh,
                    offset: off,
                });
            }
        }

        // Periodic live RTT ping measurement (every 1.5s)
        self.ping_accum += safe_dt;
        if self.ping_accum >= 1.5 {
            self.ping_accum = 0.0;
            self.ping_seq = self.ping_seq.wrapping_add(1);
            let nonce = self.ping_seq;
            self.last_ping_sent = Some((nonce, Instant::now()));
            self.send(&ClientMsg::Ping { nonce });
        }

        audio_ev
    }

    fn poll_packets(&mut self, audio_ev: &mut MpAudioEvents) {
        let mut buf = [0u8; 65536];
        loop {
            match self.socket.recv(&mut buf) {
                Ok(len) => {
                    self.last_packet_at = Instant::now();
                    if let Ok(msg) = serde_json::from_slice::<ServerMsg>(&buf[..len]) {
                        self.handle_server_msg(msg, audio_ev);
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => break,
            }
        }
    }

    fn handle_server_msg(&mut self, msg: ServerMsg, audio_ev: &mut MpAudioEvents) {
        match msg {
            ServerMsg::Pong { nonce, info } => {
                if let Some((sent_nonce, sent_at)) = self.last_ping_sent {
                    if sent_nonce == nonce {
                        let ms = sent_at.elapsed().as_millis().clamp(1, 999) as u16;
                        self.ping_ms = Some(ms);
                        self.match_info.max_players = info.max_players;
                        self.send(&ClientMsg::UpdatePing(ms));
                    }
                }
            }
            ServerMsg::JoinRejected { reason } => {
                self.status = MpConnStatus::Disconnected(reason);
            }
            ServerMsg::Kicked { reason } => {
                self.status = MpConnStatus::Disconnected(reason);
            }
            ServerMsg::Welcome {
                player_id,
                map_hash,
                map_file,
                map_name,
                total_map_bytes,
                match_info,
            } => {
                self.player_id = player_id;
                self.match_info = match_info;
                self.map_file = map_file;
                self.map_name = map_name.clone();
                self.world.player.config.gravity = 21.0 * self.match_info.gravity_scale;
                self.begin_map_download(map_hash, map_name, total_map_bytes);
            }
            ServerMsg::MapChunk {
                map_hash,
                offset,
                total_len,
                data,
            } => {
                let mut completed_bytes: Option<Vec<u8>> = None;
                if let Some(dl) = &mut self.map_download {
                    if dl.hash == map_hash {
                        dl.received_chunks.entry(offset).or_insert(data);
                        let got = dl.received_bytes().min(total_len);
                        self.status = MpConnStatus::DownloadingMap {
                            received: got,
                            total: total_len,
                        };
                        if let Some(full) = dl.try_assemble() {
                            if hash_bytes_fnv1a(&full) == map_hash {
                                completed_bytes = Some(full);
                            } else {
                                // Corrupted hash, restart download
                                dl.received_chunks.clear();
                            }
                        }
                    }
                }
                if let Some(bytes) = completed_bytes {
                    if let Ok(lvl) = serde_json::from_slice::<Level>(&bytes) {
                        self.map_hash = map_hash;
                        self.map_name = lvl.name.clone();
                        let spawn = Vec3::from_array(lvl.player_spawn);
                        let cur_weapon = self.world.weapon;
                        self.world = GameWorld::from_level(&lvl, spawn);
                        self.world.weapon = cur_weapon;
                        self.world.player.config.gravity = 21.0 * self.match_info.gravity_scale;
                        self.level = lvl;
                        self.rebuild_solid_blocks();
                        self.level_mesh_dirty = true;
                        self.map_download = None;
                        self.status = MpConnStatus::Ready;
                        audio_ev.map_changed = true;
                    }
                }
            }
            ServerMsg::RequestModelUpload { model_hash } => {
                if self.match_info.allow_custom_models {
                    if let Some((h, _, _)) = &self.local_model_bundle {
                        if *h == model_hash && self.pending_model_upload_offset.is_none() {
                            self.pending_model_upload_offset = Some((model_hash, 0));
                            self.pending_upload_retry_offsets.clear();
                        }
                    }
                }
            }
            ServerMsg::RequestModelUploadChunks {
                model_hash,
                offsets,
            } => {
                if self.match_info.allow_custom_models {
                    if let Some((h, _, _)) = &self.local_model_bundle {
                        if *h == model_hash {
                            for off in offsets {
                                if !self.pending_upload_retry_offsets.contains(&off)
                                    && self.pending_upload_retry_offsets.len() < 128
                                {
                                    self.pending_upload_retry_offsets.push_back(off);
                                }
                            }
                        }
                    }
                }
            }
            ServerMsg::ModelChunk {
                model_hash,
                model_name,
                offset,
                total_len,
                data,
            } => {
                let mut completed: Option<(String, Vec<u8>)> = None;
                if let Some(dl) = self.model_downloads.get_mut(&model_hash) {
                    if dl.total_len == 0 && total_len > 0 {
                        dl.total_len = total_len;
                    }
                    if dl.name.is_empty() && !model_name.is_empty() {
                        dl.name = model_name.clone();
                    }
                    dl.received_chunks.entry(offset).or_insert(data);
                    if let Some(full) = dl.try_assemble() {
                        if hash_bytes_fnv1a(&full) == model_hash {
                            completed = Some((dl.name.clone(), full));
                        } else {
                            dl.received_chunks.clear();
                        }
                    }
                }
                if let Some((_cname, _full)) = completed {
                    self.model_downloads.remove(&model_hash);
                    #[cfg(feature = "client")]
                    if crate::level::glb::register_downloaded_model(model_hash, &_cname, &_full)
                        .is_ok()
                    {
                        self.textures_need_reload = true;
                    }
                }
            }
            ServerMsg::Snapshot(snap) => {
                if snap.map_hash != self.map_hash && self.map_download.is_none() {
                    // Server switched maps mid-match; check events or request download
                    self.begin_map_download(snap.map_hash, snap.map_name.clone(), 0);
                }

                self.match_state = snap.match_state;
                self.time_remaining = snap.time_remaining;
                self.frag_limit = snap.frag_limit;
                self.match_info.mode = snap.mode;
                self.match_info.gravity_scale = snap.gravity_scale;
                self.match_info.allow_custom_models = snap.allow_custom_models;
                self.current_round = snap.current_round;
                self.rounds_per_map = snap.rounds_per_map.max(1);
                self.match_info.rounds_per_map = self.rounds_per_map;
                self.world.player.config.gravity = 21.0 * snap.gravity_scale;

                let l = &snap.local;
                let server_center = Vec3::from_array(l.center);
                let err = server_center.distance(self.world.player.center);
                if !self.alive || !l.alive || err > 1.8 {
                    self.world.player.center = server_center;
                    self.world.player.velocity = Vec3::from_array(l.velocity);
                    self.world.player.grounded = l.grounded;
                } else if err > 0.14 {
                    self.world.player.center = self.world.player.center.lerp(server_center, 0.35);
                    self.world.player.velocity = self
                        .world
                        .player
                        .velocity
                        .lerp(Vec3::from_array(l.velocity), 0.35);
                }

                if l.hp < self.prev_hp && l.alive {
                    audio_ev.player_hurt = true;
                } else if l.hp > self.prev_hp + 5 {
                    audio_ev.picked_up = true;
                }
                if l.frags > self.prev_frags {
                    audio_ev.kill_scored = true;
                }
                self.prev_hp = l.hp;
                self.prev_frags = l.frags;

                self.alive = l.alive;
                self.respawn_timer = l.respawn_timer;
                self.killed_by = l.killed_by.clone();
                self.killed_by_id = l.killed_by_id;
                self.local_team = l.team;
                self.my_vote = l.my_vote;
                self.local_frags = l.frags;
                self.local_deaths = l.deaths;

                self.world.hp = l.hp;
                self.world.armor = l.armor;
                self.world.reload_timer = l.reload_timer;
                self.world.reload_total = l.reload_total;
                self.world.clip_shells = l.clips[0];
                self.world.clip_nails = l.clips[1];
                self.world.clip_rockets = l.clips[2];
                self.world.clip_cells = l.clips[3];
                self.world.ammo_shells = l.reserve[0];
                self.world.ammo_nails = l.reserve[1];
                self.world.ammo_rockets = l.reserve[2];
                self.world.ammo_cells = l.reserve[3];
                self.world.dash_cooldown = l.dash_cooldown;
                self.world.dash_timer = l.dash_timer;
                self.world.quad_timer = l.quad_timer;
                self.world.haste_timer = l.haste_timer;
                self.world.keys = l.keys;
                let prev_unlocked = self.world.unlocked_weapons;
                self.world.unlocked_weapons = l.unlocked_weapons;
                if snap.mode != MatchMode::Instagib {
                    for (wi, wk) in WeaponKind::ALL.iter().enumerate() {
                        if !prev_unlocked[wi] && l.unlocked_weapons[wi] {
                            self.world.weapon = *wk;
                            self.world.reload_timer = 0.0;
                            self.world.push_feed(format!("Podniesiono: {}", wk.label()));
                            audio_ev.picked_up = true;
                        }
                    }
                    if !self.world.unlocked_weapons[self.world.weapon.index()] {
                        self.world.weapon = WeaponKind::Shotgun;
                    }
                }
                if l.damage_flash > self.world.damage_flash {
                    self.world.damage_flash = l.damage_flash;
                }
                if l.hit_marker_timer > self.world.hit_marker_timer {
                    self.world.hit_marker_timer = l.hit_marker_timer;
                    self.world.hit_marker_crit = l.hit_marker_crit;
                    audio_ev.hit_enemy = true;
                }
                if snap.mode == MatchMode::Instagib {
                    self.world.weapon = WeaponKind::Railgun;
                }

                let haste_mul = if l.haste_timer > 0.0 { 1.38 } else { 1.0 };
                self.world.player.config.max_speed = 8.5 * haste_mul;
                self.world.player.config.crouch_speed = 4.5 * haste_mul;

                // Sync movers, pickups, remote players, projectiles
                for (i, prog) in snap.mover_progress.iter().enumerate() {
                    if let Some(m) = self.world.movers.get_mut(i) {
                        m.progress = *prog;
                    }
                }
                for (i, ang) in snap.mover_angles.iter().enumerate() {
                    if let Some(m) = self.world.movers.get_mut(i) {
                        m.angle = *ang;
                    }
                }
                self.rebuild_solid_blocks();
                for (i, act) in snap.pickups_active.iter().enumerate() {
                    if let Some(pk) = self.world.pickups.get_mut(i) {
                        pk.active = *act;
                    }
                }
                let mut destr_changed = false;
                for (i, &alive) in snap.destructibles_alive.iter().enumerate() {
                    if let Some(d) = self.world.destructibles.get_mut(i) {
                        if d.alive != alive {
                            destr_changed = true;
                            if d.alive && !alive && d.def.kind == crate::level::DestructibleKind::Crate {
                                let c = d.center();
                                for k in 0..8 {
                                    let a = k as f32 * 0.785;
                                    self.world.particles.push(crate::game::Particle {
                                        position: c,
                                        velocity: Vec3::new(a.cos() * 3.8, 3.2, a.sin() * 3.8),
                                        life: 0.35,
                                        size: 0.08,
                                        tex: TextureKind::WoodPlanks as u32,
                                    });
                                }
                            }
                            d.alive = alive;
                        }
                    }
                }
                if destr_changed {
                    self.rebuild_solid_blocks();
                }
                for (i, ns) in snap.enemies.iter().enumerate() {
                    if let Some(e) = self.world.enemies.get_mut(i) {
                        if e.alive && !ns.alive {
                            let c = e.center();
                            for k in 0..10 {
                                let a = k as f32 * 0.628;
                                self.world.particles.push(crate::game::Particle {
                                    position: c,
                                    velocity: Vec3::new(a.cos() * 4.0, 3.6, a.sin() * 4.0),
                                    life: 0.38,
                                    size: 0.09,
                                    tex: TextureKind::CrimsonPortal as u32,
                                });
                            }
                        }
                        e.position = Vec3::from_array(ns.position);
                        e.yaw = ns.yaw;
                        e.alive = ns.alive;
                        e.emerge_progress = ns.emerge_progress;
                        if ns.hit_flash {
                            e.hit_flash = e.hit_flash.max(0.6);
                        }
                        if ns.attacking {
                            e.attack_anim_timer = e.attack_anim_timer.max(0.28);
                        }
                        e.velocity = if ns.moving {
                            Vec3::new(1.0, 0.0, 0.0)
                        } else {
                            Vec3::ZERO
                        };
                    }
                }
                #[cfg(feature = "client")]
                {
                    if snap.players.iter().any(|rp| rp.is_bot && rp.model_hash == 0) {
                        let _ = crate::level::glb::ensure_named_model_loaded("player.glb");
                    }
                    if snap.allow_custom_models {
                        let max_bundle = MAX_CUSTOM_MODEL_BYTES + MAX_MODEL_RIG_BYTES + 12;
                        for rp in &snap.players {
                            if rp.id != self.player_id
                                && rp.model_hash != 0
                                && rp.model_bytes > 0
                                && rp.model_bytes <= max_bundle
                                && !self.model_downloads.contains_key(&rp.model_hash)
                                && !crate::level::glb::has_model_hash(rp.model_hash)
                            {
                                self.model_downloads.insert(
                                    rp.model_hash,
                                    ChunkDownloadState {
                                        hash: rp.model_hash,
                                        name: rp.model_name.clone(),
                                        total_len: rp.model_bytes,
                                        chunk_size: MODEL_CHUNK_SIZE,
                                        received_chunks: HashMap::new(),
                                        last_request_at: Instant::now() - Duration::from_secs(1),
                                    },
                                );
                            }
                        }
                    }
                    if crate::level::glb::take_peer_textures_dirty() {
                        self.textures_need_reload = true;
                    }
                }
                self.remote_players = snap.players;
                self.net_projectiles = snap.projectiles;
                self.backpacks = snap.backpacks;
                self.flags = snap.flags;
                self.team_scores = snap.team_scores;
                self.vote_options = snap.vote_options;

                for ev in snap.events {
                    if !self.seen_events.insert(ev.id) {
                        continue;
                    }
                    if self.seen_events.len() > 256 {
                        self.seen_events.clear();
                        self.seen_events.insert(ev.id);
                    }
                    match ev.kind {
                        NetEventKind::Shot {
                            shooter_id,
                            weapon,
                            origin,
                            end,
                            quad,
                        } => {
                            if shooter_id == self.player_id {
                                self.world.weapon_recoil = 1.0;
                                self.world.muzzle_flash = 1.0;
                            }
                            audio_ev.fired_weapon = Some(weapon);
                            if weapon == 3 {
                                self.world.beams.push(BeamEffect {
                                    start: Vec3::from_array(origin),
                                    end: Vec3::from_array(end),
                                    ttl: 0.45,
                                    max_ttl: 0.45,
                                    quad,
                                });
                            }
                        }
                        NetEventKind::Explosion { pos } => {
                            let p = Vec3::from_array(pos);
                            audio_ev.explosion = true;
                            if p.distance(self.world.player.center) < 12.0 {
                                self.world.screen_shake =
                                    (self.world.screen_shake + 0.35).min(0.65);
                            }
                            self.world.flash_lights.push(crate::game::FlashLight {
                                position: p,
                                color: [1.0, 0.52, 0.14],
                                intensity: 3.4,
                                radius: 10.0,
                                ttl: 0.32,
                                max_ttl: 0.32,
                            });
                            for k in 0..10 {
                                let a = k as f32 * 0.628;
                                self.world.particles.push(crate::game::Particle {
                                    position: p,
                                    velocity: Vec3::new(a.cos() * 4.5, 4.0, a.sin() * 4.5),
                                    life: 0.35,
                                    size: 0.08,
                                    tex: TextureKind::Lava as u32,
                                });
                            }
                        }
                        NetEventKind::KillFeed {
                            killer,
                            victim,
                            weapon,
                        } => {
                            let line = format!("{killer} [{weapon}] {victim}");
                            if self.kill_feed.len() >= 6 {
                                self.kill_feed.pop_front();
                            }
                            self.kill_feed.push_back((line, 6.0));
                        }
                        NetEventKind::Announcement { text } => {
                            self.world.push_feed(text);
                        }
                        NetEventKind::Chat {
                            sender,
                            text,
                            color_idx,
                            is_server,
                        } => {
                            if self.chat_history.len() >= 32 {
                                self.chat_history.pop_front();
                            }
                            self.chat_history.push_back(ChatLine {
                                sender,
                                text,
                                color_idx,
                                is_server,
                                ttl: 11.0,
                            });
                        }
                        NetEventKind::MapChanged {
                            map_hash,
                            map_file,
                            map_name,
                            total_map_bytes,
                        } => {
                            self.map_file = map_file;
                            self.begin_map_download(map_hash, map_name, total_map_bytes);
                        }
                        NetEventKind::JumpPad { player_id } if player_id == self.player_id => {
                            audio_ev.jumped = true;
                        }
                        NetEventKind::Gibs { pos, .. } => {
                            audio_ev.gib_burst = true;
                            let origin = Vec3::from_array(pos);
                            for k in 0..14 {
                                let a = k as f32 * 0.448;
                                let elev = if k % 3 == 0 { 6.2 } else { 4.2 };
                                let speed = 2.6 + (k % 4) as f32 * 1.1;
                                let tex = if k % 4 == 0 {
                                    TextureKind::Sandstone as u32
                                } else {
                                    TextureKind::CrimsonPortal as u32
                                };
                                self.world.particles.push(crate::game::Particle {
                                    position: origin + Vec3::new(0.0, 0.25, 0.0),
                                    velocity: Vec3::new(a.cos() * speed, elev, a.sin() * speed),
                                    life: 0.72,
                                    size: if k % 4 == 0 { 0.11 } else { 0.09 },
                                    tex,
                                });
                            }
                        }
                        NetEventKind::FragScored {
                            killer_id,
                            medal,
                            ..
                        } => {
                            if killer_id == self.player_id {
                                audio_ev.frag_scored = true;
                                if let Some(text) = medal {
                                    self.medal_banner = Some((text, 3.2));
                                }
                            }
                        }
                        NetEventKind::PickedBackpack { player_id, .. } => {
                            if player_id == self.player_id {
                                audio_ev.picked_backpack = true;
                                self.world.push_feed("Podniesiono plecak z amunicją!");
                            }
                        }
                        NetEventKind::FishEvent { kind, .. } => match kind {
                            0 => audio_ev.fish_alerted = true,
                            1 => audio_ev.fish_bit = true,
                            _ => audio_ev.fish_killed = true,
                        },
                        NetEventKind::FlagEvent { text, .. } => {
                            if text.contains("ZDOBYŁ") {
                                audio_ev.frag_scored = true;
                                self.medal_banner = Some(("ZDOBYTA FLAGA! (+5)".to_string(), 3.2));
                            } else {
                                audio_ev.picked_up = true;
                            }
                            self.world.push_feed(text);
                        }
                        NetEventKind::JumpPad { .. } | NetEventKind::Teleport { .. } => {}
                    }
                }
            }
        }
    }

    fn rebuild_solid_blocks(&mut self) {
        self.level_solid_blocks = self.level.blocks.clone();
        for m in &self.world.movers {
            self.level_solid_blocks.push(m.as_block());
        }
        for d in &self.world.destructibles {
            if d.alive {
                self.level_solid_blocks.push(d.as_block());
            }
        }
    }

    pub fn collect_render_lights(&self, muzzle_flash: f32) -> Vec<PointLight> {
        let mut lights = self
            .world
            .collect_render_lights(&self.level.lights, muzzle_flash);
        for np in &self.net_projectiles {
            if lights.len() >= 16 {
                break;
            }
            if np.kind == 1 {
                lights.push(PointLight {
                    position: np.pos,
                    color: [1.0, 0.55, 0.18],
                    intensity: 2.1,
                    radius: 6.5,
                });
            }
        }
        lights
    }

    pub fn build_dynamic_mesh(&self) -> (Vec<crate::level::Vertex>, Vec<u32>) {
        let (mut verts, mut idx) = self.world.build_dynamic_mesh(&self.level);

        // Render network projectiles (nails, rockets & monster bolts from server)
        for pr in &self.net_projectiles {
            let p = Vec3::from_array(pr.pos);
            let (r, tex) = match pr.kind {
                1 => (0.14, TextureKind::Lava as u32),
                2 => (0.11, TextureKind::PlasmaCore as u32),
                _ => (0.07, TextureKind::HazardFloor as u32),
            };
            push_textured_box(
                &mut verts,
                &mut idx,
                [p.x - r, p.y - r, p.z - r],
                [p.x + r, p.y + r, p.z + r],
                tex,
                tex,
                tex,
            );
        }

        // Render network dropped Backpacks
        for (bi, bp) in self.backpacks.iter().enumerate() {
            let bob = (self.world.elapsed_time() * 2.8 + bi as f32).sin() * 0.08;
            let bpos = Vec3::new(bp.position[0], bp.position[1] + bob, bp.position[2]);
            #[cfg(feature = "client")]
            let drew_model = {
                let spin = self.world.elapsed_time() * 2.1;
                crate::level::quake_assets::push_item_model_mesh(
                    &mut verts,
                    &mut idx,
                    crate::level::quake_assets::ItemModelKind::Backpack,
                    bpos,
                    spin + bi as f32 * 0.7,
                )
            };
            #[cfg(not(feature = "client"))]
            let drew_model = false;
            if !drew_model {
                push_textured_box(
                    &mut verts,
                    &mut idx,
                    [bpos.x - 0.25, bpos.y, bpos.z - 0.22],
                    [bpos.x + 0.25, bpos.y + 0.45, bpos.z + 0.22],
                    TextureKind::WoodPlanks as u32,
                    TextureKind::BrassTrim as u32,
                    TextureKind::GunmetalBrushed as u32,
                );
            }
        }

        // Render CTF Flags (base / dropped / carried)
        for flag in &self.flags {
            let flag_tex = if flag.team == 1 {
                TextureKind::CrimsonPortal as u32
            } else {
                TextureKind::PlasmaCore as u32
            };
            let pole_tex = TextureKind::BrassTrim as u32;
            let fp = if let Some(cid) = flag.carrier_id {
                if cid == self.player_id {
                    continue;
                }
                let Some(carrier) = self.remote_players.iter().find(|p| p.id == cid && p.alive)
                else {
                    continue;
                };
                Vec3::new(carrier.center[0], carrier.center[1] + 1.05, carrier.center[2])
            } else {
                let pos = Vec3::from_array(flag.position);
                if flag.at_base {
                    push_textured_box(
                        &mut verts,
                        &mut idx,
                        [pos.x - 0.6, pos.y - 0.08, pos.z - 0.6],
                        [pos.x + 0.6, pos.y + 0.14, pos.z + 0.6],
                        flag_tex,
                        flag_tex,
                        TextureKind::GunmetalBrushed as u32,
                    );
                }
                pos
            };
            push_textured_box(
                &mut verts,
                &mut idx,
                [fp.x - 0.05, fp.y, fp.z - 0.05],
                [fp.x + 0.05, fp.y + 2.1, fp.z + 0.05],
                pole_tex,
                pole_tex,
                pole_tex,
            );
            let wave = (self.world.elapsed_time() * 4.5).sin() * 0.06;
            push_textured_box(
                &mut verts,
                &mut idx,
                [fp.x + 0.05, fp.y + 1.35, fp.z - 0.04 + wave],
                [fp.x + 0.85, fp.y + 2.02, fp.z + 0.04 - wave],
                flag_tex,
                flag_tex,
                flag_tex,
            );
        }

        // Render all remote OpenArena gladiators (active custom .glb model OR armored voxel gladiator + 3D weapon + reload & walk anim)
        for rp in &self.remote_players {
            if rp.id == self.player_id || !rp.alive {
                continue;
            }
            let c = Vec3::from_array(rp.center);
            let feet_y = c.y - if rp.crouching { 0.55 } else { 0.95 };
            let scale_y = if rp.crouching { 0.68 } else { 1.0 };
            let base = Vec3::new(c.x, feet_y, c.z);
            let yaw_q = Quat::from_rotation_y(-rp.yaw);
            let anim = self.remote_anim.get(&rp.id).cloned().unwrap_or(RemoteAnimState {
                grounded: true,
                ..Default::default()
            });

            let armor = if self.match_info.mode.is_team_based() && rp.team == 1 {
                TextureKind::CrimsonPortal as u32
            } else if self.match_info.mode.is_team_based() && rp.team == 2 {
                TextureKind::PlasmaCore as u32
            } else {
                player_color_tex(rp.color_idx)
            };
            let dark = TextureKind::GunmetalBrushed as u32;
            let steel = TextureKind::SteelPlates as u32;
            let brass = TextureKind::BrassTrim as u32;
            let visor = if rp.quad {
                TextureKind::PlasmaViolet as u32
            } else if rp.haste {
                TextureKind::PlasmaCore as u32
            } else {
                TextureKind::NeonTech as u32
            };

            let weapon_kind = match rp.weapon {
                1 => WeaponKind::Nailgun,
                2 => WeaponKind::RocketLauncher,
                3 => WeaponKind::Railgun,
                _ => WeaponKind::Shotgun,
            };
            let reloading = rp.reload_frac > 0.001;
            let reload_arch = if reloading {
                (rp.reload_frac * std::f32::consts::PI).sin()
            } else {
                0.0
            };
            let mag_drop = if reloading { reload_arch.powf(1.2) } else { 0.0 };

            #[cfg(feature = "client")]
            let drew_glb = {
                let bot_hash = if rp.is_bot && rp.model_hash == 0 {
                    crate::level::glb::ensure_named_model_loaded("player.glb").unwrap_or(0)
                } else {
                    0
                };
                let (eff_hash, allow_c, allow_fb) = if rp.is_bot && rp.model_hash == 0 {
                    (bot_hash, bot_hash != 0, false)
                } else {
                    (
                        rp.model_hash,
                        self.match_info.allow_custom_models,
                        self.use_glb_model,
                    )
                };
                if allow_fb || (allow_c && eff_hash != 0) {
                    crate::level::glb::with_model_for_hash(
                        eff_hash,
                        allow_c,
                        allow_fb,
                        |opt_glb_tex| {
                            if let Some((glb, model_tex)) = opt_glb_tex {
                                let pose = crate::level::glb::PlayerAnimPose {
                                    pitch: rp.pitch,
                                    scale_y,
                                    reload_frac: rp.reload_frac,
                                    walk_phase: anim.walk_phase,
                                    walk_amp: anim.walk_amp,
                                    grounded: anim.grounded,
                                    bind_pose: false,
                                };
                                glb.push_animated_player(
                                    &mut verts,
                                    &mut idx,
                                    base,
                                    rp.yaw,
                                    pose,
                                    model_tex,
                                );
                                true
                            } else {
                                false
                            }
                        },
                    )
                } else {
                    false
                }
            };
            #[cfg(not(feature = "client"))]
            let drew_glb = false;

            if !drew_glb {
                // Independent left/right legs with walk cycle & hip pivot
                let leg_stride = if anim.grounded {
                    anim.walk_phase.sin() * 0.58 * anim.walk_amp
                } else {
                    0.32
                };
                for (side, sx, pitch_s) in [
                    (-1.0_f32, -0.14_f32, -leg_stride),
                    (1.0_f32, 0.14_f32, leg_stride),
                ] {
                    let hip_pivot = base + yaw_q * Vec3::new(sx, 0.72 * scale_y, 0.0);
                    let leg_rot = yaw_q
                        * Quat::from_rotation_x(pitch_s + if rp.crouching { 0.35 } else { 0.0 })
                        * Quat::from_rotation_z(if rp.crouching { side * 0.07 } else { 0.0 });
                    push_quat_unit_uv_box(
                        &mut verts,
                        &mut idx,
                        hip_pivot,
                        leg_rot,
                        [-0.10, -0.72 * scale_y, -0.13],
                        [0.10, 0.0, 0.13],
                        dark,
                        steel,
                        dark,
                    );
                    push_quat_unit_uv_box(
                        &mut verts,
                        &mut idx,
                        hip_pivot,
                        leg_rot,
                        [-0.09, -0.36 * scale_y, -0.16],
                        [0.09, -0.20 * scale_y, -0.10],
                        armor,
                        steel,
                        dark,
                    );
                }

                // Armored torso, chestplate & back power pack
                push_rotated_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    base,
                    rp.yaw,
                    [-0.30, 0.72 * scale_y, -0.18],
                    [0.30, 1.40 * scale_y, 0.18],
                    armor,
                    steel,
                    dark,
                );
                push_rotated_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    base,
                    rp.yaw,
                    [-0.22, 0.88 * scale_y, -0.22],
                    [0.22, 1.32 * scale_y, -0.16],
                    steel,
                    armor,
                    dark,
                );
                push_rotated_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    base,
                    rp.yaw,
                    [-0.17, 0.84 * scale_y, 0.17],
                    [0.17, 1.32 * scale_y, 0.27],
                    dark,
                    steel,
                    dark,
                );
                push_rotated_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    base,
                    rp.yaw,
                    [-0.07, 0.94 * scale_y, 0.26],
                    [0.07, 1.24 * scale_y, 0.29],
                    visor,
                    visor,
                    visor,
                );

                // Pauldrons (shoulders)
                for sx in [-0.36_f32, 0.36] {
                    push_rotated_unit_uv_box(
                        &mut verts,
                        &mut idx,
                        base,
                        rp.yaw,
                        [sx - 0.10, 1.20 * scale_y, -0.17],
                        [sx + 0.10, 1.44 * scale_y, 0.17],
                        steel,
                        armor,
                        dark,
                    );
                }

                // Articulated helmet tilting with look pitch
                let neck_pivot = base + Vec3::Y * (1.42 * scale_y);
                let head_rot = yaw_q * Quat::from_rotation_x(rp.pitch * 0.55);
                push_quat_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    neck_pivot,
                    head_rot,
                    [-0.19, 0.0, -0.19],
                    [0.19, 0.41, 0.19],
                    armor,
                    steel,
                    dark,
                );
                push_quat_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    neck_pivot,
                    head_rot,
                    [-0.15, 0.13, -0.22],
                    [0.15, 0.28, -0.17],
                    visor,
                    visor,
                    visor,
                );

                // Right arm holding weapon grip
                let r_shoulder = base + yaw_q * Vec3::new(0.36, 1.24 * scale_y, 0.0);
                let r_arm_rot = yaw_q
                    * Quat::from_rotation_x(rp.pitch * 0.65 - reload_arch * 0.40)
                    * Quat::from_rotation_y(reload_arch * 0.35);
                push_quat_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    r_shoulder,
                    r_arm_rot,
                    [-0.08, -0.10, -0.44],
                    [0.08, 0.06, 0.05],
                    armor,
                    steel,
                    dark,
                );

                // Left arm holding barrel or reloading magazine
                let l_shoulder = base + yaw_q * Vec3::new(-0.36, 1.24 * scale_y, 0.0);
                let l_reload_pitch = if reloading {
                    let swing = (rp.reload_frac * 2.0 * std::f32::consts::PI).sin();
                    -0.55 + swing * 0.42
                } else {
                    rp.pitch * 0.55
                };
                let l_arm_rot = yaw_q
                    * Quat::from_rotation_x(l_reload_pitch)
                    * Quat::from_rotation_y(-0.58 - reload_arch * 0.25);
                push_quat_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    l_shoulder,
                    l_arm_rot,
                    [-0.08, -0.10, -0.48],
                    [0.08, 0.06, 0.05],
                    armor,
                    steel,
                    dark,
                );
                if reloading && rp.reload_frac > 0.15 && rp.reload_frac < 0.85 {
                    let mag_tex = match weapon_kind {
                        WeaponKind::Railgun => TextureKind::PlasmaCore as u32,
                        WeaponKind::RocketLauncher => TextureKind::ButtonPadAmber as u32,
                        _ => brass,
                    };
                    push_quat_unit_uv_box(
                        &mut verts,
                        &mut idx,
                        l_shoulder,
                        l_arm_rot,
                        [-0.05, -0.16, -0.52],
                        [0.05, -0.02, -0.40],
                        mag_tex,
                        mag_tex,
                        dark,
                    );
                }
            }

            // High-detail 3D weapon in hands + reload tilt + muzzle flash (for both GLB & Classic)
            let (gun_offset, gun_scale) = if drew_glb {
                (
                    Vec3::new(
                        0.22 - reload_arch * 0.13,
                        1.13 * scale_y - reload_arch * 0.13,
                        -0.43 + reload_arch * 0.12,
                    ),
                    1.28,
                )
            } else {
                (
                    Vec3::new(
                        0.28 - reload_arch * 0.15,
                        1.14 * scale_y - reload_arch * 0.15,
                        -0.44 + reload_arch * 0.14,
                    ),
                    1.36,
                )
            };
            let gun_pivot = base + yaw_q * gun_offset;
            let reload_tilt = if reloading {
                Quat::from_rotation_x(-reload_arch * 0.52)
                    * Quat::from_rotation_z(reload_arch * 0.48)
                    * Quat::from_rotation_y(reload_arch * 0.28)
            } else {
                Quat::IDENTITY
            };
            let gun_rot = yaw_q * Quat::from_rotation_x(rp.pitch * 0.72) * reload_tilt;
            push_weapon_model_parts(
                &mut verts,
                &mut idx,
                weapon_kind,
                gun_pivot,
                gun_rot,
                gun_scale,
                mag_drop,
                rp.muzzle_flash,
                rp.quad,
            );
        }

        (verts, idx)
    }
}
