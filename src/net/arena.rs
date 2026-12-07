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
use crate::game::{
    find_liquid_at, DestructibleRuntime, EnemyAiState, EnemyRuntime, MoverPhase, MoverRuntime,
    WeaponKind,
};
use crate::level::textures::TextureKind;
use crate::level::{Block, DestructibleKind, EnemyKind, Level, MoverKind, PickupKind};
use crate::physics::{
    overlaps_world, ray_aabb, raycast_solid_blocks, resolve_overlaps, step_slide_move,
    sweep_world, Player, PlayerInput,
};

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
    pub killed_by_id: Option<u32>,
    pub team: u8,
    pub is_bot: bool,
    pub bot_think_timer: f32,
    pub bot_strafe_dir: f32,
    pub bot_target_pt: Option<Vec3>,
    pub multi_kill: u32,
    pub multi_kill_timer: f32,
    pub my_vote: Option<u8>,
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
    pub wanted_model_hash: u64,
    pub model_retry_timer: f32,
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

#[derive(Debug, Clone)]
pub struct ArenaBackpackDrop {
    pub position: Vec3,
    pub weapon: WeaponKind,
    pub ttl: f32,
}

#[derive(Debug, Clone)]
pub struct ArenaFlag {
    pub team: u8, // 1 = Red, 2 = Blue
    pub base_pos: Vec3,
    pub pos: Vec3,
    pub at_base: bool,
    pub carrier_id: Option<u32>,
    pub drop_timer: f32,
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
    pub spawn_points_with_team: Vec<(Vec3, f32, u8)>,

    pub players: HashMap<u32, ServerPlayer>,
    pub addr_to_id: HashMap<SocketAddr, u32>,
    pub pickups: Vec<ArenaPickupState>,
    pub backpacks: Vec<ArenaBackpackDrop>,
    pub flags: Vec<ArenaFlag>,
    pub team_scores: [i32; 2],
    pub vote_candidates: Vec<(String, String)>,
    pub destructibles: Vec<DestructibleRuntime>,
    pub enemies: Vec<EnemyRuntime>,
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
            spawn_points_with_team: Vec::new(),
            players: HashMap::new(),
            addr_to_id: HashMap::new(),
            pickups: Vec::new(),
            backpacks: Vec::new(),
            flags: Vec::new(),
            team_scores: [0, 0],
            vote_candidates: Vec::new(),
            destructibles: Vec::new(),
            enemies: Vec::new(),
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
        srv.sync_bots();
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
        self.spawn_points_with_team = Self::collect_spawn_points_with_team(&self.level);
        self.spawn_points = self
            .spawn_points_with_team
            .iter()
            .map(|&(p, y, _)| (p, y))
            .collect();
        self.backpacks.clear();
        self.team_scores = [0, 0];
        self.vote_candidates.clear();
        self.rebuild_flags();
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
        self.destructibles = self
            .level
            .destructibles
            .iter()
            .cloned()
            .map(|def| DestructibleRuntime {
                hp: def.kind.max_hp(),
                def,
                alive: true,
                hit_flash: 0.0,
            })
            .collect();
        self.enemies = self
            .level
            .enemies
            .iter()
            .map(|sp| {
                let pos = Vec3::from_array(sp.position);
                let liquid = if matches!(sp.kind, EnemyKind::Titan | EnemyKind::Fish) {
                    find_liquid_at(pos + Vec3::Y * 0.4, &self.level.blocks)
                } else {
                    None
                };
                EnemyRuntime {
                    id: sp.id,
                    kind: sp.kind,
                    position: pos,
                    velocity: Vec3::ZERO,
                    knockback: Vec3::ZERO,
                    yaw: sp.yaw,
                    hp: sp.kind.max_hp(),
                    ai_state: EnemyAiState::Patrol,
                    patrol_origin: pos,
                    patrol_dir: 1.0,
                    attack_cooldown: 0.5,
                    attack_anim_timer: 0.0,
                    hit_flash: 0.0,
                    walk_phase: 0.0,
                    alive: true,
                    emerge_progress: if sp.kind == EnemyKind::Titan && liquid.is_some() {
                        0.0
                    } else {
                        1.0
                    },
                    in_liquid_tex: liquid.map(|(_, tex)| tex),
                    liquid_surface_y: liquid.map(|(y, _)| y).unwrap_or(pos.y),
                    ripple_timer: 0.25,
                }
            })
            .collect();
        self.projectiles.clear();
        self.match_state = MatchState::Playing;
        self.time_remaining = self.config.time_limit_secs;
        self.intermission_timer = 0.0;
    }

    fn collect_spawn_points_with_team(lvl: &Level) -> Vec<(Vec3, f32, u8)> {
        let mut pts = Vec::new();
        let primary = Vec3::from_array(lvl.player_spawn);
        pts.push((primary, lvl.player_yaw, 1));
        for sp in &lvl.player_spawns {
            pts.push((Vec3::from_array(sp.position), sp.yaw, sp.team));
        }
        if !lvl.player_spawns.is_empty() {
            return pts;
        }

        // Fallback dla starszych map z jednym spawnem: użyj bezpiecznych wolnych miejsc po wrogach.
        let test_extents = Vec3::new(0.45, 0.95, 0.45);
        for (idx, e) in lvl.enemies.iter().enumerate() {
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
                let team = if idx % 2 == 0 { 2 } else { 1 };
                pts.push((p + Vec3::Y * 0.05, yaw, team));
            }
        }
        pts
    }

    fn rebuild_flags(&mut self) {
        self.flags.clear();
        if self.config.mode != MatchMode::CaptureTheFlag {
            return;
        }
        let red_explicit = self.level.flags.iter().find(|f| f.team == 1);
        let blue_explicit = self.level.flags.iter().find(|f| f.team == 2);
        let red_pos = red_explicit
            .map(|f| Vec3::from_array(f.position))
            .or_else(|| self.spawn_points.first().map(|(p, _)| *p + Vec3::Y * 0.45))
            .unwrap_or(Vec3::new(0.0, 0.6, 8.0));
        let blue_pos = blue_explicit
            .map(|f| Vec3::from_array(f.position))
            .or_else(|| {
                self.spawn_points
                    .iter()
                    .max_by(|a, b| a.0.distance_squared(red_pos).total_cmp(&b.0.distance_squared(red_pos)))
                    .map(|(p, _)| *p + Vec3::Y * 0.45)
            })
            .unwrap_or(Vec3::new(0.0, 0.6, -8.0));

        for (team, base) in [(1_u8, red_pos), (2_u8, blue_pos)] {
            self.flags.push(ArenaFlag {
                team,
                base_pos: base,
                pos: base,
                at_base: true,
                carrier_id: None,
                drop_timer: 0.0,
            });
        }
    }

    fn assign_team(&self) -> u8 {
        if !self.config.mode.is_team_based() {
            return 0;
        }
        let red = self.players.values().filter(|p| p.team == 1).count();
        let blue = self.players.values().filter(|p| p.team == 2).count();
        if red <= blue { 1 } else { 2 }
    }

    fn is_friendly(&self, a_id: u32, b_id: u32) -> bool {
        if !self.config.mode.is_team_based() || a_id == b_id || a_id == 0 || b_id == 0 {
            return false;
        }
        match (self.players.get(&a_id), self.players.get(&b_id)) {
            (Some(a), Some(b)) => a.team != 0 && a.team == b.team,
            _ => false,
        }
    }

    fn best_spawn_point(&self, exclude_id: u32) -> (Vec3, f32) {
        let wanted_team = self.players.get(&exclude_id).map(|p| p.team).unwrap_or(0);
        let team_pts: Vec<(Vec3, f32)> = if wanted_team != 0 {
            self.spawn_points_with_team
                .iter()
                .filter(|&&(_, _, t)| t == wanted_team)
                .map(|&(p, y, _)| (p, y))
                .collect()
        } else {
            Vec::new()
        };
        let pool = if !team_pts.is_empty() {
            &team_pts
        } else {
            &self.spawn_points
        };
        if pool.len() <= 1 {
            return pool
                .first()
                .copied()
                .unwrap_or((Vec3::new(0.0, 1.0, 0.0), 0.0));
        }
        let mut best = pool[0];
        let mut best_min_d2 = -1.0_f32;
        for &(pos, yaw) in pool {
            let mut min_d2 = f32::MAX;
            for p in self.players.values() {
                if p.id != exclude_id && p.alive {
                    min_d2 = min_d2.min(p.player.center.distance_squared(pos));
                }
            }
            for e in &self.enemies {
                if e.alive {
                    min_d2 = min_d2.min(e.center().distance_squared(pos));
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
            sp.hp = if sp.is_bot { 75 } else { 100 };
            sp.armor = if instagib || sp.is_bot { 0 } else { 50 };
            sp.alive = true;
            sp.respawn_timer = 0.0;
            sp.killed_by.clear();
            sp.multi_kill = 0;
            sp.multi_kill_timer = 0.0;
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
        for p in self.players.values_mut() {
            p.alive = false;
            p.frags = 0;
            p.deaths = 0;
            p.my_vote = None;
        }
        for pid in ids {
            self.spawn_player_entity(pid);
        }
        self.sync_bots();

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
        let mode_changed = next.mode != self.config.mode;
        next.sanitize();
        next.save(&self.config_path)?;
        self.config = next;
        for sp in self.players.values_mut() {
            sp.player.config.gravity = 21.0 * self.config.gravity_scale;
        }
        if mode_changed {
            self.team_scores = [0, 0];
            if self.config.mode.is_team_based() {
                let ids: Vec<u32> = self.players.keys().copied().collect();
                for (idx, pid) in ids.into_iter().enumerate() {
                    if let Some(p) = self.players.get_mut(&pid) {
                        p.team = if idx % 2 == 0 { 1 } else { 2 };
                        p.color_idx = if p.team == 1 { 0 } else { 1 };
                    }
                }
            } else {
                for p in self.players.values_mut() {
                    p.team = 0;
                }
            }
            self.rebuild_flags();
        }
        self.sync_bots();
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
        for p in self.players.values_mut() {
            p.alive = false;
            p.frags = 0;
            p.deaths = 0;
            p.my_vote = None;
        }
        for pid in ids {
            self.spawn_player_entity(pid);
        }
        self.sync_bots();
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

    pub fn broadcast_chat(
        &mut self,
        sender: &str,
        text: &str,
        color_idx: Option<u8>,
        is_server: bool,
    ) -> bool {
        let cleaned: String = text
            .replace(['\r', '\n', '\0'], " ")
            .trim()
            .chars()
            .take(180)
            .collect();
        if cleaned.is_empty() {
            return false;
        }
        let sender_clean: String = sender
            .replace(['\r', '\n', '\0'], " ")
            .trim()
            .chars()
            .take(28)
            .collect();
        let sender_final = if sender_clean.is_empty() {
            if is_server {
                "SERWER".to_string()
            } else {
                "Gracz".to_string()
            }
        } else {
            sender_clean
        };
        if is_server {
            self.log_line(format!("[{sender_final}]: {cleaned}"));
        } else {
            self.log_line(format!("[CZAT] {sender_final}: {cleaned}"));
        }
        self.push_event(NetEventKind::Chat {
            sender: sender_final,
            text: cleaned,
            color_idx,
            is_server,
        });
        true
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
                            sp.wanted_model_hash = model_hash;
                            sp.model_retry_timer = 0.25;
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
                            sp.wanted_model_hash = 0;
                            sp.model_hash = 0;
                            sp.model_bytes = 0;
                        }
                        out.push((addr, self.make_welcome(existing_id)));
                        return out;
                    }
                }
                if self.players.len() >= self.config.max_players {
                    if let Some(bot_id) = self.players.values().find(|p| p.is_bot).map(|b| b.id) {
                        self.players.remove(&bot_id);
                    } else {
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
                let assigned_team = self.assign_team();
                let assigned_color = match assigned_team {
                    1 => 0,
                    2 => 1,
                    _ => color_idx.min((PLAYER_COLORS.len() - 1) as u8),
                };
                let sp = ServerPlayer {
                    id: pid,
                    addr,
                    name: final_name.clone(),
                    color_idx: assigned_color,
                    player: Player::from_spawn(Vec3::ZERO),
                    hp: 100,
                    armor: 50,
                    alive: true,
                    respawn_timer: 0.0,
                    killed_by: String::new(),
                    killed_by_id: None,
                    team: assigned_team,
                    is_bot: false,
                    bot_think_timer: 0.0,
                    bot_strafe_dir: 1.0,
                    bot_target_pt: None,
                    multi_kill: 0,
                    multi_kill_timer: 0.0,
                    my_vote: None,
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
                    wanted_model_hash: if accepts_model { model_hash } else { 0 },
                    model_retry_timer: 0.25,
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
                        for sp in self.players.values_mut() {
                            if sp.wanted_model_hash == model_hash {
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
            ClientMsg::Chat { text } => {
                if let Some(&pid) = self.addr_to_id.get(&addr) {
                    if let Some((sender, color_idx)) = self.players.get_mut(&pid).map(|sp| {
                        sp.last_heard_secs = self.server_time;
                        (sp.name.clone(), sp.color_idx)
                    }) {
                        if self.broadcast_chat(&sender, &text, Some(color_idx), false) {
                            println!("[CZAT] {sender}: {}", text.replace(['\r', '\n', '\0'], " ").trim());
                        }
                    }
                }
            }
            ClientMsg::VoteMap { option_idx } => {
                if self.match_state == MatchState::Intermission
                    && (option_idx as usize) < self.vote_candidates.len()
                {
                    if let Some(&pid) = self.addr_to_id.get(&addr) {
                        if let Some(sp) = self.players.get_mut(&pid) {
                            sp.last_heard_secs = self.server_time;
                            sp.my_vote = Some(option_idx);
                        }
                    }
                }
            }
            ClientMsg::Disconnect => {
                if let Some(pid) = self.addr_to_id.remove(&addr) {
                    self.drop_carried_flag(pid);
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

        // Disconnect timed-out human players (never time out bots)
        let timed_out: Vec<(u32, SocketAddr, String)> = self
            .players
            .values()
            .filter(|p| !p.is_bot && self.server_time - p.last_heard_secs > CLIENT_TIMEOUT_SECS)
            .map(|p| (p.id, p.addr, p.name.clone()))
            .collect();
        for (pid, addr, name) in timed_out {
            self.drop_carried_flag(pid);
            self.players.remove(&pid);
            self.addr_to_id.remove(&addr);
            self.log_line(format!("Timeout gracza: {name}"));
            self.push_event(NetEventKind::Announcement {
                text: format!("{name} stracił połączenie"),
            });
        }
        self.sync_bots();

        if self.match_state == MatchState::Intermission {
            self.intermission_timer -= dt;
            if self.intermission_timer <= 0.0 {
                if self.current_round < self.config.rounds_per_map {
                    self.advance_round_same_map();
                } else {
                    self.advance_to_voted_or_next_map();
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

        // Build solid world geometry (walls+movers for weapon wall tests, + destructibles for player movement)
        let mut all_walls_and_movers = self.level_blocks_static.clone();
        for m in &self.movers {
            all_walls_and_movers.push(m.as_block());
        }
        let mut all_solid = all_walls_and_movers.clone();
        for d in &self.destructibles {
            if d.alive {
                all_solid.push(d.as_block());
            }
        }

        // 1b. Retry incomplete custom model uploads cleanly over WAN UDP
        let mut extra_msgs: Vec<(SocketAddr, ServerMsg)> = Vec::new();
        if self.config.allow_custom_models {
            for sp in self.players.values_mut() {
                if sp.wanted_model_hash == 0 || sp.model_hash == sp.wanted_model_hash {
                    continue;
                }
                if let Some(cached) = self.custom_models.get(&sp.wanted_model_hash) {
                    sp.model_hash = sp.wanted_model_hash;
                    sp.model_bytes = cached.bundle.len();
                    sp.model_name = cached.name.clone();
                    continue;
                }
                sp.model_retry_timer -= dt;
                if sp.model_retry_timer <= 0.0 {
                    sp.model_retry_timer = 0.25;
                    if let Some(pending) = self.pending_model_uploads.get(&sp.wanted_model_hash) {
                        if pending.total_len > 0 {
                            let missing: Vec<usize> = (0..pending.total_len)
                                .step_by(MODEL_CHUNK_SIZE)
                                .filter(|off| !pending.chunks.contains_key(off))
                                .take(12)
                                .collect();
                            if !missing.is_empty() {
                                extra_msgs.push((
                                    sp.addr,
                                    ServerMsg::RequestModelUploadChunks {
                                        model_hash: sp.wanted_model_hash,
                                        offsets: missing,
                                    },
                                ));
                            }
                            continue;
                        }
                    }
                    extra_msgs.push((
                        sp.addr,
                        ServerMsg::RequestModelUpload {
                            model_hash: sp.wanted_model_hash,
                        },
                    ));
                }
            }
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

        for bk in &mut self.backpacks {
            bk.ttl -= dt;
        }
        self.backpacks.retain(|bk| bk.ttl > 0.0);
        self.step_bots(dt);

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
            sp.multi_kill_timer = (sp.multi_kill_timer - dt).max(0.0);
            if sp.multi_kill_timer <= 0.0 {
                sp.multi_kill = 0;
            }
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
            for (pick_idx, pk) in self.pickups.iter_mut().enumerate() {
                if !pk.active {
                    continue;
                }
                if sp.player.center.distance(pk.position + Vec3::Y * 0.4) < 1.35 {
                    let eff_kind = pk.kind.resolved_ammo_kind(pick_idx).unwrap_or(pk.kind);
                    let consumed = match eff_kind {
                        PickupKind::Health if sp.hp < 150 => {
                            sp.hp = (sp.hp + 35).min(150);
                            true
                        }
                        PickupKind::HealthSmall if sp.hp < 150 => {
                            sp.hp = (sp.hp + 15).min(150);
                            true
                        }
                        PickupKind::MegaHealth if sp.hp < 200 => {
                            sp.hp = (sp.hp + 100).min(200);
                            true
                        }
                        PickupKind::Armor if sp.armor < 150 => {
                            sp.armor = (sp.armor + 40).min(150);
                            true
                        }
                        PickupKind::AmmoShellsSmall => {
                            sp.reserve[0] += 8;
                            true
                        }
                        PickupKind::AmmoShells => {
                            sp.reserve[0] += 16;
                            true
                        }
                        PickupKind::AmmoNailsSmall => {
                            sp.reserve[1] += 20;
                            true
                        }
                        PickupKind::AmmoNails => {
                            sp.reserve[1] += 45;
                            true
                        }
                        PickupKind::AmmoRocketsSmall => {
                            sp.reserve[2] += 3;
                            true
                        }
                        PickupKind::AmmoRockets => {
                            sp.reserve[2] += 6;
                            true
                        }
                        PickupKind::AmmoCellsSmall => {
                            sp.reserve[3] += 4;
                            true
                        }
                        PickupKind::AmmoCells => {
                            sp.reserve[3] += 8;
                            true
                        }
                        PickupKind::Backpack => {
                            sp.reserve[0] += 8;
                            sp.reserve[1] += 25;
                            sp.reserve[2] += 4;
                            sp.reserve[3] += 4;
                            pending_move_events.push(NetEventKind::PickedBackpack { player_id: pid });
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

            // Dropped Death Backpacks
            let mut bi = 0;
            while bi < self.backpacks.len() {
                if sp.player.center.distance(self.backpacks[bi].position) < 1.35 {
                    let drop = self.backpacks.swap_remove(bi);
                    let dwi = weapon_index(drop.weapon);
                    let first = !sp.unlocked_weapons[dwi];
                    sp.unlocked_weapons[dwi] = true;
                    sp.reserve[0] += 6;
                    sp.reserve[1] += 20;
                    sp.reserve[2] += 3;
                    sp.reserve[3] += 4;
                    if first && sp.clips[dwi] == 0 {
                        sp.clips[dwi] = drop.weapon.clip_size();
                    }
                    pending_move_events.push(NetEventKind::PickedBackpack { player_id: pid });
                } else {
                    bi += 1;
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
                    let bot_cd_mul = if sp.is_bot { 1.8 } else { 1.0 };
                    sp.fire_cooldown = base_cd * rate_mul * bot_cd_mul;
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
                        let (wall_t, wall_pt) =
                            match raycast_solid_blocks(eye, dir, 90.0, &all_walls_and_movers) {
                                Some(hit) => (hit.distance, hit.point),
                                None => (90.0, eye + dir * 90.0),
                            };
                        let opp_hit = self.raycast_opponent(shooter_id, eye, dir, wall_t);
                        let enemy_hit = self.raycast_enemy(eye, dir, wall_t);
                        let destr_hit = self.raycast_destructible(eye, dir, wall_t);
                        let opp_t = opp_hit.map(|h| h.1).unwrap_or(f32::MAX);
                        let enemy_t = enemy_hit.map(|h| h.1).unwrap_or(f32::MAX);
                        let destr_t = destr_hit.map(|h| h.1).unwrap_or(f32::MAX);
                        if opp_t <= enemy_t && opp_t <= destr_t {
                            if let Some((target_id, hit_t, _)) = opp_hit {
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
                        } else if enemy_t <= destr_t {
                            if let Some((ei, hit_t, _)) = enemy_hit {
                                last_end = eye + dir * hit_t;
                                self.damage_enemy(ei, shooter_id, 11 * mult, dir * 2.2, "Shotgun");
                            } else {
                                last_end = wall_pt;
                            }
                        } else if let Some((di, hit_t, _)) = destr_hit {
                            last_end = eye + dir * hit_t;
                            self.damage_destructible(di, shooter_id, 12 * mult, 0);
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
                    let (wall_t, end_pt) =
                        match raycast_solid_blocks(eye, fwd, 180.0, &all_walls_and_movers) {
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
                    let mut dhits = self.raycast_all_destructibles(eye, fwd, wall_t);
                    dhits.sort_by(|a, b| a.1.total_cmp(&b.1));
                    for (di, _) in dhits {
                        self.damage_destructible(di, shooter_id, base_dmg * mult, 0);
                    }
                    let mut ehits = self.raycast_all_enemies(eye, fwd, wall_t);
                    ehits.sort_by(|a, b| a.1.total_cmp(&b.1));
                    for (ei, _) in ehits {
                        self.damage_enemy(ei, shooter_id, base_dmg * mult, fwd * 6.5, "Railgun");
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

        // 3b. Step Monsters (AI, attacks, physics, Chthon liquid emerge)
        self.step_enemies(dt, &all_walls_and_movers, &all_solid);

        // 4. Step Projectiles
        let mut explosions: Vec<(Vec3, u32, i32)> = Vec::new();
        let mut nail_hits: Vec<(u32, u32, i32, Vec3, &'static str)> = Vec::new();
        let mut nail_enemy_hits: Vec<(usize, u32, i32, Vec3)> = Vec::new();
        let mut nail_destr_hits: Vec<(usize, u32, i32)> = Vec::new();
        let mut pi = 0;
        while pi < self.projectiles.len() {
            self.projectiles[pi].ttl -= dt;
            if self.projectiles[pi].ttl <= 0.0 {
                self.projectiles.swap_remove(pi);
                continue;
            }
            let pos = self.projectiles[pi].position;
            let vel = self.projectiles[pi].velocity;
            let pr_kind = self.projectiles[pi].kind;
            let step = vel * dt;
            let step_len = step.length();
            let dir = if step_len > 1e-6 {
                step / step_len
            } else {
                Vec3::NEG_Z
            };

            let wall_hit =
                raycast_solid_blocks(pos, dir, step_len + 0.08, &all_walls_and_movers);
            let owner = self.projectiles[pi].owner_id;
            let player_hit = self.raycast_opponent(owner, pos, dir, step_len + 0.14);
            let is_enemy_proj = pr_kind == 2;
            let enemy_hit = if is_enemy_proj {
                None
            } else {
                self.raycast_enemy(pos, dir, step_len + 0.14)
            };
            let destr_hit = if is_enemy_proj {
                None
            } else {
                self.raycast_destructible(pos, dir, step_len + 0.12)
            };

            let mut best_t = f32::MAX;
            let mut hit_point: Option<Vec3> = None;
            let mut hit_player_id: Option<u32> = None;
            let mut hit_enemy_idx: Option<usize> = None;
            let mut hit_destr_idx: Option<usize> = None;

            if let Some(w) = wall_hit {
                best_t = w.distance;
                hit_point = Some(w.point);
            }
            if let Some((pid, pt_d, pt_p)) = player_hit {
                if pt_d <= best_t {
                    best_t = pt_d;
                    hit_point = Some(pt_p);
                    hit_player_id = Some(pid);
                    hit_enemy_idx = None;
                    hit_destr_idx = None;
                }
            }
            if let Some((ei, et_d, et_p)) = enemy_hit {
                if et_d <= best_t {
                    best_t = et_d;
                    hit_point = Some(et_p);
                    hit_player_id = None;
                    hit_enemy_idx = Some(ei);
                    hit_destr_idx = None;
                }
            }
            if let Some((di, dt_d, dt_p)) = destr_hit {
                if dt_d <= best_t {
                    hit_point = Some(dt_p);
                    hit_player_id = None;
                    hit_enemy_idx = None;
                    hit_destr_idx = Some(di);
                }
            }

            if let Some(hp) = hit_point {
                let pr = self.projectiles.swap_remove(pi);
                if pr.kind == 1 {
                    explosions.push((hp, pr.owner_id, pr.damage));
                } else if let Some(tid) = hit_player_id {
                    let lbl = if pr.kind == 2 { "Potwór" } else { "Nailgun" };
                    nail_hits.push((tid, pr.owner_id, pr.damage, dir * 2.0, lbl));
                } else if let Some(ei) = hit_enemy_idx {
                    nail_enemy_hits.push((ei, pr.owner_id, pr.damage, dir * 2.0));
                } else if let Some(di) = hit_destr_idx {
                    nail_destr_hits.push((di, pr.owner_id, pr.damage));
                }
            } else {
                self.projectiles[pi].position += step;
                pi += 1;
            }
        }

        for (tid, oid, dmg, knock, lbl) in nail_hits {
            let opt_atk = (oid != 0).then_some(oid);
            self.apply_damage_to_player(tid, opt_atk, dmg, knock, lbl);
        }
        for (ei, oid, dmg, knock) in nail_enemy_hits {
            self.damage_enemy(ei, oid, dmg, knock, "Nailgun");
        }
        for (di, oid, dmg) in nail_destr_hits {
            self.damage_destructible(di, oid, dmg, 0);
        }

        for (pos, owner_id, max_dmg) in explosions {
            self.explode_at(pos, owner_id, max_dmg, "Rocket Launcher", 0);
        }

        // 4b. Step Capture The Flag
        if self.config.mode == MatchMode::CaptureTheFlag {
            self.step_ctf(dt);
        }

        // 5. Check frag/time limits -> Intermission
        let human_or_any = !self.players.is_empty();
        let (leader_label, leader_score) = if self.config.mode.is_team_based() {
            if self.team_scores[0] >= self.team_scores[1] {
                ("Drużyna CZERWONA".to_string(), self.team_scores[0])
            } else {
                ("Drużyna NIEBIESKA".to_string(), self.team_scores[1])
            }
        } else {
            self.players
                .values()
                .max_by_key(|p| p.frags)
                .map(|p| (p.name.clone(), p.frags))
                .unwrap_or_else(|| ("Brak".to_string(), 0))
        };
        let frag_hit = self.config.frag_limit > 0 && human_or_any && leader_score >= self.config.frag_limit;
        let time_hit = self.time_remaining <= 0.0 && human_or_any;
        if frag_hit || time_hit {
            self.begin_intermission(leader_label, leader_score);
        }

        let mut out = self.build_all_snapshots();
        out.extend(extra_msgs);
        out
    }

    fn raycast_destructible(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_t: f32,
    ) -> Option<(usize, f32, Vec3)> {
        let mut best: Option<(usize, f32, Vec3)> = None;
        let mut cur_t = max_t;
        for (i, d) in self.destructibles.iter().enumerate() {
            if !d.alive {
                continue;
            }
            let (bmin, bmax) = d.bounds();
            if let Some((t, _)) = ray_aabb(origin, dir, Vec3::from_array(bmin), Vec3::from_array(bmax), cur_t) {
                cur_t = t;
                best = Some((i, t, origin + dir * t));
            }
        }
        best
    }

    fn raycast_all_destructibles(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Vec<(usize, f32)> {
        let mut out = Vec::new();
        for (i, d) in self.destructibles.iter().enumerate() {
            if !d.alive {
                continue;
            }
            let (bmin, bmax) = d.bounds();
            if let Some((t, _)) =
                ray_aabb(origin, dir, Vec3::from_array(bmin), Vec3::from_array(bmax), max_t)
            {
                out.push((i, t));
            }
        }
        out
    }

    fn damage_destructible(&mut self, idx: usize, owner_id: u32, damage: i32, depth: u8) {
        if idx >= self.destructibles.len() || !self.destructibles[idx].alive || damage <= 0 {
            return;
        }
        self.destructibles[idx].hp -= damage;
        if self.destructibles[idx].hp <= 0 {
            self.destructibles[idx].alive = false;
            let center = self.destructibles[idx].center();
            let kind = self.destructibles[idx].def.kind;
            if kind == DestructibleKind::Barrel {
                self.explode_at(center, owner_id, 95, "Wybuch beczki", depth);
            }
        }
    }

    fn explode_at(
        &mut self,
        pos: Vec3,
        owner_id: u32,
        max_dmg: i32,
        weapon_label: &str,
        depth: u8,
    ) {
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
                self.apply_damage_to_player(tid, (owner_id != 0).then_some(owner_id), dmg, push, weapon_label);
            }
        }
        for ei in 0..self.enemies.len() {
            if !self.enemies[ei].is_targetable() {
                continue;
            }
            let ecenter = self.enemies[ei].center();
            let dist = ecenter.distance(pos);
            if dist <= radius {
                let falloff = (1.0 - dist / radius).clamp(0.15, 1.0);
                let dmg = ((max_dmg as f32 * falloff).round() as i32).max(1);
                let push = (ecenter - pos + Vec3::Y * 0.45).normalize_or(Vec3::Y) * (9.0 * falloff);
                self.damage_enemy(ei, owner_id, dmg, push, weapon_label);
            }
        }
        if depth < 4 {
            for di in 0..self.destructibles.len() {
                if !self.destructibles[di].alive {
                    continue;
                }
                let dcenter = self.destructibles[di].center();
                let dist = dcenter.distance(pos);
                if dist <= radius {
                    let falloff = (1.0 - dist / radius).clamp(0.15, 1.0);
                    let ddmg = (max_dmg as f32 * falloff).round().max(1.0) as i32;
                    self.damage_destructible(di, owner_id, ddmg, depth + 1);
                }
            }
        }
    }

    fn step_enemies(&mut self, dt: f32, los_blocks: &[Block], solid_blocks: &[Block]) {
        if self.enemies.is_empty() {
            return;
        }
        let targets: Vec<(u32, Vec3, Vec3)> = self
            .players
            .values()
            .filter(|p| p.alive)
            .map(|p| (p.id, p.player.center, p.player.velocity))
            .collect();

        let mut melee_hits: Vec<(u32, i32, Vec3, &'static str)> = Vec::new();
        let mut fish_events: Vec<(u8, [f32; 3])> = Vec::new();
        let mut spawned_bolts: Vec<ArenaProjectile> = Vec::new();
        let elapsed = self.server_time;

        for enemy in &mut self.enemies {
            if !enemy.alive {
                continue;
            }
            enemy.hit_flash = (enemy.hit_flash - dt * 4.5).max(0.0);
            enemy.attack_cooldown = (enemy.attack_cooldown - dt).max(0.0);
            enemy.attack_anim_timer = (enemy.attack_anim_timer - dt).max(0.0);

            if matches!(enemy.kind, EnemyKind::Titan | EnemyKind::Fish) {
                let probe_pos =
                    enemy.position + Vec3::Y * if enemy.kind == EnemyKind::Fish { 0.3 } else { 0.4 };
                if let Some((surf_y, ltex)) = find_liquid_at(probe_pos, los_blocks) {
                    enemy.in_liquid_tex = Some(ltex);
                    enemy.liquid_surface_y = surf_y;
                } else if enemy.kind == EnemyKind::Fish {
                    enemy.in_liquid_tex = None;
                }
            }

            let sight_origin = if enemy.kind == EnemyKind::Titan && enemy.in_liquid_tex.is_some() {
                Vec3::new(
                    enemy.position.x,
                    enemy.liquid_surface_y + 0.95,
                    enemy.position.z,
                )
            } else {
                enemy.center() + Vec3::Y * 0.3
            };

            let mut chosen: Option<(u32, Vec3, Vec3, bool, f32)> = None;
            let mut best_los_d = f32::MAX;
            let mut best_any_d = f32::MAX;
            let mut fallback_target: Option<(u32, Vec3, Vec3, f32)> = None;
            for &(pid, pcenter, pvel) in &targets {
                let to_sight = pcenter - sight_origin;
                let ds = to_sight.length();
                let los = ds < 26.0
                    && raycast_solid_blocks(
                        sight_origin,
                        to_sight.normalize_or(Vec3::Z),
                        ds,
                        los_blocks,
                    )
                    .is_none();
                let aggro = if enemy.kind == EnemyKind::Titan && enemy.in_liquid_tex.is_some() {
                    (los && ds < 20.0) || ds < 11.5 || enemy.hit_flash > 0.05
                } else {
                    los
                };
                if aggro && ds < best_los_d {
                    best_los_d = ds;
                    chosen = Some((pid, pcenter, pvel, los, ds));
                }
                if ds < best_any_d {
                    best_any_d = ds;
                    fallback_target = Some((pid, pcenter, pvel, ds));
                }
            }

            if chosen.is_some() {
                if enemy.ai_state == EnemyAiState::Patrol && enemy.kind == EnemyKind::Fish {
                    fish_events.push((0, enemy.position.to_array()));
                }
                enemy.ai_state = EnemyAiState::Chase;
            }
            let target = chosen.or_else(|| {
                if enemy.ai_state == EnemyAiState::Chase {
                    fallback_target.map(|(id, c, v, d)| (id, c, v, false, d))
                } else {
                    None
                }
            });

            if enemy.kind == EnemyKind::Titan {
                if enemy.in_liquid_tex.is_some() && enemy.ai_state == EnemyAiState::Chase {
                    enemy.emerge_progress = (enemy.emerge_progress + dt * 0.95).min(1.0);
                } else if enemy.in_liquid_tex.is_none() {
                    enemy.emerge_progress = 1.0;
                }
            }

            let prev_cd = enemy.attack_cooldown;
            let (mut move_dir, mut speed) = match (enemy.ai_state, target) {
                (EnemyAiState::Chase, Some((tpid, tpos, tvel, has_los, dist_sight))) => {
                    let to_p = tpos - enemy.center();
                    let dist = to_p.length();
                    let flat = Vec3::new(to_p.x, 0.0, to_p.z).normalize_or(Vec3::Z);
                    enemy.yaw = flat.x.atan2(-flat.z);
                    let lead_dir = |origin: Vec3, spd: f32, lead: f32| -> Vec3 {
                        let t_flight = (origin.distance(tpos) / spd.max(1.0)).min(0.9);
                        ((tpos + tvel * (t_flight * lead)) - origin).normalize_or(flat)
                    };
                    let mut bolt = |origin: Vec3, dir: Vec3, spd: f32, dmg: i32, ttl: f32| {
                        spawned_bolts.push(ArenaProjectile {
                            owner_id: 0,
                            position: origin,
                            velocity: dir * spd,
                            kind: 2,
                            damage: dmg,
                            quad: false,
                            ttl,
                        });
                    };

                    match enemy.kind {
                        EnemyKind::Grunt => {
                            if has_los && dist < 24.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.95;
                                let muzzle = enemy.center() + Vec3::Y * 0.25 + flat * 0.55;
                                bolt(muzzle, lead_dir(muzzle, 25.5, 0.8), 25.5, 11, 2.8);
                            }
                            if dist > 6.5 || !has_los { (flat, 3.6) } else { (Vec3::ZERO, 0.0) }
                        }
                        EnemyKind::Fiend => {
                            if dist < 1.65 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.85;
                                melee_hits.push((tpid, 16, flat * 4.0, enemy.kind.label()));
                            }
                            (flat, 5.4)
                        }
                        EnemyKind::Ogre => {
                            if dist < 1.9 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.95;
                                melee_hits.push((tpid, 22, flat * 5.0, enemy.kind.label()));
                            } else if has_los && dist < 25.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 1.18;
                                let muzzle = enemy.center() + Vec3::Y * 0.35 + flat * 0.75;
                                bolt(muzzle, lead_dir(muzzle, 23.0, 0.85), 23.0, 18, 3.0);
                            }
                            if dist > 5.5 || !has_los { (flat, 2.85) } else { (Vec3::ZERO, 0.0) }
                        }
                        EnemyKind::Shambler => {
                            if dist < 2.25 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 1.05;
                                melee_hits.push((tpid, 28, flat * 6.0, enemy.kind.label()));
                            } else if has_los && dist < 28.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 1.25;
                                let muzzle = enemy.center() + Vec3::Y * 0.55 + flat * 0.85;
                                let d = lead_dir(muzzle, 30.0, 0.9);
                                bolt(muzzle, d, 30.0, 24, 3.0);
                            }
                            if dist > 3.5 || !has_los { (flat, 2.45) } else { (Vec3::ZERO, 0.0) }
                        }
                        EnemyKind::Enforcer => {
                            if has_los && dist < 28.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.82;
                                let muzzle = enemy.center() + Vec3::Y * 0.28 + flat * 0.65;
                                bolt(muzzle, lead_dir(muzzle, 31.0, 0.92), 31.0, 14, 3.0);
                            }
                            if dist > 7.5 || !has_los {
                                (flat, 3.85)
                            } else {
                                let sign = if (elapsed * 0.8 + enemy.id as f32).sin() >= 0.0 { 1.0 } else { -1.0 };
                                let right = Vec3::new(-flat.z, 0.0, flat.x).normalize_or(Vec3::X);
                                (right * sign, 2.6)
                            }
                        }
                        EnemyKind::Cyborg => {
                            if dist < 2.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.85;
                                melee_hits.push((tpid, 24, flat * 5.0, enemy.kind.label()));
                            } else if has_los && dist < 30.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.90;
                                let right = Vec3::new(-flat.z, 0.0, flat.x).normalize_or(Vec3::X);
                                for sh in [-0.38_f32, 0.38] {
                                    let muzzle = enemy.center() + Vec3::Y * 0.48 + flat * 0.65 + right * sh;
                                    bolt(muzzle, lead_dir(muzzle, 34.0, 0.94), 34.0, 13, 3.2);
                                }
                            }
                            if dist > 6.0 || !has_los { (flat, 3.45) } else { (Vec3::ZERO, 0.0) }
                        }
                        EnemyKind::Titan => {
                            if enemy.emerge_progress < 0.72 {
                                (Vec3::ZERO, 0.0)
                            } else {
                                if dist < 2.45 && enemy.attack_cooldown <= 0.0 {
                                    enemy.attack_cooldown = 1.0;
                                    melee_hits.push((tpid, 32, flat * 6.5, enemy.kind.label()));
                                } else if has_los && dist_sight < 32.0 && enemy.attack_cooldown <= 0.0 {
                                    enemy.attack_cooldown = 0.98;
                                    let muzzle = enemy.center() + Vec3::Y * 0.45 + flat * 0.92;
                                    bolt(muzzle, lead_dir(muzzle, 31.5, 0.95), 31.5, 22, 3.2);
                                }
                                if dist > 4.5 || !has_los {
                                    (flat, if enemy.in_liquid_tex.is_some() { 2.25 } else { 2.65 })
                                } else {
                                    (Vec3::ZERO, 0.0)
                                }
                            }
                        }
                        EnemyKind::Fish => {
                            if dist < 1.85 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.78;
                                melee_hits.push((tpid, 14, flat * 3.8, enemy.kind.label()));
                                fish_events.push((1, enemy.position.to_array()));
                            }
                            (
                                flat,
                                if enemy.in_liquid_tex.is_some() { 4.85 } else { 3.55 },
                            )
                        }
                    }
                }
                _ => {
                    enemy.ai_state = EnemyAiState::Patrol;
                    if enemy.kind == EnemyKind::Titan && enemy.in_liquid_tex.is_some() {
                        (Vec3::ZERO, 0.0)
                    } else {
                        let off_x = enemy.position.x - enemy.patrol_origin.x;
                        if off_x.abs() > 2.5 {
                            enemy.patrol_dir = -off_x.signum();
                        }
                        let d = Vec3::new(enemy.patrol_dir, 0.0, 0.0);
                        enemy.yaw = d.x.atan2(-d.z);
                        (d, 1.8)
                    }
                }
            };

            if matches!(enemy.kind, EnemyKind::Titan | EnemyKind::Fish)
                && enemy.in_liquid_tex.is_some()
                && move_dir.length_squared() > 0.01
            {
                let ahead = enemy.position + move_dir * 0.85 + Vec3::Y * 0.4;
                if find_liquid_at(ahead, los_blocks).is_none() {
                    if enemy.kind == EnemyKind::Fish && enemy.ai_state == EnemyAiState::Patrol {
                        enemy.patrol_dir = -enemy.patrol_dir;
                    }
                    move_dir = Vec3::ZERO;
                    speed = 0.0;
                }
            }
            if prev_cd <= 0.0 && enemy.attack_cooldown > 0.05 {
                enemy.attack_anim_timer = 0.35;
            }

            let fish_swim_target_y = if enemy.kind == EnemyKind::Fish && enemy.in_liquid_tex.is_some() {
                let surface_cap = enemy.liquid_surface_y - 0.56;
                let desired = match (enemy.ai_state, target) {
                    (EnemyAiState::Chase, Some((_, tpos, _, _, _))) => (tpos.y - 0.38).min(surface_cap),
                    _ => (enemy.patrol_origin.y + (elapsed * 1.8 + enemy.id as f32).sin() * 0.24)
                        .min(surface_cap),
                };
                Some(desired)
            } else {
                None
            };

            enemy.velocity.x = move_dir.x * speed + enemy.knockback.x;
            enemy.velocity.z = move_dir.z * speed + enemy.knockback.z;
            enemy.knockback *= (-10.0 * dt).exp();
            if enemy.knockback.length_squared() < 0.01 {
                enemy.knockback = Vec3::ZERO;
            }

            let he = enemy.half_extents();
            let mut center = resolve_overlaps(enemy.center(), he, solid_blocks);
            let prev_center = center;
            let grounded = if let Some(desired_y) = fish_swim_target_y {
                enemy.velocity.y = ((desired_y - enemy.position.y) * 4.5).clamp(-3.5, 3.5);
                false
            } else {
                let ground_hit = sweep_world(center, Vec3::new(0.0, -0.14, 0.0), he, solid_blocks)
                    .filter(|h| h.normal.y > 0.55);
                let g = ground_hit.is_some() && enemy.velocity.y <= 0.5;
                if let Some(gh) = ground_hit {
                    if g {
                        let horiz = Vec3::new(enemy.velocity.x, 0.0, enemy.velocity.z);
                        let hs = horiz.length();
                        if gh.normal.y < 0.999 && hs > 1e-4 {
                            let along = Vec3::new(
                                horiz.x,
                                -(horiz.x * gh.normal.x + horiz.z * gh.normal.z) / gh.normal.y,
                                horiz.z,
                            );
                            enemy.velocity = along.normalize_or_zero() * hs;
                        } else {
                            enemy.velocity.y = 0.0;
                        }
                    }
                }
                if !g {
                    enemy.velocity.y = (enemy.velocity.y - 20.0 * dt).max(-20.0);
                }
                g
            };
            let (moved_c, mut moved_v) = step_slide_move(
                center,
                enemy.velocity,
                he,
                0.55,
                grounded,
                dt,
                solid_blocks,
            );
            center = moved_c;
            if fish_swim_target_y.is_none() {
                let probe = if grounded { 0.24 } else { 0.05 };
                if grounded || moved_v.y <= 0.15 {
                    if let Some(hit) = sweep_world(center, Vec3::new(0.0, -probe, 0.0), he, solid_blocks)
                    {
                        if hit.normal.y > 0.55 {
                            center.y += -probe * hit.fraction;
                            moved_v.y = 0.0;
                        }
                    }
                }
            }
            center = resolve_overlaps(center, he, solid_blocks);
            enemy.velocity = moved_v;
            enemy.position = center - Vec3::new(0.0, he.y, 0.0);

            if enemy.ai_state == EnemyAiState::Patrol && speed > 0.1 {
                let hm = Vec3::new(center.x - prev_center.x, 0.0, center.z - prev_center.z).length();
                if hm < speed * dt * 0.25 {
                    enemy.patrol_dir = -enemy.patrol_dir;
                }
            }
        }

        self.projectiles.extend(spawned_bolts);
        for (pid, dmg, push, label) in melee_hits {
            self.apply_damage_to_player(pid, None, dmg, push, label);
        }
        for (kind, _pos) in fish_events {
            self.push_event(NetEventKind::FishEvent { kind });
        }
    }

    fn raycast_enemy(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Option<(usize, f32, Vec3)> {
        let mut best: Option<(usize, f32, Vec3)> = None;
        let mut cur_t = max_t;
        for (i, e) in self.enemies.iter().enumerate() {
            if !e.is_targetable() {
                continue;
            }
            let c = e.center();
            let he = e.half_extents();
            if let Some((t, _)) = ray_aabb(origin, dir, c - he, c + he, cur_t) {
                cur_t = t;
                best = Some((i, t, origin + dir * t));
            }
        }
        best
    }

    fn raycast_all_enemies(&self, origin: Vec3, dir: Vec3, max_t: f32) -> Vec<(usize, f32)> {
        let mut out = Vec::new();
        for (i, e) in self.enemies.iter().enumerate() {
            if !e.is_targetable() {
                continue;
            }
            let c = e.center();
            let he = e.half_extents();
            if let Some((t, _)) = ray_aabb(origin, dir, c - he, c + he, max_t) {
                out.push((i, t));
            }
        }
        out
    }

    fn damage_enemy(
        &mut self,
        idx: usize,
        attacker_id: u32,
        damage: i32,
        knockback: Vec3,
        weapon_label: &str,
    ) {
        if idx >= self.enemies.len() || !self.enemies[idx].is_targetable() || damage <= 0 {
            return;
        }
        let mut died = false;
        let mut overkill = false;
        let enemy_kind;
        let mut death_pos = Vec3::ZERO;
        let enemy_label;
        {
            let e = &mut self.enemies[idx];
            enemy_kind = e.kind;
            e.hp -= damage;
            e.hit_flash = 1.0;
            e.knockback += knockback;
            e.ai_state = EnemyAiState::Chase;
            enemy_label = e.kind.label().to_string();
            if e.hp <= 0 {
                e.alive = false;
                died = true;
                overkill = e.hp <= -20 || damage >= 75;
                death_pos = e.center();
            }
        }
        if died {
            if enemy_kind == EnemyKind::Fish {
                self.push_event(NetEventKind::FishEvent { kind: 2 });
            }
            if overkill {
                self.push_event(NetEventKind::Gibs {
                    pos: death_pos.to_array(),
                    count: 14,
                });
            }
        }
        if attacker_id != 0 {
            if let Some(ap) = self.players.get_mut(&attacker_id) {
                ap.hit_marker_timer = 0.18;
                ap.hit_marker_crit = died;
                if died {
                    ap.frags += 1;
                }
            }
            if died {
                let killer_name = self
                    .players
                    .get(&attacker_id)
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| "Gracz".into());
                self.push_event(NetEventKind::KillFeed {
                    killer: killer_name,
                    victim: enemy_label,
                    weapon: weapon_label.to_string(),
                });
            }
        }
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
        if amount <= 0 {
            return;
        }
        if let Some(aid) = attacker_id {
            if self.is_friendly(aid, victim_id) {
                return;
            }
        }
        let mut died = false;
        let mut overkill = false;
        let victim_airborne;
        let mut drop_pos = Vec3::ZERO;
        let mut drop_weapon = WeaponKind::Shotgun;
        let mut victim_name = String::new();
        if let Some(vp) = self.players.get_mut(&victim_id) {
            if !vp.alive {
                return;
            }
            victim_airborne = !vp.player.grounded && vp.player.velocity.y.abs() > 2.2;
            vp.player.velocity += knockback;
            if knockback.y > 1.5 {
                vp.player.grounded = false;
            }
            let absorb = (amount / 2).min(vp.armor);
            vp.armor -= absorb;
            let raw_hp = vp.hp - (amount - absorb);
            vp.hp = raw_hp.max(0);
            vp.damage_flash = 0.45;
            if vp.hp <= 0 {
                vp.alive = false;
                vp.respawn_timer = self.config.respawn_delay;
                vp.deaths += 1;
                died = true;
                overkill = raw_hp <= -20 || weapon_label.contains("Rocket") || weapon_label.contains("Railgun");
                drop_pos = vp.player.center;
                drop_weapon = vp.weapon;
                victim_name = vp.name.clone();
            }
        } else {
            return;
        }

        if died {
            self.drop_carried_flag(victim_id);
            self.backpacks.push(ArenaBackpackDrop {
                position: drop_pos - Vec3::Y * 0.25,
                weapon: drop_weapon,
                ttl: 20.0,
            });
            if overkill {
                self.push_event(NetEventKind::Gibs {
                    pos: drop_pos.to_array(),
                    count: 14,
                });
            }
        }

        let attacker_name = attacker_id
            .and_then(|aid| self.players.get(&aid).map(|p| p.name.clone()));

        let mut scored_team: Option<u8> = None;
        let mut medal: Option<String> = None;
        if let Some(aid) = attacker_id {
            if aid != victim_id {
                if let Some(ap) = self.players.get_mut(&aid) {
                    ap.hit_marker_timer = 0.22;
                    ap.hit_marker_crit = died;
                    if died {
                        ap.frags += 1;
                        if ap.team == 1 || ap.team == 2 {
                            scored_team = Some(ap.team);
                        }
                        ap.multi_kill = if ap.multi_kill_timer > 0.0 {
                            ap.multi_kill + 1
                        } else {
                            1
                        };
                        ap.multi_kill_timer = 4.5;
                        let is_revenge = ap.killed_by_id == Some(victim_id);
                        if is_revenge {
                            ap.killed_by_id = None;
                        }
                        medal = if victim_airborne {
                            Some("W POWIETRZU! (Mid-Air)".to_string())
                        } else if ap.multi_kill == 2 {
                            Some("PODWÓJNE ZABÓJSTWO!".to_string())
                        } else if ap.multi_kill == 3 {
                            Some("POTRÓJNE ZABÓJSTWO!".to_string())
                        } else if ap.multi_kill >= 4 {
                            Some(format!("SZAŁ ZABIJANIA x{}!", ap.multi_kill))
                        } else if is_revenge {
                            Some("ZEMSTA!".to_string())
                        } else {
                            None
                        };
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
        if self.config.mode == MatchMode::TeamDeathmatch {
            if let Some(t) = scored_team {
                self.team_scores[(t - 1) as usize] += 1;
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
                vp.killed_by_id = attacker_id.filter(|&aid| aid != victim_id);
            }
            if let Some(aid) = attacker_id {
                if aid != victim_id {
                    self.push_event(NetEventKind::FragScored {
                        killer_id: aid,
                        medal,
                    });
                }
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
                    team: p.team,
                    is_bot: p.is_bot,
                }
            })
            .collect();

        let backpacks: Vec<NetBackpackDrop> = self
            .backpacks
            .iter()
            .map(|b| NetBackpackDrop {
                position: b.position.to_array(),
                weapon: weapon_index(b.weapon) as u8,
            })
            .collect();
        let flags: Vec<NetFlagState> = self
            .flags
            .iter()
            .map(|f| NetFlagState {
                team: f.team,
                position: f.pos.to_array(),
                at_base: f.at_base,
                carrier_id: f.carrier_id,
            })
            .collect();
        let vote_options: Vec<MapVoteOption> = if self.match_state == MatchState::Intermission {
            self.vote_candidates
                .iter()
                .enumerate()
                .map(|(oi, (fname, mname))| {
                    let votes = self
                        .players
                        .values()
                        .filter(|p| !p.is_bot && p.my_vote == Some(oi as u8))
                        .count();
                    MapVoteOption {
                        filename: fname.clone(),
                        map_name: mname.clone(),
                        votes,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };

        let projs: Vec<NetProjectile> = self
            .projectiles
            .iter()
            .map(|pr| NetProjectile {
                pos: pr.position.to_array(),
                kind: pr.kind,
            })
            .collect();
        let pickups_active: Vec<bool> = self.pickups.iter().map(|p| p.active).collect();
        let destructibles_alive: Vec<bool> = self.destructibles.iter().map(|d| d.alive).collect();
        let mover_progress: Vec<f32> = self.movers.iter().map(|m| m.progress).collect();
        let mover_angles: Vec<f32> = self.movers.iter().map(|m| m.angle).collect();
        let events: Vec<NetEvent> = self.recent_events.iter().map(|(_, ev)| ev.clone()).collect();

        let mut packets = Vec::with_capacity(self.players.len());
        let enemies: Vec<NetEnemyState> = self
            .enemies
            .iter()
            .map(|e| NetEnemyState {
                position: e.position.to_array(),
                yaw: e.yaw,
                alive: e.alive,
                hit_flash: e.hit_flash > 0.2,
                attacking: e.attack_anim_timer > 0.05,
                moving: e.velocity.x.abs() + e.velocity.z.abs() > 0.25,
                emerge_progress: e.emerge_progress,
            })
            .collect();
        for sp in self.players.values() {
            if sp.is_bot {
                continue;
            }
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
                    team: sp.team,
                    killed_by_id: sp.killed_by_id,
                    my_vote: sp.my_vote,
                },
                players: remotes.clone(),
                projectiles: projs.clone(),
                pickups_active: pickups_active.clone(),
                destructibles_alive: destructibles_alive.clone(),
                enemies: enemies.clone(),
                mover_progress: mover_progress.clone(),
                mover_angles: mover_angles.clone(),
                backpacks: backpacks.clone(),
                flags: flags.clone(),
                team_scores: self.team_scores,
                vote_options: vote_options.clone(),
                events: events.clone(),
            };
            packets.push((sp.addr, ServerMsg::Snapshot(Box::new(snap))));
        }
        packets
    }

    fn begin_intermission(&mut self, winner_label: String, winner_score: i32) {
        self.match_state = MatchState::Intermission;
        self.intermission_timer = 10.0;
        for p in self.players.values_mut() {
            p.my_vote = None;
        }
        let all_maps = self.list_maps();
        let mut cands: Vec<(String, String)> = Vec::new();
        for m in all_maps.iter().filter(|m| !m.active) {
            if cands.len() < 3 {
                cands.push((m.filename.clone(), m.level_name.clone()));
            }
        }
        for m in all_maps {
            if cands.len() >= 3 {
                break;
            }
            if !cands.iter().any(|c| c.0 == m.filename) {
                cands.push((m.filename, m.level_name));
            }
        }
        self.vote_candidates = cands;

        let rotate_next = self.current_round >= self.config.rounds_per_map;
        let next_txt = if rotate_next {
            "zmiana mapy za 10s (głosuj [1-3]!)".to_string()
        } else {
            format!(
                "kolejna runda ({}/{}) za 10s",
                self.current_round + 1,
                self.config.rounds_per_map
            )
        };
        let unit = if self.config.mode.is_team_based() { "pkt" } else { "fragów" };
        let win_msg = format!("Koniec rundy! Wygrywa {winner_label} ({winner_score} {unit}) — {next_txt}");
        self.push_event(NetEventKind::Announcement { text: win_msg.clone() });
        self.log_line(win_msg);
    }

    fn advance_to_voted_or_next_map(&mut self) {
        if !self.vote_candidates.is_empty() {
            let mut counts = vec![0usize; self.vote_candidates.len()];
            for p in self.players.values().filter(|p| !p.is_bot) {
                if let Some(vi) = p.my_vote {
                    if let Some(c) = counts.get_mut(vi as usize) {
                        *c += 1;
                    }
                }
            }
            if let Some((best_i, &best_v)) = counts.iter().enumerate().max_by_key(|(_, &c)| c) {
                if best_v > 0 {
                    let target = self.vote_candidates[best_i].0.clone();
                    let _ = self.switch_map(&target);
                    return;
                }
            }
        }
        self.next_map();
    }

    fn drop_carried_flag(&mut self, carrier_pid: u32) {
        let mut pending = Vec::new();
        for flag in &mut self.flags {
            if flag.carrier_id == Some(carrier_pid) {
                flag.carrier_id = None;
                flag.at_base = false;
                flag.drop_timer = 25.0;
                if let Some(sp) = self.players.get(&carrier_pid) {
                    flag.pos = sp.player.center;
                    let fname = if flag.team == 1 { "CZERWONĄ" } else { "NIEBIESKĄ" };
                    pending.push(NetEventKind::FlagEvent {
                        text: format!("{} upuścił {} flagę!", sp.name, fname),
                        team: flag.team,
                    });
                }
            }
        }
        for ev in pending {
            self.push_event(ev);
        }
    }

    fn step_ctf(&mut self, dt: f32) {
        let mut events_out: Vec<NetEventKind> = Vec::new();
        let mut score_for_team: Option<(u8, u32, String)> = None;

        for fi in 0..self.flags.len() {
            if let Some(cid) = self.flags[fi].carrier_id {
                if let Some(cp) = self.players.get(&cid).filter(|p| p.alive) {
                    self.flags[fi].pos = cp.player.center;
                } else {
                    self.flags[fi].carrier_id = None;
                    self.flags[fi].at_base = false;
                    self.flags[fi].drop_timer = 25.0;
                }
            } else if !self.flags[fi].at_base {
                self.flags[fi].drop_timer -= dt;
                if self.flags[fi].drop_timer <= 0.0 {
                    self.flags[fi].pos = self.flags[fi].base_pos;
                    self.flags[fi].at_base = true;
                    let fname = if self.flags[fi].team == 1 { "CZERWONA" } else { "NIEBIESKA" };
                    events_out.push(NetEventKind::FlagEvent {
                        text: format!("Flaga {fname} wróciła do bazy!"),
                        team: self.flags[fi].team,
                    });
                }
            }
        }

        let live_players: Vec<(u32, String, u8, Vec3)> = self
            .players
            .values()
            .filter(|p| p.alive && (p.team == 1 || p.team == 2))
            .map(|p| (p.id, p.name.clone(), p.team, p.player.center))
            .collect();

        for (pid, pname, pteam, ppos) in live_players {
            for fi in 0..self.flags.len() {
                if self.flags[fi].carrier_id.is_some() {
                    continue;
                }
                if self.flags[fi].pos.distance(ppos) >= 1.5 {
                    continue;
                }
                if self.flags[fi].team != pteam {
                    self.flags[fi].carrier_id = Some(pid);
                    self.flags[fi].at_base = false;
                    let fname = if self.flags[fi].team == 1 { "CZERWONĄ" } else { "NIEBIESKĄ" };
                    events_out.push(NetEventKind::FlagEvent {
                        text: format!("{pname} przejął {fname} flagę!"),
                        team: pteam,
                    });
                } else if !self.flags[fi].at_base {
                    self.flags[fi].pos = self.flags[fi].base_pos;
                    self.flags[fi].at_base = true;
                    let fname = if self.flags[fi].team == 1 { "CZERWONĄ" } else { "NIEBIESKĄ" };
                    events_out.push(NetEventKind::FlagEvent {
                        text: format!("{pname} odzyskał {fname} flagę!"),
                        team: pteam,
                    });
                } else {
                    for efi in 0..self.flags.len() {
                        if efi != fi && self.flags[efi].carrier_id == Some(pid) {
                            self.flags[efi].carrier_id = None;
                            self.flags[efi].at_base = true;
                            self.flags[efi].pos = self.flags[efi].base_pos;
                            score_for_team = Some((pteam, pid, pname.clone()));
                        }
                    }
                }
            }
        }

        if let Some((t, pid, pname)) = score_for_team {
            self.team_scores[(t - 1) as usize] += 5;
            if let Some(sp) = self.players.get_mut(&pid) {
                sp.frags += 5;
            }
            let tname = if t == 1 { "CZERWONI" } else { "NIEBIESCY" };
            events_out.push(NetEventKind::FlagEvent {
                text: format!("★ {pname} ZDOBYŁ FLAGĘ! (+5 pkt dla {tname})"),
                team: t,
            });
            events_out.push(NetEventKind::FragScored {
                killer_id: pid,
                medal: Some("ZDOBYTA FLAGA! (+5)".to_string()),
            });
        }

        for ev in events_out {
            self.push_event(ev);
        }
    }

    fn sync_bots(&mut self) {
        let wanted_bots = self
            .config
            .bot_count
            .min(self.config.max_players.saturating_sub(self.players.values().filter(|p| !p.is_bot).count()));
        let cur_bots: Vec<u32> = self
            .players
            .values()
            .filter(|p| p.is_bot)
            .map(|p| p.id)
            .collect();
        if cur_bots.len() > wanted_bots {
            for bid in cur_bots.into_iter().skip(wanted_bots) {
                self.drop_carried_flag(bid);
                self.players.remove(&bid);
            }
            return;
        }
        const BOT_NAMES: [&str; 11] = [
            "Ranger_Bot",
            "DoomGuy_Bot",
            "Visor_Bot",
            "Sarge_Bot",
            "Crash_Bot",
            "Mynx_Bot",
            "Klesk_Bot",
            "Bitter_Bot",
            "Grunt_Bot",
            "Orbb_Bot",
            "Anarki_Bot",
        ];
        for k in cur_bots.len()..wanted_bots {
            let pid = self.next_player_id;
            self.next_player_id += 1;
            let assigned_team = self.assign_team();
            let color_idx = match assigned_team {
                1 => 0,
                2 => 1,
                _ => ((k + 2) % PLAYER_COLORS.len()) as u8,
            };
            let dummy_addr = SocketAddr::new(
                std::net::IpAddr::V4(std::net::Ipv4Addr::new(127, 0, 0, 2)),
                (50000 + (pid as u16) % 10000).max(1),
            );
            let bot = ServerPlayer {
                id: pid,
                addr: dummy_addr,
                name: BOT_NAMES[k % BOT_NAMES.len()].to_string(),
                color_idx,
                player: Player::from_spawn(Vec3::ZERO),
                hp: 75,
                armor: 0,
                alive: true,
                respawn_timer: 0.0,
                killed_by: String::new(),
                killed_by_id: None,
                team: assigned_team,
                is_bot: true,
                bot_think_timer: 0.0,
                bot_strafe_dir: if k % 2 == 0 { 1.0 } else { -1.0 },
                bot_target_pt: None,
                multi_kill: 0,
                multi_kill_timer: 0.0,
                my_vote: None,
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
                ping_ms: (12 + (k * 7) % 28) as u16,
                yaw: 0.0,
                pitch: 0.0,
                model_hash: 0,
                model_bytes: 0,
                model_name: String::new(),
                wanted_model_hash: 0,
                model_retry_timer: 99.0,
                last_input: ClientInputPacket {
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
                },
                prev_use_held: false,
                last_heard_secs: self.server_time,
            };
            self.players.insert(pid, bot);
            self.spawn_player_entity(pid);
        }
    }

    fn step_bots(&mut self, dt: f32) {
        let bot_ids: Vec<u32> = self
            .players
            .values()
            .filter(|p| p.is_bot && p.alive)
            .map(|p| p.id)
            .collect();
        if bot_ids.is_empty() {
            return;
        }
        let team_based = self.config.mode.is_team_based();
        let instagib = self.config.mode == MatchMode::Instagib;
        let mut rng = self.rng_state;
        let mut next_r = || -> f32 {
            rng = rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((rng >> 16) as f32) / 65536.0 - 0.5
        };
        let blocks = &self.level_blocks_static;
        let targets_snap: Vec<(u32, u8, Vec3)> = self
            .players
            .values()
            .filter(|p| p.alive)
            .map(|p| (p.id, p.team, p.player.center))
            .collect();
        let enemy_targets: Vec<Vec3> = self
            .enemies
            .iter()
            .filter(|e| e.is_targetable())
            .map(|e| e.center())
            .collect();
        let active_pickups: Vec<Vec3> = self
            .pickups
            .iter()
            .filter(|p| p.active)
            .map(|p| p.position)
            .collect();
        let spawns: Vec<Vec3> = self.spawn_points.iter().map(|s| s.0).collect();

        for bid in bot_ids {
            let (b_pos, b_eye, b_team, b_yaw, b_unlocked, b_clips, b_dash_cd, mut think_t, mut strafe, mut wp_opt) = {
                let Some(bp) = self.players.get(&bid) else {
                    continue;
                };
                (
                    bp.player.center,
                    bp.player.eye_position(),
                    bp.team,
                    bp.yaw,
                    bp.unlocked_weapons,
                    bp.clips,
                    bp.dash_cooldown,
                    bp.bot_think_timer - dt,
                    bp.bot_strafe_dir,
                    bp.bot_target_pt,
                )
            };

            let mut best_enemy: Option<(Vec3, f32)> = None;
            for &(tid, tteam, tpos) in &targets_snap {
                if tid == bid || (team_based && b_team != 0 && b_team == tteam) {
                    continue;
                }
                let d = b_eye.distance(tpos);
                if d < 22.0 {
                    let dir = (tpos - b_eye).normalize_or(Vec3::Z);
                    if raycast_solid_blocks(b_eye, dir, d, blocks).is_none()
                        && best_enemy.is_none_or(|(_, bd)| d < bd)
                    {
                        best_enemy = Some((tpos, d));
                    }
                }
            }
            if best_enemy.is_none() {
                for &ep in &enemy_targets {
                    let d = b_eye.distance(ep);
                    if d < 16.0 {
                        let dir = (ep - b_eye).normalize_or(Vec3::Z);
                        if raycast_solid_blocks(b_eye, dir, d, blocks).is_none()
                            && best_enemy.is_none_or(|(_, bd)| d < bd)
                        {
                            best_enemy = Some((ep, d));
                        }
                    }
                }
            }

            if think_t <= 0.0 {
                think_t = 0.65 + (next_r() + 0.5) * 0.5;
                if next_r() > 0.1 {
                    strafe = -strafe;
                }
                let mut goal = None;
                if self.config.mode == MatchMode::CaptureTheFlag && b_team != 0 {
                    let carrying = self.flags.iter().any(|f| f.carrier_id == Some(bid));
                    if carrying {
                        goal = self.flags.iter().find(|f| f.team == b_team).map(|f| f.base_pos);
                    } else {
                        goal = self.flags.iter().find(|f| f.team != b_team).map(|f| f.pos);
                    }
                }
                if goal.is_none() && !active_pickups.is_empty() && wp_opt.is_none_or(|w| w.distance(b_pos) < 1.8) {
                    let idx = (((next_r() + 0.5) * active_pickups.len() as f32) as usize)
                        .min(active_pickups.len() - 1);
                    goal = Some(active_pickups[idx]);
                }
                if goal.is_none() && !spawns.is_empty() && wp_opt.is_none_or(|w| w.distance(b_pos) < 1.8) {
                    let idx = (((next_r() + 0.5) * spawns.len() as f32) as usize)
                        .min(spawns.len() - 1);
                    goal = Some(spawns[idx]);
                }
                if let Some(g) = goal {
                    wp_opt = Some(g);
                }
            }

            let weapon_choice: u8 = if instagib {
                3
            } else if b_unlocked[3] && b_clips[3] > 0 {
                3
            } else if b_unlocked[2] && b_clips[2] > 0 {
                2
            } else if b_unlocked[1] && b_clips[1] > 0 {
                1
            } else {
                0
            };

            let sway_yaw = (self.server_time * 3.1 + bid as f32 * 1.7).sin() * 0.21 + next_r() * 0.16;
            let sway_pitch = (self.server_time * 2.4 + bid as f32).cos() * 0.10;
            let turn_toward = |cur: f32, desired: f32, max_step: f32| -> (f32, f32) {
                let mut diff = (desired - cur).rem_euclid(std::f32::consts::TAU);
                if diff > std::f32::consts::PI {
                    diff -= std::f32::consts::TAU;
                }
                let next = cur + diff.clamp(-max_step, max_step);
                (next, diff.abs())
            };
            let max_turn = 2.6 * dt;
            let (target_yaw, target_pitch, forward, right, firing) =
                if let Some((tpos, dist)) = best_enemy {
                    let to = tpos - b_eye;
                    let flat_len = Vec3::new(to.x, 0.0, to.z).length().max(0.01);
                    let ideal_yaw = to.x.atan2(-to.z) + sway_yaw;
                    let (new_yaw, yaw_err) = turn_toward(b_yaw, ideal_yaw, max_turn);
                    let tpitch = ((to.y / flat_len).atan() + sway_pitch).clamp(-0.9, 0.9);
                    let fwd = if dist > 6.5 { 0.72 } else { 0.0 };
                    let burst_ok = (self.server_time * 1.4 + bid as f32 * 0.9).sin() > -0.22;
                    let firing = dist < 20.0 && yaw_err < 0.22 && burst_ok;
                    (new_yaw, tpitch, fwd, strafe * 0.42, firing)
                } else if let Some(wp) = wp_opt {
                    let to = wp - b_pos;
                    let (new_yaw, _) = turn_toward(b_yaw, to.x.atan2(-to.z), max_turn * 1.35);
                    (new_yaw, 0.0, 0.78, strafe * 0.15, false)
                } else {
                    (b_yaw + dt * 1.0, 0.0, 0.60, strafe * 0.2, false)
                };

            let fwd_dir = Vec3::new(target_yaw.sin(), 0.0, -target_yaw.cos());
            let wall_ahead = raycast_solid_blocks(b_pos, fwd_dir, 1.1, blocks).is_some();
            let jump_held = wall_ahead || (best_enemy.is_some() && next_r() > 0.48);
            let _ = b_dash_cd;
            let dash = false;

            if let Some(bp) = self.players.get_mut(&bid) {
                bp.bot_think_timer = think_t;
                bp.bot_strafe_dir = strafe;
                bp.bot_target_pt = wp_opt;
                bp.last_input = ClientInputPacket {
                    seq: bp.last_input.seq.wrapping_add(1),
                    forward,
                    right: if wall_ahead { strafe } else { right },
                    jump_held,
                    crouch_held: false,
                    yaw: target_yaw,
                    pitch: target_pitch,
                    weapon: weapon_choice,
                    firing,
                    reload: b_clips[weapon_choice as usize] == 0,
                    dash,
                    use_pressed: false,
                };
            }
        }
        self.rng_state = rng;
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
