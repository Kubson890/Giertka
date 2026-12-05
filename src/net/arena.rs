use std::collections::{BTreeMap, HashMap, VecDeque};
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use glam::Vec3;

use super::config::{
    ensure_server_maps, hash_bytes_fnv1a, list_server_maps, sanitize_map_filename, MapSummaryInfo,
    MatchMode, ServerConfig,
};
use super::protocol::*;
use crate::game::{MoverPhase, MoverRuntime, WeaponKind};
use crate::level::textures::TextureKind;
use crate::level::{Block, Level, MoverKind, PickupKind};
use crate::physics::{overlaps_world, ray_aabb, raycast_solid_blocks, Player, PlayerInput};

pub const SERVER_TICK_HZ: f32 = 60.0;
const CLIENT_TIMEOUT_SECS: f32 = 15.0;

#[derive(Debug, Clone)]
pub struct ArenaPickupState {
    pub kind: PickupKind,
    pub position: Vec3,
    pub active: bool,
    pub respawn_timer: f32,
}

#[derive(Debug, Clone)]
pub struct ArenaProjectile {
    pub owner_id: u32,
    pub position: Vec3,
    pub velocity: Vec3,
    pub kind: u8, // 0=Nail, 1=Rocket
    pub damage: i32,
    pub quad: bool,
    pub ttl: f32,
}

#[derive(Debug, Clone)]
pub struct ServerPlayer {
    pub id: u32,
    pub addr: SocketAddr,
    pub name: String,
    pub color_idx: u8,
    pub player: Player,
    pub hp: i32,
    pub armor: i32,
    pub alive: bool,
    pub respawn_timer: f32,
    pub killed_by: String,
    pub weapon: WeaponKind,
    pub clips: [i32; 4],
    pub reserve: [i32; 4],
    pub fire_cooldown: f32,
    pub reload_timer: f32,
    pub reload_total: f32,
    pub reload_weapon: WeaponKind,
    pub unlocked_weapons: [bool; 4],
    pub muzzle_flash: f32,
    pub damage_flash: f32,
    pub hit_marker_timer: f32,
    pub hit_marker_crit: bool,
    pub dash_cooldown: f32,
    pub dash_timer: f32,
    pub quad_timer: f32,
    pub haste_timer: f32,
    pub keys: [bool; 3],
    pub jump_pad_cooldown: f32,
    pub teleport_cooldown: f32,
    pub lava_cooldown: f32,
    pub frags: i32,
    pub deaths: i32,
    pub ping_ms: u16,
    pub yaw: f32,
    pub pitch: f32,
    pub model_hash: u64,
    pub model_bytes: usize,
    pub model_name: String,
    pub last_input: ClientInputPacket,
    pub prev_use_held: bool,
    pub last_heard_secs: f32,
}

#[derive(Debug, Clone)]
pub struct CachedCustomModel {
    pub name: String,
    pub bundle: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct PendingModelUpload {
    pub owner_addr: Option<SocketAddr>,
    pub name: String,
    pub total_len: usize,
    pub chunks: BTreeMap<usize, Vec<u8>>,
    pub received_bytes: usize,
}

pub struct ArenaServer {
    pub data_dir: PathBuf,
    pub maps_dir: PathBuf,
    pub models_dir: PathBuf,
    pub config_path: PathBuf,
    pub config: ServerConfig,
    pub custom_models: HashMap<u64, CachedCustomModel>,
    pub pending_model_uploads: HashMap<u64, PendingModelUpload>,
    pub level: Level,
    pub map_bytes: Vec<u8>,
    pub map_hash: u64,
    pub level_blocks_static: Vec<Block>,
    pub spawn_points: Vec<(Vec3, f32)>,

    pub players: HashMap<u32, ServerPlayer>,
    pub addr_to_id: HashMap<SocketAddr, u32>,
    pub pickups: Vec<ArenaPickupState>,
    pub movers: Vec<MoverRuntime>,
    pub projectiles: Vec<ArenaProjectile>,
    pub recent_events: VecDeque<(f32, NetEvent)>,
    pub event_log: VecDeque<String>,

    pub match_state: MatchState,
    pub current_round: u32,
    pub time_remaining: f32,
    pub intermission_timer: f32,
    pub tick_counter: u32,
    pub server_time: f32,

    next_player_id: u32,
    next_event_id: u64,
    rng_state: u32,
}

impl ArenaServer {
    pub fn new(data_dir: impl AsRef<Path>, seed_dir: Option<&Path>) -> Result<Self, String> {
        let data_dir = data_dir.as_ref().to_path_buf();
        let maps_dir = data_dir.join("maps");
        let models_dir = data_dir.join("models");
        let config_path = data_dir.join("config.json");
        ensure_server_maps(&maps_dir, seed_dir);
        let _ = fs::create_dir_all(&models_dir);
        let mut config = ServerConfig::load_or_create(&config_path);
        config.sanitize();

        let (level, map_bytes) = Self::read_map_or_fallback(&maps_dir, &mut config)?;
        let _ = config.save(&config_path);
        let map_hash = hash_bytes_fnv1a(&map_bytes);
        let custom_models = load_cached_custom_models(&models_dir);

        let mut srv = Self {
            data_dir,
            maps_dir,
            models_dir,
            config_path,
            config,
            custom_models,
            pending_model_uploads: HashMap::new(),
            level,
            map_bytes,
            map_hash,
            level_blocks_static: Vec::new(),
            spawn_points: Vec::new(),
            players: HashMap::new(),
            addr_to_id: HashMap::new(),
            pickups: Vec::new(),
            movers: Vec::new(),
            projectiles: Vec::new(),
            recent_events: VecDeque::new(),
            event_log: VecDeque::with_capacity(64),
            match_state: MatchState::Playing,
            current_round: 1,
            time_remaining: 300.0,
            intermission_timer: 0.0,
            tick_counter: 0,
            server_time: 0.0,
            next_player_id: 1,
            next_event_id: 1,
            rng_state: 0x1337_BEEF,
        };
        srv.time_remaining = srv.config.time_limit_secs;
        srv.rebuild_world_from_level();
        srv.log_line(format!(
            "Serwer uruchomiony: mapa '{}' ({}), tryb {}",
            srv.config.active_map,
            srv.level.name,
            srv.config.mode.label()
        ));
        Ok(srv)
    }

    fn read_map_or_fallback(maps_dir: &Path, cfg: &mut ServerConfig) -> Result<(Level, Vec<u8>), String> {
        let wanted = maps_dir.join(sanitize_map_filename(&cfg.active_map));
        if let Ok(bytes) = fs::read(&wanted) {
            if let Ok(lvl) = serde_json::from_slice::<Level>(&bytes) {
                return Ok((lvl, bytes));
            }
        }
        // Fallback to first valid map in maps_dir
        let summaries = list_server_maps(maps_dir, cfg);
        for s in summaries {
            let p = maps_dir.join(&s.filename);
            if let Ok(bytes) = fs::read(&p) {
                if let Ok(lvl) = serde_json::from_slice::<Level>(&bytes) {
                    cfg.active_map = s.filename;
                    return Ok((lvl, bytes));
                }
            }
        }
        let lvl = Level::default_arena();
        let bytes = serde_json::to_vec(&lvl).map_err(|e| e.to_string())?;
        cfg.active_map = "arena.json".to_string();
        Ok((lvl, bytes))
    }

    fn log_line(&mut self, msg: impl Into<String>) {
        if self.event_log.len() >= 60 {
            self.event_log.pop_front();
        }
        self.event_log.push_back(msg.into());
    }

    fn push_event(&mut self, kind: NetEventKind) {
        let id = self.next_event_id;
        self.next_event_id += 1;
        self.recent_events
            .push_back((self.server_time + 0.45, NetEvent { id, kind }));
        while self.recent_events.len() > 64 {
            self.recent_events.pop_front();
        }
    }

    fn next_rand(&mut self) -> f32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        ((self.rng_state >> 16) as f32) / 65536.0 - 0.5
    }

    fn rebuild_world_from_level(&mut self) {
        self.level_blocks_static = self.level.blocks.clone();
        self.spawn_points = Self::collect_spawn_points(&self.level);
        self.movers = self
            .level
            .movers
            .iter()
            .cloned()
            .map(MoverRuntime::from_def)
            .collect();
        self.pickups = self
            .level
            .pickups
            .iter()
            .map(|pk| ArenaPickupState {
                kind: pk.kind,
                position: Vec3::from_array(pk.position),
                active: true,
                respawn_timer: 0.0,
            })
            .collect();
        self.projectiles.clear();
        self.match_state = MatchState::Playing;
        self.time_remaining = self.config.time_limit_secs;
        self.intermission_timer = 0.0;
    }

    fn collect_spawn_points(lvl: &Level) -> Vec<(Vec3, f32)> {
        let mut pts = Vec::new();
        let primary = Vec3::from_array(lvl.player_spawn);
        pts.push((primary, lvl.player_yaw));

        // Reuse open enemy spawn locations as distributed OpenArena deathmatch spawns!
        let test_extents = Vec3::new(0.45, 0.95, 0.45);
        for e in &lvl.enemies {
            let p = Vec3::from_array(e.position);
            if p.distance_squared(primary) < 4.0 {
                continue;
            }
            let center = p + Vec3::new(0.0, test_extents.y + 0.05, 0.0);
            if !overlaps_world(center, test_extents, &lvl.blocks) {
                let to_origin = Vec3::new(-p.x, 0.0, -p.z);
                let yaw = if to_origin.length_squared() > 0.1 {
                    to_origin.x.atan2(-to_origin.z)
                } else {
                    0.0
                };
                pts.push((p + Vec3::Y * 0.05, yaw));
            }
        }
        pts
    }

    fn best_spawn_point(&self, exclude_id: u32) -> (Vec3, f32) {
        if self.spawn_points.len() <= 1 {
            return self
                .spawn_points
                .first()
                .copied()
                .unwrap_or((Vec3::new(0.0, 1.0, 0.0), 0.0));
        }
        let mut best = self.spawn_points[0];
        let mut best_min_d2 = -1.0_f32;
        for &(pos, yaw) in &self.spawn_points {
            let mut min_d2 = f32::MAX;
            for p in self.players.values() {
                if p.id != exclude_id && p.alive {
                    min_d2 = min_d2.min(p.player.center.distance_squared(pos));
                }
            }
            if min_d2 > best_min_d2 {
                best_min_d2 = min_d2;
                best = (pos, yaw);
            }
        }
        best
    }

    fn spawn_player_entity(&mut self, pid: u32) {
        let (spawn_pos, spawn_yaw) = self.best_spawn_point(pid);
        let gravity_scale = self.config.gravity_scale;
        let instagib = self.config.mode == MatchMode::Instagib;
        if let Some(sp) = self.players.get_mut(&pid) {
            sp.player = Player::from_spawn(spawn_pos);
            sp.player.config.gravity = 21.0 * gravity_scale;
            sp.yaw = spawn_yaw;
            sp.hp = 100;
            sp.armor = if instagib { 0 } else { 50 };
            sp.alive = true;
            sp.respawn_timer = 0.0;
            sp.killed_by.clear();
            sp.weapon = if instagib {
                WeaponKind::Railgun
            } else {
                WeaponKind::Shotgun
            };
            sp.unlocked_weapons = if instagib {
                [false, false, false, true]
            } else {
                [true, false, false, false]
            };
            sp.clips = [
                WeaponKind::Shotgun.clip_size(),
                WeaponKind::Nailgun.clip_size(),
                WeaponKind::RocketLauncher.clip_size(),
                WeaponKind::Railgun.clip_size(),
            ];
            sp.reserve = [24, 0, 0, 0];
            sp.fire_cooldown = 0.0;
            sp.reload_timer = 0.0;
            sp.reload_total = 0.0;
            sp.muzzle_flash = 0.0;
            sp.damage_flash = 0.0;
            sp.dash_cooldown = 0.0;
            sp.dash_timer = 0.0;
            sp.quad_timer = 0.0;
            sp.haste_timer = 0.0;
            sp.keys = [false; 3];
        }
    }

    pub fn list_maps(&self) -> Vec<MapSummaryInfo> {
        list_server_maps(&self.maps_dir, &self.config)
    }

    pub fn save_uploaded_map(&mut self, raw_filename: &str, bytes: &[u8]) -> Result<MapSummaryInfo, String> {
        let lvl: Level = serde_json::from_slice(bytes)
            .map_err(|e| format!("Nieprawidłowy plik mapy JSON: {e}"))?;
        let fname = sanitize_map_filename(raw_filename);
        let dest = self.maps_dir.join(&fname);
        fs::write(&dest, bytes).map_err(|e| format!("Błąd zapisu mapy: {e}"))?;
        if !self.config.map_rotation.iter().any(|m| m == &fname) {
            self.config.map_rotation.push(fname.clone());
            let _ = self.config.save(&self.config_path);
        }
        self.log_line(format!("Wgrano nową mapę: {} ({})", fname, lvl.name));
        Ok(MapSummaryInfo {
            filename: fname.clone(),
            level_name: lvl.name,
            blocks: lvl.blocks.len(),
            enemies: lvl.enemies.len(),
            size_bytes: bytes.len(),
            in_rotation: true,
            active: fname == self.config.active_map,
        })
    }

    pub fn delete_map(&mut self, raw_filename: &str) -> Result<(), String> {
        let fname = sanitize_map_filename(raw_filename);
        if fname == self.config.active_map {
            return Err("Nie można usunąć aktualnie uruchomionej mapy.".to_string());
        }
        let path = self.maps_dir.join(&fname);
        if path.exists() {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
        self.config.map_rotation.retain(|m| m != &fname);
        let _ = self.config.save(&self.config_path);
        self.log_line(format!("Usunięto mapę: {fname}"));
        Ok(())
    }

    pub fn switch_map(&mut self, raw_filename: &str) -> Result<(), String> {
        let fname = sanitize_map_filename(raw_filename);
        let path = self.maps_dir.join(&fname);
        let bytes = fs::read(&path).map_err(|_| format!("Brak mapy '{fname}' na serwerze"))?;
        let lvl: Level = serde_json::from_slice(&bytes)
            .map_err(|e| format!("Uszkodzony JSON mapy '{fname}': {e}"))?;

        self.config.active_map = fname.clone();
        let _ = self.config.save(&self.config_path);

        self.level = lvl;
        self.map_bytes = bytes;
        self.map_hash = hash_bytes_fnv1a(&self.map_bytes);
        self.current_round = 1;
        self.rebuild_world_from_level();

        let ids: Vec<u32> = self.players.keys().copied().collect();
        for pid in ids {
            if let Some(p) = self.players.get_mut(&pid) {
                p.frags = 0;
                p.deaths = 0;
            }
            self.spawn_player_entity(pid);
        }

        let map_name = self.level.name.clone();
        let total_len = self.map_bytes.len();
        self.push_event(NetEventKind::MapChanged {
            map_hash: self.map_hash,
            map_file: fname.clone(),
            map_name: map_name.clone(),
            total_map_bytes: total_len,
        });
        self.push_event(NetEventKind::Announcement {
            text: format!("Zmiana mapy: {map_name}"),
        });
        self.log_line(format!("Zmieniono mapę na: {fname} ({map_name})"));
        Ok(())
    }

    pub fn apply_config(&mut self, mut next: ServerConfig) -> Result<(), String> {
        let map_changed = sanitize_map_filename(&next.active_map) != self.config.active_map;
        next.sanitize();
        next.save(&self.config_path)?;
        self.config = next;
        for sp in self.players.values_mut() {
            sp.player.config.gravity = 21.0 * self.config.gravity_scale;
        }
        if map_changed {
            let target = self.config.active_map.clone();
            let _ = self.switch_map(&target);
        }
        self.log_line(format!(
            "Zapisano konfigurację serwera (tryb: {}, frag limit: {})",
            self.config.mode.label(),
            self.config.frag_limit
        ));
        Ok(())
    }

    pub fn restart_match(&mut self) {
        let cur = self.config.active_map.clone();
        let _ = self.switch_map(&cur);
    }

    pub fn advance_round_same_map(&mut self) {
        self.current_round += 1;
        self.rebuild_world_from_level();
        let ids: Vec<u32> = self.players.keys().copied().collect();
        for pid in ids {
            if let Some(p) = self.players.get_mut(&pid) {
                p.frags = 0;
                p.deaths = 0;
            }
            self.spawn_player_entity(pid);
        }
        let msg = format!(
            "Runda {}/{} na mapie: {}",
            self.current_round, self.config.rounds_per_map, self.level.name
        );
        self.push_event(NetEventKind::Announcement { text: msg.clone() });
        self.log_line(msg);
    }

    pub fn next_map(&mut self) {
        let rot = if self.config.map_rotation.is_empty() {
            self.list_maps()
                .into_iter()
                .map(|m| m.filename)
                .collect::<Vec<_>>()
        } else {
            self.config.map_rotation.clone()
        };
        if rot.is_empty() {
            self.restart_match();
            return;
        }
        let cur_idx = rot
            .iter()
            .position(|m| m == &self.config.active_map)
            .unwrap_or(0);
        let next = rot[(cur_idx + 1) % rot.len()].clone();
        let _ = self.switch_map(&next);
    }

    pub fn kick_player(&mut self, player_id: u32) -> Option<(SocketAddr, ServerMsg)> {
        let sp = self.players.remove(&player_id)?;
        self.addr_to_id.remove(&sp.addr);
        self.log_line(format!("Wyrzucono gracza: {} (#{player_id})", sp.name));
        self.push_event(NetEventKind::Announcement {
            text: format!("{} został wyrzucony przez admina", sp.name),
        });
        Some((
            sp.addr,
            ServerMsg::Kicked {
                reason: "Wyrzucony przez administratora serwera".to_string(),
            },
        ))
    }

    pub fn server_info(&self) -> ServerInfo {
        ServerInfo {
            protocol: PROTOCOL_VERSION,
            server_name: self.config.server_name.clone(),
            motd: self.config.motd.clone(),
            map_file: self.config.active_map.clone(),
            map_name: self.level.name.clone(),
            mode: self.config.mode,
            players: self.players.len(),
            max_players: self.config.max_players,
            frag_limit: self.config.frag_limit,
            time_remaining: self.time_remaining,
            allow_custom_models: self.config.allow_custom_models,
        }
    }

    pub fn handle_packet(&mut self, addr: SocketAddr, msg: ClientMsg) -> Vec<(SocketAddr, ServerMsg)> {
        let mut out = Vec::new();
        match msg {
            ClientMsg::Ping { nonce } => {
                out.push((
                    addr,
                    ServerMsg::Pong {
                        nonce,
                        info: self.server_info(),
                    },
                ));
            }
            ClientMsg::Join {
                protocol,
                name,
                color_idx,
                model_hash,
                model_name,
                model_bytes,
            } => {
                if protocol != PROTOCOL_VERSION && protocol != 2 {
                    out.push((
                        addr,
                        ServerMsg::JoinRejected {
                            reason: format!(
                                "Niezgodna wersja protokołu (klient {protocol}, serwer {PROTOCOL_VERSION})"
                            ),
                        },
                    ));
                    return out;
                }
                let max_bundle = MAX_CUSTOM_MODEL_BYTES + MAX_MODEL_RIG_BYTES + 12;
                let accepts_model = self.config.allow_custom_models
                    && model_hash != 0
                    && model_bytes <= max_bundle;
                let clean_model_name = sanitize_model_name(&model_name);

                if let Some(&existing_id) = self.addr_to_id.get(&addr) {
                    if let Some(sp) = self.players.get_mut(&existing_id) {
                        sp.last_heard_secs = self.server_time;
                        if accepts_model {
                            if let Some(cached) = self.custom_models.get(&model_hash) {
                                sp.model_hash = model_hash;
                                sp.model_bytes = cached.bundle.len();
                                sp.model_name = cached.name.clone();
                            } else {
                                sp.model_hash = 0;
                                sp.model_bytes = 0;
                                out.push((addr, ServerMsg::RequestModelUpload { model_hash }));
                            }
                        } else {
                            sp.model_hash = 0;
                            sp.model_bytes = 0;
                        }
                        out.push((addr, self.make_welcome(existing_id)));
                        return out;
                    }
                }
                if self.players.len() >= self.config.max_players {
                    out.push((
                        addr,
                        ServerMsg::JoinRejected {
                            reason: format!(
                                "Serwer pełny ({}/{})",
                                self.players.len(),
                                self.config.max_players
                            ),
                        },
                    ));
                    return out;
                }

                let pid = self.next_player_id;
                self.next_player_id += 1;
                let clean_name: String = name
                    .trim()
                    .chars()
                    .filter(|c| !c.is_control())
                    .take(20)
                    .collect();
                let final_name = if clean_name.is_empty() {
                    format!("Gladiator#{pid}")
                } else {
                    clean_name
                };

                let mut need_upload = false;
                let (assigned_hash, assigned_bytes, assigned_name) = if accepts_model {
                    if let Some(cached) = self.custom_models.get(&model_hash) {
                        (model_hash, cached.bundle.len(), cached.name.clone())
                    } else {
                        need_upload = true;
                        (0, 0, clean_model_name)
                    }
                } else {
                    (0, 0, String::new())
                };

                let dummy_input = ClientInputPacket {
                    seq: 0,
                    forward: 0.0,
                    right: 0.0,
                    jump_held: false,
                    crouch_held: false,
                    yaw: 0.0,
                    pitch: 0.0,
                    weapon: 0,
                    firing: false,
                    reload: false,
                    dash: false,
                    use_pressed: false,
                };
                let sp = ServerPlayer {
                    id: pid,
                    addr,
                    name: final_name.clone(),
                    color_idx: color_idx.min((PLAYER_COLORS.len() - 1) as u8),
                    player: Player::from_spawn(Vec3::ZERO),
                    hp: 100,
                    armor: 50,
                    alive: true,
                    respawn_timer: 0.0,
                    killed_by: String::new(),
                    weapon: WeaponKind::Shotgun,
                    clips: [6, 30, 4, 5],
                    reserve: [30, 120, 16, 15],
                    fire_cooldown: 0.0,
                    reload_timer: 0.0,
                    reload_total: 0.0,
                    reload_weapon: WeaponKind::Shotgun,
                    unlocked_weapons: [true, false, false, false],
                    muzzle_flash: 0.0,
                    damage_flash: 0.0,
                    hit_marker_timer: 0.0,
                    hit_marker_crit: false,
                    dash_cooldown: 0.0,
                    dash_timer: 0.0,
                    quad_timer: 0.0,
                    haste_timer: 0.0,
                    keys: [false; 3],
                    jump_pad_cooldown: 0.0,
                    teleport_cooldown: 0.0,
                    lava_cooldown: 0.0,
                    frags: 0,
                    deaths: 0,
                    ping_ms: 0,
                    yaw: 0.0,
                    pitch: 0.0,
                    model_hash: assigned_hash,
                    model_bytes: assigned_bytes,
                    model_name: assigned_name,
                    last_input: dummy_input,
                    prev_use_held: false,
                    last_heard_secs: self.server_time,
                };
                self.players.insert(pid, sp);
                self.addr_to_id.insert(addr, pid);
                self.spawn_player_entity(pid);

                self.log_line(format!("Dołączył gracz: {final_name} ({addr})"));
                self.push_event(NetEventKind::Announcement {
                    text: format!("{final_name} dołączył do areny!"),
                });
                out.push((addr, self.make_welcome(pid)));
                if need_upload {
                    out.push((addr, ServerMsg::RequestModelUpload { model_hash }));
                }
            }
            ClientMsg::RequestMapChunk { map_hash, offset } => {
                if map_hash == self.map_hash && offset < self.map_bytes.len() {
                    let end = (offset + MAP_CHUNK_SIZE).min(self.map_bytes.len());
                    out.push((
                        addr,
                        ServerMsg::MapChunk {
                            map_hash: self.map_hash,
                            offset,
                            total_len: self.map_bytes.len(),
                            data: self.map_bytes[offset..end].to_vec(),
                        },
                    ));
                }
            }
            ClientMsg::ModelUploadChunk {
                model_hash,
                model_name,
                offset,
                total_len,
                data,
            } => {
                let max_bundle = MAX_CUSTOM_MODEL_BYTES + MAX_MODEL_RIG_BYTES + 12;
                if !self.config.allow_custom_models
                    || model_hash == 0
                    || total_len < 32
                    || total_len > max_bundle
                    || offset >= total_len
                    || data.is_empty()
                    || data.len() > MODEL_CHUNK_SIZE
                {
                    return out;
                }
                let complete_bundle = {
                    let entry = self
                        .pending_model_uploads
                        .entry(model_hash)
                        .or_insert_with(|| PendingModelUpload {
                            owner_addr: Some(addr),
                            name: sanitize_model_name(&model_name),
                            total_len,
                            ..Default::default()
                        });
                    if entry.total_len != total_len {
                        *entry = PendingModelUpload {
                            owner_addr: Some(addr),
                            name: sanitize_model_name(&model_name),
                            total_len,
                            ..Default::default()
                        };
                    }
                    if let std::collections::btree_map::Entry::Vacant(v) = entry.chunks.entry(offset)
                    {
                        entry.received_bytes += data.len();
                        v.insert(data);
                    }
                    if entry.received_bytes >= entry.total_len {
                        let mut assembled = Vec::with_capacity(entry.total_len);
                        for chunk in entry.chunks.values() {
                            assembled.extend_from_slice(chunk);
                        }
                        if assembled.len() == entry.total_len {
                            Some((entry.name.clone(), assembled))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some((cname, bundle)) = complete_bundle {
                    self.pending_model_uploads.remove(&model_hash);
                    if hash_bytes_fnv1a(&bundle) == model_hash && decode_model_bundle(&bundle).is_ok()
                    {
                        let len = bundle.len();
                        let _ = save_cached_custom_model(&self.models_dir, model_hash, &cname, &bundle);
                        self.custom_models.insert(
                            model_hash,
                            CachedCustomModel {
                                name: cname.clone(),
                                bundle,
                            },
                        );
                        if let Some(&pid) = self.addr_to_id.get(&addr) {
                            if let Some(sp) = self.players.get_mut(&pid) {
                                sp.model_hash = model_hash;
                                sp.model_bytes = len;
                                sp.model_name = cname.clone();
                            }
                        }
                        self.log_line(format!(
                            "Zapisano model gracza '{cname}' ({:.1} KB, hash {:08x})",
                            len as f32 / 1024.0,
                            model_hash
                        ));
                    }
                }
            }
            ClientMsg::RequestModelChunk { model_hash, offset } => {
                if self.config.allow_custom_models {
                    if let Some(cached) = self.custom_models.get(&model_hash) {
                        if offset < cached.bundle.len() {
                            let end = (offset + MODEL_CHUNK_SIZE).min(cached.bundle.len());
                            out.push((
                                addr,
                                ServerMsg::ModelChunk {
                                    model_hash,
                                    model_name: cached.name.clone(),
                                    offset,
                                    total_len: cached.bundle.len(),
                                    data: cached.bundle[offset..end].to_vec(),
                                },
                            ));
                        }
                    }
                }
            }
            ClientMsg::UpdatePing(ms) => {
                if let Some(&pid) = self.addr_to_id.get(&addr) {
                    if let Some(sp) = self.players.get_mut(&pid) {
                        sp.ping_ms = ms.min(999);
                        sp.last_heard_secs = self.server_time;
                    }
                }
            }
            ClientMsg::Input(inp) => {
                if let Some(&pid) = self.addr_to_id.get(&addr) {
                    if let Some(sp) = self.players.get_mut(&pid) {
                        sp.last_heard_secs = self.server_time;
                        if inp.seq >= sp.last_input.seq || sp.last_input.seq - inp.seq > 10_000 {
                            sp.last_input = inp;
                        }
                    }
                }
            }
            ClientMsg::Disconnect => {
                if let Some(pid) = self.addr_to_id.remove(&addr) {
                    if let Some(sp) = self.players.remove(&pid) {
                        self.log_line(format!("Rozłączył się gracz: {}", sp.name));
                        self.push_event(NetEventKind::Announcement {
                            text: format!("{} opuścił arenę", sp.name),
                        });
                    }
                }
            }
        }
        out
    }

    fn make_welcome(&self, player_id: u32) -> ServerMsg {
        ServerMsg::Welcome {
            player_id,
            map_hash: self.map_hash,
            map_file: self.config.active_map.clone(),
            map_name: self.level.name.clone(),
            total_map_bytes: self.map_bytes.len(),
            match_info: PublicMatchInfo {
                server_name: self.config.server_name.clone(),
                motd: self.config.motd.clone(),
                mode: self.config.mode,
                frag_limit: self.config.frag_limit,
                time_limit_secs: self.config.time_limit_secs,
                gravity_scale: self.config.gravity_scale,
                allow_custom_models: self.config.allow_custom_models,
                rounds_per_map: self.config.rounds_per_map,
                max_players: self.config.max_players,
            },
        }
    }

    pub fn tick(&mut self, dt: f32) -> Vec<(SocketAddr, ServerMsg)> {
        self.tick_counter = self.tick_counter.wrapping_add(1);
        self.server_time += dt;

        // Purge expired reliable events
        while let Some((exp, _)) = self.recent_events.front() {
            if *exp <= self.server_time {
                self.recent_events.pop_front();
            } else {
                break;
            }
        }

        // Disconnect timed-out players
        let timed_out: Vec<(u32, SocketAddr, String)> = self
            .players
            .values()
            .filter(|p| self.server_time - p.last_heard_secs > CLIENT_TIMEOUT_SECS)
            .map(|p| (p.id, p.addr, p.name.clone()))
            .collect();
        for (pid, addr, name) in timed_out {
            self.players.remove(&pid);
            self.addr_to_id.remove(&addr);
            self.log_line(format!("Timeout gracza: {name}"));
            self.push_event(NetEventKind::Announcement {
                text: format!("{name} stracił połączenie"),
            });
        }

        if self.match_state == MatchState::Intermission {
            self.intermission_timer -= dt;
            if self.intermission_timer <= 0.0 {
                if self.current_round < self.config.rounds_per_map {
                    self.advance_round_same_map();
                } else {
                    self.next_map();
                }
            }
            return self.build_all_snapshots();
        }

        if !self.players.is_empty() {
            self.time_remaining = (self.time_remaining - dt).max(0.0);
        }

        // 1. Update Movers
        for m in &mut self.movers {
            match m.def.kind {
                MoverKind::LoopPlatform => {
                    let speed_norm = m.def.speed / Vec3::from_array(m.def.open_offset).length().max(0.01);
                    match m.phase {
                        MoverPhase::Closed => {
                            m.phase = MoverPhase::Opening;
                        }
                        MoverPhase::Opening => {
                            m.progress = (m.progress + speed_norm * dt).min(1.0);
                            if m.progress >= 1.0 {
                                m.phase = MoverPhase::OpenWait;
                                m.wait_timer = m.def.wait_time.max(0.05);
                            }
                        }
                        MoverPhase::OpenWait => {
                            m.wait_timer -= dt;
                            if m.wait_timer <= 0.0 {
                                m.phase = MoverPhase::Closing;
                            }
                        }
                        MoverPhase::Closing => {
                            m.progress = (m.progress - speed_norm * dt).max(0.0);
                            if m.progress <= 0.0 {
                                m.phase = MoverPhase::Opening;
                            }
                        }
                    }
                }
                MoverKind::SpinningTrap => {
                    m.angle = (m.angle + m.def.speed * dt) % std::f32::consts::TAU;
                }
                _ => {
                    let speed_norm = m.def.speed / Vec3::from_array(m.def.open_offset).length().max(0.01);
                    match m.phase {
                        MoverPhase::Closed => {
                            if m.def.auto_open {
                                let (bmin, bmax) = m.current_bounds();
                                let any_near = self.players.values().any(|p| {
                                    p.alive
                                        && p.player.center.x >= bmin[0] - 2.6
                                        && p.player.center.x <= bmax[0] + 2.6
                                        && p.player.center.z >= bmin[2] - 2.6
                                        && p.player.center.z <= bmax[2] + 2.6
                                        && p.player.center.y >= bmin[1] - 1.0
                                        && p.player.center.y <= bmax[1] + 2.5
                                });
                                if any_near {
                                    m.phase = MoverPhase::Opening;
                                }
                            }
                        }
                        MoverPhase::Opening => {
                            m.progress = (m.progress + speed_norm * dt).min(1.0);
                            if m.progress >= 1.0 {
                                m.phase = MoverPhase::OpenWait;
                                m.wait_timer = m.def.wait_time;
                            }
                        }
                        MoverPhase::OpenWait => {
                            if m.def.kind != MoverKind::SecretWall {
                                m.wait_timer -= dt;
                                if m.wait_timer <= 0.0 {
                                    m.phase = MoverPhase::Closing;
                                }
                            }
                        }
                        MoverPhase::Closing => {
                            m.progress = (m.progress - speed_norm * dt).max(0.0);
                            if m.progress <= 0.0 {
                                m.phase = MoverPhase::Closed;
                            }
                        }
                    }
                }
            }
        }

        // Build full solid world slice (level blocks + mover blocks)
        let mut all_solid = self.level_blocks_static.clone();
        for m in &self.movers {
            all_solid.push(m.as_block());
        }

        // 2. Respawn pickups
        for pk in &mut self.pickups {
            if !pk.active {
                pk.respawn_timer -= dt;
                if pk.respawn_timer <= 0.0 {
                    pk.active = true;
                }
            }
        }

        // 3. Step all players (movement, weapons, triggers, hazards)
        let player_ids: Vec<u32> = self.players.keys().copied().collect();
        let mut pending_shots: Vec<(u32, WeaponKind, Vec3, f32, f32)> = Vec::new();
        let mut pending_self_damage: Vec<(u32, i32, &'static str)> = Vec::new();
        let mut pending_move_events: Vec<NetEventKind> = Vec::new();

        for &pid in &player_ids {
            let Some(sp) = self.players.get_mut(&pid) else {
                continue;
            };
            sp.fire_cooldown = (sp.fire_cooldown - dt).max(0.0);
            sp.muzzle_flash = (sp.muzzle_flash - dt * 10.0).max(0.0);
            sp.damage_flash = (sp.damage_flash - dt * 2.2).max(0.0);
            sp.hit_marker_timer = (sp.hit_marker_timer - dt).max(0.0);
            sp.dash_cooldown = (sp.dash_cooldown - dt).max(0.0);
            sp.dash_timer = (sp.dash_timer - dt).max(0.0);
            sp.quad_timer = (sp.quad_timer - dt).max(0.0);
            sp.haste_timer = (sp.haste_timer - dt).max(0.0);
            sp.jump_pad_cooldown = (sp.jump_pad_cooldown - dt).max(0.0);
            sp.teleport_cooldown = (sp.teleport_cooldown - dt).max(0.0);
            sp.lava_cooldown = (sp.lava_cooldown - dt).max(0.0);

            if !sp.alive {
                sp.respawn_timer -= dt;
                if sp.respawn_timer <= 0.0 {
                    self.spawn_player_entity(pid);
                }
                continue;
            }

            let inp = sp.last_input.clone();
            sp.yaw = inp.yaw;
            sp.pitch = inp.pitch.clamp(-1.54, 1.54);

            // Weapon select (only allow unlocked weapons; Instagib forces Railgun)
            let wanted_weapon = match inp.weapon {
                1 => WeaponKind::Nailgun,
                2 => WeaponKind::RocketLauncher,
                3 => WeaponKind::Railgun,
                _ => WeaponKind::Shotgun,
            };
            let instagib = self.config.mode == MatchMode::Instagib;
            let effective_weapon = if instagib {
                WeaponKind::Railgun
            } else if sp.unlocked_weapons[weapon_index(wanted_weapon)] {
                wanted_weapon
            } else {
                sp.weapon
            };
            if effective_weapon != sp.weapon {
                sp.weapon = effective_weapon;
                sp.reload_timer = 0.0;
            }

            // Haste speed boost
            let haste_mul = if sp.haste_timer > 0.0 { 1.38 } else { 1.0 };
            sp.player.config.max_speed = 8.5 * haste_mul;
            sp.player.config.crouch_speed = 4.5 * haste_mul;
            sp.player.config.ground_accel = 10.0 * haste_mul;
            sp.player.config.gravity = 21.0 * self.config.gravity_scale;

            // Dash
            if inp.dash && sp.dash_cooldown <= 0.0 {
                let fwd = Vec3::new(sp.yaw.sin(), 0.0, -sp.yaw.cos());
                let right_v = Vec3::new(sp.yaw.cos(), 0.0, sp.yaw.sin());
                let dir = (fwd * inp.forward + right_v * inp.right).normalize_or(fwd);
                sp.player.velocity.x = dir.x * 17.5;
                sp.player.velocity.z = dir.z * 17.5;
                if !sp.player.grounded && sp.player.velocity.y < 1.8 {
                    sp.player.velocity.y = 1.8;
                }
                sp.dash_cooldown = 1.5;
                sp.dash_timer = 0.22;
            }

            // Physics step
            sp.player.step(
                PlayerInput {
                    forward: inp.forward,
                    right: inp.right,
                    jump_held: inp.jump_held,
                    crouch_held: inp.crouch_held,
                    yaw: sp.yaw,
                },
                dt,
                &all_solid,
            );

            // Reload tick
            let wi = weapon_index(sp.weapon);
            if sp.reload_timer > 0.0 {
                sp.reload_timer -= dt;
                if sp.reload_timer <= 0.0 {
                    sp.reload_timer = 0.0;
                    let rw = sp.reload_weapon;
                    let rwi = weapon_index(rw);
                    let need = rw.clip_size() - sp.clips[rwi];
                    let take = need.min(sp.reserve[rwi]);
                    sp.clips[rwi] += take;
                    sp.reserve[rwi] -= take;
                }
            } else if inp.reload && !instagib && sp.clips[wi] < sp.weapon.clip_size() && sp.reserve[wi] > 0 {
                sp.reload_weapon = sp.weapon;
                sp.reload_total = sp.weapon.reload_time();
                sp.reload_timer = sp.reload_total;
            }

            // Use key [E] for SecretWall
            let use_edge = inp.use_pressed && !sp.prev_use_held;
            sp.prev_use_held = inp.use_pressed;
            if use_edge {
                let eye = sp.player.eye_position();
                for m in &mut self.movers {
                    if m.def.kind == MoverKind::SecretWall && m.phase == MoverPhase::Closed {
                        let c = (Vec3::from_array(m.def.min) + Vec3::from_array(m.def.max)) * 0.5;
                        if c.distance(eye) < 3.6 {
                            m.phase = MoverPhase::Opening;
                        }
                    }
                }
            }

            // Jump pads
            let p_feet = sp.player.feet_position();
            if sp.jump_pad_cooldown <= 0.0 {
                for jp in &self.level.jump_pads {
                    let jpos = Vec3::from_array(jp.position);
                    let horiz_d2 =
                        (p_feet.x - jpos.x).powi(2) + (p_feet.z - jpos.z).powi(2);
                    if horiz_d2 <= (jp.radius + 0.4).powi(2)
                        && (p_feet.y - jpos.y).abs() <= 1.25
                    {
                        sp.player.velocity = Vec3::from_array(jp.velocity);
                        sp.player.grounded = false;
                        sp.jump_pad_cooldown = 0.35;
                        pending_move_events.push(NetEventKind::JumpPad { player_id: pid });
                        break;
                    }
                }
            }

            // Teleporters
            if sp.teleport_cooldown <= 0.0 {
                for tp in &self.level.teleporters {
                    let spos = Vec3::from_array(tp.source);
                    let horiz_d2 =
                        (p_feet.x - spos.x).powi(2) + (p_feet.z - spos.z).powi(2);
                    if horiz_d2 <= (tp.radius + 0.4).powi(2)
                        && (p_feet.y - spos.y).abs() <= 1.6
                    {
                        let target = Vec3::from_array(tp.target);
                        sp.player.center =
                            target + Vec3::Y * (sp.player.config.half_extents.y + 0.05);
                        sp.player.velocity = Vec3::ZERO;
                        sp.yaw = tp.target_yaw;
                        sp.teleport_cooldown = 0.5;
                        pending_move_events.push(NetEventKind::Teleport { player_id: pid });
                        break;
                    }
                }
            }

            // Pickups
            for pk in &mut self.pickups {
                if !pk.active {
                    continue;
                }
                if sp.player.center.distance(pk.position + Vec3::Y * 0.4) < 1.35 {
                    let consumed = match pk.kind {
                        PickupKind::Health if sp.hp < 150 => {
                            sp.hp = (sp.hp + 35).min(150);
                            true
                        }
                        PickupKind::Armor if sp.armor < 150 => {
                            sp.armor = (sp.armor + 40).min(150);
                            true
                        }
                        PickupKind::Ammo => {
                            sp.reserve[0] += 12;
                            sp.reserve[1] += 45;
                            sp.reserve[2] += 6;
                            sp.reserve[3] += 5;
                            true
                        }
                        PickupKind::WeaponShotgun => {
                            let first = !sp.unlocked_weapons[0];
                            sp.unlocked_weapons[0] = true;
                            sp.reserve[0] += 10;
                            if first {
                                sp.clips[0] = WeaponKind::Shotgun.clip_size();
                            }
                            true
                        }
                        PickupKind::WeaponNailgun => {
                            let first = !sp.unlocked_weapons[1];
                            sp.unlocked_weapons[1] = true;
                            sp.reserve[1] += 45;
                            if first {
                                sp.clips[1] = WeaponKind::Nailgun.clip_size();
                            }
                            true
                        }
                        PickupKind::WeaponRocketLauncher => {
                            let first = !sp.unlocked_weapons[2];
                            sp.unlocked_weapons[2] = true;
                            sp.reserve[2] += 6;
                            if first {
                                sp.clips[2] = WeaponKind::RocketLauncher.clip_size();
                            }
                            true
                        }
                        PickupKind::WeaponRailgun => {
                            let first = !sp.unlocked_weapons[3];
                            sp.unlocked_weapons[3] = true;
                            sp.reserve[3] += 6;
                            if first {
                                sp.clips[3] = WeaponKind::Railgun.clip_size();
                            }
                            true
                        }
                        PickupKind::QuadDamage => {
                            sp.quad_timer = 15.0;
                            true
                        }
                        PickupKind::Haste => {
                            sp.haste_timer = 15.0;
                            true
                        }
                        _ => false,
                    };
                    if consumed {
                        pk.active = false;
                        pk.respawn_timer = match pk.kind {
                            PickupKind::QuadDamage | PickupKind::Haste => {
                                (self.config.pickup_respawn_secs * 1.6).max(20.0)
                            }
                            _ => self.config.pickup_respawn_secs,
                        };
                    }
                }
            }

            // Hazard lava / green toxic slime / void check
            if sp.player.center.y < -15.0 {
                pending_self_damage.push((pid, 999, "Otchłań"));
            } else if sp.lava_cooldown <= 0.0 {
                let hx = sp.player.config.half_extents.x;
                let hz = sp.player.config.half_extents.z;
                let on_lava = all_solid.iter().any(|b| {
                    b.tex_top == TextureKind::Lava as u32
                        && p_feet.x + hx > b.min[0]
                        && p_feet.x - hx < b.max[0]
                        && p_feet.z + hz > b.min[2]
                        && p_feet.z - hz < b.max[2]
                        && p_feet.y >= b.min[1]
                        && p_feet.y <= b.max[1] + 0.16
                });
                if sp.player.in_toxic || on_lava {
                    sp.lava_cooldown = 0.45;
                    if sp.player.in_toxic && !on_lava {
                        pending_self_damage.push((pid, 12, "Toksyny"));
                    } else {
                        pending_self_damage.push((pid, 14, "Lawa"));
                    }
                }
            }

            // Weapon Firing check
            if inp.firing && sp.fire_cooldown <= 0.0 && sp.reload_timer <= 0.0 {
                let rate_mul = if sp.haste_timer > 0.0 { 0.65 } else { 1.0 };
                let has_ammo = if instagib {
                    true
                } else if sp.clips[wi] > 0 {
                    sp.clips[wi] -= 1;
                    true
                } else {
                    if sp.reserve[wi] > 0 {
                        sp.reload_weapon = sp.weapon;
                        sp.reload_total = sp.weapon.reload_time();
                        sp.reload_timer = sp.reload_total;
                    }
                    false
                };

                if has_ammo {
                    let base_cd = match sp.weapon {
                        WeaponKind::Shotgun => 0.58,
                        WeaponKind::Nailgun => 0.11,
                        WeaponKind::RocketLauncher => 0.68,
                        WeaponKind::Railgun => {
                            if instagib {
                                0.72
                            } else {
                                1.15
                            }
                        }
                    };
                    sp.fire_cooldown = base_cd * rate_mul;
                    sp.muzzle_flash = 1.0;
                    pending_shots.push((pid, sp.weapon, sp.player.eye_position(), sp.yaw, sp.pitch));
                }
            }
        }

        for ev in pending_move_events {
            self.push_event(ev);
        }

        // Apply hazard self-damages
        for (pid, dmg, cause) in pending_self_damage {
            self.apply_damage_to_player(pid, None, dmg, Vec3::ZERO, cause);
        }

        // Process pending shots (hitscan & projectiles)
        for (shooter_id, weapon, eye, yaw, pitch) in pending_shots {
            let quad = self
                .players
                .get(&shooter_id)
                .is_some_and(|p| p.quad_timer > 0.0);
            let mult = if quad { 4 } else { 1 };
            let fwd = look_dir(yaw, pitch);
            let right_v = Vec3::new(yaw.cos(), 0.0, yaw.sin());
            let up_v = right_v.cross(fwd).normalize_or(Vec3::Y);
            let muzzle = eye + fwd * 0.45 - Vec3::Y * 0.12 + right_v * 0.14;

            match weapon {
                WeaponKind::Shotgun => {
                    let mut last_end = eye + fwd * 40.0;
                    for _pellet in 0..8 {
                        let sx = self.next_rand() * 0.075;
                        let sy = self.next_rand() * 0.055;
                        let dir = (fwd + right_v * sx + up_v * sy).normalize_or(fwd);
                        let (wall_t, wall_pt) = match raycast_solid_blocks(eye, dir, 90.0, &all_solid) {
                            Some(hit) => (hit.distance, hit.point),
                            None => (90.0, eye + dir * 90.0),
                        };
                        if let Some((target_id, hit_t, _)) =
                            self.raycast_opponent(shooter_id, eye, dir, wall_t)
                        {
                            last_end = eye + dir * hit_t;
                            self.apply_damage_to_player(
                                target_id,
                                Some(shooter_id),
                                11 * mult,
                                dir * 2.2,
                                "Shotgun",
                            );
                        } else {
                            last_end = wall_pt;
                        }
                    }
                    self.push_event(NetEventKind::Shot {
                        shooter_id,
                        weapon: 0,
                        origin: muzzle.to_array(),
                        end: last_end.to_array(),
                        quad,
                    });
                }
                WeaponKind::Nailgun => {
                    self.projectiles.push(ArenaProjectile {
                        owner_id: shooter_id,
                        position: muzzle,
                        velocity: fwd * 38.0,
                        kind: 0,
                        damage: 16 * mult,
                        quad,
                        ttl: 2.2,
                    });
                    self.push_event(NetEventKind::Shot {
                        shooter_id,
                        weapon: 1,
                        origin: muzzle.to_array(),
                        end: (muzzle + fwd * 2.0).to_array(),
                        quad,
                    });
                }
                WeaponKind::RocketLauncher => {
                    self.projectiles.push(ArenaProjectile {
                        owner_id: shooter_id,
                        position: muzzle,
                        velocity: fwd * 24.0,
                        kind: 1,
                        damage: 95 * mult,
                        quad,
                        ttl: 3.5,
                    });
                    self.push_event(NetEventKind::Shot {
                        shooter_id,
                        weapon: 2,
                        origin: muzzle.to_array(),
                        end: (muzzle + fwd * 2.0).to_array(),
                        quad,
                    });
                }
                WeaponKind::Railgun => {
                    let (wall_t, end_pt) = match raycast_solid_blocks(eye, fwd, 180.0, &all_solid) {
                        Some(hit) => (hit.distance, hit.point),
                        None => (180.0, eye + fwd * 180.0),
                    };
                    let base_dmg = if self.config.mode == MatchMode::Instagib {
                        150
                    } else {
                        90
                    };
                    let mut hits = self.raycast_all_opponents(shooter_id, eye, fwd, wall_t);
                    hits.sort_by(|a, b| a.1.total_cmp(&b.1));
                    for (tid, _) in hits {
                        self.apply_damage_to_player(
                            tid,
                            Some(shooter_id),
                            base_dmg * mult,
                            fwd * 6.5,
                            "Railgun",
                        );
                    }
                    self.push_event(NetEventKind::Shot {
                        shooter_id,
                        weapon: 3,
                        origin: muzzle.to_array(),
                        end: end_pt.to_array(),
                        quad,
                    });
                }
            }
        }

        // 4. Step Projectiles
        let mut explosions: Vec<(Vec3, u32, i32)> = Vec::new();
        let mut nail_hits: Vec<(u32, u32, i32, Vec3)> = Vec::new();
        let mut pi = 0;
        while pi < self.projectiles.len() {
            self.projectiles[pi].ttl -= dt;
            if self.projectiles[pi].ttl <= 0.0 {
                self.projectiles.swap_remove(pi);
                continue;
            }
            let pos = self.projectiles[pi].position;
            let vel = self.projectiles[pi].velocity;
            let step = vel * dt;
            let step_len = step.length();
            let dir = if step_len > 1e-6 {
                step / step_len
            } else {
                Vec3::NEG_Z
            };

            let wall_hit = raycast_solid_blocks(pos, dir, step_len + 0.08, &all_solid);
            let owner = self.projectiles[pi].owner_id;
            let player_hit = self.raycast_opponent(owner, pos, dir, step_len + 0.14);

            let (hit_point, hit_player_id) = match (wall_hit, player_hit) {
                (Some(w), Some((pid, pt_d, pt_p))) => {
                    if pt_d <= w.distance {
                        (Some(pt_p), Some(pid))
                    } else {
                        (Some(w.point), None)
                    }
                }
                (Some(w), None) => (Some(w.point), None),
                (None, Some((pid, _, pt_p))) => (Some(pt_p), Some(pid)),
                (None, None) => (None, None),
            };

            if let Some(hp) = hit_point {
                let pr = self.projectiles.swap_remove(pi);
                if pr.kind == 1 {
                    explosions.push((hp, pr.owner_id, pr.damage));
                } else if let Some(tid) = hit_player_id {
                    nail_hits.push((tid, pr.owner_id, pr.damage, dir * 2.0));
                }
            } else {
                self.projectiles[pi].position += step;
                pi += 1;
            }
        }

        for (tid, oid, dmg, knock) in nail_hits {
            self.apply_damage_to_player(tid, Some(oid), dmg, knock, "Nailgun");
        }

        for (pos, owner_id, max_dmg) in explosions {
            self.push_event(NetEventKind::Explosion { pos: pos.to_array() });
            let radius = 4.2_f32;
            let pids: Vec<u32> = self.players.keys().copied().collect();
            for tid in pids {
                let Some(tp) = self.players.get(&tid) else {
                    continue;
                };
                if !tp.alive {
                    continue;
                }
                let center = tp.player.center;
                let dist = center.distance(pos);
                if dist <= radius {
                    let falloff = (1.0 - dist / radius).clamp(0.15, 1.0);
                    let raw = (max_dmg as f32 * falloff).round() as i32;
                    let dmg = if tid == owner_id {
                        ((raw as f32) * 0.42).round() as i32
                    } else {
                        raw
                    };
                    let mut push = (center - pos + Vec3::Y * 0.55).normalize_or(Vec3::Y)
                        * (11.5 * falloff);
                    if tid == owner_id {
                        push.y = push.y.max(8.5 * falloff);
                    }
                    self.apply_damage_to_player(
                        tid,
                        Some(owner_id),
                        dmg,
                        push,
                        "Rocket Launcher",
                    );
                }
            }
        }

        // 5. Check frag/time limits -> Intermission
        let leader = self
            .players
            .values()
            .max_by_key(|p| p.frags)
            .map(|p| (p.name.clone(), p.frags));
        let frag_hit = self.config.frag_limit > 0
            && leader
                .as_ref()
                .is_some_and(|(_, f)| *f >= self.config.frag_limit);
        let time_hit = self.time_remaining <= 0.0 && !self.players.is_empty();
        if frag_hit || time_hit {
            self.match_state = MatchState::Intermission;
            self.intermission_timer = 10.0;
            let rotate_next = self.current_round >= self.config.rounds_per_map;
            let next_txt = if rotate_next {
                "zmiana mapy za 10s".to_string()
            } else {
                format!(
                    "kolejna runda ({}/{}) za 10s",
                    self.current_round + 1,
                    self.config.rounds_per_map
                )
            };
            let win_msg = if let Some((lname, lfrags)) = leader {
                format!("Koniec rundy! Wygrywa {lname} ({lfrags} fragów) — {next_txt}")
            } else {
                format!("Koniec rundy — {next_txt}")
            };
            self.push_event(NetEventKind::Announcement { text: win_msg.clone() });
            self.log_line(win_msg);
        }

        self.build_all_snapshots()
    }

    fn raycast_opponent(
        &self,
        exclude_id: u32,
        origin: Vec3,
        dir: Vec3,
        max_t: f32,
    ) -> Option<(u32, f32, Vec3)> {
        let mut best: Option<(u32, f32, Vec3)> = None;
        let mut cur_t = max_t;
        for p in self.players.values() {
            if p.id == exclude_id || !p.alive {
                continue;
            }
            let he = p.player.current_half_extents();
            let bmin = p.player.center - he;
            let bmax = p.player.center + he;
            if let Some((t, _)) = ray_aabb(origin, dir, bmin, bmax, cur_t) {
                cur_t = t;
                best = Some((p.id, t, origin + dir * t));
            }
        }
        best
    }

    fn raycast_all_opponents(
        &self,
        exclude_id: u32,
        origin: Vec3,
        dir: Vec3,
        max_t: f32,
    ) -> Vec<(u32, f32)> {
        let mut out = Vec::new();
        for p in self.players.values() {
            if p.id == exclude_id || !p.alive {
                continue;
            }
            let he = p.player.current_half_extents();
            let bmin = p.player.center - he;
            let bmax = p.player.center + he;
            if let Some((t, _)) = ray_aabb(origin, dir, bmin, bmax, max_t) {
                out.push((p.id, t));
            }
        }
        out
    }

    pub fn apply_damage_to_player(
        &mut self,
        victim_id: u32,
        attacker_id: Option<u32>,
        amount: i32,
        knockback: Vec3,
        weapon_label: &str,
    ) {
        if amount <= 0 {
            return;
        }
        let mut died = false;
        let mut victim_name = String::new();
        if let Some(vp) = self.players.get_mut(&victim_id) {
            if !vp.alive {
                return;
            }
            vp.player.velocity += knockback;
            if knockback.y > 1.5 {
                vp.player.grounded = false;
            }
            let absorb = (amount / 2).min(vp.armor);
            vp.armor -= absorb;
            vp.hp = (vp.hp - (amount - absorb)).max(0);
            vp.damage_flash = 0.45;
            if vp.hp <= 0 {
                vp.alive = false;
                vp.respawn_timer = self.config.respawn_delay;
                vp.deaths += 1;
                died = true;
                victim_name = vp.name.clone();
            }
        } else {
            return;
        }

        let attacker_name = attacker_id
            .and_then(|aid| self.players.get(&aid).map(|p| p.name.clone()));

        if let Some(aid) = attacker_id {
            if aid != victim_id {
                if let Some(ap) = self.players.get_mut(&aid) {
                    ap.hit_marker_timer = 0.22;
                    ap.hit_marker_crit = died;
                    if died {
                        ap.frags += 1;
                    }
                }
            } else if died {
                if let Some(vp) = self.players.get_mut(&victim_id) {
                    vp.frags = (vp.frags - 1).max(0);
                }
            }
        } else if died {
            if let Some(vp) = self.players.get_mut(&victim_id) {
                vp.frags = (vp.frags - 1).max(0);
            }
        }

        if died {
            let killer_str = if attacker_id == Some(victim_id) {
                victim_name.clone()
            } else {
                attacker_name.unwrap_or_else(|| weapon_label.to_string())
            };
            if let Some(vp) = self.players.get_mut(&victim_id) {
                vp.killed_by = killer_str.clone();
            }
            self.push_event(NetEventKind::KillFeed {
                killer: killer_str,
                victim: victim_name,
                weapon: weapon_label.to_string(),
            });
        }
    }

    fn build_all_snapshots(&self) -> Vec<(SocketAddr, ServerMsg)> {
        let remotes: Vec<RemotePlayerState> = self
            .players
            .values()
            .map(|p| {
                let reload_frac = if p.reload_timer > 0.0 && p.reload_total > 0.001 {
                    (1.0 - p.reload_timer / p.reload_total).clamp(0.01, 1.0)
                } else {
                    0.0
                };
                RemotePlayerState {
                    id: p.id,
                    name: p.name.clone(),
                    color_idx: p.color_idx,
                    center: p.player.center.to_array(),
                    yaw: p.yaw,
                    pitch: p.pitch,
                    crouching: p.player.crouching,
                    alive: p.alive,
                    weapon: weapon_index(p.weapon) as u8,
                    reload_frac,
                    muzzle_flash: p.muzzle_flash,
                    quad: p.quad_timer > 0.0,
                    haste: p.haste_timer > 0.0,
                    frags: p.frags,
                    deaths: p.deaths,
                    ping_ms: p.ping_ms,
                    model_hash: if self.config.allow_custom_models {
                        p.model_hash
                    } else {
                        0
                    },
                    model_bytes: if self.config.allow_custom_models {
                        p.model_bytes
                    } else {
                        0
                    },
                    model_name: if self.config.allow_custom_models {
                        p.model_name.clone()
                    } else {
                        String::new()
                    },
                }
            })
            .collect();

        let projs: Vec<NetProjectile> = self
            .projectiles
            .iter()
            .map(|pr| NetProjectile {
                pos: pr.position.to_array(),
                kind: pr.kind,
            })
            .collect();
        let pickups_active: Vec<bool> = self.pickups.iter().map(|p| p.active).collect();
        let mover_progress: Vec<f32> = self.movers.iter().map(|m| m.progress).collect();
        let mover_angles: Vec<f32> = self.movers.iter().map(|m| m.angle).collect();
        let events: Vec<NetEvent> = self.recent_events.iter().map(|(_, ev)| ev.clone()).collect();

        let mut packets = Vec::with_capacity(self.players.len());
        for sp in self.players.values() {
            let snap = ServerSnapshot {
                tick: self.tick_counter,
                ack_input_seq: sp.last_input.seq,
                map_hash: self.map_hash,
                map_file: self.config.active_map.clone(),
                map_name: self.level.name.clone(),
                match_state: self.match_state,
                time_remaining: if self.match_state == MatchState::Intermission {
                    self.intermission_timer
                } else {
                    self.time_remaining
                },
                frag_limit: self.config.frag_limit,
                gravity_scale: self.config.gravity_scale,
                mode: self.config.mode,
                allow_custom_models: self.config.allow_custom_models,
                current_round: self.current_round,
                rounds_per_map: self.config.rounds_per_map,
                local: LocalPlayerNetState {
                    center: sp.player.center.to_array(),
                    velocity: sp.player.velocity.to_array(),
                    grounded: sp.player.grounded,
                    hp: sp.hp,
                    armor: sp.armor,
                    alive: sp.alive,
                    respawn_timer: sp.respawn_timer,
                    killed_by: sp.killed_by.clone(),
                    weapon: weapon_index(sp.weapon) as u8,
                    reload_timer: sp.reload_timer,
                    reload_total: sp.reload_total,
                    clips: sp.clips,
                    reserve: sp.reserve,
                    dash_cooldown: sp.dash_cooldown,
                    dash_timer: sp.dash_timer,
                    quad_timer: sp.quad_timer,
                    haste_timer: sp.haste_timer,
                    keys: sp.keys,
                    unlocked_weapons: sp.unlocked_weapons,
                    damage_flash: sp.damage_flash,
                    hit_marker_timer: sp.hit_marker_timer,
                    hit_marker_crit: sp.hit_marker_crit,
                    frags: sp.frags,
                    deaths: sp.deaths,
                },
                players: remotes.clone(),
                projectiles: projs.clone(),
                pickups_active: pickups_active.clone(),
                mover_progress: mover_progress.clone(),
                mover_angles: mover_angles.clone(),
                events: events.clone(),
            };
            packets.push((sp.addr, ServerMsg::Snapshot(Box::new(snap))));
        }
        packets
    }
}

pub fn look_dir(yaw: f32, pitch: f32) -> Vec3 {
    let cp = pitch.cos();
    Vec3::new(yaw.sin() * cp, pitch.sin(), -yaw.cos() * cp).normalize_or(Vec3::NEG_Z)
}

pub fn weapon_index(w: WeaponKind) -> usize {
    match w {
        WeaponKind::Shotgun => 0,
        WeaponKind::Nailgun => 1,
        WeaponKind::RocketLauncher => 2,
        WeaponKind::Railgun => 3,
    }
}

fn sanitize_model_name(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("custom.glb");
    let clean: String = base
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if clean.to_ascii_lowercase().ends_with(".glb") {
        clean
    } else {
        format!("{clean}.glb")
    }
}

fn save_cached_custom_model(
    models_dir: &Path,
    hash: u64,
    name: &str,
    bundle: &[u8],
) -> Result<(), String> {
    fs::create_dir_all(models_dir).map_err(|e| e.to_string())?;
    let name_bytes = name.as_bytes();
    let nlen = name_bytes.len().min(u16::MAX as usize) as u16;
    let mut disk = Vec::with_capacity(2 + nlen as usize + bundle.len());
    disk.extend_from_slice(&nlen.to_le_bytes());
    disk.extend_from_slice(&name_bytes[..nlen as usize]);
    disk.extend_from_slice(bundle);
    let path = models_dir.join(format!("{hash:016x}.gkmd"));
    fs::write(path, disk).map_err(|e| e.to_string())
}

fn load_cached_custom_models(models_dir: &Path) -> HashMap<u64, CachedCustomModel> {
    let mut map = HashMap::new();
    let Ok(entries) = fs::read_dir(models_dir) else {
        return map;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) != Some("gkmd") {
            continue;
        }
        let Ok(bytes) = fs::read(&p) else {
            continue;
        };
        if bytes.len() < 14 {
            continue;
        }
        let nlen = u16::from_le_bytes(bytes[0..2].try_into().unwrap()) as usize;
        if 2 + nlen > bytes.len() {
            continue;
        }
        let name = String::from_utf8_lossy(&bytes[2..2 + nlen]).into_owned();
        let bundle = bytes[2 + nlen..].to_vec();
        if decode_model_bundle(&bundle).is_ok() {
            let hash = hash_bytes_fnv1a(&bundle);
            map.insert(hash, CachedCustomModel { name, bundle });
        }
    }
    map
}
