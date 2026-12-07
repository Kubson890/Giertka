use serde::{Deserialize, Serialize};

use super::config::MatchMode;
use crate::level::textures::TextureKind;

pub const DEFAULT_GAME_PORT: u16 = 27960;
pub const DEFAULT_HTTP_PORT: u16 = 27961;
pub const MAP_CHUNK_SIZE: usize = 960;
pub const MODEL_CHUNK_SIZE: usize = 960;
pub const MAX_CUSTOM_MODEL_BYTES: usize = 10 * 1024 * 1024;
pub const MAX_MODEL_RIG_BYTES: usize = 64 * 1024;
pub const PROTOCOL_VERSION: u32 = 1;

const MODEL_BUNDLE_MAGIC: &[u8; 4] = b"GKMD";

pub fn encode_model_bundle(glb_bytes: &[u8], rig_json: &[u8]) -> Result<Vec<u8>, String> {
    if glb_bytes.len() > MAX_CUSTOM_MODEL_BYTES {
        return Err(format!(
            "Model przekracza limit 10 MB ({} B)",
            glb_bytes.len()
        ));
    }
    if rig_json.len() > MAX_MODEL_RIG_BYTES {
        return Err("Plik kości .rig.json jest zbyt duży".into());
    }
    let mut out = Vec::with_capacity(12 + rig_json.len() + glb_bytes.len());
    out.extend_from_slice(MODEL_BUNDLE_MAGIC);
    out.extend_from_slice(&(rig_json.len() as u32).to_le_bytes());
    out.extend_from_slice(&(glb_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(rig_json);
    out.extend_from_slice(glb_bytes);
    Ok(out)
}

pub fn decode_model_bundle(bundle: &[u8]) -> Result<(&[u8], &[u8]), String> {
    if bundle.len() < 12 || &bundle[0..4] != MODEL_BUNDLE_MAGIC {
        return Err("Nieprawidłowy nagłówek paczki modelu GKMD".into());
    }
    let rig_len = u32::from_le_bytes(bundle[4..8].try_into().unwrap()) as usize;
    let glb_len = u32::from_le_bytes(bundle[8..12].try_into().unwrap()) as usize;
    if rig_len > MAX_MODEL_RIG_BYTES || glb_len > MAX_CUSTOM_MODEL_BYTES || glb_len < 20 {
        return Err("Model przekracza limit 10 MB lub ma zły rozmiar".into());
    }
    let expected = 12 + rig_len + glb_len;
    if bundle.len() != expected {
        return Err("Uszkodzona długość paczki modelu".into());
    }
    let rig_slice = &bundle[12..12 + rig_len];
    let glb_slice = &bundle[12 + rig_len..expected];
    if &glb_slice[0..4] != b"glTF" {
        return Err("Paczka nie zawiera prawidłowego pliku GLB (glTF 2.0)".into());
    }
    Ok((glb_slice, rig_slice))
}

pub const PLAYER_COLORS: [(&str, TextureKind, [u8; 3]); 7] = [
    ("Czerwony", TextureKind::CrimsonPortal, [235, 70, 65]),
    ("Niebieski", TextureKind::PlasmaCore, [75, 175, 255]),
    ("Złoty", TextureKind::GoldRune, [245, 200, 65]),
    ("Szmaragdowy", TextureKind::ButtonPadGreen, [75, 230, 125]),
    ("Fioletowy", TextureKind::PlasmaViolet, [195, 95, 255]),
    ("Pomarańczowy", TextureKind::Lava, [255, 145, 50]),
    ("Stalowy", TextureKind::SteelPlates, [185, 200, 215]),
];

pub fn player_color_tex(color_idx: u8) -> u32 {
    PLAYER_COLORS
        .get(color_idx as usize)
        .unwrap_or(&PLAYER_COLORS[1])
        .1 as u32
}

pub fn player_color_rgb(color_idx: u8) -> [u8; 3] {
    PLAYER_COLORS
        .get(color_idx as usize)
        .unwrap_or(&PLAYER_COLORS[1])
        .2
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerInfo {
    pub protocol: u32,
    pub server_name: String,
    pub motd: String,
    pub map_file: String,
    pub map_name: String,
    pub mode: MatchMode,
    pub players: usize,
    pub max_players: usize,
    pub frag_limit: i32,
    pub time_remaining: f32,
    #[serde(default = "default_true")]
    pub allow_custom_models: bool,
}

fn default_true() -> bool {
    true
}

fn default_one_u32() -> u32 {
    1
}

fn default_max_players() -> usize {
    12
}

fn default_unlocked_weapons() -> [bool; 4] {
    [true, false, false, false]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PublicMatchInfo {
    pub server_name: String,
    pub motd: String,
    pub mode: MatchMode,
    pub frag_limit: i32,
    pub time_limit_secs: f32,
    pub gravity_scale: f32,
    #[serde(default = "default_true")]
    pub allow_custom_models: bool,
    #[serde(default = "default_one_u32")]
    pub rounds_per_map: u32,
    #[serde(default = "default_max_players")]
    pub max_players: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchState {
    Playing,
    Intermission,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClientInputPacket {
    pub seq: u32,
    pub forward: f32,
    pub right: f32,
    pub jump_held: bool,
    pub crouch_held: bool,
    pub yaw: f32,
    pub pitch: f32,
    pub weapon: u8,
    pub firing: bool,
    pub reload: bool,
    pub dash: bool,
    pub use_pressed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClientMsg {
    Ping { nonce: u64 },
    Join {
        protocol: u32,
        name: String,
        color_idx: u8,
        #[serde(default)]
        model_hash: u64,
        #[serde(default)]
        model_name: String,
        #[serde(default)]
        model_bytes: usize,
    },
    RequestMapChunk {
        map_hash: u64,
        offset: usize,
    },
    ModelUploadChunk {
        model_hash: u64,
        model_name: String,
        offset: usize,
        total_len: usize,
        data: Vec<u8>,
    },
    RequestModelChunk {
        model_hash: u64,
        offset: usize,
    },
    UpdatePing(u16),
    Input(ClientInputPacket),
    Chat {
        text: String,
    },
    VoteMap {
        option_idx: u8,
    },
    Disconnect,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalPlayerNetState {
    pub center: [f32; 3],
    pub velocity: [f32; 3],
    pub grounded: bool,
    pub hp: i32,
    pub armor: i32,
    pub alive: bool,
    pub respawn_timer: f32,
    pub killed_by: String,
    pub weapon: u8,
    pub reload_timer: f32,
    pub reload_total: f32,
    pub clips: [i32; 4],
    pub reserve: [i32; 4],
    pub dash_cooldown: f32,
    pub dash_timer: f32,
    pub quad_timer: f32,
    pub haste_timer: f32,
    pub keys: [bool; 3],
    #[serde(default = "default_unlocked_weapons")]
    pub unlocked_weapons: [bool; 4],
    pub damage_flash: f32,
    pub hit_marker_timer: f32,
    pub hit_marker_crit: bool,
    pub frags: i32,
    pub deaths: i32,
    #[serde(default)]
    pub team: u8,
    #[serde(default)]
    pub killed_by_id: Option<u32>,
    #[serde(default)]
    pub my_vote: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemotePlayerState {
    pub id: u32,
    pub name: String,
    pub color_idx: u8,
    pub center: [f32; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub crouching: bool,
    pub alive: bool,
    pub weapon: u8,
    pub reload_frac: f32,
    pub muzzle_flash: f32,
    pub quad: bool,
    pub haste: bool,
    pub frags: i32,
    pub deaths: i32,
    #[serde(default)]
    pub ping_ms: u16,
    #[serde(default)]
    pub model_hash: u64,
    #[serde(default)]
    pub model_bytes: usize,
    #[serde(default)]
    pub model_name: String,
    #[serde(default)]
    pub team: u8,
    #[serde(default)]
    pub is_bot: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetBackpackDrop {
    pub position: [f32; 3],
    pub weapon: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetFlagState {
    pub team: u8, // 1 = Red, 2 = Blue
    pub position: [f32; 3],
    pub at_base: bool,
    pub carrier_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapVoteOption {
    pub filename: String,
    pub map_name: String,
    pub votes: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetProjectile {
    pub pos: [f32; 3],
    pub kind: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetEnemyState {
    pub position: [f32; 3],
    pub yaw: f32,
    pub alive: bool,
    pub hit_flash: bool,
    pub attacking: bool,
    pub moving: bool,
    pub emerge_progress: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum NetEventKind {
    Shot {
        shooter_id: u32,
        weapon: u8,
        origin: [f32; 3],
        end: [f32; 3],
        quad: bool,
    },
    Explosion {
        pos: [f32; 3],
    },
    KillFeed {
        killer: String,
        victim: String,
        weapon: String,
    },
    Announcement {
        text: String,
    },
    Chat {
        sender: String,
        text: String,
        #[serde(default)]
        color_idx: Option<u8>,
        #[serde(default)]
        is_server: bool,
    },
    MapChanged {
        map_hash: u64,
        map_file: String,
        map_name: String,
        total_map_bytes: usize,
    },
    JumpPad {
        player_id: u32,
    },
    Teleport {
        player_id: u32,
    },
    Gibs {
        pos: [f32; 3],
        count: u8,
    },
    FragScored {
        killer_id: u32,
        medal: Option<String>,
    },
    PickedBackpack {
        player_id: u32,
    },
    FishEvent {
        kind: u8, // 0 = alert, 1 = bite, 2 = death
    },
    FlagEvent {
        text: String,
        team: u8,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NetEvent {
    pub id: u64,
    pub kind: NetEventKind,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerSnapshot {
    pub tick: u32,
    pub ack_input_seq: u32,
    pub map_hash: u64,
    pub map_file: String,
    pub map_name: String,
    pub match_state: MatchState,
    pub time_remaining: f32,
    pub frag_limit: i32,
    pub gravity_scale: f32,
    pub mode: MatchMode,
    #[serde(default = "default_true")]
    pub allow_custom_models: bool,
    #[serde(default = "default_one_u32")]
    pub current_round: u32,
    #[serde(default = "default_one_u32")]
    pub rounds_per_map: u32,
    pub local: LocalPlayerNetState,
    pub players: Vec<RemotePlayerState>,
    pub projectiles: Vec<NetProjectile>,
    pub pickups_active: Vec<bool>,
    #[serde(default)]
    pub destructibles_alive: Vec<bool>,
    #[serde(default)]
    pub enemies: Vec<NetEnemyState>,
    pub mover_progress: Vec<f32>,
    pub mover_angles: Vec<f32>,
    #[serde(default)]
    pub backpacks: Vec<NetBackpackDrop>,
    #[serde(default)]
    pub flags: Vec<NetFlagState>,
    #[serde(default)]
    pub team_scores: [i32; 2],
    #[serde(default)]
    pub vote_options: Vec<MapVoteOption>,
    pub events: Vec<NetEvent>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ServerMsg {
    Pong {
        nonce: u64,
        info: ServerInfo,
    },
    JoinRejected {
        reason: String,
    },
    Welcome {
        player_id: u32,
        map_hash: u64,
        map_file: String,
        map_name: String,
        total_map_bytes: usize,
        match_info: PublicMatchInfo,
    },
    MapChunk {
        map_hash: u64,
        offset: usize,
        total_len: usize,
        data: Vec<u8>,
    },
    RequestModelUpload {
        model_hash: u64,
    },
    RequestModelUploadChunks {
        model_hash: u64,
        offsets: Vec<usize>,
    },
    ModelChunk {
        model_hash: u64,
        model_name: String,
        offset: usize,
        total_len: usize,
        data: Vec<u8>,
    },
    Snapshot(Box<ServerSnapshot>),
    Kicked {
        reason: String,
    },
}
