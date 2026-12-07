//! Ładowarka modeli 3D z katalogów `assets/items/*.zip` (Wavefront OBJ+MTL) oraz `assets/opponents/*.zip` (COLLADA DAE).

use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;

use flate2::read::DeflateDecoder;
use glam::{Mat3, Quat, Vec3};

use super::glb::{
    EnemyArmPose, GlbEnemyModel, GlbPlayerModel, GlbVertex, LimbZone, RigProfile,
};
use super::textures::TEX_SIZE;
use super::Vertex;

const ITEMS_DIR: &str = "assets/items";
const ROTFISH_ZIP: &str = "assets/opponents/MS-DOS - Quake - Enemies - Rotfish.zip";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum ItemModelKind {
    Health10 = 0,
    Health25 = 1,
    Health100 = 2,
    SmallShell = 3,
    LargeShell = 4,
    SmallNail = 5,
    LargeNail = 6,
    SmallRocket = 7,
    LargeRocket = 8,
    SmallCell = 9,
    LargeCell = 10,
    Backpack = 11,
}

impl ItemModelKind {
    pub const COUNT: usize = 12;

    pub const ALL: [ItemModelKind; 12] = [
        ItemModelKind::Health10,
        ItemModelKind::Health25,
        ItemModelKind::Health100,
        ItemModelKind::SmallShell,
        ItemModelKind::LargeShell,
        ItemModelKind::SmallNail,
        ItemModelKind::LargeNail,
        ItemModelKind::SmallRocket,
        ItemModelKind::LargeRocket,
        ItemModelKind::SmallCell,
        ItemModelKind::LargeCell,
        ItemModelKind::Backpack,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    pub fn spec(self) -> (&'static str, &'static str, f32) {
        match self {
            ItemModelKind::Health10 => (
                "item health10",
                "MS-DOS - Quake - Powerups - Health 10.zip",
                0.50,
            ),
            ItemModelKind::Health25 => (
                "item health25",
                "MS-DOS - Quake - Powerups - Health 25.zip",
                0.58,
            ),
            ItemModelKind::Health100 => (
                "item health100",
                "MS-DOS - Quake - Powerups - Health 100.zip",
                0.62,
            ),
            ItemModelKind::SmallShell => (
                "item small_shell",
                "MS-DOS - Quake - Ammo - Small Shell.zip",
                0.50,
            ),
            ItemModelKind::LargeShell => (
                "item large_shell",
                "MS-DOS - Quake - Ammo - Large Shell.zip",
                0.60,
            ),
            ItemModelKind::SmallNail => (
                "item small_nail",
                "MS-DOS - Quake - Ammo - Small Nail.zip",
                0.50,
            ),
            ItemModelKind::LargeNail => (
                "item large_nail",
                "MS-DOS - Quake - Ammo - Large Nail.zip",
                0.60,
            ),
            ItemModelKind::SmallRocket => (
                "item small_rocket",
                "MS-DOS - Quake - Ammo - Small Rocket.zip",
                0.50,
            ),
            ItemModelKind::LargeRocket => (
                "item large_rocket",
                "MS-DOS - Quake - Ammo - Large Rocket.zip",
                0.60,
            ),
            ItemModelKind::SmallCell => (
                "item small_cell",
                "MS-DOS - Quake - Ammo - Small Cell.zip",
                0.50,
            ),
            ItemModelKind::LargeCell => (
                "item large_cell",
                "MS-DOS - Quake - Ammo - Large Cell (1).zip",
                0.60,
            ),
            ItemModelKind::Backpack => (
                "item backpack",
                "MS-DOS - Quake - Powerups - Backpack.zip",
                0.56,
            ),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ItemSubMesh {
    pub mat_name: String,
    pub texture_rgba: Option<Vec<u8>>,
    pub vertices: Vec<ObjVertex>,
    pub indices: Vec<u32>,
    pub tex_idx: u32,
}

#[derive(Debug, Clone)]
pub struct ObjVertex {
    pub pos: Vec3,
    pub normal: Vec3,
    pub uv: [f32; 2],
}

#[derive(Debug, Clone)]
pub struct ItemModel {
    pub label: &'static str,
    pub submeshes: Vec<ItemSubMesh>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

static ITEM_MODELS: OnceLock<[Option<ItemModel>; ItemModelKind::COUNT]> = OnceLock::new();
static ITEM_TEX_SLOTS: OnceLock<[Vec<AtomicU32>; ItemModelKind::COUNT]> = OnceLock::new();

fn read_zip_entries(zip_bytes: &[u8]) -> Option<HashMap<String, Vec<u8>>> {
    if zip_bytes.len() < 22 {
        return None;
    }
    let min_pos = zip_bytes.len().saturating_sub(65_557);
    let mut eocd = None;
    for i in (min_pos..=zip_bytes.len() - 22).rev() {
        if &zip_bytes[i..i + 4] == b"PK\x05\x06" {
            eocd = Some(i);
            break;
        }
    }
    let eocd_pos = eocd?;
    let total_entries =
        u16::from_le_bytes(zip_bytes[eocd_pos + 10..eocd_pos + 12].try_into().ok()?) as usize;
    let cd_offset =
        u32::from_le_bytes(zip_bytes[eocd_pos + 16..eocd_pos + 20].try_into().ok()?) as usize;
    if cd_offset >= zip_bytes.len() {
        return None;
    }

    let mut out = HashMap::new();
    let mut cur = cd_offset;
    for _ in 0..total_entries {
        if cur + 46 > zip_bytes.len() || &zip_bytes[cur..cur + 4] != b"PK\x01\x02" {
            break;
        }
        let method = u16::from_le_bytes(zip_bytes[cur + 10..cur + 12].try_into().ok()?);
        let comp_size =
            u32::from_le_bytes(zip_bytes[cur + 20..cur + 24].try_into().ok()?) as usize;
        let name_len =
            u16::from_le_bytes(zip_bytes[cur + 28..cur + 30].try_into().ok()?) as usize;
        let extra_len =
            u16::from_le_bytes(zip_bytes[cur + 30..cur + 32].try_into().ok()?) as usize;
        let comment_len =
            u16::from_le_bytes(zip_bytes[cur + 32..cur + 34].try_into().ok()?) as usize;
        let lfh_ofs =
            u32::from_le_bytes(zip_bytes[cur + 42..cur + 46].try_into().ok()?) as usize;
        if cur + 46 + name_len > zip_bytes.len() {
            break;
        }
        let fname = String::from_utf8_lossy(&zip_bytes[cur + 46..cur + 46 + name_len])
            .replace('\\', "/")
            .to_ascii_lowercase();
        cur += 46 + name_len + extra_len + comment_len;

        if lfh_ofs + 30 > zip_bytes.len() || &zip_bytes[lfh_ofs..lfh_ofs + 4] != b"PK\x03\x04" {
            continue;
        }
        let lfh_nlen =
            u16::from_le_bytes(zip_bytes[lfh_ofs + 26..lfh_ofs + 28].try_into().ok()?) as usize;
        let lfh_elen =
            u16::from_le_bytes(zip_bytes[lfh_ofs + 28..lfh_ofs + 30].try_into().ok()?) as usize;
        let data_ofs = lfh_ofs + 30 + lfh_nlen + lfh_elen;
        if data_ofs + comp_size > zip_bytes.len() {
            continue;
        }
        let payload = &zip_bytes[data_ofs..data_ofs + comp_size];
        let decompressed = match method {
            0 => payload.to_vec(),
            8 => {
                let mut dec = DeflateDecoder::new(payload);
                let mut buf = Vec::new();
                if dec.read_to_end(&mut buf).is_err() {
                    continue;
                }
                buf
            }
            _ => continue,
        };
        out.insert(fname, decompressed);
    }
    Some(out)
}

fn find_zip_entry<'a>(entries: &'a HashMap<String, Vec<u8>>, wanted: &str) -> Option<&'a [u8]> {
    let clean = wanted.trim().replace('\\', "/").to_ascii_lowercase();
    if clean.is_empty() {
        return None;
    }
    if let Some(exact) = entries.get(&clean) {
        return Some(exact.as_slice());
    }
    let suffix = format!("/{clean}");
    let basename = Path::new(&clean)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(&clean);
    let bsuf = format!("/{basename}");
    entries
        .iter()
        .find(|(k, _)| k.ends_with(&suffix) || k.ends_with(&bsuf) || *k == basename)
        .map(|(_, v)| v.as_slice())
}

fn decode_rgba64(
    bytes: &[u8],
    emission_bytes: Option<&[u8]>,
    filter: image::imageops::FilterType,
) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes)
        .ok()?
        .resize_exact(TEX_SIZE, TEX_SIZE, filter)
        .to_rgba8();
    let mut raw = img.into_raw();
    if let Some(em_bytes) = emission_bytes {
        if let Ok(em) = image::load_from_memory(em_bytes) {
            let em_rgba = em
                .resize_exact(TEX_SIZE, TEX_SIZE, filter)
                .to_rgba8()
                .into_raw();
            for (dst, src) in raw.chunks_exact_mut(4).zip(em_rgba.chunks_exact(4)) {
                dst[0] = dst[0].max(src[0]);
                dst[1] = dst[1].max(src[1]);
                dst[2] = dst[2].max(src[2]);
            }
        }
    }
    Some(raw)
}

#[derive(Default)]
struct MtlMaps {
    kd: Option<String>,
    ke: Option<String>,
}

fn parse_mtl(mtl_text: &str) -> HashMap<String, MtlMaps> {
    let mut out: HashMap<String, MtlMaps> = HashMap::new();
    let mut current: Option<String> = None;
    for raw_line in mtl_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix("newmtl ") {
            let clean = name.trim().to_string();
            out.entry(clean.clone()).or_default();
            current = Some(clean);
        } else if let Some(cur) = &current {
            if let Some(kd) = line.strip_prefix("map_Kd ") {
                if let Some(m) = out.get_mut(cur) {
                    m.kd = Some(kd.trim().to_string());
                }
            } else if let Some(ke) = line.strip_prefix("map_Ke ") {
                if let Some(m) = out.get_mut(cur) {
                    m.ke = Some(ke.trim().to_string());
                }
            }
        }
    }
    out
}

fn resolve_obj_idx(raw: isize, len: usize) -> Option<usize> {
    if raw > 0 {
        let idx = (raw - 1) as usize;
        (idx < len).then_some(idx)
    } else if raw < 0 {
        let offset = (-raw) as usize;
        len.checked_sub(offset)
    } else {
        None
    }
}

pub fn load_item_model_kind(kind: ItemModelKind) -> Option<ItemModel> {
    let (label, zip_name, target_width) = kind.spec();
    let zip_path = Path::new(ITEMS_DIR).join(zip_name);
    let zip_bytes = fs::read(&zip_path).ok()?;
    let entries = read_zip_entries(&zip_bytes)?;

    let obj_bytes = entries
        .iter()
        .find(|(k, _)| k.ends_with(".obj"))
        .map(|(_, v)| v.as_slice())?;
    let obj_text = std::str::from_utf8(obj_bytes).ok()?;

    let mtls = entries
        .iter()
        .find(|(k, _)| k.ends_with(".mtl"))
        .and_then(|(_, v)| std::str::from_utf8(v).ok())
        .map(parse_mtl)
        .unwrap_or_default();

    let mut positions: Vec<Vec3> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut normals: Vec<Vec3> = Vec::new();

    struct RawGroup {
        mat_name: String,
        vertices: Vec<ObjVertex>,
        indices: Vec<u32>,
    }
    let mut groups: Vec<RawGroup> = Vec::new();
    let mut group_map: HashMap<String, usize> = HashMap::new();
    let mut active_group = 0usize;

    let ensure_group = |name: &str,
                        groups: &mut Vec<RawGroup>,
                        group_map: &mut HashMap<String, usize>|
     -> usize {
        if let Some(&idx) = group_map.get(name) {
            return idx;
        }
        let idx = groups.len();
        groups.push(RawGroup {
            mat_name: name.to_string(),
            vertices: Vec::new(),
            indices: Vec::new(),
        });
        group_map.insert(name.to_string(), idx);
        idx
    };

    for raw_line in obj_text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else {
            continue;
        };
        match tag {
            "v" => {
                let x: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let z: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                positions.push(Vec3::new(x, y, z));
            }
            "vt" => {
                let u: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let v: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                // Convert Wavefront bottom-up V to wgpu top-down V
                uvs.push([u, 1.0 - v]);
            }
            "vn" => {
                let x: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                let y: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
                let z: f32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0.0);
                normals.push(Vec3::new(x, y, z).normalize_or(Vec3::Y));
            }
            "usemtl" => {
                let mat = parts.next().unwrap_or("default");
                active_group = ensure_group(mat, &mut groups, &mut group_map);
            }
            "f" => {
                if groups.is_empty() {
                    active_group = ensure_group("default", &mut groups, &mut group_map);
                }
                let mut corners: Vec<(Vec3, Option<Vec3>, [f32; 2])> = Vec::new();
                for tok in parts {
                    let mut segs = tok.split('/');
                    let vi = segs
                        .next()
                        .and_then(|s| s.parse::<isize>().ok())
                        .and_then(|r| resolve_obj_idx(r, positions.len()));
                    let Some(vi) = vi else {
                        continue;
                    };
                    let ti = segs
                        .next()
                        .filter(|s| !s.is_empty())
                        .and_then(|s| s.parse::<isize>().ok())
                        .and_then(|r| resolve_obj_idx(r, uvs.len()));
                    let ni = segs
                        .next()
                        .filter(|s| !s.is_empty())
                        .and_then(|s| s.parse::<isize>().ok())
                        .and_then(|r| resolve_obj_idx(r, normals.len()));
                    corners.push((
                        positions[vi],
                        ni.map(|k| normals[k]),
                        ti.map(|k| uvs[k]).unwrap_or([0.5, 0.5]),
                    ));
                }
                if corners.len() < 3 {
                    continue;
                }
                let face_n = (corners[1].0 - corners[0].0)
                    .cross(corners[2].0 - corners[0].0)
                    .normalize_or(Vec3::Y);
                let grp = &mut groups[active_group];
                for i in 1..corners.len() - 1 {
                    let base = grp.vertices.len() as u32;
                    for &(pos, opt_n, uv) in &[corners[0], corners[i], corners[i + 1]] {
                        grp.vertices.push(ObjVertex {
                            pos,
                            normal: opt_n.unwrap_or(face_n),
                            uv,
                        });
                    }
                    grp.indices.extend_from_slice(&[base, base + 1, base + 2]);
                }
            }
            _ => {}
        }
    }

    if positions.is_empty() || groups.is_empty() {
        return None;
    }

    let mut raw_min = Vec3::splat(f32::MAX);
    let mut raw_max = Vec3::splat(f32::MIN);
    for grp in &groups {
        for v in &grp.vertices {
            raw_min = raw_min.min(v.pos);
            raw_max = raw_max.max(v.pos);
        }
    }
    let base_offset = Vec3::new(
        (raw_min.x + raw_max.x) * 0.5,
        raw_min.y,
        (raw_min.z + raw_max.z) * 0.5,
    );
    let max_horiz = (raw_max.x - raw_min.x)
        .max(raw_max.z - raw_min.z)
        .max(0.001);
    let scale = target_width / max_horiz;

    let mut bounds_min = Vec3::splat(f32::MAX);
    let mut bounds_max = Vec3::splat(f32::MIN);
    let mut submeshes = Vec::with_capacity(groups.len());

    for grp in groups {
        if grp.vertices.is_empty() || grp.indices.is_empty() {
            continue;
        }
        let mut vertices = Vec::with_capacity(grp.vertices.len());
        for mut v in grp.vertices {
            v.pos = (v.pos - base_offset) * scale;
            bounds_min = bounds_min.min(v.pos);
            bounds_max = bounds_max.max(v.pos);
            vertices.push(v);
        }

        let texture_rgba = mtls.get(&grp.mat_name).and_then(|m| {
            let kd = m.kd.as_deref().and_then(|n| find_zip_entry(&entries, n))?;
            let ke = m.ke.as_deref().and_then(|n| find_zip_entry(&entries, n));
            decode_rgba64(kd, ke, image::imageops::FilterType::Nearest)
        });

        submeshes.push(ItemSubMesh {
            mat_name: grp.mat_name,
            texture_rgba,
            vertices,
            indices: grp.indices,
            tex_idx: 42, // fallback MedkitCross/Ammo
        });
    }

    if submeshes.is_empty() {
        return None;
    }

    Some(ItemModel {
        label,
        submeshes,
        bounds_min,
        bounds_max,
    })
}

fn cached_item_models() -> &'static [Option<ItemModel>; ItemModelKind::COUNT] {
    ITEM_MODELS.get_or_init(|| {
        [
            load_item_model_kind(ItemModelKind::Health10),
            load_item_model_kind(ItemModelKind::Health25),
            load_item_model_kind(ItemModelKind::Health100),
            load_item_model_kind(ItemModelKind::SmallShell),
            load_item_model_kind(ItemModelKind::LargeShell),
            load_item_model_kind(ItemModelKind::SmallNail),
            load_item_model_kind(ItemModelKind::LargeNail),
            load_item_model_kind(ItemModelKind::SmallRocket),
            load_item_model_kind(ItemModelKind::LargeRocket),
            load_item_model_kind(ItemModelKind::SmallCell),
            load_item_model_kind(ItemModelKind::LargeCell),
            load_item_model_kind(ItemModelKind::Backpack),
        ]
    })
}

fn item_tex_slots() -> &'static [Vec<AtomicU32>; ItemModelKind::COUNT] {
    ITEM_TEX_SLOTS.get_or_init(|| {
        let models = cached_item_models();
        std::array::from_fn(|k| {
            let n = models[k].as_ref().map(|m| m.submeshes.len()).unwrap_or(0);
            (0..n).map(|_| AtomicU32::new(42)).collect()
        })
    })
}

/// Zwraca listę `(kind_idx, submesh_idx, nazwa, rgba64)` wszystkich tekstur modeli pickupów z `assets/items/`.
pub fn item_model_textures() -> Vec<(usize, usize, String, Vec<u8>)> {
    let mut out = Vec::new();
    for (k_idx, opt) in cached_item_models().iter().enumerate() {
        let Some(model) = opt else { continue };
        for (m_idx, sub) in model.submeshes.iter().enumerate() {
            if let Some(rgba) = &sub.texture_rgba {
                out.push((
                    k_idx,
                    m_idx,
                    format!("{} {}", model.label, sub.mat_name),
                    rgba.clone(),
                ));
            }
        }
    }
    out
}

/// Zapisuje indeks warstwy GPU dla podsiatki pickupu z `assets/items/`.
pub fn set_item_tex_index(kind_idx: usize, submesh_idx: usize, tex_idx: u32) {
    if let Some(slots) = item_tex_slots().get(kind_idx) {
        if let Some(atom) = slots.get(submesh_idx) {
            atom.store(tex_idx, Ordering::Relaxed);
        }
    }
}

/// Wstawia gotowy model 3D OBJ pickupu do bufora geometrii świata. Zwraca `false`, jeśli model nie jest załadowany.
pub fn push_item_model_mesh(
    verts: &mut Vec<Vertex>,
    idx: &mut Vec<u32>,
    kind: ItemModelKind,
    pos: Vec3,
    yaw: f32,
) -> bool {
    let k_idx = kind.index();
    let Some(model) = cached_item_models().get(k_idx).and_then(|o| o.as_ref()) else {
        return false;
    };
    let slots = item_tex_slots().get(k_idx);
    let rot = Quat::from_rotation_y(yaw);

    for (m_idx, sub) in model.submeshes.iter().enumerate() {
        let tex_index = slots
            .and_then(|s| s.get(m_idx))
            .map(|a| a.load(Ordering::Relaxed))
            .unwrap_or(sub.tex_idx);
        let base_v = verts.len() as u32;
        for ov in &sub.vertices {
            let wp = pos + rot * ov.pos;
            let wn = (rot * ov.normal).normalize_or(Vec3::Y);
            verts.push(Vertex {
                position: wp.to_array(),
                normal: wn.to_array(),
                uv: ov.uv,
                tex_index,
            });
        }
        idx.extend(sub.indices.iter().map(|&i| base_v + i));
    }
    true
}

fn extract_tag_body<'a>(xml: &'a str, open_prefix: &str, close_tag: &str) -> Option<&'a str> {
    let start = xml.find(open_prefix)?;
    let after_prefix = &xml[start..];
    let gt = after_prefix.find('>')?;
    let body_start = start + gt + 1;
    let body_end = xml[body_start..].find(close_tag)? + body_start;
    Some(&xml[body_start..body_end])
}

fn extract_source_floats(xml: &str, source_id: &str) -> Option<Vec<f32>> {
    let marker = format!("id=\"{source_id}\"");
    let src_start = xml.find(&marker)?;
    let slice = &xml[src_start..];
    let src_end = slice.find("</source>")?;
    let body = extract_tag_body(&slice[..src_end], "<float_array", "</float_array>")?;
    let mut vals = Vec::new();
    for tok in body.split_whitespace() {
        if let Ok(v) = tok.parse::<f32>() {
            vals.push(v);
        }
    }
    Some(vals)
}

/// Oblicza wektory własne macierzy symetrycznej 3x3 metodą Jacobiego (kolumny w kolejności rosnących wartości własnych).
fn jacobi_eigen_sym3(mut a: [[f64; 3]; 3]) -> ([f64; 3], [Vec3; 3]) {
    let mut v = [[1.0_f64, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..24 {
        let mut p = 0;
        let mut q = 1;
        let mut best = a[0][1].abs();
        for (i, j) in [(0, 2), (1, 2)] {
            if a[i][j].abs() > best {
                best = a[i][j].abs();
                p = i;
                q = j;
            }
        }
        if best < 1e-12 {
            break;
        }
        let app = a[p][p];
        let aqq = a[q][q];
        let apq = a[p][q];
        let tau = (aqq - app) / (2.0 * apq);
        let t = if tau >= 0.0 {
            1.0 / (tau + (1.0 + tau * tau).sqrt())
        } else {
            -1.0 / (-tau + (1.0 + tau * tau).sqrt())
        };
        let c = 1.0 / (1.0 + t * t).sqrt();
        let s = t * c;
        let r = s / (1.0 + c);

        a[p][p] = app - t * apq;
        a[q][q] = aqq + t * apq;
        a[p][q] = 0.0;
        a[q][p] = 0.0;
        for k in 0..3 {
            if k != p && k != q {
                let akp = a[k][p];
                let akq = a[k][q];
                a[k][p] = akp - s * (akq + r * akp);
                a[p][k] = a[k][p];
                a[k][q] = akq + s * (akp - r * akq);
                a[q][k] = a[k][q];
            }
        }
        for row in &mut v {
            let vrp = row[p];
            let vrq = row[q];
            row[p] = c * vrp - s * vrq;
            row[q] = s * vrp + c * vrq;
        }
    }

    let mut pairs = [0usize, 1, 2];
    pairs.sort_by(|&i, &j| {
        a[i][i]
            .partial_cmp(&a[j][j])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let evals = [a[pairs[0]][pairs[0]], a[pairs[1]][pairs[1]], a[pairs[2]][pairs[2]]];
    let vecs = pairs.map(|col| Vec3::new(v[0][col] as f32, v[1][col] as f32, v[2][col] as f32));
    (evals, vecs)
}

/// Ładuje przeciwnika Rotfish (ryba) z archiwum COLLADA `.dae` + `fish_0.png`.
pub fn load_fish_enemy_model() -> Option<GlbEnemyModel> {
    let zip_bytes = fs::read(Path::new(ROTFISH_ZIP)).ok()?;
    let entries = read_zip_entries(&zip_bytes)?;
    let dae_bytes = find_zip_entry(&entries, "fish.dae")
        .or_else(|| {
            entries
                .iter()
                .find(|(k, _)| k.ends_with(".dae"))
                .map(|(_, v)| v.as_slice())
        })?;
    let dae = std::str::from_utf8(dae_bytes).ok()?;

    let pos_vals = extract_source_floats(dae, "fish-mesh-positions")?;
    let norm_vals = extract_source_floats(dae, "fish-mesh-normals")?;
    let uv_vals = extract_source_floats(dae, "fish-mesh-map-0")?;
    let p_body = extract_tag_body(dae, "<triangles", "</triangles>")
        .and_then(|t| extract_tag_body(t, "<p>", "</p>"))?;
    let p_idx: Vec<usize> = p_body
        .split_whitespace()
        .filter_map(|s| s.parse::<usize>().ok())
        .collect();

    if pos_vals.len() < 9 || p_idx.len() < 9 {
        return None;
    }

    let raw_pts: Vec<Vec3> = pos_vals
        .chunks_exact(3)
        .map(|c| Vec3::new(c[0], c[1], c[2]))
        .collect();
    let raw_norms: Vec<Vec3> = norm_vals
        .chunks_exact(3)
        .map(|c| Vec3::new(c[0], c[1], c[2]).normalize_or(Vec3::Y))
        .collect();
    let raw_uvs: Vec<[f32; 2]> = uv_vals
        .chunks_exact(2)
        .map(|c| [c[0], 1.0 - c[1]])
        .collect();

    // Prostujemy pozę pływacką Rotfisha na oś długości (-Z głowa, +Z ogon), grzbiet +Y.
    let mut centroid = Vec3::ZERO;
    for &p in &raw_pts {
        centroid += p;
    }
    centroid /= raw_pts.len() as f32;

    let mut cov = [[0.0_f64; 3]; 3];
    for &p in &raw_pts {
        let d = p - centroid;
        let a = [d.x as f64, d.y as f64, d.z as f64];
        for i in 0..3 {
            for j in 0..3 {
                cov[i][j] += a[i] * a[j];
            }
        }
    }
    let (_, [pc0, pc1, pc2]) = jacobi_eigen_sym3(cov);

    // Długość wzdłuż pc2: przód (głowa) jest szerszy w pc0 niż cienka płetwa ogonowa.
    let proj_2: Vec<(f32, f32)> = raw_pts
        .iter()
        .map(|&p| {
            let d = p - centroid;
            (d.dot(pc0), d.dot(pc2))
        })
        .collect();
    let z2_min = proj_2.iter().map(|v| v.1).fold(f32::MAX, f32::min);
    let z2_max = proj_2.iter().map(|v| v.1).fold(f32::MIN, f32::max);
    let z2_span = (z2_max - z2_min).max(1e-3);
    let span_neg = {
        let s: Vec<f32> = proj_2
            .iter()
            .filter(|v| v.1 < z2_min + z2_span * 0.25)
            .map(|v| v.0)
            .collect();
        s.iter().copied().fold(f32::MIN, f32::max) - s.iter().copied().fold(f32::MAX, f32::min)
    };
    let span_pos = {
        let s: Vec<f32> = proj_2
            .iter()
            .filter(|v| v.1 > z2_max - z2_span * 0.25)
            .map(|v| v.0)
            .collect();
        s.iter().copied().fold(f32::MIN, f32::max) - s.iter().copied().fold(f32::MAX, f32::min)
    };
    // +Z to tył (cieńsza płetwa ogonowa), więc spany ujemnej połówki > dodatniej dla zwrotu zgodnego z pc2.
    let mut back = pc2.normalize_or(Vec3::Z);
    if span_neg < span_pos {
        back = -back;
    }

    // Grzbiet (+Y) ma wyższy szczyt płetwy (max_y > |min_y|).
    let mut up = (pc1 - back * pc1.dot(back)).normalize_or(Vec3::Y);
    let proj_1: Vec<f32> = raw_pts.iter().map(|&p| (p - centroid).dot(up)).collect();
    let y1_max = proj_1.iter().copied().fold(f32::MIN, f32::max);
    let y1_min = proj_1.iter().copied().fold(f32::MAX, f32::min);
    if y1_max < -y1_min {
        up = -up;
    }
    let right = up.cross(back).normalize_or(Vec3::X);
    up = back.cross(right).normalize_or(Vec3::Y);
    // Wiersze basis: x' = d.dot(right), y' = d.dot(up), z' = d.dot(back) -> det = +1.
    let basis_t = Mat3::from_cols(right, up, back).transpose();

    let aligned_pts: Vec<Vec3> = raw_pts.iter().map(|&p| basis_t * (p - centroid)).collect();
    let mut min_p = Vec3::splat(f32::MAX);
    let mut max_p = Vec3::splat(f32::MIN);
    for &p in &aligned_pts {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let z_len = (max_p.z - min_p.z).max(0.001);
    let scale = 1.10 / z_len;
    let xz_center = Vec3::new((min_p.x + max_p.x) * 0.5, min_p.y, (min_p.z + max_p.z) * 0.5);

    let mut vertices = Vec::with_capacity(p_idx.len() / 3);
    let mut indices = Vec::with_capacity(p_idx.len() / 3);

    for (vi_out, triple) in p_idx.chunks_exact(3).enumerate() {
        let (vi, ni, ti) = (triple[0], triple[1], triple[2]);
        if vi >= aligned_pts.len() {
            continue;
        }
        let pos = (aligned_pts[vi] - xz_center) * scale;
        let normal = raw_norms
            .get(ni)
            .map(|&n| (basis_t * n).normalize_or(Vec3::Y))
            .unwrap_or(Vec3::Y);
        let uv = raw_uvs.get(ti).copied().unwrap_or([0.5, 0.5]);
        vertices.push(GlbVertex {
            pos,
            normal,
            uv,
            zone: LimbZone::Body,
            parent_blend: 0.0,
            blend: 0.0,
        });
        indices.push(vi_out as u32);
    }

    if vertices.is_empty() {
        return None;
    }

    let texture_rgba = find_zip_entry(&entries, "fish_0.png")
        .or_else(|| {
            entries
                .iter()
                .find(|(k, _)| k.ends_with(".png"))
                .map(|(_, v)| v.as_slice())
        })
        .and_then(|bytes| decode_rgba64(bytes, None, image::imageops::FilterType::Triangle));

    Some(GlbEnemyModel {
        label: "opponent rotfish",
        model: GlbPlayerModel {
            vertices,
            indices,
            rig: RigProfile::default(),
            texture_rgba,
        },
        has_legs: false,
        arm_pose: EnemyArmPose::FishSwim,
    })
}

/// Rysuje animowanego Rotfisha z falującym ruchem ogona i wypadem przy ugryzieniu.
pub fn push_fish_enemy_mesh(
    verts: &mut Vec<Vertex>,
    idx: &mut Vec<u32>,
    em: &GlbEnemyModel,
    feet_pos: Vec3,
    yaw: f32,
    walk_phase: f32,
    moving: bool,
    attack_pulse: f32,
    tex_idx: u32,
) {
    let mut min_z = f32::MAX;
    let mut max_z = f32::MIN;
    for gv in &em.model.vertices {
        min_z = min_z.min(gv.pos.z);
        max_z = max_z.max(gv.pos.z);
    }
    let z_span = (max_z - min_z).max(0.05);
    let rot = Quat::from_rotation_y(yaw);
    let atk = attack_pulse.clamp(0.0, 1.0);
    let amp = if moving { 1.0 } else { 0.35 };
    let bob_y = (walk_phase * 0.9).sin() * 0.04;
    let lunge_z = -atk * 0.16;
    let pitch = Quat::from_rotation_x(atk * 0.14);

    let base_v = verts.len() as u32;
    for gv in &em.model.vertices {
        // t = 0 przy pysku (-Z), 1 przy płetwie ogonowej (+Z)
        let t = ((gv.pos.z - min_z) / z_span).clamp(0.0, 1.0);
        let tail_wave = (walk_phase * 1.35 - t * 2.9).sin() * (0.14 * amp) * t * t;
        let local_p = Vec3::new(gv.pos.x + tail_wave, gv.pos.y + bob_y, gv.pos.z + lunge_z);
        let wp = feet_pos + rot * (pitch * local_p);
        let wn = (rot * (pitch * gv.normal)).normalize_or(Vec3::Y);
        verts.push(Vertex {
            position: wp.to_array(),
            normal: wn.to_array(),
            uv: gv.uv,
            tex_index: tex_idx,
        });
    }
    idx.extend(em.model.indices.iter().map(|&i| base_v + i));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_and_orients_all_item_zip_models() {
        let mut total_tex = 0usize;
        for kind in ItemModelKind::ALL {
            let model = load_item_model_kind(kind)
                .unwrap_or_else(|| panic!("expected item ZIP model for {kind:?}"));
            assert!(
                !model.submeshes.is_empty(),
                "{kind:?} has no submeshes"
            );
            assert!(
                model.bounds_min.y.abs() < 0.01 && model.bounds_max.y > 0.20,
                "{kind:?} should sit on Y=0, got [{:.3}..{:.3}]",
                model.bounds_min.y,
                model.bounds_max.y
            );
            assert!(
                (model.bounds_min.x + model.bounds_max.x).abs() < 0.02
                    && (model.bounds_min.z + model.bounds_max.z).abs() < 0.02,
                "{kind:?} should be centered on XZ, got X=[{:.3}..{:.3}] Z=[{:.3}..{:.3}]",
                model.bounds_min.x,
                model.bounds_max.x,
                model.bounds_min.z,
                model.bounds_max.z
            );
            for sub in &model.submeshes {
                assert!(!sub.vertices.is_empty() && !sub.indices.is_empty());
                assert!(
                    sub.texture_rgba.is_some(),
                    "{kind:?} submesh {} should have texture",
                    sub.mat_name
                );
                total_tex += 1;
            }
        }
        assert!(total_tex >= 20, "expected textures across item packs, got {total_tex}");
    }

    #[test]
    fn loads_and_orients_rotfish_dae_model() {
        let em = load_fish_enemy_model().expect("expected Rotfish DAE model from assets/opponents");
        assert!(em.model.texture_rgba.is_some(), "expected fish_0.png texture");
        assert!(!em.has_legs);
        assert_eq!(em.arm_pose, EnemyArmPose::FishSwim);
        let mut bmin = Vec3::splat(f32::MAX);
        let mut bmax = Vec3::splat(f32::MIN);
        for v in &em.model.vertices {
            bmin = bmin.min(v.pos);
            bmax = bmax.max(v.pos);
        }
        assert!(
            bmin.y.abs() < 0.02 && bmax.y > 0.50,
            "fish Y bounds expected [0..~0.76], got [{:.3}..{:.3}]",
            bmin.y,
            bmax.y
        );
        let z_len = bmax.z - bmin.z;
        let x_wid = bmax.x - bmin.x;
        assert!(
            (z_len - 1.10).abs() < 0.02 && x_wid < 0.55,
            "fish should swim elongated along Z (len={z_len:.3}, wid={x_wid:.3})"
        );

        let mut verts = Vec::new();
        let mut idx = Vec::new();
        push_fish_enemy_mesh(&mut verts, &mut idx, &em, Vec3::ZERO, 0.0, 1.0, true, 0.5, 13);
        assert_eq!(verts.len(), em.model.vertices.len());
        assert_eq!(idx.len(), em.model.indices.len());
    }
}
