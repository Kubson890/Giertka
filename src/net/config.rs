use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::level::Level;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchMode {
    Deathmatch,
    Instagib,
    TeamDeathmatch,
    CaptureTheFlag,
}

impl MatchMode {
    pub const ALL: [MatchMode; 4] = [
        MatchMode::Deathmatch,
        MatchMode::Instagib,
        MatchMode::TeamDeathmatch,
        MatchMode::CaptureTheFlag,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MatchMode::Deathmatch => "Deathmatch (DM)",
            MatchMode::Instagib => "Instagib Rail",
            MatchMode::TeamDeathmatch => "Team Deathmatch (TDM)",
            MatchMode::CaptureTheFlag => "Capture The Flag (CTF)",
        }
    }

    pub fn is_team_based(self) -> bool {
        matches!(self, MatchMode::TeamDeathmatch | MatchMode::CaptureTheFlag)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerConfig {
    pub server_name: String,
    pub motd: String,
    pub mode: MatchMode,
    pub max_players: usize,
    pub frag_limit: i32,
    pub time_limit_secs: f32,
    pub respawn_delay: f32,
    pub pickup_respawn_secs: f32,
    pub gravity_scale: f32,
    pub active_map: String,
    pub map_rotation: Vec<String>,
    pub rounds_per_map: u32,
    pub bot_count: usize,
    pub allow_custom_models: bool,
    pub admin_password: String,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            server_name: "Giertka OpenArena Server".to_string(),
            motd: "Witaj na arenie! LPM: Strzał | Shift: Dash | Tab: Wyniki".to_string(),
            mode: MatchMode::Deathmatch,
            max_players: 12,
            frag_limit: 20,
            time_limit_secs: 300.0,
            respawn_delay: 2.2,
            pickup_respawn_secs: 18.0,
            gravity_scale: 1.0,
            active_map: "arena.json".to_string(),
            map_rotation: vec!["arena.json".to_string(), "citadel.json".to_string()],
            rounds_per_map: 1,
            bot_count: 0,
            allow_custom_models: true,
            admin_password: String::new(),
        }
    }
}

impl ServerConfig {
    pub fn sanitize(&mut self) {
        if self.server_name.trim().is_empty() {
            self.server_name = "Giertka Arena".to_string();
        }
        self.max_players = self.max_players.clamp(2, 32);
        self.frag_limit = self.frag_limit.clamp(0, 200);
        self.time_limit_secs = self.time_limit_secs.clamp(30.0, 3600.0);
        self.respawn_delay = self.respawn_delay.clamp(0.5, 10.0);
        self.pickup_respawn_secs = self.pickup_respawn_secs.clamp(3.0, 120.0);
        self.gravity_scale = self.gravity_scale.clamp(0.25, 2.5);
        self.rounds_per_map = self.rounds_per_map.clamp(1, 50);
        self.bot_count = self.bot_count.min(self.max_players.saturating_sub(1)).min(11);
        if self.active_map.trim().is_empty() {
            self.active_map = "arena.json".to_string();
        }
    }

    pub fn load_or_create(path: &Path) -> Self {
        if let Ok(raw) = fs::read_to_string(path) {
            if let Ok(mut cfg) = serde_json::from_str::<Self>(&raw) {
                cfg.sanitize();
                return cfg;
            }
        }
        let cfg = Self::default();
        let _ = cfg.save(path);
        cfg
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, json).map_err(|e| e.to_string())
    }
}

/// Sanitizes an uploaded/selected map filename into a safe `<stem>.json` filename.
pub fn sanitize_map_filename(raw: &str) -> String {
    let base = Path::new(raw)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("custom.json");
    let stem = base.strip_suffix(".json").unwrap_or(base);
    let clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let final_stem = if clean.trim_matches('_').is_empty() {
        "custom_map"
    } else {
        clean.trim_matches('_')
    };
    format!("{final_stem}.json")
}

/// Ensures built-in arena maps exist in `maps_dir` (seeding from `seed_dir` or procedural generators).
pub fn ensure_server_maps(maps_dir: &Path, seed_dir: Option<&Path>) {
    let _ = fs::create_dir_all(maps_dir);

    let has_any = fs::read_dir(maps_dir)
        .ok()
        .map(|rd| {
            rd.flatten().any(|e| {
                e.path()
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
            })
        })
        .unwrap_or(false);

    if has_any {
        return;
    }

    // First copy any seed maps from Docker `/app/seed_maps` or `./assets/levels`
    if let Some(sd) = seed_dir {
        if let Ok(rd) = fs::read_dir(sd) {
            for entry in rd.flatten() {
                let p = entry.path();
                if p.extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                {
                    if let Some(fname) = p.file_name() {
                        let _ = fs::copy(&p, maps_dir.join(fname));
                    }
                }
            }
        }
    }

    // Guarantee arena.json and citadel.json always exist
    let arena_p = maps_dir.join("arena.json");
    if !arena_p.exists() {
        let _ = Level::default_arena().save_to_file(&arena_p);
    }
    let citadel_p = maps_dir.join("citadel.json");
    if !citadel_p.exists() {
        let _ = Level::citadel_demo().save_to_file(&citadel_p);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapSummaryInfo {
    pub filename: String,
    pub level_name: String,
    pub blocks: usize,
    pub enemies: usize,
    pub size_bytes: usize,
    pub in_rotation: bool,
    pub active: bool,
}

pub fn list_server_maps(maps_dir: &Path, cfg: &ServerConfig) -> Vec<MapSummaryInfo> {
    let mut files: Vec<PathBuf> = fs::read_dir(maps_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .and_then(|s| s.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
        })
        .collect();
    files.sort();

    files
        .into_iter()
        .filter_map(|p| {
            let filename = p.file_name()?.to_str()?.to_string();
            let bytes = fs::read(&p).ok()?;
            let lvl = serde_json::from_slice::<Level>(&bytes).ok()?;
            Some(MapSummaryInfo {
                active: filename == cfg.active_map,
                in_rotation: cfg.map_rotation.iter().any(|r| r == &filename),
                filename,
                level_name: lvl.name,
                blocks: lvl.blocks.len(),
                enemies: lvl.enemies.len(),
                size_bytes: bytes.len(),
            })
        })
        .collect()
}

pub fn hash_bytes_fnv1a(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}
