use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use glam::{Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};

use super::textures::TEX_SIZE;
use super::Vertex;
use crate::net::config::hash_bytes_fnv1a;
use crate::net::protocol::{decode_model_bundle, encode_model_bundle, MAX_CUSTOM_MODEL_BYTES};

pub const MODELS_DIR: &str = "assets/models";

static GLB_PLAYER_TEX_IDX: AtomicU32 = AtomicU32::new(0);
static PEER_TEXTURES_DIRTY: AtomicBool = AtomicBool::new(false);
static ACTIVE_MODEL_NAME: OnceLock<RwLock<String>> = OnceLock::new();
static ACTIVE_PLAYER_MODEL: OnceLock<RwLock<Option<Arc<GlbPlayerModel>>>> = OnceLock::new();
static PEER_MODELS: OnceLock<RwLock<HashMap<u64, Arc<PeerModelEntry>>>> = OnceLock::new();
static NAMED_MODEL_HASHES: OnceLock<RwLock<HashMap<String, Option<u64>>>> = OnceLock::new();

pub struct PeerModelEntry {
    pub hash: u64,
    pub name: String,
    pub model: Arc<GlbPlayerModel>,
    pub tex_idx: AtomicU32,
}

fn active_name_lock() -> &'static RwLock<String> {
    ACTIVE_MODEL_NAME.get_or_init(|| RwLock::new("player.glb".to_string()))
}

fn active_model_lock() -> &'static RwLock<Option<Arc<GlbPlayerModel>>> {
    ACTIVE_PLAYER_MODEL.get_or_init(|| {
        let name = active_name_lock()
            .read()
            .map(|g| g.clone())
            .unwrap_or_else(|_| "player.glb".to_string());
        RwLock::new(load_named_model(&name).ok().map(Arc::new))
    })
}

fn peer_models_lock() -> &'static RwLock<HashMap<u64, Arc<PeerModelEntry>>> {
    PEER_MODELS.get_or_init(|| RwLock::new(HashMap::new()))
}

fn named_hashes_lock() -> &'static RwLock<HashMap<String, Option<u64>>> {
    NAMED_MODEL_HASHES.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Loads and caches a named model from `assets/models/<filename>` into `PEER_MODELS`,
/// returning its bundle hash if present so bots or presets can render with a fixed model
/// independently of the user's locally selected active skin.
pub fn ensure_named_model_loaded(filename: &str) -> Option<u64> {
    if let Ok(cache) = named_hashes_lock().read() {
        if let Some(&cached) = cache.get(filename) {
            return cached;
        }
    }
    let gp = model_glb_path(filename);
    let mut loaded_hash = None;
    if let Ok(gb) = fs::read(&gp) {
        if gb.len() <= MAX_CUSTOM_MODEL_BYTES {
            let rig = load_rig_profile(filename).unwrap_or_default();
            if let Ok(rb) = serde_json::to_vec_pretty(&rig) {
                if let Ok(bundle) = encode_model_bundle(&gb, &rb) {
                    let hash = hash_bytes_fnv1a(&bundle);
                    let already = peer_models_lock()
                        .read()
                        .is_ok_and(|m| m.contains_key(&hash));
                    if !already {
                        if let Ok(raw) = GlbRawData::from_glb_bytes(&gb) {
                            let model = Arc::new(GlbPlayerModel::from_raw(&raw, rig));
                            let has_tex = model.texture_rgba.is_some();
                            let entry = Arc::new(PeerModelEntry {
                                hash,
                                name: filename.to_string(),
                                model,
                                tex_idx: AtomicU32::new(glb_player_tex_index()),
                            });
                            if let Ok(mut map) = peer_models_lock().write() {
                                map.insert(hash, entry);
                            }
                            if has_tex {
                                PEER_TEXTURES_DIRTY.store(true, Ordering::Release);
                            }
                            loaded_hash = Some(hash);
                        }
                    } else {
                        loaded_hash = Some(hash);
                    }
                }
            }
        }
    }
    if let Ok(mut cache) = named_hashes_lock().write() {
        cache.insert(filename.to_string(), loaded_hash);
    }
    loaded_hash
}

pub fn set_glb_player_tex_index(idx: u32) {
    GLB_PLAYER_TEX_IDX.store(idx, Ordering::Relaxed);
}

pub fn glb_player_tex_index() -> u32 {
    GLB_PLAYER_TEX_IDX.load(Ordering::Relaxed)
}

pub fn active_model_name() -> String {
    active_name_lock()
        .read()
        .map(|g| g.clone())
        .unwrap_or_else(|_| "player.glb".to_string())
}

pub fn ensure_models_dir() {
    let dir = Path::new(MODELS_DIR);
    let _ = fs::create_dir_all(dir);
    let root_legacy = Path::new("player.glb");
    let target = dir.join("player.glb");
    if root_legacy.exists() && !target.exists() {
        let _ = fs::copy(root_legacy, &target);
    }
}

pub fn model_glb_path(name: &str) -> PathBuf {
    let clean = Path::new(name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("player.glb");
    Path::new(MODELS_DIR).join(clean)
}

pub fn model_rig_path(name: &str) -> PathBuf {
    let glb_path = model_glb_path(name);
    let stem = glb_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("player");
    Path::new(MODELS_DIR).join(format!("{stem}.rig.json"))
}

pub fn list_player_models() -> Vec<String> {
    ensure_models_dir();
    let mut names = Vec::new();
    if let Ok(entries) = fs::read_dir(MODELS_DIR) {
        for entry in entries.flatten() {
            let p = entry.path();
            let is_glb = p
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("glb"));
            if is_glb {
                if let Some(fname) = p.file_name().and_then(|s| s.to_str()) {
                    names.push(fname.to_string());
                }
            }
        }
    }
    names.sort();
    names
}

pub fn load_named_model(name: &str) -> Result<GlbPlayerModel, String> {
    ensure_models_dir();
    let candidate = model_glb_path(name);
    if candidate.exists() {
        return GlbPlayerModel::load_with_sidecar(&candidate);
    }
    for fallback in [
        Path::new(MODELS_DIR).join("player.glb"),
        PathBuf::from("player.glb"),
    ] {
        if fallback.exists() {
            return GlbPlayerModel::load_with_sidecar(&fallback);
        }
    }
    Err(format!("Nie znaleziono modelu '{name}' w {MODELS_DIR}"))
}

pub fn set_active_player_model(name: &str) -> Result<(), String> {
    if let Ok(mut n) = active_name_lock().write() {
        *n = name.to_string();
    }
    let loaded = load_named_model(name)?;
    if let Ok(mut m) = active_model_lock().write() {
        *m = Some(Arc::new(loaded));
    }
    Ok(())
}

pub fn set_active_model_instance(name: &str, model: GlbPlayerModel) {
    if let Ok(mut n) = active_name_lock().write() {
        *n = name.to_string();
    }
    if let Ok(mut m) = active_model_lock().write() {
        *m = Some(Arc::new(model));
    }
}

pub fn with_active_model<R>(f: impl FnOnce(Option<&GlbPlayerModel>) -> R) -> R {
    let lock = active_model_lock();
    let guard = lock.read().expect("active player model rwlock poisoned");
    f(guard.as_deref())
}

pub fn active_model_texture_rgba() -> Option<Vec<u8>> {
    with_active_model(|m| m.and_then(|model| model.texture_rgba.clone()))
}

/// Returns `(bundle_hash, filename, bundle_bytes)` for the active local model if `<= 10 MB`.
pub fn build_active_model_bundle() -> Option<(u64, String, Vec<u8>)> {
    ensure_models_dir();
    let name = active_model_name();
    let glb_path = model_glb_path(&name);
    let glb_bytes = fs::read(&glb_path).ok()?;
    if glb_bytes.len() > MAX_CUSTOM_MODEL_BYTES {
        return None;
    }
    let rig = load_rig_profile(&name).unwrap_or_else(|| {
        with_active_model(|m| m.map(|gm| gm.rig.clone()).unwrap_or_default())
    });
    let rig_bytes = serde_json::to_vec_pretty(&rig).ok()?;
    let bundle = encode_model_bundle(&glb_bytes, &rig_bytes).ok()?;
    let hash = hash_bytes_fnv1a(&bundle);
    Some((hash, name, bundle))
}

/// Checks if a given network model hash is already loaded or cached locally in `assets/models/`.
pub fn has_model_hash(hash: u64) -> bool {
    if hash == 0 {
        return true;
    }
    if peer_models_lock()
        .read()
        .is_ok_and(|g| g.contains_key(&hash))
    {
        return true;
    }
    if let Some((active_hash, name, _)) = build_active_model_bundle() {
        if active_hash == hash {
            if let Ok(Some(active_arc)) = active_model_lock().read().map(|g| g.clone()) {
                let entry = Arc::new(PeerModelEntry {
                    hash,
                    name,
                    model: active_arc,
                    tex_idx: AtomicU32::new(glb_player_tex_index()),
                });
                if let Ok(mut map) = peer_models_lock().write() {
                    map.insert(hash, entry);
                }
            }
            return true;
        }
    }
    for fname in list_player_models() {
        let gp = model_glb_path(&fname);
        if let Ok(gb) = fs::read(&gp) {
            if gb.len() <= MAX_CUSTOM_MODEL_BYTES {
                let rig = load_rig_profile(&fname).unwrap_or_default();
                if let Ok(rb) = serde_json::to_vec_pretty(&rig) {
                    if let Ok(bundle) = encode_model_bundle(&gb, &rb) {
                        if hash_bytes_fnv1a(&bundle) == hash {
                            if let Ok(raw) = GlbRawData::from_glb_bytes(&gb) {
                                let model = Arc::new(GlbPlayerModel::from_raw(&raw, rig));
                                let has_tex = model.texture_rgba.is_some();
                                let entry = Arc::new(PeerModelEntry {
                                    hash,
                                    name: fname,
                                    model,
                                    tex_idx: AtomicU32::new(glb_player_tex_index()),
                                });
                                if let Ok(mut map) = peer_models_lock().write() {
                                    map.insert(hash, entry);
                                }
                                if has_tex {
                                    PEER_TEXTURES_DIRTY.store(true, Ordering::Release);
                                }
                                return true;
                            }
                        }
                    }
                }
            }
        }
    }
    false
}

/// Validates and registers a network-downloaded model bundle (`<= 10 MB`) locally and in `PEER_MODELS`.
pub fn register_downloaded_model(hash: u64, raw_name: &str, bundle: &[u8]) -> Result<(), String> {
    let (glb_bytes, rig_bytes) = decode_model_bundle(bundle)?;
    if glb_bytes.len() > MAX_CUSTOM_MODEL_BYTES {
        return Err("Pobrany model przekracza 10 MB".into());
    }
    let raw = GlbRawData::from_glb_bytes(glb_bytes)?;
    let rig = serde_json::from_slice::<RigProfile>(rig_bytes)
        .unwrap_or_else(|_| auto_detect_rig(&raw, None));

    ensure_models_dir();
    let base_clean: String = Path::new(raw_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("peer_model.glb")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let candidate_name = if base_clean.to_ascii_lowercase().ends_with(".glb") {
        base_clean
    } else {
        format!("{base_clean}.glb")
    };
    let dest_name = if model_glb_path(&candidate_name).exists() {
        let stem = candidate_name.trim_end_matches(".glb");
        format!("{stem}_{:06x}.glb", (hash & 0xFF_FFFF) as u32)
    } else {
        candidate_name
    };
    let _ = fs::write(model_glb_path(&dest_name), glb_bytes);
    let _ = save_rig_profile(&dest_name, &rig);

    let model = Arc::new(GlbPlayerModel::from_raw(&raw, rig));
    let entry = Arc::new(PeerModelEntry {
        hash,
        name: dest_name,
        model,
        tex_idx: AtomicU32::new(glb_player_tex_index()),
    });
    if let Ok(mut map) = peer_models_lock().write() {
        map.insert(hash, entry);
    }
    Ok(())
}

pub fn take_peer_textures_dirty() -> bool {
    PEER_TEXTURES_DIRTY.swap(false, Ordering::AcqRel)
}

/// Returns `(hash, name, rgba)` for every loaded peer custom model with an embedded texture.
pub fn peer_model_textures() -> Vec<(u64, String, Vec<u8>)> {
    let Ok(map) = peer_models_lock().read() else {
        return Vec::new();
    };
    let mut keys: Vec<u64> = map.keys().copied().collect();
    keys.sort_unstable();
    let mut out = Vec::new();
    for k in keys {
        if let Some(entry) = map.get(&k) {
            if let Some(rgba) = &entry.model.texture_rgba {
                out.push((k, entry.name.clone(), rgba.clone()));
            }
        }
    }
    out
}

pub fn set_peer_tex_index(hash: u64, idx: u32) {
    if let Ok(map) = peer_models_lock().read() {
        if let Some(entry) = map.get(&hash) {
            entry.tex_idx.store(idx, Ordering::Relaxed);
        }
    }
}

pub fn with_model_for_hash<R>(
    hash: u64,
    allow_custom: bool,
    allow_active_fallback: bool,
    f: impl FnOnce(Option<(&GlbPlayerModel, u32)>) -> R,
) -> R {
    if allow_custom && hash != 0 {
        if let Ok(map) = peer_models_lock().read() {
            if let Some(entry) = map.get(&hash) {
                let tex = if entry.model.texture_rgba.is_some() {
                    entry.tex_idx.load(Ordering::Relaxed)
                } else {
                    glb_player_tex_index()
                };
                return f(Some((&entry.model, tex)));
            }
        }
    }
    if allow_active_fallback {
        with_active_model(|opt| f(opt.map(|m| (m, glb_player_tex_index()))))
    } else {
        f(None)
    }
}

pub fn import_glb_into_models(src: &Path) -> Result<String, String> {
    ensure_models_dir();
    let raw = GlbRawData::from_file(src)?;
    let rig = auto_detect_rig(&raw, None);

    let file_name = src
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or("Nieprawidłowa nazwa pliku .glb")?;
    let safe_name: String = file_name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let final_name = if safe_name.to_ascii_lowercase().ends_with(".glb") {
        safe_name
    } else {
        format!("{safe_name}.glb")
    };

    let dst = model_glb_path(&final_name);
    if src.canonicalize().ok() != dst.canonicalize().ok() {
        fs::copy(src, &dst).map_err(|e| format!("Błąd kopiowania do {}: {e}", dst.display()))?;
    }
    save_rig_profile(&final_name, &rig)?;
    let _ = set_active_player_model(&final_name);
    Ok(final_name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LimbZone {
    Body,
    Head,
    RightArm,
    RightForearm,
    LeftArm,
    LeftForearm,
    RightLeg,
    RightShin,
    LeftLeg,
    LeftShin,
}

impl LimbZone {
    pub const EDITABLE: [LimbZone; 9] = [
        LimbZone::Head,
        LimbZone::RightArm,
        LimbZone::RightForearm,
        LimbZone::LeftArm,
        LimbZone::LeftForearm,
        LimbZone::RightLeg,
        LimbZone::RightShin,
        LimbZone::LeftLeg,
        LimbZone::LeftShin,
    ];

    pub fn label(self) -> &'static str {
        match self {
            LimbZone::Body => "Tułów (Rdzeń)",
            LimbZone::Head => "Głowa / Szyja",
            LimbZone::RightArm => "Prawe ramię (Bark)",
            LimbZone::RightForearm => "Prawe przedramię (Łokieć)",
            LimbZone::LeftArm => "Lewe ramię (Bark)",
            LimbZone::LeftForearm => "Lewe przedramię (Łokieć)",
            LimbZone::RightLeg => "Prawe udo (Biodro)",
            LimbZone::RightShin => "Prawa łydka (Kolano)",
            LimbZone::LeftLeg => "Lewe udo (Biodro)",
            LimbZone::LeftShin => "Lewa łydka (Kolano)",
        }
    }

    pub fn mirror_partner(self) -> Option<LimbZone> {
        match self {
            LimbZone::RightArm => Some(LimbZone::LeftArm),
            LimbZone::LeftArm => Some(LimbZone::RightArm),
            LimbZone::RightForearm => Some(LimbZone::LeftForearm),
            LimbZone::LeftForearm => Some(LimbZone::RightForearm),
            LimbZone::RightLeg => Some(LimbZone::LeftLeg),
            LimbZone::LeftLeg => Some(LimbZone::RightLeg),
            LimbZone::RightShin => Some(LimbZone::LeftShin),
            LimbZone::LeftShin => Some(LimbZone::RightShin),
            _ => None,
        }
    }

    pub fn gizmo_color(self) -> [f32; 4] {
        match self {
            LimbZone::Body => [0.75, 0.78, 0.85, 0.85],
            LimbZone::Head => [0.95, 0.85, 0.25, 0.95],
            LimbZone::RightArm => [0.35, 0.85, 1.0, 0.95],
            LimbZone::RightForearm => [0.20, 0.60, 1.0, 0.95],
            LimbZone::LeftArm => [1.0, 0.55, 0.30, 0.95],
            LimbZone::LeftForearm => [1.0, 0.32, 0.22, 0.95],
            LimbZone::RightLeg => [0.40, 0.95, 0.55, 0.95],
            LimbZone::RightShin => [0.20, 0.80, 0.42, 0.95],
            LimbZone::LeftLeg => [0.90, 0.45, 0.95, 0.95],
            LimbZone::LeftShin => [0.75, 0.30, 0.95, 0.95],
        }
    }

    fn slot_index(self) -> usize {
        match self {
            LimbZone::Body => 0,
            LimbZone::Head => 1,
            LimbZone::RightArm => 2,
            LimbZone::RightForearm => 3,
            LimbZone::LeftArm => 4,
            LimbZone::LeftForearm => 5,
            LimbZone::RightLeg => 6,
            LimbZone::RightShin => 7,
            LimbZone::LeftLeg => 8,
            LimbZone::LeftShin => 9,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LimbRigBox {
    pub pivot: [f32; 3],
    pub box_min: [f32; 3],
    pub box_max: [f32; 3],
    pub feather: f32,
}

impl Default for LimbRigBox {
    fn default() -> Self {
        Self {
            pivot: [0.0, 1.0, 0.0],
            box_min: [-0.2, 0.8, -0.2],
            box_max: [0.2, 1.2, 0.2],
            feather: 0.08,
        }
    }
}

impl LimbRigBox {
    pub fn evaluate_blend(&self, p: Vec3) -> f32 {
        if p.x < self.box_min[0]
            || p.x > self.box_max[0]
            || p.y < self.box_min[1]
            || p.y > self.box_max[1]
            || p.z < self.box_min[2]
            || p.z > self.box_max[2]
        {
            return 0.0;
        }
        let mx = (p.x - self.box_min[0]).min(self.box_max[0] - p.x);
        let my = (p.y - self.box_min[1]).min(self.box_max[1] - p.y);
        let mz = (p.z - self.box_min[2]).min(self.box_max[2] - p.z);
        let min_margin = mx.min(my).min(mz);
        let f = self.feather.max(0.005);
        (min_margin / f).clamp(0.0, 1.0)
    }

    pub fn mirrored_x(&self) -> Self {
        Self {
            pivot: [-self.pivot[0], self.pivot[1], self.pivot[2]],
            box_min: [-self.box_max[0], self.box_min[1], self.box_min[2]],
            box_max: [-self.box_min[0], self.box_max[1], self.box_max[2]],
            feather: self.feather,
        }
    }
}

fn default_arm_down_deg() -> f32 {
    -1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RigProfile {
    pub facing_yaw_deg: f32,
    #[serde(default)]
    pub rot_x_deg: f32,
    #[serde(default)]
    pub rot_z_deg: f32,
    #[serde(default)]
    pub mirror_x: bool,
    #[serde(default)]
    pub offset_xyz: [f32; 3],
    pub target_height: f32,
    pub t_pose_arms: bool,
    #[serde(default = "default_arm_down_deg")]
    pub arm_down_deg: f32,
    pub use_gltf_skin: bool,
    pub elbow_bend_deg: f32,
    pub knee_bend_deg: f32,
    pub head: LimbRigBox,
    pub right_arm: LimbRigBox,
    pub right_forearm: LimbRigBox,
    pub left_arm: LimbRigBox,
    pub left_forearm: LimbRigBox,
    pub right_leg: LimbRigBox,
    pub right_shin: LimbRigBox,
    pub left_leg: LimbRigBox,
    pub left_shin: LimbRigBox,
}

impl Default for RigProfile {
    fn default() -> Self {
        Self {
            facing_yaw_deg: 180.0,
            rot_x_deg: 0.0,
            rot_z_deg: 0.0,
            mirror_x: false,
            offset_xyz: [0.0, 0.0, 0.0],
            target_height: 1.85,
            t_pose_arms: true,
            arm_down_deg: -1.0,
            use_gltf_skin: true,
            elbow_bend_deg: 24.0,
            knee_bend_deg: 42.0,
            head: LimbRigBox {
                pivot: [0.0, 1.43, 0.0],
                box_min: [-0.36, 1.41, -0.55],
                box_max: [0.36, 2.25, 0.55],
                feather: 0.08,
            },
            right_arm: LimbRigBox {
                pivot: [0.27, 1.31, 0.0],
                box_min: [0.24, 0.96, -0.65],
                box_max: [1.60, 1.60, 0.65],
                feather: 0.12,
            },
            right_forearm: LimbRigBox {
                pivot: [0.54, 1.30, 0.0],
                box_min: [0.52, 0.96, -0.65],
                box_max: [1.60, 1.60, 0.65],
                feather: 0.08,
            },
            left_arm: LimbRigBox {
                pivot: [-0.27, 1.31, 0.0],
                box_min: [-1.60, 0.96, -0.65],
                box_max: [-0.24, 1.60, 0.65],
                feather: 0.12,
            },
            left_forearm: LimbRigBox {
                pivot: [-0.54, 1.30, 0.0],
                box_min: [-1.60, 0.96, -0.65],
                box_max: [-0.52, 1.60, 0.65],
                feather: 0.08,
            },
            right_leg: LimbRigBox {
                pivot: [0.14, 0.92, 0.0],
                box_min: [0.005, -0.25, -0.85],
                box_max: [0.95, 0.94, 0.85],
                feather: 0.09,
            },
            right_shin: LimbRigBox {
                pivot: [0.15, 0.47, 0.0],
                box_min: [0.005, -0.25, -0.85],
                box_max: [0.95, 0.49, 0.85],
                feather: 0.08,
            },
            left_leg: LimbRigBox {
                pivot: [-0.14, 0.92, 0.0],
                box_min: [-0.95, -0.25, -0.85],
                box_max: [-0.005, 0.94, 0.85],
                feather: 0.09,
            },
            left_shin: LimbRigBox {
                pivot: [-0.15, 0.47, 0.0],
                box_min: [-0.95, -0.25, -0.85],
                box_max: [-0.005, 0.49, 0.85],
                feather: 0.08,
            },
        }
    }
}

impl RigProfile {
    pub fn effective_arm_down_deg(&self) -> f32 {
        if self.arm_down_deg >= 0.0 {
            self.arm_down_deg.clamp(0.0, 90.0)
        } else if self.t_pose_arms {
            0.0
        } else {
            90.0
        }
    }

    pub fn limb_mut(&mut self, zone: LimbZone) -> Option<&mut LimbRigBox> {
        match zone {
            LimbZone::Head => Some(&mut self.head),
            LimbZone::RightArm => Some(&mut self.right_arm),
            LimbZone::RightForearm => Some(&mut self.right_forearm),
            LimbZone::LeftArm => Some(&mut self.left_arm),
            LimbZone::LeftForearm => Some(&mut self.left_forearm),
            LimbZone::RightLeg => Some(&mut self.right_leg),
            LimbZone::RightShin => Some(&mut self.right_shin),
            LimbZone::LeftLeg => Some(&mut self.left_leg),
            LimbZone::LeftShin => Some(&mut self.left_shin),
            LimbZone::Body => None,
        }
    }

    pub fn limb(&self, zone: LimbZone) -> Option<&LimbRigBox> {
        match zone {
            LimbZone::Head => Some(&self.head),
            LimbZone::RightArm => Some(&self.right_arm),
            LimbZone::RightForearm => Some(&self.right_forearm),
            LimbZone::LeftArm => Some(&self.left_arm),
            LimbZone::LeftForearm => Some(&self.left_forearm),
            LimbZone::RightLeg => Some(&self.right_leg),
            LimbZone::RightShin => Some(&self.right_shin),
            LimbZone::LeftLeg => Some(&self.left_leg),
            LimbZone::LeftShin => Some(&self.left_shin),
            LimbZone::Body => None,
        }
    }

    pub fn mirror_limb(&mut self, source: LimbZone) {
        let Some(target) = source.mirror_partner() else {
            return;
        };
        if let Some(src_box) = self.limb(source).cloned() {
            let mirrored = src_box.mirrored_x();
            if let Some(dst_box) = self.limb_mut(target) {
                *dst_box = mirrored;
            }
        }
    }
}

pub fn load_rig_profile(model_name: &str) -> Option<RigProfile> {
    let p = model_rig_path(model_name);
    let raw = fs::read_to_string(p).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn save_rig_profile(model_name: &str, rig: &RigProfile) -> Result<(), String> {
    ensure_models_dir();
    let p = model_rig_path(model_name);
    let json = serde_json::to_string_pretty(rig).map_err(|e| format!("Błąd zapisu rig JSON: {e}"))?;
    fs::write(&p, json).map_err(|e| format!("Nie można zapisać {}: {e}", p.display()))
}

#[derive(Debug, Clone, Copy)]
pub struct PlayerAnimPose {
    pub pitch: f32,
    pub scale_y: f32,
    pub reload_frac: f32,
    pub walk_phase: f32,
    pub walk_amp: f32,
    pub grounded: bool,
    pub bind_pose: bool,
}

impl Default for PlayerAnimPose {
    fn default() -> Self {
        Self {
            pitch: 0.0,
            scale_y: 1.0,
            reload_frac: 0.0,
            walk_phase: 0.0,
            walk_amp: 0.0,
            grounded: true,
            bind_pose: false,
        }
    }
}

#[derive(Debug, Clone)]
pub struct GlbRawVertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
    pub skin_zone: Option<(LimbZone, f32)>,
}

#[derive(Debug, Clone)]
pub struct GlbRawData {
    pub vertices: Vec<GlbRawVertex>,
    pub indices: Vec<u32>,
    pub texture_rgba: Option<Vec<u8>>,
    pub has_gltf_skin: bool,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

impl GlbRawData {
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let bytes =
            fs::read(path).map_err(|e| format!("Nie można odczytać {}: {e}", path.display()))?;
        Self::from_glb_bytes(&bytes)
    }

    pub fn from_glb_bytes(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() < 20 {
            return Err("Plik GLB jest zbyt krótki".into());
        }
        let magic = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
        if magic != 0x4654_6C67 || version != 2 {
            return Err("Nieobsługiwany nagłówek GLB (wymagany glTF 2.0)".into());
        }

        let mut offset = 12_usize;
        let mut json_slice: Option<&[u8]> = None;
        let mut bin_slice: Option<&[u8]> = None;

        while offset + 8 <= bytes.len() {
            let chunk_len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
            let chunk_type = u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap());
            offset += 8;
            if offset + chunk_len > bytes.len() {
                return Err("Uszkodzona długość chunku GLB".into());
            }
            match chunk_type {
                0x4E4F_534A => json_slice = Some(&bytes[offset..offset + chunk_len]),
                0x004E_4942 => bin_slice = Some(&bytes[offset..offset + chunk_len]),
                _ => {}
            }
            offset += chunk_len;
        }

        let json_bytes = json_slice.ok_or("Brak chunku JSON w GLB")?;
        let bin = bin_slice.unwrap_or(&[]);
        let gltf: GltfDoc =
            serde_json::from_slice(json_bytes).map_err(|e| format!("Błąd JSON glTF: {e}"))?;

        let world_mats = compute_node_world_matrices(&gltf);
        let mut vertices: Vec<GlbRawVertex> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();
        let mut has_gltf_skin = false;

        for (ni, node) in gltf.nodes.iter().enumerate() {
            let Some(mesh_idx) = node.mesh else {
                continue;
            };
            let Some(mesh) = gltf.meshes.get(mesh_idx) else {
                continue;
            };
            let mat = world_mats.get(ni).copied().unwrap_or(Mat4::IDENTITY);
            let skin_joint_zones = node
                .skin
                .and_then(|s_idx| gltf.skins.get(s_idx))
                .map(|skin| classify_skin_joints(&gltf, skin));

            for prim in &mesh.primitives {
                let pos_acc = prim
                    .attributes
                    .get("POSITION")
                    .copied()
                    .ok_or("Brak atrybutu POSITION w GLB")?;
                let positions = read_vec3_f32(&gltf, bin, pos_acc)?;
                let normals = if let Some(&n_acc) = prim.attributes.get("NORMAL") {
                    read_vec3_f32(&gltf, bin, n_acc)?
                } else {
                    vec![Vec3::Y; positions.len()]
                };
                let uvs = if let Some(&uv_acc) = prim.attributes.get("TEXCOORD_0") {
                    read_vec2_f32(&gltf, bin, uv_acc)?
                } else {
                    vec![[0.5, 0.5]; positions.len()]
                };

                let joints_opt = prim
                    .attributes
                    .get("JOINTS_0")
                    .and_then(|&acc| read_uvec4(&gltf, bin, acc).ok());
                let weights_opt = prim
                    .attributes
                    .get("WEIGHTS_0")
                    .and_then(|&acc| read_vec4_f32(&gltf, bin, acc).ok());

                let base_v = vertices.len() as u32;
                for i in 0..positions.len() {
                    let wp = mat.transform_point3(positions[i]);
                    let wn = mat.transform_vector3(normals[i]).normalize_or(Vec3::Y);
                    let skin_zone = if let (Some(jmap), Some(js), Some(ws)) =
                        (&skin_joint_zones, &joints_opt, &weights_opt)
                    {
                        has_gltf_skin = true;
                        dominant_skin_limb(jmap, js[i], ws[i])
                    } else {
                        None
                    };
                    vertices.push(GlbRawVertex {
                        pos: wp,
                        normal: wn,
                        uv: uvs[i],
                        skin_zone,
                    });
                }

                if let Some(ind_acc) = prim.indices {
                    let tris = read_indices_u32(&gltf, bin, ind_acc)?;
                    for idx_val in tris {
                        indices.push(base_v + idx_val);
                    }
                } else {
                    for i in 0..positions.len() as u32 {
                        indices.push(base_v + i);
                    }
                }
            }
        }

        if vertices.is_empty() || indices.is_empty() {
            return Err("Model GLB nie zawiera siatki trójkątów".into());
        }

        let mut bounds_min = Vec3::splat(f32::MAX);
        let mut bounds_max = Vec3::splat(f32::MIN);
        for v in &vertices {
            bounds_min = bounds_min.min(v.pos);
            bounds_max = bounds_max.max(v.pos);
        }

        let mut texture_rgba = None;
        let preferred_img_idx = prim_base_color_image(&gltf).unwrap_or(0);
        if let Some(img_def) = gltf
            .images
            .get(preferred_img_idx)
            .or_else(|| gltf.images.first())
        {
            if let Some(bv_idx) = img_def.buffer_view {
                if let Some(bv) = gltf.buffer_views.get(bv_idx) {
                    let start = bv.byte_offset;
                    let end = start + bv.byte_length;
                    if end <= bin.len() {
                        if let Ok(decoded) = image::load_from_memory(&bin[start..end]) {
                            let resized = decoded
                                .resize_exact(
                                    TEX_SIZE,
                                    TEX_SIZE,
                                    image::imageops::FilterType::Triangle,
                                )
                                .to_rgba8();
                            texture_rgba = Some(resized.into_raw());
                        }
                    }
                }
            }
        }
        if texture_rgba.is_none() {
            if let Some(rgba_px) = prim_solid_color_rgba(&gltf) {
                let mut solid = Vec::with_capacity((TEX_SIZE * TEX_SIZE * 4) as usize);
                for _ in 0..(TEX_SIZE * TEX_SIZE) {
                    solid.extend_from_slice(&rgba_px);
                }
                texture_rgba = Some(solid);
            }
        }

        Ok(Self {
            vertices,
            indices,
            texture_rgba,
            has_gltf_skin,
            bounds_min,
            bounds_max,
        })
    }
}

pub fn detect_auto_orientation(raw: &GlbRawData) -> (f32, f32, f32) {
    let span = raw.bounds_max - raw.bounds_min;
    if span.z > span.y * 1.15 && span.z >= span.x * 1.15 {
        // Z-up mesh (e.g. Sketchfab FBX -> glTF): stand +Z upright to +Y via rot_x = -90 deg
        let z_lo = raw.bounds_min.z + span.z * 0.12;
        let z_hi = raw.bounds_min.z + span.z * 0.85;
        let (mut mid_x, mut mid_y, mut mid_n) = (0.0_f32, 0.0_f32, 0usize);
        let (mut ext_x, mut ext_y, mut ext_n) = (0.0_f32, 0.0_f32, 0usize);
        for v in &raw.vertices {
            if v.pos.z >= z_lo && v.pos.z <= z_hi {
                mid_x += v.pos.x;
                mid_y += v.pos.y;
                mid_n += 1;
            } else {
                ext_x += v.pos.x;
                ext_y += v.pos.y;
                ext_n += 1;
            }
        }
        let mx = if mid_n > 0 { mid_x / mid_n as f32 } else { 0.0 };
        let my = if mid_n > 0 { mid_y / mid_n as f32 } else { 0.0 };
        let ex = if ext_n > 0 { ext_x / ext_n as f32 } else { mx };
        let ey = if ext_n > 0 { ext_y / ext_n as f32 } else { my };
        let yaw = if span.y > span.x * 1.15 {
            if ex - mx >= 0.0 { 90.0 } else { 270.0 }
        } else if ey - my >= 0.0 {
            180.0
        } else {
            0.0
        };
        (-90.0, yaw, 0.0)
    } else if span.x > span.y * 1.15 && span.x >= span.z * 1.15 {
        let yaw = if span.z > span.y * 1.15 { 90.0 } else { 180.0 };
        (0.0, yaw, 90.0)
    } else {
        let yaw = if span.z > span.x * 1.25 { 90.0 } else { 180.0 };
        (0.0, yaw, 0.0)
    }
}

fn orient_raw_points(
    raw: &GlbRawData,
    rot_x_deg: f32,
    facing_yaw_deg: f32,
    rot_z_deg: f32,
    mirror_x: bool,
    offset_xyz: [f32; 3],
    target_height: f32,
) -> (Vec<(Vec3, Vec3, Option<(LimbZone, f32)>)>, f32) {
    let raw_center = (raw.bounds_min + raw.bounds_max) * 0.5;
    let rot_q = Quat::from_rotation_y(facing_yaw_deg.to_radians())
        * Quat::from_rotation_x(rot_x_deg.to_radians())
        * Quat::from_rotation_z(rot_z_deg.to_radians());

    let mut rotated: Vec<(Vec3, Vec3, Option<(LimbZone, f32)>)> =
        Vec::with_capacity(raw.vertices.len());
    let mut rmin = Vec3::splat(f32::MAX);
    let mut rmax = Vec3::splat(f32::MIN);
    for rv in &raw.vertices {
        let mut p = rot_q * (rv.pos - raw_center);
        let mut n = (rot_q * rv.normal).normalize_or(Vec3::Y);
        if mirror_x {
            p.x = -p.x;
            n.x = -n.x;
        }
        rmin = rmin.min(p);
        rmax = rmax.max(p);
        rotated.push((p, n, rv.skin_zone));
    }

    let rspan_y = (rmax.y - rmin.y).max(0.001);
    let h = target_height.clamp(1.0, 3.6);
    let scale = h / rspan_y;
    let cx = (rmin.x + rmax.x) * 0.5;
    let cz = (rmin.z + rmax.z) * 0.5;
    let off = Vec3::from_array(offset_xyz);

    for (p, _, _) in &mut rotated {
        *p = Vec3::new((p.x - cx) * scale, (p.y - rmin.y) * scale, (p.z - cz) * scale) + off;
    }
    (rotated, h)
}

pub fn auto_detect_rig(raw: &GlbRawData, facing_override_deg: Option<f32>) -> RigProfile {
    if let Some(yaw) = facing_override_deg {
        auto_detect_rig_with_orientation(raw, 0.0, yaw, 0.0, false, [0.0; 3], 1.85, None, true)
    } else {
        let (rx, ry, rz) = detect_auto_orientation(raw);
        auto_detect_rig_with_orientation(raw, rx, ry, rz, false, [0.0; 3], 1.85, None, true)
    }
}

pub fn auto_detect_rig_with_params(
    raw: &GlbRawData,
    facing_override_deg: Option<f32>,
    target_height: f32,
    t_pose_override: Option<bool>,
    has_legs: bool,
) -> RigProfile {
    let yaw = facing_override_deg.unwrap_or(180.0);
    auto_detect_rig_with_orientation(
        raw,
        0.0,
        yaw,
        0.0,
        false,
        [0.0; 3],
        target_height,
        t_pose_override,
        has_legs,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn auto_detect_rig_with_orientation(
    raw: &GlbRawData,
    rot_x_deg: f32,
    facing_yaw_deg: f32,
    rot_z_deg: f32,
    mirror_x: bool,
    offset_xyz: [f32; 3],
    target_height: f32,
    t_pose_override: Option<bool>,
    has_legs: bool,
) -> RigProfile {
    let (oriented, h) = orient_raw_points(
        raw,
        rot_x_deg,
        facing_yaw_deg,
        rot_z_deg,
        mirror_x,
        offset_xyz,
        target_height,
    );
    let pts: Vec<(Vec3, Option<(LimbZone, f32)>)> =
        oriented.into_iter().map(|(p, _, s)| (p, s)).collect();

    let s = h / 1.85;
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    let mut waist_pts: Vec<f32> = Vec::new();
    let waist_lo = if has_legs { 0.90 * s } else { 0.25 * h };
    let waist_hi = if has_legs { 1.12 * s } else { 0.45 * h };
    for (p, _) in &pts {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        if p.y >= waist_lo && p.y <= waist_hi {
            waist_pts.push(p.x.abs());
        }
    }
    let waist_half_x = if !waist_pts.is_empty() {
        waist_pts.sort_by(|a, b| a.total_cmp(b));
        waist_pts[waist_pts.len() * 85 / 100].clamp(0.14 * s, 0.45 * s)
    } else {
        0.19 * s
    };

    let span_x_m = (max_x - min_x).max(0.1);
    let t_pose_arms = t_pose_override.unwrap_or(span_x_m > h * 0.62);
    let arm_inner_x = if t_pose_arms {
        (waist_half_x * 1.18).clamp(0.20 * s, 0.48 * s)
    } else {
        (waist_half_x * 1.02).clamp(0.18 * s, 0.44 * s)
    };
    let shoulder_y = if has_legs { 1.31 * s } else { 0.62 * h };
    let shoulder_x = (arm_inner_x + 0.03 * s).clamp(0.20 * s, 0.48 * s);
    let outer_r = (max_x + 0.25 * s).max(arm_inner_x + 0.45 * s);
    let outer_l = (min_x - 0.25 * s).min(-arm_inner_x - 0.45 * s);

    // Measure actual arm vertical span & A-pose slope from outer arm vertices
    let mut arm_pts_min_y = f32::MAX;
    let mut arm_pts_max_y = f32::MIN;
    let mut wrist_sum_x = 0.0_f32;
    let mut wrist_sum_y = 0.0_f32;
    let mut wrist_cnt = 0usize;
    let wrist_thresh = shoulder_x + (max_x.abs().max(min_x.abs()) - shoulder_x).max(0.25 * s) * 0.58;
    for (p, _) in &pts {
        if p.x.abs() > arm_inner_x + 0.05 * s && p.y >= 0.45 * s && p.y <= 1.70 * s {
            arm_pts_min_y = arm_pts_min_y.min(p.y);
            arm_pts_max_y = arm_pts_max_y.max(p.y);
            if p.x.abs() >= wrist_thresh {
                wrist_sum_x += p.x.abs();
                wrist_sum_y += p.y;
                wrist_cnt += 1;
            }
        }
    }

    let arm_min_y = if !has_legs {
        0.38 * h
    } else if t_pose_arms {
        if arm_pts_min_y < f32::MAX {
            (arm_pts_min_y - 0.10 * s).clamp(0.48 * s, 1.02 * s)
        } else {
            0.90 * s
        }
    } else {
        0.66 * s
    };
    let arm_max_y = if has_legs {
        if arm_pts_max_y > f32::MIN {
            (arm_pts_max_y + 0.16 * s).clamp(1.50 * s, 1.82 * s)
        } else {
            1.62 * s
        }
    } else {
        0.82 * h
    };

    let arm_down_deg = if t_pose_arms && wrist_cnt > 0 {
        let wx = wrist_sum_x / wrist_cnt as f32;
        let wy = wrist_sum_y / wrist_cnt as f32;
        ((shoulder_y - wy).max(0.0))
            .atan2((wx - shoulder_x).max(0.15 * s))
            .to_degrees()
            .clamp(0.0, 65.0)
    } else if t_pose_arms {
        0.0
    } else {
        90.0
    };

    let elbow_y = if has_legs {
        if t_pose_arms {
            if wrist_cnt > 0 {
                let wy = wrist_sum_y / wrist_cnt as f32;
                shoulder_y * 0.55 + wy * 0.45
            } else {
                1.30 * s
            }
        } else {
            1.04 * s
        }
    } else {
        0.60 * h
    };
    let neck_y = if has_legs { 1.43 * s } else { 0.72 * h };
    let hip_y = if has_legs { 0.92 * s } else { -1.0 };
    let knee_y = if has_legs { 0.47 * s } else { -1.0 };
    let hip_x = (waist_half_x * 0.65).clamp(0.09 * s, 0.28 * s);
    let leg_outer = (waist_half_x * 3.5).max(0.70 * s);

    let elbow_x = if t_pose_arms {
        (shoulder_x + (max_x - shoulder_x).max(0.32 * s) * 0.48)
            .clamp(arm_inner_x + 0.12 * s, outer_r - 0.10 * s)
    } else {
        shoulder_x + 0.05 * s
    };
    let (right_forearm, left_forearm) = if t_pose_arms {
        (
            LimbRigBox {
                pivot: [elbow_x, elbow_y, 0.0],
                box_min: [elbow_x - 0.02 * s, arm_min_y, -0.70 * s],
                box_max: [outer_r, arm_max_y, 0.70 * s],
                feather: 0.08 * s,
            },
            LimbRigBox {
                pivot: [-elbow_x, elbow_y, 0.0],
                box_min: [outer_l, arm_min_y, -0.70 * s],
                box_max: [-elbow_x + 0.02 * s, arm_max_y, 0.70 * s],
                feather: 0.08 * s,
            },
        )
    } else {
        (
            LimbRigBox {
                pivot: [elbow_x, elbow_y, 0.0],
                box_min: [arm_inner_x, arm_min_y, -0.70 * s],
                box_max: [outer_r, 1.06 * s, 0.70 * s],
                feather: 0.08 * s,
            },
            LimbRigBox {
                pivot: [-elbow_x, elbow_y, 0.0],
                box_min: [outer_l, arm_min_y, -0.70 * s],
                box_max: [-arm_inner_x, 1.06 * s, 0.70 * s],
                feather: 0.08 * s,
            },
        )
    };

    let leg_zero = LimbRigBox::default();
    let (right_leg, right_shin, left_leg, left_shin) = if has_legs {
        (
            LimbRigBox {
                pivot: [hip_x, hip_y, 0.0],
                box_min: [0.005, -0.25 * s, -0.85 * s],
                box_max: [leg_outer, hip_y + 0.02 * s, 0.85 * s],
                feather: 0.09 * s,
            },
            LimbRigBox {
                pivot: [hip_x + 0.01 * s, knee_y, 0.0],
                box_min: [0.005, -0.25 * s, -0.85 * s],
                box_max: [leg_outer, knee_y + 0.02 * s, 0.85 * s],
                feather: 0.08 * s,
            },
            LimbRigBox {
                pivot: [-hip_x, hip_y, 0.0],
                box_min: [-leg_outer, -0.25 * s, -0.85 * s],
                box_max: [-0.005, hip_y + 0.02 * s, 0.85 * s],
                feather: 0.09 * s,
            },
            LimbRigBox {
                pivot: [-hip_x - 0.01 * s, knee_y, 0.0],
                box_min: [-leg_outer, -0.25 * s, -0.85 * s],
                box_max: [-0.005, knee_y + 0.02 * s, 0.85 * s],
                feather: 0.08 * s,
            },
        )
    } else {
        (leg_zero.clone(), leg_zero.clone(), leg_zero.clone(), leg_zero)
    };

    let mut rig = RigProfile {
        facing_yaw_deg,
        rot_x_deg,
        rot_z_deg,
        mirror_x,
        offset_xyz,
        target_height: h,
        t_pose_arms,
        arm_down_deg,
        use_gltf_skin: raw.has_gltf_skin,
        elbow_bend_deg: 24.0,
        knee_bend_deg: 42.0,
        head: LimbRigBox {
            pivot: [0.0, neck_y, 0.0],
            box_min: [-(waist_half_x * 1.85).max(0.32 * s), neck_y - 0.02 * s, -0.58 * s],
            box_max: [(waist_half_x * 1.85).max(0.32 * s), h + 0.40 * s, 0.58 * s],
            feather: 0.08 * s,
        },
        right_arm: LimbRigBox {
            pivot: [shoulder_x, shoulder_y, 0.0],
            box_min: [arm_inner_x, arm_min_y, -0.70 * s],
            box_max: [outer_r, arm_max_y, 0.70 * s],
            feather: 0.11 * s,
        },
        right_forearm,
        left_arm: LimbRigBox {
            pivot: [-shoulder_x, shoulder_y, 0.0],
            box_min: [outer_l, arm_min_y, -0.70 * s],
            box_max: [-arm_inner_x, arm_max_y, 0.70 * s],
            feather: 0.11 * s,
        },
        left_forearm,
        right_leg,
        right_shin,
        left_leg,
        left_shin,
    };

    if raw.has_gltf_skin {
        for zone in LimbZone::EDITABLE {
            if !has_legs
                && matches!(
                    zone,
                    LimbZone::RightLeg
                        | LimbZone::RightShin
                        | LimbZone::LeftLeg
                        | LimbZone::LeftShin
                )
            {
                continue;
            }
            let zpts: Vec<Vec3> = pts
                .iter()
                .filter_map(|(p, sk)| match sk {
                    Some((z, w)) if *z == zone && *w > 0.35 => Some(*p),
                    _ => None,
                })
                .collect();
            if zpts.len() >= 4 {
                let mut zmin = Vec3::splat(f32::MAX);
                let mut zmax = Vec3::splat(f32::MIN);
                for p in &zpts {
                    zmin = zmin.min(*p);
                    zmax = zmax.max(*p);
                }
                let piv = match zone {
                    LimbZone::Head => [0.5 * (zmin.x + zmax.x), zmin.y + 0.04 * s, 0.5 * (zmin.z + zmax.z)],
                    LimbZone::RightArm | LimbZone::RightForearm => {
                        [zmin.x + 0.05 * s, zmax.y - 0.06 * s, 0.5 * (zmin.z + zmax.z)]
                    }
                    LimbZone::LeftArm | LimbZone::LeftForearm => {
                        [zmax.x - 0.05 * s, zmax.y - 0.06 * s, 0.5 * (zmin.z + zmax.z)]
                    }
                    LimbZone::RightLeg
                    | LimbZone::RightShin
                    | LimbZone::LeftLeg
                    | LimbZone::LeftShin => {
                        [0.5 * (zmin.x + zmax.x), zmax.y - 0.04 * s, 0.5 * (zmin.z + zmax.z)]
                    }
                    LimbZone::Body => [0.0, 1.0 * s, 0.0],
                };
                if let Some(lb) = rig.limb_mut(zone) {
                    lb.pivot = piv;
                    lb.box_min = (zmin - Vec3::splat(0.03 * s)).to_array();
                    lb.box_max = (zmax + Vec3::splat(0.03 * s)).to_array();
                }
            }
        }
    }

    rig
}

#[derive(Debug, Clone)]
pub struct GlbVertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
    pub zone: LimbZone,
    pub parent_blend: f32,
    pub blend: f32,
}

#[derive(Debug, Clone)]
pub struct GlbPlayerModel {
    pub vertices: Vec<GlbVertex>,
    pub indices: Vec<u32>,
    pub texture_rgba: Option<Vec<u8>>,
    pub rig: RigProfile,
}

pub struct ComputedLimbRotations {
    pub head: Quat,
    pub r_arm: Quat,
    pub r_forearm: Quat,
    pub l_arm: Quat,
    pub l_forearm: Quat,
    pub r_leg: Quat,
    pub r_shin: Quat,
    pub l_leg: Quat,
    pub l_shin: Quat,
}

impl GlbPlayerModel {
    pub fn load_with_sidecar(glb_path: &Path) -> Result<Self, String> {
        let raw = GlbRawData::from_file(glb_path)?;
        let stem_name = glb_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("player.glb");
        let rig = load_rig_profile(stem_name).unwrap_or_else(|| {
            let detected = auto_detect_rig(&raw, None);
            let _ = save_rig_profile(stem_name, &detected);
            detected
        });
        Ok(Self::from_raw(&raw, rig))
    }

    pub fn from_raw(raw: &GlbRawData, rig: RigProfile) -> Self {
        Self::from_raw_ex(raw, rig, true)
    }

    pub fn from_raw_ex(raw: &GlbRawData, rig: RigProfile, has_legs: bool) -> Self {
        let (oriented, _) = orient_raw_points(
            raw,
            rig.rot_x_deg,
            rig.facing_yaw_deg,
            rig.rot_z_deg,
            rig.mirror_x,
            rig.offset_xyz,
            rig.target_height,
        );

        let vertices = raw
            .vertices
            .iter()
            .zip(oriented.into_iter())
            .map(|(rv, (np, nn, _))| {
                let (mut zone, mut parent_blend, mut blend) = if rig.use_gltf_skin {
                    if let Some((sz, sw)) = rv.skin_zone {
                        (sz, sw, sw)
                    } else {
                        classify_by_rig_boxes(&rig, np)
                    }
                } else {
                    classify_by_rig_boxes(&rig, np)
                };

                if !has_legs
                    && matches!(
                        zone,
                        LimbZone::RightLeg
                            | LimbZone::RightShin
                            | LimbZone::LeftLeg
                            | LimbZone::LeftShin
                    )
                {
                    zone = LimbZone::Body;
                    parent_blend = 0.0;
                    blend = 0.0;
                }

                GlbVertex {
                    pos: np,
                    normal: nn,
                    uv: rv.uv,
                    zone,
                    parent_blend,
                    blend,
                }
            })
            .collect();

        let mut indices = raw.indices.clone();
        if rig.mirror_x {
            for tri in indices.chunks_exact_mut(3) {
                tri.swap(1, 2);
            }
        }

        Self {
            vertices,
            indices,
            texture_rgba: raw.texture_rgba.clone(),
            rig,
        }
    }

    pub fn limb_vertex_counts(&self) -> [usize; 10] {
        let mut counts = [0_usize; 10];
        for v in &self.vertices {
            counts[v.zone.slot_index()] += 1;
        }
        counts
    }

    pub fn compute_limb_rotations(&self, pose: PlayerAnimPose) -> ComputedLimbRotations {
        if pose.bind_pose {
            return ComputedLimbRotations {
                head: Quat::IDENTITY,
                r_arm: Quat::IDENTITY,
                r_forearm: Quat::IDENTITY,
                l_arm: Quat::IDENTITY,
                l_forearm: Quat::IDENTITY,
                r_leg: Quat::IDENTITY,
                r_shin: Quat::IDENTITY,
                l_leg: Quat::IDENTITY,
                l_shin: Quat::IDENTITY,
            };
        }

        let reloading = pose.reload_frac > 0.001;
        let reload_arch = if reloading {
            (pose.reload_frac * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        let l_swing = if reloading {
            (pose.reload_frac * 2.0 * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        let crouching = pose.scale_y < 0.85;
        let amp = pose.walk_amp.clamp(0.0, 1.0);
        let stride = if pose.grounded {
            pose.walk_phase.sin() * 0.62 * amp
        } else {
            0.34
        };
        let arm_bob = pose.walk_phase.sin() * 0.06 * amp;
        let elbow_base = self.rig.elbow_bend_deg.to_radians();
        let knee_max = self.rig.knee_bend_deg.to_radians();

        let head = Quat::from_rotation_x(pose.pitch * 0.55)
            * Quat::from_rotation_z((pose.walk_phase * 0.5).sin() * 0.03 * amp);

        let down_deg = self.rig.effective_arm_down_deg();
        let (r_arm, r_forearm, l_arm, l_forearm) = if down_deg < 68.0 {
            let apose_lift = down_deg.to_radians();
            let ra = Quat::from_rotation_y(1.56 + reload_arch * 0.26)
                * Quat::from_rotation_z(-0.44 - pose.pitch * 0.45 - reload_arch * 0.25 + arm_bob)
                * Quat::from_rotation_z(apose_lift);
            let rf = Quat::from_rotation_y((elbow_base + reload_arch * 0.30).min(1.4));
            let la = if reloading {
                Quat::from_rotation_y(-1.38 + reload_arch * 0.22)
                    * Quat::from_rotation_z(0.56 - l_swing * 0.45)
                    * Quat::from_rotation_z(-apose_lift)
            } else {
                Quat::from_rotation_y(-2.04)
                    * Quat::from_rotation_z(0.40 + pose.pitch * 0.40 - arm_bob)
                    * Quat::from_rotation_z(-apose_lift)
            };
            let lf = Quat::from_rotation_y(
                -(elbow_base * 1.15 + if reloading { reload_arch * 0.38 } else { 0.0 }).min(1.5),
            );
            (ra, rf, la, lf)
        } else {
            let ra = Quat::from_rotation_x(0.45 + pose.pitch * 0.60 - reload_arch * 0.25 - arm_bob)
                * Quat::from_rotation_y(-0.16)
                * Quat::from_rotation_z(-0.12);
            let rf = Quat::from_rotation_x((elbow_base * 1.65 + 0.35 + reload_arch * 0.35).min(1.65));
            let la = if reloading {
                Quat::from_rotation_x(0.65 - l_swing * 0.35)
                    * Quat::from_rotation_y(0.28 + reload_arch * 0.20)
            } else {
                Quat::from_rotation_x(0.42 + pose.pitch * 0.55 + arm_bob * 1.3)
                    * Quat::from_rotation_y(0.36)
            };
            let lf = Quat::from_rotation_x(
                (elbow_base * 1.65 + 0.35 + if reloading { 0.35 - l_swing * 0.25 } else { 0.0 })
                    .min(1.75),
            );
            (ra, rf, la, lf)
        };

        let thigh_crouch = if crouching { 0.55 } else { 0.0 };
        let r_leg = Quat::from_rotation_x(stride + thigh_crouch)
            * Quat::from_rotation_z(if crouching { 0.08 } else { 0.0 });
        let l_leg = Quat::from_rotation_x(-stride + thigh_crouch)
            * Quat::from_rotation_z(if crouching { -0.08 } else { 0.0 });

        // Knees flex backwards (-X rotation on -Y calf) during swing & crouch
        let r_knee_amt = if crouching {
            0.95
        } else if !pose.grounded {
            0.65
        } else {
            ((-pose.walk_phase.sin() * 0.5 + 0.5) * knee_max * amp + 0.06 * amp).min(1.55)
        };
        let l_knee_amt = if crouching {
            0.95
        } else if !pose.grounded {
            0.35
        } else {
            ((pose.walk_phase.sin() * 0.5 + 0.5) * knee_max * amp + 0.06 * amp).min(1.55)
        };
        let r_shin = Quat::from_rotation_x(-r_knee_amt);
        let l_shin = Quat::from_rotation_x(-l_knee_amt);

        ComputedLimbRotations {
            head,
            r_arm,
            r_forearm,
            l_arm,
            l_forearm,
            r_leg,
            r_shin,
            l_leg,
            l_shin,
        }
    }

    pub fn push_animated_player(
        &self,
        verts: &mut Vec<Vertex>,
        idx: &mut Vec<u32>,
        feet_pos: Vec3,
        yaw: f32,
        pose: PlayerAnimPose,
        tex_idx: u32,
    ) {
        self.push_animated_player_highlighted(verts, idx, feet_pos, yaw, pose, tex_idx, None, tex_idx);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_animated_player_highlighted(
        &self,
        verts: &mut Vec<Vertex>,
        idx: &mut Vec<u32>,
        feet_pos: Vec3,
        yaw: f32,
        pose: PlayerAnimPose,
        tex_idx: u32,
        highlight_zone: Option<LimbZone>,
        highlight_tex: u32,
    ) {
        let walk_bob = if pose.bind_pose {
            0.0
        } else {
            pose.walk_phase.cos().abs() * 0.028 * pose.walk_amp
        };
        let rots = self.compute_limb_rotations(pose);
        self.push_animated_with_rots_ex(
            verts,
            idx,
            feet_pos,
            yaw,
            rots,
            pose.scale_y,
            walk_bob,
            Quat::IDENTITY,
            tex_idx,
            highlight_zone,
            highlight_tex,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn push_animated_with_rots(
        &self,
        verts: &mut Vec<Vertex>,
        idx: &mut Vec<u32>,
        feet_pos: Vec3,
        yaw: f32,
        rots: ComputedLimbRotations,
        scale_y: f32,
        walk_bob: f32,
        body_tilt: Quat,
        tex_idx: u32,
    ) {
        self.push_animated_with_rots_ex(
            verts,
            idx,
            feet_pos,
            yaw,
            rots,
            scale_y,
            walk_bob,
            body_tilt,
            tex_idx,
            None,
            tex_idx,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_animated_with_rots_ex(
        &self,
        verts: &mut Vec<Vertex>,
        idx: &mut Vec<u32>,
        feet_pos: Vec3,
        yaw: f32,
        rots: ComputedLimbRotations,
        scale_y: f32,
        walk_bob: f32,
        body_tilt: Quat,
        tex_idx: u32,
        highlight_zone: Option<LimbZone>,
        highlight_tex: u32,
    ) {
        let base_v = verts.len() as u32;
        let yaw_q = Quat::from_rotation_y(-yaw) * body_tilt;
        let sy = scale_y;
        let piv = |arr: [f32; 3]| Vec3::new(arr[0], arr[1] * sy, arr[2]);

        for gv in &self.vertices {
            let mut local_p = Vec3::new(gv.pos.x, gv.pos.y * sy, gv.pos.z);
            let mut local_n = gv.normal;

            match gv.zone {
                LimbZone::Head if gv.blend > 0.0 => {
                    let hp = piv(self.rig.head.pivot);
                    let posed = hp + rots.head * (local_p - hp);
                    local_p = local_p.lerp(posed, gv.blend);
                    local_n = local_n.lerp(rots.head * local_n, gv.blend).normalize_or(Vec3::Y);
                }
                LimbZone::RightArm if gv.parent_blend > 0.0 => {
                    apply_single_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.right_arm.pivot),
                        rots.r_arm,
                        gv.parent_blend,
                    );
                }
                LimbZone::RightForearm => {
                    apply_hierarchical_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.right_arm.pivot),
                        rots.r_arm,
                        gv.parent_blend,
                        piv(self.rig.right_forearm.pivot),
                        rots.r_forearm,
                        gv.blend,
                    );
                }
                LimbZone::LeftArm if gv.parent_blend > 0.0 => {
                    apply_single_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.left_arm.pivot),
                        rots.l_arm,
                        gv.parent_blend,
                    );
                }
                LimbZone::LeftForearm => {
                    apply_hierarchical_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.left_arm.pivot),
                        rots.l_arm,
                        gv.parent_blend,
                        piv(self.rig.left_forearm.pivot),
                        rots.l_forearm,
                        gv.blend,
                    );
                }
                LimbZone::RightLeg if gv.parent_blend > 0.0 => {
                    apply_single_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.right_leg.pivot),
                        rots.r_leg,
                        gv.parent_blend,
                    );
                }
                LimbZone::RightShin => {
                    apply_hierarchical_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.right_leg.pivot),
                        rots.r_leg,
                        gv.parent_blend,
                        piv(self.rig.right_shin.pivot),
                        rots.r_shin,
                        gv.blend,
                    );
                }
                LimbZone::LeftLeg if gv.parent_blend > 0.0 => {
                    apply_single_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.left_leg.pivot),
                        rots.l_leg,
                        gv.parent_blend,
                    );
                }
                LimbZone::LeftShin => {
                    apply_hierarchical_joint(
                        &mut local_p,
                        &mut local_n,
                        piv(self.rig.left_leg.pivot),
                        rots.l_leg,
                        gv.parent_blend,
                        piv(self.rig.left_shin.pivot),
                        rots.l_shin,
                        gv.blend,
                    );
                }
                _ => {}
            }

            local_p.y += walk_bob;
            let wp = feet_pos + yaw_q * local_p;
            let wn = (yaw_q * local_n).normalize_or(Vec3::Y);
            let v_tex = if highlight_zone == Some(gv.zone) {
                highlight_tex
            } else {
                tex_idx
            };
            verts.push(Vertex {
                position: wp.to_array(),
                normal: wn.to_array(),
                uv: gv.uv,
                tex_index: v_tex,
            });
        }

        for &i in &self.indices {
            idx.push(base_v + i);
        }
    }

    pub fn build_rig_gizmo_segments(
        &self,
        pose: PlayerAnimPose,
        selected_limb: LimbZone,
    ) -> Vec<([f32; 3], [f32; 3], [f32; 4])> {
        let mut segs = Vec::new();
        let sy = pose.scale_y;
        let rots = self.compute_limb_rotations(pose);
        let p3 = |arr: [f32; 3]| Vec3::new(arr[0], arr[1] * sy, arr[2]);

        let neck = p3(self.rig.head.pivot);
        let r_sh = p3(self.rig.right_arm.pivot);
        let r_el = p3(self.rig.right_forearm.pivot);
        let l_sh = p3(self.rig.left_arm.pivot);
        let l_el = p3(self.rig.left_forearm.pivot);
        let r_hip = p3(self.rig.right_leg.pivot);
        let r_knee = p3(self.rig.right_shin.pivot);
        let l_hip = p3(self.rig.left_leg.pivot);
        let l_knee = p3(self.rig.left_shin.pivot);
        let pelvis = (r_hip + l_hip) * 0.5;
        let spine_col = [0.95, 0.95, 0.95, 0.90];

        segs.push((pelvis.to_array(), neck.to_array(), spine_col));
        segs.push((l_sh.to_array(), r_sh.to_array(), spine_col));
        segs.push((l_hip.to_array(), r_hip.to_array(), spine_col));

        let head_tip = neck + rots.head * Vec3::new(0.0, 0.36 * sy, 0.0);
        let posed_r_el = r_sh + rots.r_arm * (r_el - r_sh);
        let posed_l_el = l_sh + rots.l_arm * (l_el - l_sh);
        let down_deg = self.rig.effective_arm_down_deg();
        let (hand_vec_r, hand_vec_l) = if down_deg < 68.0 {
            let a = down_deg.to_radians();
            (
                Vec3::new(0.28 * a.cos(), -0.28 * a.sin() * sy, 0.0),
                Vec3::new(-0.28 * a.cos(), -0.28 * a.sin() * sy, 0.0),
            )
        } else {
            (
                Vec3::new(0.0, -0.26 * sy, 0.0),
                Vec3::new(0.0, -0.26 * sy, 0.0),
            )
        };
        let posed_r_hand = posed_r_el + (rots.r_arm * rots.r_forearm) * hand_vec_r;
        let posed_l_hand = posed_l_el + (rots.l_arm * rots.l_forearm) * hand_vec_l;

        let posed_r_knee = r_hip + rots.r_leg * (r_knee - r_hip);
        let posed_l_knee = l_hip + rots.l_leg * (l_knee - l_hip);
        let posed_r_foot =
            posed_r_knee + (rots.r_leg * rots.r_shin) * Vec3::new(0.0, -0.44 * sy, 0.0);
        let posed_l_foot =
            posed_l_knee + (rots.l_leg * rots.l_shin) * Vec3::new(0.0, -0.44 * sy, 0.0);

        segs.push((neck.to_array(), head_tip.to_array(), LimbZone::Head.gizmo_color()));
        segs.push((r_sh.to_array(), posed_r_el.to_array(), LimbZone::RightArm.gizmo_color()));
        segs.push((
            posed_r_el.to_array(),
            posed_r_hand.to_array(),
            LimbZone::RightForearm.gizmo_color(),
        ));
        segs.push((l_sh.to_array(), posed_l_el.to_array(), LimbZone::LeftArm.gizmo_color()));
        segs.push((
            posed_l_el.to_array(),
            posed_l_hand.to_array(),
            LimbZone::LeftForearm.gizmo_color(),
        ));
        segs.push((r_hip.to_array(), posed_r_knee.to_array(), LimbZone::RightLeg.gizmo_color()));
        segs.push((
            posed_r_knee.to_array(),
            posed_r_foot.to_array(),
            LimbZone::RightShin.gizmo_color(),
        ));
        segs.push((l_hip.to_array(), posed_l_knee.to_array(), LimbZone::LeftLeg.gizmo_color()));
        segs.push((
            posed_l_knee.to_array(),
            posed_l_foot.to_array(),
            LimbZone::LeftShin.gizmo_color(),
        ));

        for zone in LimbZone::EDITABLE {
            if let Some(lb) = self.rig.limb(zone) {
                let piv = match zone {
                    LimbZone::RightForearm => posed_r_el,
                    LimbZone::LeftForearm => posed_l_el,
                    LimbZone::RightShin => posed_r_knee,
                    LimbZone::LeftShin => posed_l_knee,
                    _ => p3(lb.pivot),
                };
                let is_sel = zone == selected_limb;
                let r = if is_sel { 0.08 } else { 0.045 };
                let c = if is_sel {
                    [1.0, 1.0, 0.25, 1.0]
                } else {
                    zone.gizmo_color()
                };
                segs.push(((piv - Vec3::X * r).to_array(), (piv + Vec3::X * r).to_array(), c));
                segs.push(((piv - Vec3::Y * r).to_array(), (piv + Vec3::Y * r).to_array(), c));
                segs.push(((piv - Vec3::Z * r).to_array(), (piv + Vec3::Z * r).to_array(), c));

                if is_sel {
                    let bmin = Vec3::new(lb.box_min[0], lb.box_min[1] * sy, lb.box_min[2]);
                    let bmax = Vec3::new(lb.box_max[0], lb.box_max[1] * sy, lb.box_max[2]);
                    push_wire_box_segments(bmin, bmax, [1.0, 0.92, 0.25, 0.92], &mut segs);
                }
            }
        }

        // Front arrow (-Z)
        segs.push(([0.0, 0.02, -0.55], [0.0, 0.02, -1.05], [0.25, 0.95, 1.0, 0.95]));
        segs.push(([-0.12, 0.02, -0.88], [0.0, 0.02, -1.05], [0.25, 0.95, 1.0, 0.95]));
        segs.push(([0.12, 0.02, -0.88], [0.0, 0.02, -1.05], [0.25, 0.95, 1.0, 0.95]));

        segs
    }
}

fn apply_single_joint(p: &mut Vec3, n: &mut Vec3, piv: Vec3, rot: Quat, blend: f32) {
    let posed = piv + rot * (*p - piv);
    *p = p.lerp(posed, blend);
    *n = n.lerp(rot * *n, blend).normalize_or(Vec3::Y);
}

#[allow(clippy::too_many_arguments)]
fn apply_hierarchical_joint(
    p: &mut Vec3,
    n: &mut Vec3,
    upper_piv: Vec3,
    upper_rot: Quat,
    parent_blend: f32,
    lower_piv: Vec3,
    lower_rot: Quat,
    child_blend: f32,
) {
    let bent_p = p.lerp(lower_piv + lower_rot * (*p - lower_piv), child_blend);
    let bent_n = n.lerp(lower_rot * *n, child_blend).normalize_or(Vec3::Y);
    let upper_posed = upper_piv + upper_rot * (bent_p - upper_piv);
    let pb = parent_blend.max(child_blend);
    *p = bent_p.lerp(upper_posed, pb);
    *n = bent_n.lerp(upper_rot * bent_n, pb).normalize_or(Vec3::Y);
}

fn push_wire_box_segments(
    min: Vec3,
    max: Vec3,
    color: [f32; 4],
    out: &mut Vec<([f32; 3], [f32; 3], [f32; 4])>,
) {
    let corners = [
        [min.x, min.y, min.z],
        [max.x, min.y, min.z],
        [max.x, max.y, min.z],
        [min.x, max.y, min.z],
        [min.x, min.y, max.z],
        [max.x, min.y, max.z],
        [max.x, max.y, max.z],
        [min.x, max.y, max.z],
    ];
    let edges = [
        (0, 1),
        (1, 2),
        (2, 3),
        (3, 0),
        (4, 5),
        (5, 6),
        (6, 7),
        (7, 4),
        (0, 4),
        (1, 5),
        (2, 6),
        (3, 7),
    ];
    for (a, b) in edges {
        out.push((corners[a], corners[b], color));
    }
}

fn classify_by_rig_boxes(rig: &RigProfile, p: Vec3) -> (LimbZone, f32, f32) {
    let head_b = rig.head.evaluate_blend(p);
    let r_arm_b = rig.right_arm.evaluate_blend(p);
    let r_fore_b = rig.right_forearm.evaluate_blend(p);
    let l_arm_b = rig.left_arm.evaluate_blend(p);
    let l_fore_b = rig.left_forearm.evaluate_blend(p);
    let r_leg_b = rig.right_leg.evaluate_blend(p);
    let r_shin_b = rig.right_shin.evaluate_blend(p);
    let l_leg_b = rig.left_leg.evaluate_blend(p);
    let l_shin_b = rig.left_shin.evaluate_blend(p);

    let child_pairs = [
        (LimbZone::RightForearm, r_arm_b.max(r_fore_b), r_fore_b),
        (LimbZone::LeftForearm, l_arm_b.max(l_fore_b), l_fore_b),
        (LimbZone::RightShin, r_leg_b.max(r_shin_b), r_shin_b),
        (LimbZone::LeftShin, l_leg_b.max(l_shin_b), l_shin_b),
    ];
    let mut best_child: Option<(LimbZone, f32, f32)> = None;
    for (z, pb, cb) in child_pairs {
        if cb > 0.05 && best_child.is_none_or(|(_, _, b)| cb > b) {
            best_child = Some((z, pb, cb));
        }
    }
    if let Some(ch) = best_child {
        return ch;
    }

    let parents = [
        (LimbZone::Head, head_b),
        (LimbZone::RightArm, r_arm_b),
        (LimbZone::LeftArm, l_arm_b),
        (LimbZone::RightLeg, r_leg_b),
        (LimbZone::LeftLeg, l_leg_b),
    ];
    let mut best = (LimbZone::Body, 0.0_f32, 0.0_f32);
    for (z, b) in parents {
        if b > best.2 {
            best = (z, b, b);
        }
    }
    best
}

fn classify_skin_joints(doc: &GltfDoc, skin: &GltfSkin) -> Vec<LimbZone> {
    skin.joints
        .iter()
        .map(|&node_idx| {
            let name = doc
                .nodes
                .get(node_idx)
                .and_then(|n| n.name.as_deref())
                .unwrap_or("")
                .to_ascii_lowercase();
            let is_left = name.contains("left")
                || name.ends_with(".l")
                || name.contains(".l_")
                || name.ends_with("_l")
                || name.contains("l_");
            let is_right = name.contains("right")
                || name.ends_with(".r")
                || name.contains(".r_")
                || name.ends_with("_r")
                || name.contains("r_");

            if name.contains("clavicle")
                || name.contains("mixamorig:leftshoulder")
                || name.contains("mixamorig:rightshoulder")
                || name.contains("shoulder.l")
                || name.contains("shoulder.r")
            {
                LimbZone::Body
            } else if name.contains("head") || name.contains("neck") {
                LimbZone::Head
            } else if name.contains("gun")
                || name.contains("barrel")
                || name.contains("muzzle")
            {
                LimbZone::RightForearm
            } else if name.contains("forearm")
                || name.contains("lowerarm")
                || name.contains("elbow")
                || name.contains("hand")
                || name.contains("wrist")
                || name.contains("blade")
                || name.contains("claw")
            {
                if is_left {
                    LimbZone::LeftForearm
                } else if is_right {
                    LimbZone::RightForearm
                } else {
                    LimbZone::Body
                }
            } else if name.contains("arm") || name.contains("shoulder") {
                if is_left {
                    LimbZone::LeftArm
                } else if is_right {
                    LimbZone::RightArm
                } else {
                    LimbZone::Body
                }
            } else if name.contains("shin")
                || name.contains("calf")
                || name.contains("lowerleg")
                || name.contains("knee")
                || name.contains("foot")
                || name.contains("toe")
                || name.contains("ankle")
            {
                if is_left {
                    LimbZone::LeftShin
                } else if is_right {
                    LimbZone::RightShin
                } else {
                    LimbZone::Body
                }
            } else if name.contains("leg") || name.contains("thigh") || name.contains("hip") {
                if is_left {
                    LimbZone::LeftLeg
                } else if is_right {
                    LimbZone::RightLeg
                } else {
                    LimbZone::Body
                }
            } else {
                LimbZone::Body
            }
        })
        .collect()
}

fn dominant_skin_limb(joint_zones: &[LimbZone], j: [u16; 4], w: [f32; 4]) -> Option<(LimbZone, f32)> {
    let mut accum = [0.0_f32; 10];
    for k in 0..4 {
        let weight = w[k];
        if weight <= 0.0 {
            continue;
        }
        let zone = joint_zones
            .get(j[k] as usize)
            .copied()
            .unwrap_or(LimbZone::Body);
        accum[zone.slot_index()] += weight;
    }
    let all = [
        LimbZone::Body,
        LimbZone::Head,
        LimbZone::RightArm,
        LimbZone::RightForearm,
        LimbZone::LeftArm,
        LimbZone::LeftForearm,
        LimbZone::RightLeg,
        LimbZone::RightShin,
        LimbZone::LeftLeg,
        LimbZone::LeftShin,
    ];
    let mut best_idx = 0;
    let mut best_w = 0.0_f32;
    for (i, &val) in accum.iter().enumerate() {
        if val > best_w {
            best_w = val;
            best_idx = i;
        }
    }
    if best_w > 0.01 {
        Some((all[best_idx], best_w.clamp(0.0, 1.0)))
    } else {
        None
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfDoc {
    #[serde(default)]
    nodes: Vec<GltfNode>,
    #[serde(default)]
    meshes: Vec<GltfMesh>,
    #[serde(default)]
    skins: Vec<GltfSkin>,
    #[serde(default)]
    accessors: Vec<GltfAccessor>,
    #[serde(default)]
    buffer_views: Vec<GltfBufferView>,
    #[serde(default)]
    images: Vec<GltfImage>,
    #[serde(default)]
    textures: Vec<GltfTexture>,
    #[serde(default)]
    materials: Vec<GltfMaterial>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfTexture {
    source: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfMaterial {
    pbr_metallic_roughness: Option<GltfPbrMetallicRoughness>,
    extensions: Option<GltfMaterialExtensions>,
}

#[derive(Deserialize)]
struct GltfMaterialExtensions {
    #[serde(rename = "KHR_materials_pbrSpecularGlossiness")]
    spec_gloss: Option<GltfSpecGloss>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfSpecGloss {
    diffuse_texture: Option<GltfTextureInfo>,
    diffuse_factor: Option<[f32; 4]>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfPbrMetallicRoughness {
    base_color_texture: Option<GltfTextureInfo>,
    base_color_factor: Option<[f32; 4]>,
}

#[derive(Deserialize)]
struct GltfTextureInfo {
    index: usize,
}

fn prim_base_color_image(doc: &GltfDoc) -> Option<usize> {
    for mat in &doc.materials {
        if let Some(pbr) = &mat.pbr_metallic_roughness {
            if let Some(tex_info) = &pbr.base_color_texture {
                if let Some(tex) = doc.textures.get(tex_info.index) {
                    if let Some(src) = tex.source {
                        return Some(src);
                    }
                }
            }
        }
        if let Some(ext) = &mat.extensions {
            if let Some(sg) = &ext.spec_gloss {
                if let Some(tex_info) = &sg.diffuse_texture {
                    if let Some(tex) = doc.textures.get(tex_info.index) {
                        if let Some(src) = tex.source {
                            return Some(src);
                        }
                    }
                }
            }
        }
    }
    None
}

fn prim_solid_color_rgba(doc: &GltfDoc) -> Option<[u8; 4]> {
    for mat in &doc.materials {
        let factor = mat
            .pbr_metallic_roughness
            .as_ref()
            .and_then(|p| p.base_color_factor)
            .or_else(|| {
                mat.extensions
                    .as_ref()
                    .and_then(|e| e.spec_gloss.as_ref())
                    .and_then(|s| s.diffuse_factor)
            });
        if let Some(f) = factor {
            return Some([
                (f[0].clamp(0.0, 1.0) * 255.0).round() as u8,
                (f[1].clamp(0.0, 1.0) * 255.0).round() as u8,
                (f[2].clamp(0.0, 1.0) * 255.0).round() as u8,
                (f[3].clamp(0.0, 1.0) * 255.0).round() as u8,
            ]);
        }
    }
    None
}

#[derive(Deserialize)]
struct GltfSkin {
    #[serde(default)]
    joints: Vec<usize>,
}

#[derive(Deserialize)]
struct GltfNode {
    name: Option<String>,
    #[serde(default)]
    children: Vec<usize>,
    mesh: Option<usize>,
    skin: Option<usize>,
    matrix: Option<[f32; 16]>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
}

#[derive(Deserialize)]
struct GltfMesh {
    #[serde(default)]
    primitives: Vec<GltfPrimitive>,
}

#[derive(Deserialize)]
struct GltfPrimitive {
    attributes: HashMap<String, usize>,
    indices: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfAccessor {
    buffer_view: usize,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    count: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfBufferView {
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GltfImage {
    buffer_view: Option<usize>,
}

fn node_local_mat(n: &GltfNode) -> Mat4 {
    if let Some(m) = n.matrix {
        return Mat4::from_cols_array(&m);
    }
    let t = Vec3::from_array(n.translation.unwrap_or([0.0; 3]));
    let r = n.rotation.map(Quat::from_array).unwrap_or(Quat::IDENTITY);
    let s = Vec3::from_array(n.scale.unwrap_or([1.0, 1.0, 1.0]));
    Mat4::from_scale_rotation_translation(s, r, t)
}

fn compute_node_world_matrices(doc: &GltfDoc) -> Vec<Mat4> {
    let n = doc.nodes.len();
    let mut has_parent = vec![false; n];
    for node in &doc.nodes {
        for &c in &node.children {
            if c < n {
                has_parent[c] = true;
            }
        }
    }
    let mut out = vec![Mat4::IDENTITY; n];
    fn dfs(doc: &GltfDoc, idx: usize, parent: Mat4, out: &mut [Mat4]) {
        if idx >= doc.nodes.len() {
            return;
        }
        let world = parent * node_local_mat(&doc.nodes[idx]);
        out[idx] = world;
        for &ch in &doc.nodes[idx].children {
            dfs(doc, ch, world, out);
        }
    }
    for i in 0..n {
        if !has_parent[i] {
            dfs(doc, i, Mat4::IDENTITY, &mut out);
        }
    }
    out
}

fn read_vec3_f32(doc: &GltfDoc, bin: &[u8], acc_idx: usize) -> Result<Vec<Vec3>, String> {
    let acc = doc.accessors.get(acc_idx).ok_or("Nieprawidłowy accessor VEC3")?;
    let bv = doc
        .buffer_views
        .get(acc.buffer_view)
        .ok_or("Nieprawidłowy bufferView")?;
    let stride = bv.byte_stride.unwrap_or(12).max(12);
    let start = bv.byte_offset + acc.byte_offset;
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let o = start + i * stride;
        if o + 12 > bin.len() {
            return Err("Przekroczono bufor VEC3 w GLB".into());
        }
        let x = f32::from_le_bytes(bin[o..o + 4].try_into().unwrap());
        let y = f32::from_le_bytes(bin[o + 4..o + 8].try_into().unwrap());
        let z = f32::from_le_bytes(bin[o + 8..o + 12].try_into().unwrap());
        out.push(Vec3::new(x, y, z));
    }
    Ok(out)
}

fn read_vec2_f32(doc: &GltfDoc, bin: &[u8], acc_idx: usize) -> Result<Vec<[f32; 2]>, String> {
    let acc = doc.accessors.get(acc_idx).ok_or("Nieprawidłowy accessor VEC2")?;
    let bv = doc
        .buffer_views
        .get(acc.buffer_view)
        .ok_or("Nieprawidłowy bufferView")?;
    let stride = bv.byte_stride.unwrap_or(8).max(8);
    let start = bv.byte_offset + acc.byte_offset;
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let o = start + i * stride;
        if o + 8 > bin.len() {
            return Err("Przekroczono bufor VEC2 w GLB".into());
        }
        let u = f32::from_le_bytes(bin[o..o + 4].try_into().unwrap());
        let v = f32::from_le_bytes(bin[o + 4..o + 8].try_into().unwrap());
        out.push([u, v]);
    }
    Ok(out)
}

fn read_vec4_f32(doc: &GltfDoc, bin: &[u8], acc_idx: usize) -> Result<Vec<[f32; 4]>, String> {
    let acc = doc.accessors.get(acc_idx).ok_or("Nieprawidłowy accessor VEC4")?;
    let bv = doc
        .buffer_views
        .get(acc.buffer_view)
        .ok_or("Nieprawidłowy bufferView")?;
    let stride = bv.byte_stride.unwrap_or(16).max(16);
    let start = bv.byte_offset + acc.byte_offset;
    let mut out = Vec::with_capacity(acc.count);
    for i in 0..acc.count {
        let o = start + i * stride;
        if o + 16 > bin.len() {
            return Err("Przekroczono bufor VEC4 w GLB".into());
        }
        out.push([
            f32::from_le_bytes(bin[o..o + 4].try_into().unwrap()),
            f32::from_le_bytes(bin[o + 4..o + 8].try_into().unwrap()),
            f32::from_le_bytes(bin[o + 8..o + 12].try_into().unwrap()),
            f32::from_le_bytes(bin[o + 12..o + 16].try_into().unwrap()),
        ]);
    }
    Ok(out)
}

fn read_uvec4(doc: &GltfDoc, bin: &[u8], acc_idx: usize) -> Result<Vec<[u16; 4]>, String> {
    let acc = doc.accessors.get(acc_idx).ok_or("Nieprawidłowy accessor JOINTS_0")?;
    let bv = doc
        .buffer_views
        .get(acc.buffer_view)
        .ok_or("Nieprawidłowy bufferView JOINTS_0")?;
    let start = bv.byte_offset + acc.byte_offset;
    let mut out = Vec::with_capacity(acc.count);
    match acc.component_type {
        5121 => {
            let stride = bv.byte_stride.unwrap_or(4).max(4);
            for i in 0..acc.count {
                let o = start + i * stride;
                if o + 4 > bin.len() {
                    return Err("Przekroczono bufor u8 JOINTS_0".into());
                }
                out.push([
                    bin[o] as u16,
                    bin[o + 1] as u16,
                    bin[o + 2] as u16,
                    bin[o + 3] as u16,
                ]);
            }
        }
        5123 => {
            let stride = bv.byte_stride.unwrap_or(8).max(8);
            for i in 0..acc.count {
                let o = start + i * stride;
                if o + 8 > bin.len() {
                    return Err("Przekroczono bufor u16 JOINTS_0".into());
                }
                out.push([
                    u16::from_le_bytes(bin[o..o + 2].try_into().unwrap()),
                    u16::from_le_bytes(bin[o + 2..o + 4].try_into().unwrap()),
                    u16::from_le_bytes(bin[o + 4..o + 6].try_into().unwrap()),
                    u16::from_le_bytes(bin[o + 6..o + 8].try_into().unwrap()),
                ]);
            }
        }
        other => return Err(format!("Nieobsługiwany typ JOINTS_0: {other}")),
    }
    Ok(out)
}

fn read_indices_u32(doc: &GltfDoc, bin: &[u8], acc_idx: usize) -> Result<Vec<u32>, String> {
    let acc = doc
        .accessors
        .get(acc_idx)
        .ok_or("Nieprawidłowy accessor indeksów")?;
    let bv = doc
        .buffer_views
        .get(acc.buffer_view)
        .ok_or("Nieprawidłowy bufferView indeksów")?;
    let start = bv.byte_offset + acc.byte_offset;
    let mut out = Vec::with_capacity(acc.count);
    match acc.component_type {
        5125 => {
            let stride = bv.byte_stride.unwrap_or(4).max(4);
            for i in 0..acc.count {
                let o = start + i * stride;
                if o + 4 > bin.len() {
                    return Err("Przekroczono bufor u32 indeksów".into());
                }
                out.push(u32::from_le_bytes(bin[o..o + 4].try_into().unwrap()));
            }
        }
        5123 => {
            let stride = bv.byte_stride.unwrap_or(2).max(2);
            for i in 0..acc.count {
                let o = start + i * stride;
                if o + 2 > bin.len() {
                    return Err("Przekroczono bufor u16 indeksów".into());
                }
                out.push(u16::from_le_bytes(bin[o..o + 2].try_into().unwrap()) as u32);
            }
        }
        5121 => {
            for i in 0..acc.count {
                let o = start + i;
                if o >= bin.len() {
                    return Err("Przekroczono bufor u8 indeksów".into());
                }
                out.push(bin[o] as u32);
            }
        }
        other => return Err(format!("Nieobsługiwany typ indeksów GLB: {other}")),
    }
    Ok(out)
}

#[derive(Debug, Clone)]
pub struct GlbWeaponVertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
}

#[derive(Debug, Clone)]
pub struct GlbWeaponModel {
    pub label: &'static str,
    pub vertices: Vec<GlbWeaponVertex>,
    pub indices: Vec<u32>,
    pub texture_rgba: Option<Vec<u8>>,
    pub muzzle_local: Vec3,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

static WEAPON_MODELS: OnceLock<[Option<GlbWeaponModel>; 4]> = OnceLock::new();
static WEAPON_TEX_INDICES: [AtomicU32; 4] = [
    AtomicU32::new(25), // fallback GunmetalBrushed/Iron if texture not yet uploaded
    AtomicU32::new(25),
    AtomicU32::new(25),
    AtomicU32::new(25),
];

struct WeaponGlbSpec {
    label: &'static str,
    paths: &'static [&'static str],
    pre_rot: Quat,
    target_len: f32,
    local_offset: Vec3,
    muzzle_local: Vec3,
}

fn weapon_specs() -> [WeaponGlbSpec; 4] {
    use std::f32::consts::{FRAC_PI_2, PI};
    [
        WeaponGlbSpec {
            label: "gun shotgun",
            paths: &["assets/guns/shotgun.glb"],
            pre_rot: Quat::from_rotation_y(-FRAC_PI_2),
            target_len: 0.86,
            local_offset: Vec3::new(0.0, -0.01, -0.14),
            muzzle_local: Vec3::new(0.0, 0.04, -0.58),
        },
        WeaponGlbSpec {
            label: "gun nailgun",
            paths: &["assets/guns/nailgun.glb"],
            pre_rot: Quat::from_rotation_z(PI) * Quat::from_rotation_x(-FRAC_PI_2),
            target_len: 0.86,
            local_offset: Vec3::new(0.0, 0.01, -0.14),
            muzzle_local: Vec3::new(0.0, 0.03, -0.58),
        },
        WeaponGlbSpec {
            label: "gun rocket_launcher",
            paths: &[
                "assets/guns/rocket_laucnher.glb",
                "assets/guns/rocket_launcher.glb",
            ],
            pre_rot: Quat::IDENTITY,
            target_len: 0.92,
            local_offset: Vec3::new(0.0, 0.01, -0.16),
            muzzle_local: Vec3::new(0.0, 0.04, -0.63),
        },
        WeaponGlbSpec {
            label: "gun railgun",
            paths: &["assets/guns/railgun.glb"],
            pre_rot: Quat::from_rotation_y(PI),
            target_len: 1.00,
            local_offset: Vec3::new(0.0, 0.01, -0.18),
            muzzle_local: Vec3::new(0.0, 0.02, -0.68),
        },
    ]
}

fn load_weapon_model_from_spec(spec: &WeaponGlbSpec) -> Option<GlbWeaponModel> {
    let raw = spec
        .paths
        .iter()
        .find_map(|p| GlbRawData::from_file(Path::new(p)).ok())?;

    let mut r_min = Vec3::splat(f32::MAX);
    let mut r_max = Vec3::splat(f32::MIN);
    let mut rotated: Vec<(Vec3, Vec3, [f32; 2])> = Vec::with_capacity(raw.vertices.len());
    for rv in &raw.vertices {
        let p = spec.pre_rot * rv.pos;
        let n = (spec.pre_rot * rv.normal).normalize_or(Vec3::Y);
        r_min = r_min.min(p);
        r_max = r_max.max(p);
        rotated.push((p, n, rv.uv));
    }

    let center = (r_min + r_max) * 0.5;
    let z_span = (r_max.z - r_min.z).max(0.001);
    let norm_scale = spec.target_len / z_span;

    let mut bounds_min = Vec3::splat(f32::MAX);
    let mut bounds_max = Vec3::splat(f32::MIN);
    let mut vertices = Vec::with_capacity(rotated.len());
    for (p, normal, uv) in rotated {
        let np = (p - center) * norm_scale + spec.local_offset;
        bounds_min = bounds_min.min(np);
        bounds_max = bounds_max.max(np);
        vertices.push(GlbWeaponVertex { pos: np, normal, uv });
    }

    Some(GlbWeaponModel {
        label: spec.label,
        vertices,
        indices: raw.indices,
        texture_rgba: raw.texture_rgba,
        muzzle_local: spec.muzzle_local,
        bounds_min,
        bounds_max,
    })
}

fn cached_weapon_models() -> &'static [Option<GlbWeaponModel>; 4] {
    WEAPON_MODELS.get_or_init(|| {
        let specs = weapon_specs();
        [
            load_weapon_model_from_spec(&specs[0]),
            load_weapon_model_from_spec(&specs[1]),
            load_weapon_model_from_spec(&specs[2]),
            load_weapon_model_from_spec(&specs[3]),
        ]
    })
}

/// Returns `(weapon_slot, name, rgba)` for every loaded weapon GLB with an embedded texture.
pub fn weapon_model_textures() -> Vec<(usize, &'static str, Vec<u8>)> {
    let mut out = Vec::new();
    for (slot, opt) in cached_weapon_models().iter().enumerate() {
        if let Some(m) = opt {
            if let Some(rgba) = &m.texture_rgba {
                out.push((slot, m.label, rgba.clone()));
            }
        }
    }
    out
}

/// Stores the uploaded texture-array layer index for a weapon GLB slot (`0..=3`).
pub fn set_weapon_tex_index(slot: usize, tex_idx: u32) {
    if let Some(atom) = WEAPON_TEX_INDICES.get(slot) {
        atom.store(tex_idx, Ordering::Relaxed);
    }
}

/// Pushes a pre-calibrated GLB weapon mesh into `verts`/`idx`, returning its local muzzle position if loaded.
pub fn push_glb_weapon_mesh(
    verts: &mut Vec<Vertex>,
    idx: &mut Vec<u32>,
    slot: usize,
    pivot: Vec3,
    rot: Quat,
    scale: f32,
) -> Option<Vec3> {
    let model = cached_weapon_models().get(slot)?.as_ref()?;
    let tex_index = WEAPON_TEX_INDICES
        .get(slot)
        .map(|a| a.load(Ordering::Relaxed))
        .unwrap_or(25);
    let base_v = verts.len() as u32;
    for gv in &model.vertices {
        let wp = pivot + rot * (gv.pos * scale);
        let wn = (rot * gv.normal).normalize_or(Vec3::Y);
        verts.push(Vertex {
            position: wp.to_array(),
            normal: wn.to_array(),
            uv: gv.uv,
            tex_index,
        });
    }
    idx.extend(model.indices.iter().map(|&i| base_v + i));
    Some(model.muzzle_local)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnemyArmPose {
    Natural,
    DropTPose,
    CannonRightArm,
    ChthonClaws,
    FishSwim,
}

#[derive(Debug, Clone)]
pub struct GlbEnemyModel {
    pub label: &'static str,
    pub model: GlbPlayerModel,
    pub has_legs: bool,
    pub arm_pose: EnemyArmPose,
}

static ENEMY_MODELS: OnceLock<[Option<GlbEnemyModel>; 8]> = OnceLock::new();
static ENEMY_TEX_INDICES: [AtomicU32; 8] = [
    AtomicU32::new(13),
    AtomicU32::new(14),
    AtomicU32::new(48),
    AtomicU32::new(49),
    AtomicU32::new(57),
    AtomicU32::new(54),
    AtomicU32::new(55),
    AtomicU32::new(13),
];

struct EnemyGlbSpec {
    label: &'static str,
    path: &'static str,
    facing_yaw_deg: f32,
    target_height: f32,
    arm_pose: EnemyArmPose,
    has_legs: bool,
}

fn enemy_specs() -> [EnemyGlbSpec; 7] {
    [
        EnemyGlbSpec {
            label: "enemy grunt",
            path: "assets/opponents/classic_quake_grunt_zombie_scream.glb",
            facing_yaw_deg: 180.0,
            target_height: 1.78,
            arm_pose: EnemyArmPose::DropTPose,
            has_legs: true,
        },
        EnemyGlbSpec {
            label: "enemy fiend",
            path: "assets/opponents/alien_slasher_enemy.glb",
            facing_yaw_deg: 90.0,
            target_height: 1.66,
            arm_pose: EnemyArmPose::Natural,
            has_legs: true,
        },
        EnemyGlbSpec {
            label: "enemy ogre",
            path: "assets/opponents/mutant_grunt.glb",
            facing_yaw_deg: 180.0,
            target_height: 2.24,
            arm_pose: EnemyArmPose::CannonRightArm,
            has_legs: true,
        },
        EnemyGlbSpec {
            label: "enemy shambler",
            path: "assets/opponents/shambler.glb",
            facing_yaw_deg: 0.0,
            target_height: 2.76,
            arm_pose: EnemyArmPose::Natural,
            has_legs: true,
        },
        EnemyGlbSpec {
            label: "enemy enforcer",
            path: "assets/opponents/pc_computer_-_quake_2_-_gunner.glb",
            facing_yaw_deg: 180.0,
            target_height: 1.92,
            arm_pose: EnemyArmPose::Natural,
            has_legs: true,
        },
        EnemyGlbSpec {
            label: "enemy cyborg",
            path: "assets/opponents/pc_computer_-_quake_2_-_machine_gun_guardian_2.glb",
            facing_yaw_deg: 180.0,
            target_height: 2.20,
            arm_pose: EnemyArmPose::Natural,
            has_legs: true,
        },
        EnemyGlbSpec {
            label: "enemy chthon",
            path: "assets/opponents/chthon.glb",
            facing_yaw_deg: 90.0,
            target_height: 2.88,
            arm_pose: EnemyArmPose::ChthonClaws,
            has_legs: false,
        },
    ]
}

fn load_enemy_model_from_spec(spec: &EnemyGlbSpec) -> Option<GlbEnemyModel> {
    let raw = GlbRawData::from_file(Path::new(spec.path)).ok()?;
    let t_pose_flag = matches!(
        spec.arm_pose,
        EnemyArmPose::DropTPose | EnemyArmPose::ChthonClaws
    );
    let rig = auto_detect_rig_with_params(
        &raw,
        Some(spec.facing_yaw_deg),
        spec.target_height,
        Some(t_pose_flag),
        spec.has_legs,
    );
    let model = GlbPlayerModel::from_raw_ex(&raw, rig, spec.has_legs);
    Some(GlbEnemyModel {
        label: spec.label,
        model,
        has_legs: spec.has_legs,
        arm_pose: spec.arm_pose,
    })
}

fn cached_enemy_models() -> &'static [Option<GlbEnemyModel>; 8] {
    ENEMY_MODELS.get_or_init(|| {
        let specs = enemy_specs();
        [
            load_enemy_model_from_spec(&specs[0]),
            load_enemy_model_from_spec(&specs[1]),
            load_enemy_model_from_spec(&specs[2]),
            load_enemy_model_from_spec(&specs[3]),
            load_enemy_model_from_spec(&specs[4]),
            load_enemy_model_from_spec(&specs[5]),
            load_enemy_model_from_spec(&specs[6]),
            super::quake_assets::load_fish_enemy_model(),
        ]
    })
}

/// Returns `(enemy_slot, name, rgba)` for every loaded opponent GLB with an embedded texture.
pub fn enemy_model_textures() -> Vec<(usize, &'static str, Vec<u8>)> {
    let mut out = Vec::new();
    for (slot, opt) in cached_enemy_models().iter().enumerate() {
        if let Some(m) = opt {
            if let Some(rgba) = &m.model.texture_rgba {
                out.push((slot, m.label, rgba.clone()));
            }
        }
    }
    out
}

/// Stores the uploaded texture-array layer index for an opponent GLB slot (`0..=6`).
pub fn set_enemy_tex_index(slot: usize, tex_idx: u32) {
    if let Some(atom) = ENEMY_TEX_INDICES.get(slot) {
        atom.store(tex_idx, Ordering::Relaxed);
    }
}

/// Pushes an animated opponent GLB mesh into `verts`/`idx`; returns `false` if no GLB is present for `slot`.
#[allow(clippy::too_many_arguments)]
pub fn push_glb_enemy_mesh(
    verts: &mut Vec<Vertex>,
    idx: &mut Vec<u32>,
    slot: usize,
    feet_pos: Vec3,
    yaw: f32,
    walk_phase: f32,
    moving: bool,
    attack_pulse: f32,
    hit_flash: bool,
) -> bool {
    let Some(em) = cached_enemy_models().get(slot).and_then(|o| o.as_ref()) else {
        return false;
    };
    let tex_idx = if hit_flash {
        5 // TextureKind::Lava
    } else {
        ENEMY_TEX_INDICES
            .get(slot)
            .map(|a| a.load(Ordering::Relaxed))
            .unwrap_or(13)
    };
    if em.arm_pose == EnemyArmPose::FishSwim {
        super::quake_assets::push_fish_enemy_mesh(
            verts,
            idx,
            em,
            feet_pos,
            yaw,
            walk_phase,
            moving,
            attack_pulse,
            tex_idx,
        );
        return true;
    }
    let amp = if moving { 1.0 } else { 0.0 };
    let swing = walk_phase.sin() * 0.18 * amp;
    let stride = walk_phase.sin() * 0.56 * amp;
    let atk = attack_pulse.clamp(0.0, 1.0);
    let knee_max = em.model.rig.knee_bend_deg.to_radians();

    let (r_arm, r_forearm, l_arm, l_forearm) = match em.arm_pose {
        EnemyArmPose::DropTPose => {
            let ra = Quat::from_rotation_x(0.35 + atk * 0.30 + swing * 0.8)
                * Quat::from_rotation_z(-1.12);
            let rf = Quat::from_rotation_x((0.28 + atk * 0.32).min(0.9));
            let la = Quat::from_rotation_x(0.35 + atk * 0.20 - swing * 0.8)
                * Quat::from_rotation_z(1.12);
            let lf = Quat::from_rotation_x((0.28 + atk * 0.20).min(0.9));
            (ra, rf, la, lf)
        }
        EnemyArmPose::CannonRightArm => {
            // Right arm + cannon points forward (-Z) and kicks when firing; left arm rests idle
            let ra = Quat::from_rotation_x(0.85 + atk * 0.28)
                * Quat::from_rotation_y(0.55);
            let la = Quat::from_rotation_z(0.28);
            (ra, Quat::IDENTITY, la, Quat::IDENTITY)
        }
        EnemyArmPose::ChthonClaws => {
            let ra = Quat::from_rotation_y(0.68 + atk * 0.28)
                * Quat::from_rotation_z(-0.22 - swing * 0.4);
            let la = Quat::from_rotation_y(-0.68 - atk * 0.28)
                * Quat::from_rotation_z(0.22 + swing * 0.4);
            (ra, Quat::IDENTITY, la, Quat::IDENTITY)
        }
        EnemyArmPose::Natural | EnemyArmPose::FishSwim => {
            let ra = Quat::from_rotation_x(swing * 0.8 + atk * 0.32);
            let rf = Quat::from_rotation_x((atk * 0.25).min(0.6));
            let la = Quat::from_rotation_x(-swing * 0.8 + atk * 0.32);
            let lf = Quat::from_rotation_x((atk * 0.25).min(0.6));
            (ra, rf, la, lf)
        }
    };

    let (r_leg, r_shin, l_leg, l_shin, body_tilt, walk_bob) = if em.has_legs {
        let rk = ((-walk_phase.sin() * 0.5 + 0.5) * knee_max * amp + 0.05 * amp).min(1.35);
        let lk = ((walk_phase.sin() * 0.5 + 0.5) * knee_max * amp + 0.05 * amp).min(1.35);
        let bob = walk_phase.cos().abs() * 0.025 * amp;
        let tilt = Quat::from_rotation_x(atk * 0.10);
        (
            Quat::from_rotation_x(stride),
            Quat::from_rotation_x(-rk),
            Quat::from_rotation_x(-stride),
            Quat::from_rotation_x(-lk),
            tilt,
            bob,
        )
    } else {
        // Aquatic / toxic Chthon: torso sways & surges without leg deformation
        let sway = (walk_phase * 0.6).sin() * 0.06;
        let tilt = Quat::from_rotation_z(sway) * Quat::from_rotation_x(atk * 0.16);
        let bob = (walk_phase * 0.8).cos() * 0.04;
        (
            Quat::IDENTITY,
            Quat::IDENTITY,
            Quat::IDENTITY,
            Quat::IDENTITY,
            tilt,
            bob,
        )
    };

    let rots = ComputedLimbRotations {
        head: Quat::from_rotation_x(atk * 0.14),
        r_arm,
        r_forearm,
        l_arm,
        l_forearm,
        r_leg,
        r_shin,
        l_leg,
        l_shin,
    };

    em.model.push_animated_with_rots(
        verts,
        idx,
        feet_pos,
        yaw,
        rots,
        1.0,
        walk_bob,
        body_tilt,
        tex_idx,
    );
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_and_orients_all_seven_opponent_glbs() {
        let specs = enemy_specs();
        for (slot, spec) in specs.iter().enumerate() {
            let em = load_enemy_model_from_spec(spec)
                .unwrap_or_else(|| panic!("expected opponent GLB for slot {slot} ({})", spec.label));
            assert!(
                !em.model.vertices.is_empty() && !em.model.indices.is_empty(),
                "{} has empty geometry",
                spec.label
            );
            assert!(
                em.model.texture_rgba.is_some(),
                "{} should have embedded baseColor texture",
                spec.label
            );
            let mut min_y = f32::MAX;
            let mut max_y = f32::MIN;
            for v in &em.model.vertices {
                min_y = min_y.min(v.pos.y);
                max_y = max_y.max(v.pos.y);
            }
            assert!(
                min_y.abs() < 0.05 && (max_y - spec.target_height).abs() < 0.08,
                "{} height normalization expected [0..{:.2}], got [{min_y:.3}..{max_y:.3}]",
                spec.label,
                spec.target_height
            );
            if !spec.has_legs {
                assert!(
                    em.model.vertices.iter().all(|v| {
                        !matches!(
                            v.zone,
                            LimbZone::RightLeg
                                | LimbZone::RightShin
                                | LimbZone::LeftLeg
                                | LimbZone::LeftShin
                        )
                    }),
                    "legless opponent {} must not assign leg zones",
                    spec.label
                );
            }
        }

        // Ogre right arm cannon must extend forward (-Z) seamlessly when posed
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        assert!(push_glb_enemy_mesh(
            &mut verts,
            &mut idx,
            2,
            Vec3::ZERO,
            0.0,
            0.0,
            false,
            0.0,
            false
        ));
        let min_z = verts.iter().map(|v| v.position[2]).fold(f32::MAX, f32::min);
        assert!(
            min_z < -0.55,
            "Ogre cannon arm should aim forward (-Z), got min_z={min_z:.3}"
        );
    }

    #[test]
    fn loads_and_orients_all_four_gun_glbs() {
        let specs = weapon_specs();
        for (slot, spec) in specs.iter().enumerate() {
            let model = load_weapon_model_from_spec(spec)
                .unwrap_or_else(|| panic!("expected GLB for slot {slot} ({})", spec.label));
            assert!(
                !model.vertices.is_empty() && !model.indices.is_empty(),
                "{} has empty geometry",
                spec.label
            );
            assert!(
                model.texture_rgba.is_some(),
                "{} should have embedded baseColor texture",
                spec.label
            );
            let z_span = model.bounds_max.z - model.bounds_min.z;
            let x_span = model.bounds_max.x - model.bounds_min.x;
            assert!(
                z_span > x_span * 1.8,
                "{} should extend primarily along -Z/+Z (z_span={z_span:.3}, x_span={x_span:.3})",
                spec.label
            );
            assert!(
                model.bounds_min.z < -0.50 && model.bounds_max.z < 0.45,
                "{} Z bounds should span roughly [-0.68..+0.35], got [{:.3}..{:.3}]",
                spec.label,
                model.bounds_min.z,
                model.bounds_max.z
            );
        }
    }

    #[test]
    fn loads_rigs_all_joints_including_elbows_and_knees() {
        let raw = GlbRawData::from_file(&model_glb_path("player.glb"))
            .expect("assets/models/player.glb should load");
        let rig = auto_detect_rig(&raw, None);
        assert!(rig.t_pose_arms);
        let model = GlbPlayerModel::from_raw(&raw, rig.clone());
        assert_eq!(model.vertices.len(), 512);
        assert_eq!(model.indices.len(), 2154);

        for zone in [
            LimbZone::Body,
            LimbZone::Head,
            LimbZone::RightArm,
            LimbZone::RightForearm,
            LimbZone::LeftArm,
            LimbZone::LeftForearm,
            LimbZone::RightLeg,
            LimbZone::RightShin,
            LimbZone::LeftLeg,
            LimbZone::LeftShin,
        ] {
            assert!(
                model.vertices.iter().any(|v| v.zone == zone),
                "expected joint zone {zone:?} to have vertices"
            );
        }

        let mut verts = Vec::new();
        let mut idx = Vec::new();
        model.push_animated_player(
            &mut verts,
            &mut idx,
            Vec3::ZERO,
            0.0,
            PlayerAnimPose {
                pitch: 0.0,
                scale_y: 1.0,
                reload_frac: 0.0,
                walk_phase: std::f32::consts::FRAC_PI_2,
                walk_amp: 1.0,
                grounded: true,
                bind_pose: false,
            },
            72,
        );
        let r_shin_avg_z: f32 = model
            .vertices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.zone == LimbZone::RightShin && v.blend > 0.8)
            .map(|(i, _)| verts[i].position[2])
            .sum();
        let l_shin_avg_z: f32 = model
            .vertices
            .iter()
            .enumerate()
            .filter(|(_, v)| v.zone == LimbZone::LeftShin && v.blend > 0.8)
            .map(|(i, _)| verts[i].position[2])
            .sum();
        assert!(
            r_shin_avg_z < -0.5 && l_shin_avg_z > 0.5,
            "expected opposite shin stride Z, got R={r_shin_avg_z}, L={l_shin_avg_z}"
        );
    }

    #[test]
    fn auto_orients_zup_a_pose_character_and_reads_spec_gloss_texture() {
        // Synthetic Z-up humanoid matching prohomocis.glb axes: height in +Z, arms slanted in +-Y, facing +X
        let mut pts = Vec::new();
        // Feet & legs (Z = 0.0..3.6, protruding forward in +X)
        for &(y_s, x_toe) in &[(-0.7, 0.8), (0.7, 0.8), (-0.5, 0.0), (0.5, 0.0)] {
            pts.push(Vec3::new(x_toe, y_s, 0.1));
            pts.push(Vec3::new(-0.1, y_s, 1.8));
            pts.push(Vec3::new(0.1, y_s, 3.5));
        }
        // Torso & head (Z = 3.6..7.7, nose at +X)
        pts.push(Vec3::new(0.0, 0.0, 4.5));
        pts.push(Vec3::new(-0.3, -0.4, 5.2));
        pts.push(Vec3::new(0.3, 0.4, 5.2));
        pts.push(Vec3::new(0.85, 0.0, 7.0));
        pts.push(Vec3::new(0.0, 0.0, 7.7));
        // Diagonal A-pose arms (|Y| = 1.2..3.2, sloping Z = 5.4 down to 3.8)
        for side in [-1.0_f32, 1.0] {
            pts.push(Vec3::new(0.1, side * 1.4, 5.4));
            pts.push(Vec3::new(0.1, side * 2.3, 4.6));
            pts.push(Vec3::new(0.1, side * 3.2, 3.8));
        }

        let mut bmin = Vec3::splat(f32::MAX);
        let mut bmax = Vec3::splat(f32::MIN);
        let mut raw_verts = Vec::with_capacity(pts.len());
        let mut indices = Vec::new();
        for (i, p) in pts.iter().enumerate() {
            bmin = bmin.min(*p);
            bmax = bmax.max(*p);
            raw_verts.push(GlbRawVertex {
                pos: *p,
                normal: Vec3::X,
                uv: [0.5, 0.5],
                skin_zone: None,
            });
            if i >= 2 {
                indices.extend_from_slice(&[0, (i - 1) as u32, i as u32]);
            }
        }
        let raw = GlbRawData {
            vertices: raw_verts,
            indices,
            texture_rgba: None,
            has_gltf_skin: false,
            bounds_min: bmin,
            bounds_max: bmax,
        };

        let rig = auto_detect_rig(&raw, None);
        assert_eq!(rig.rot_x_deg, -90.0);
        assert_eq!(rig.facing_yaw_deg, 90.0);
        assert!(rig.t_pose_arms);
        assert!(
            rig.arm_down_deg > 10.0 && rig.arm_down_deg < 65.0,
            "expected A-pose arm_down_deg, got {}",
            rig.arm_down_deg
        );

        let model = GlbPlayerModel::from_raw(&raw, rig);
        let counts = model.limb_vertex_counts();
        assert!(counts[LimbZone::Head.slot_index()] >= 1);
        assert!(counts[LimbZone::RightArm.slot_index()] + counts[LimbZone::RightForearm.slot_index()] >= 2);
        assert!(counts[LimbZone::LeftArm.slot_index()] + counts[LimbZone::LeftForearm.slot_index()] >= 2);
        assert!(counts[LimbZone::RightLeg.slot_index()] + counts[LimbZone::RightShin.slot_index()] >= 1);
        assert!(counts[LimbZone::LeftLeg.slot_index()] + counts[LimbZone::LeftShin.slot_index()] >= 1);

        // Verify KHR_materials_pbrSpecularGlossiness diffuseTexture selection
        let doc: GltfDoc = serde_json::from_str(
            r#"{
              "materials": [{
                "extensions": {
                  "KHR_materials_pbrSpecularGlossiness": {
                    "diffuseTexture": { "index": 1 }
                  }
                }
              }],
              "textures": [{ "source": 0 }, { "source": 2 }]
            }"#,
        )
        .unwrap();
        assert_eq!(prim_base_color_image(&doc), Some(2));
    }
}
