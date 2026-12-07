#[cfg(feature = "client")]
pub mod glb;
#[cfg(feature = "client")]
pub mod quake_assets;
pub mod textures;

use bytemuck::{Pod, Zeroable};
use glam::{EulerRot, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use textures::TextureKind;

/// World units per single texture tile (64x64 texels).
pub const UV_TILE_SIZE: f32 = 2.0;

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub uv: [f32; 2],
    pub tex_index: u32,
}

#[cfg(feature = "client")]
impl Vertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &[
            wgpu::VertexAttribute {
                offset: 0,
                shader_location: 0,
                format: wgpu::VertexFormat::Float32x3,
            },
            wgpu::VertexAttribute {
                offset: 12,
                shader_location: 1,
                format: wgpu::VertexFormat::Float32x3,
            },
            wgpu::VertexAttribute {
                offset: 24,
                shader_location: 2,
                format: wgpu::VertexFormat::Float32x2,
            },
            wgpu::VertexAttribute {
                offset: 32,
                shader_location: 3,
                format: wgpu::VertexFormat::Uint32,
            },
        ],
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum BlockShape {
    #[default]
    Box,
    RampPosX,
    RampNegX,
    RampPosZ,
    RampNegZ,
    Triangle,
    Pentagon,
    Hexagon,
    Octagon,
    Cylinder,
    Ring,
}

impl BlockShape {
    pub const ALL: [BlockShape; 11] = [
        BlockShape::Box,
        BlockShape::RampPosX,
        BlockShape::RampNegX,
        BlockShape::RampPosZ,
        BlockShape::RampNegZ,
        BlockShape::Triangle,
        BlockShape::Pentagon,
        BlockShape::Hexagon,
        BlockShape::Octagon,
        BlockShape::Cylinder,
        BlockShape::Ring,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BlockShape::Box => "Blok",
            BlockShape::RampPosX => "Rampa +X",
            BlockShape::RampNegX => "Rampa -X",
            BlockShape::RampPosZ => "Rampa +Z",
            BlockShape::RampNegZ => "Rampa -Z",
            BlockShape::Triangle => "Trójkąt",
            BlockShape::Pentagon => "Pięciokąt (5-kąt)",
            BlockShape::Hexagon => "Sześciokąt (6-kąt)",
            BlockShape::Octagon => "Ośmiokąt (8-kąt)",
            BlockShape::Cylinder => "Koło / Walec",
            BlockShape::Ring => "Koło z dziurą / Pierścień",
        }
    }

    pub fn is_ramp(self) -> bool {
        matches!(
            self,
            BlockShape::RampPosX
                | BlockShape::RampNegX
                | BlockShape::RampPosZ
                | BlockShape::RampNegZ
        )
    }

    pub fn rotate_cw(self) -> Self {
        match self {
            BlockShape::RampPosX => BlockShape::RampPosZ,
            BlockShape::RampPosZ => BlockShape::RampNegX,
            BlockShape::RampNegX => BlockShape::RampNegZ,
            BlockShape::RampNegZ => BlockShape::RampPosX,
            other => other,
        }
    }
}

fn default_tex_scale() -> [f32; 2] {
    [1.0, 1.0]
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Block {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub tex_sides: u32,
    pub tex_top: u32,
    pub tex_bottom: u32,
    #[serde(default)]
    pub tex_per_face: Option<[u32; 6]>, // [+Z, -Z, +X, -X, +Y, -Y]
    #[serde(default = "default_tex_scale")]
    pub tex_scale: [f32; 2],
    #[serde(default)]
    pub shape: BlockShape,
    #[serde(default)]
    pub rotation_deg: [f32; 3],
    #[serde(default)]
    pub parts: Vec<Block>,
}

impl Block {
    pub fn new(
        id: u64,
        min: [f32; 3],
        max: [f32; 3],
        tex_sides: u32,
        tex_top: u32,
        tex_bottom: u32,
    ) -> Self {
        Self::with_shape(id, min, max, tex_sides, tex_top, tex_bottom, BlockShape::Box)
    }

    pub fn with_shape(
        id: u64,
        min: [f32; 3],
        max: [f32; 3],
        tex_sides: u32,
        tex_top: u32,
        tex_bottom: u32,
        shape: BlockShape,
    ) -> Self {
        Self {
            id,
            name: String::new(),
            min: [
                min[0].min(max[0]),
                min[1].min(max[1]),
                min[2].min(max[2]),
            ],
            max: [
                min[0].max(max[0]),
                min[1].max(max[1]),
                min[2].max(max[2]),
            ],
            tex_sides,
            tex_top,
            tex_bottom,
            tex_per_face: None,
            tex_scale: [1.0, 1.0],
            shape,
            rotation_deg: [0.0, 0.0, 0.0],
            parts: Vec::new(),
        }
    }

    pub fn is_group(&self) -> bool {
        !self.parts.is_empty()
    }

    pub fn is_rotated(&self) -> bool {
        self.rotation_deg[0].abs() > 1e-3
            || self.rotation_deg[1].abs() > 1e-3
            || self.rotation_deg[2].abs() > 1e-3
    }

    pub fn rotation_quat(&self) -> Quat {
        let [rx, ry, rz] = self.rotation_deg;
        Quat::from_euler(
            EulerRot::YXZ,
            ry.to_radians(),
            rx.to_radians(),
            rz.to_radians(),
        )
    }

    pub fn rotated_corners(&self) -> [Vec3; 8] {
        let [x0, y0, z0] = self.min;
        let [x1, y1, z1] = self.max;
        let raw = [
            Vec3::new(x0, y0, z0),
            Vec3::new(x1, y0, z0),
            Vec3::new(x1, y1, z0),
            Vec3::new(x0, y1, z0),
            Vec3::new(x0, y0, z1),
            Vec3::new(x1, y0, z1),
            Vec3::new(x1, y1, z1),
            Vec3::new(x0, y1, z1),
        ];
        if !self.is_rotated() {
            return raw;
        }
        let c = self.center();
        let q = self.rotation_quat();
        raw.map(|p| c + q * (p - c))
    }

    pub fn rotated_aabb(&self) -> (Vec3, Vec3) {
        if !self.is_rotated() {
            return (self.min_vec(), self.max_vec());
        }
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for p in self.rotated_corners() {
            lo = lo.min(p);
            hi = hi.max(p);
        }
        (lo, hi)
    }

    pub fn collect_leaves<'a>(&'a self, out: &mut Vec<&'a Block>) {
        if self.parts.is_empty() {
            out.push(self);
        } else {
            for p in &self.parts {
                p.collect_leaves(out);
            }
        }
    }

    pub fn recompute_bounds_from_parts(&mut self) {
        if self.parts.is_empty() {
            return;
        }
        let mut lo = [f32::MAX; 3];
        let mut hi = [f32::MIN; 3];
        for p in &self.parts {
            for a in 0..3 {
                lo[a] = lo[a].min(p.min[a]);
                hi[a] = hi[a].max(p.max[a]);
            }
        }
        self.min = lo;
        self.max = hi;
    }

    pub fn translate(&mut self, delta: [f32; 3]) {
        for a in 0..3 {
            self.min[a] += delta[a];
            self.max[a] += delta[a];
        }
        for p in &mut self.parts {
            p.translate(delta);
        }
    }

    pub fn apply_bounds(&mut self, new_min: [f32; 3], new_max: [f32; 3]) {
        let nmin = [
            new_min[0].min(new_max[0]),
            new_min[1].min(new_max[1]),
            new_min[2].min(new_max[2]),
        ];
        let nmax = [
            new_min[0].max(new_max[0]),
            new_min[1].max(new_max[1]),
            new_min[2].max(new_max[2]),
        ];
        if !self.parts.is_empty() {
            let old_min = self.min;
            let old_max = self.max;
            for p in &mut self.parts {
                let mut p_min = p.min;
                let mut p_max = p.max;
                for a in 0..3 {
                    let old_span = old_max[a] - old_min[a];
                    let new_span = nmax[a] - nmin[a];
                    if old_span.abs() > 1e-4 {
                        let t0 = (p.min[a] - old_min[a]) / old_span;
                        let t1 = (p.max[a] - old_min[a]) / old_span;
                        p_min[a] = nmin[a] + t0 * new_span;
                        p_max[a] = nmin[a] + t1 * new_span;
                    } else {
                        let d = nmin[a] - old_min[a];
                        p_min[a] += d;
                        p_max[a] += d;
                    }
                }
                p.apply_bounds(p_min, p_max);
            }
        }
        self.min = nmin;
        self.max = nmax;
    }

    pub fn set_uniform_tex(&mut self, tex: u32) {
        self.tex_sides = tex;
        self.tex_top = tex;
        self.tex_bottom = tex;
        self.tex_per_face = None;
        for p in &mut self.parts {
            p.set_uniform_tex(tex);
        }
    }

    pub fn set_tex_scale(&mut self, scale: [f32; 2]) {
        let clamped = [scale[0].clamp(0.05, 16.0), scale[1].clamp(0.05, 16.0)];
        self.tex_scale = clamped;
        for p in &mut self.parts {
            p.set_tex_scale(clamped);
        }
    }

    /// Returns texture index for face (`0=+Z, 1=-Z, 2=+X, 3=-X, 4=+Y, 5=-Y`).
    pub fn face_tex(&self, face_idx: usize) -> u32 {
        if let Some(arr) = self.tex_per_face {
            return arr[face_idx.min(5)];
        }
        match face_idx {
            4 => self.tex_top,
            5 => self.tex_bottom,
            _ => self.tex_sides,
        }
    }

    pub fn set_face_tex(&mut self, face_idx: usize, tex: u32) {
        let mut arr = self.tex_per_face.unwrap_or([
            self.tex_sides,
            self.tex_sides,
            self.tex_sides,
            self.tex_sides,
            self.tex_top,
            self.tex_bottom,
        ]);
        arr[face_idx.min(5)] = tex;
        self.tex_per_face = Some(arr);
    }

    #[allow(dead_code)]
    pub fn uniform(id: u64, min: [f32; 3], max: [f32; 3], tex: TextureKind) -> Self {
        let t = tex as u32;
        Self::new(id, min, max, t, t, t)
    }

    pub fn min_vec(&self) -> Vec3 {
        Vec3::from_array(self.min)
    }

    pub fn max_vec(&self) -> Vec3 {
        Vec3::from_array(self.max)
    }

    pub fn center(&self) -> Vec3 {
        (self.min_vec() + self.max_vec()) * 0.5
    }

    /// Returns `(unit_normal, point_on_slope)` for ramp shapes, or `None` for boxes.
    pub fn slope_plane(&self) -> Option<(Vec3, Vec3)> {
        let [x0, y0, z0] = self.min;
        let [x1, y1, z1] = self.max;
        let dx = (x1 - x0).max(1e-4);
        let dy = (y1 - y0).max(1e-4);
        let dz = (z1 - z0).max(1e-4);

        match self.shape {
            BlockShape::Box => None,
            BlockShape::RampPosX => Some((Vec3::new(-dy, dx, 0.0).normalize(), Vec3::new(x0, y0, z0))),
            BlockShape::RampNegX => Some((Vec3::new(dy, dx, 0.0).normalize(), Vec3::new(x1, y0, z0))),
            BlockShape::RampPosZ => Some((Vec3::new(0.0, dz, -dy).normalize(), Vec3::new(x0, y0, z0))),
            BlockShape::RampNegZ => Some((Vec3::new(0.0, dz, dy).normalize(), Vec3::new(x0, y0, z1))),
            _ => None,
        }
    }

    /// Returns CCW-XZ polygon points for convex vertical prism shapes (`Triangle`, polygons, `Cylinder`).
    pub fn xz_polygon(&self) -> Option<Vec<[f32; 2]>> {
        let [x0, _, z0] = self.min;
        let [x1, _, z1] = self.max;
        let cx = (x0 + x1) * 0.5;
        let cz = (z0 + z1) * 0.5;
        let rx = ((x1 - x0) * 0.5).max(1e-4);
        let rz = ((z1 - z0) * 0.5).max(1e-4);

        let sides = match self.shape {
            BlockShape::Triangle => {
                return Some(vec![[x0, z1], [x1, z1], [cx, z0]]);
            }
            BlockShape::Pentagon => 5,
            BlockShape::Hexagon => 6,
            BlockShape::Octagon => 8,
            BlockShape::Cylinder => 16,
            _ => return None,
        };

        let start = if sides == 5 {
            std::f32::consts::FRAC_PI_2
        } else {
            std::f32::consts::PI / sides as f32
        };
        let mut pts = Vec::with_capacity(sides);
        for i in 0..sides {
            let a = start + (i as f32) * std::f32::consts::TAU / (sides as f32);
            pts.push([cx + rx * a.cos(), cz - rz * a.sin()]);
        }
        Some(pts)
    }

    /// Returns 16 hollow ring sectors `[out0, out1, in1, in0]` in CCW-XZ order for `BlockShape::Ring`.
    pub fn ring_sectors(&self) -> Option<Vec<[[f32; 2]; 4]>> {
        if self.shape != BlockShape::Ring {
            return None;
        }
        let [x0, _, z0] = self.min;
        let [x1, _, z1] = self.max;
        let cx = (x0 + x1) * 0.5;
        let cz = (z0 + z1) * 0.5;
        let rx = ((x1 - x0) * 0.5).max(1e-4);
        let rz = ((z1 - z0) * 0.5).max(1e-4);
        let inner = 0.48_f32;
        let segs = 16;
        let mut out = Vec::with_capacity(segs);
        for i in 0..segs {
            let a0 = (i as f32) * std::f32::consts::TAU / (segs as f32);
            let a1 = ((i + 1) as f32) * std::f32::consts::TAU / (segs as f32);
            let out0 = [cx + rx * a0.cos(), cz - rz * a0.sin()];
            let out1 = [cx + rx * a1.cos(), cz - rz * a1.sin()];
            let in1 = [cx + rx * inner * a1.cos(), cz - rz * inner * a1.sin()];
            let in0 = [cx + rx * inner * a0.cos(), cz - rz * inner * a0.sin()];
            out.push([out0, out1, in1, in0]);
        }
        Some(out)
    }
}

/// Computes outward 3D side planes `(unit_normal, point_on_plane)` for an extruded CCW-XZ polygon.
pub fn polygon_side_planes(pts: &[[f32; 2]], y0: f32) -> Vec<(Vec3, Vec3)> {
    let mut planes = Vec::with_capacity(pts.len());
    for i in 0..pts.len() {
        let p0 = pts[i];
        let p1 = pts[(i + 1) % pts.len()];
        let ex = p1[0] - p0[0];
        let ez = p1[1] - p0[1];
        let n = Vec3::new(-ez, 0.0, ex).normalize_or(Vec3::X);
        planes.push((n, Vec3::new(p0[0], y0, p0[1])));
    }
    planes
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PointLight {
    pub position: [f32; 3],
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum KeyColor {
    #[default]
    Red,
    Blue,
    Gold,
}

impl KeyColor {
    pub const ALL: [KeyColor; 3] = [KeyColor::Red, KeyColor::Blue, KeyColor::Gold];

    pub fn label(self) -> &'static str {
        match self {
            KeyColor::Red => "Czerwony",
            KeyColor::Blue => "Niebieski",
            KeyColor::Gold => "Złoty",
        }
    }

    pub fn index(self) -> usize {
        match self {
            KeyColor::Red => 0,
            KeyColor::Blue => 1,
            KeyColor::Gold => 2,
        }
    }

    pub fn tex_index(self) -> u32 {
        match self {
            KeyColor::Red => TextureKind::CrimsonPortal as u32,
            KeyColor::Blue => TextureKind::PlasmaCore as u32,
            KeyColor::Gold => TextureKind::GoldRune as u32,
        }
    }

    pub fn rgb(self) -> [u8; 3] {
        match self {
            KeyColor::Red => [245, 70, 70],
            KeyColor::Blue => [70, 195, 255],
            KeyColor::Gold => [255, 210, 65],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MoverKind {
    #[default]
    Door,
    Lift,
    LoopPlatform,
    SpinningTrap,
    SecretWall,
}

impl MoverKind {
    pub const ALL: [MoverKind; 5] = [
        MoverKind::Door,
        MoverKind::Lift,
        MoverKind::LoopPlatform,
        MoverKind::SpinningTrap,
        MoverKind::SecretWall,
    ];

    pub fn label(self) -> &'static str {
        match self {
            MoverKind::Door => "Drzwi",
            MoverKind::Lift => "Winda",
            MoverKind::LoopPlatform => "Platforma w pętli",
            MoverKind::SpinningTrap => "Wirująca pułapka",
            MoverKind::SecretWall => "Sekretna ściana (Wolf3D)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mover {
    pub id: u64,
    pub tag: String,
    pub kind: MoverKind,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub open_offset: [f32; 3],
    pub speed: f32,
    pub wait_time: f32,
    pub auto_open: bool,
    pub tex_sides: u32,
    pub tex_top: u32,
    pub tex_bottom: u32,
    #[serde(default)]
    pub required_key: Option<KeyColor>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TriggerKind {
    #[default]
    UseButton,
    TouchZone,
}

impl TriggerKind {
    pub fn label(self) -> &'static str {
        match self {
            TriggerKind::UseButton => "Przycisk (E / Strzał)",
            TriggerKind::TouchZone => "Strefa dotykowa",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TriggerButton {
    pub id: u64,
    pub position: [f32; 3],
    pub target_tag: String,
    pub kind: TriggerKind,
    pub one_shot: bool,
    #[serde(default)]
    pub yaw: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum EnemyKind {
    #[default]
    Grunt,
    Fiend,
    Ogre,
    Shambler,
    Enforcer,
    Cyborg,
    Titan,
    Fish,
}

impl EnemyKind {
    pub const ALL: [EnemyKind; 8] = [
        EnemyKind::Grunt,
        EnemyKind::Fiend,
        EnemyKind::Ogre,
        EnemyKind::Shambler,
        EnemyKind::Enforcer,
        EnemyKind::Cyborg,
        EnemyKind::Titan,
        EnemyKind::Fish,
    ];

    pub fn label(self) -> &'static str {
        match self {
            EnemyKind::Grunt => "Grunt (55 HP)",
            EnemyKind::Fiend => "Fiend (95 HP)",
            EnemyKind::Ogre => "Ogre (220 HP)",
            EnemyKind::Shambler => "Kolos (360 HP)",
            EnemyKind::Enforcer => "Komandos (520 HP)",
            EnemyKind::Cyborg => "Cyborg (780 HP)",
            EnemyKind::Titan => "Chthon (Wodny Boss, 1150 HP)",
            EnemyKind::Fish => "Rotfish (Ryba, 65 HP)",
        }
    }

    pub fn index(self) -> usize {
        match self {
            EnemyKind::Grunt => 0,
            EnemyKind::Fiend => 1,
            EnemyKind::Ogre => 2,
            EnemyKind::Shambler => 3,
            EnemyKind::Enforcer => 4,
            EnemyKind::Cyborg => 5,
            EnemyKind::Titan => 6,
            EnemyKind::Fish => 7,
        }
    }

    pub fn max_hp(self) -> i32 {
        match self {
            EnemyKind::Grunt => 55,
            EnemyKind::Fiend => 95,
            EnemyKind::Ogre => 220,
            EnemyKind::Shambler => 360,
            EnemyKind::Enforcer => 520,
            EnemyKind::Cyborg => 780,
            EnemyKind::Titan => 1150,
            EnemyKind::Fish => 65,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnemySpawn {
    pub id: u64,
    pub position: [f32; 3],
    pub yaw: f32,
    pub kind: EnemyKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum DestructibleKind {
    #[default]
    Crate,
    Barrel,
}

impl DestructibleKind {
    pub const ALL: [DestructibleKind; 2] = [DestructibleKind::Crate, DestructibleKind::Barrel];

    pub fn label(self) -> &'static str {
        match self {
            DestructibleKind::Crate => "Skrzynia (40 HP)",
            DestructibleKind::Barrel => "Wybuchowa beczka (30 HP)",
        }
    }

    pub fn max_hp(self) -> i32 {
        match self {
            DestructibleKind::Crate => 40,
            DestructibleKind::Barrel => 30,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DestructibleSpawn {
    pub id: u64,
    pub position: [f32; 3],
    pub kind: DestructibleKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PickupKind {
    #[default]
    Health,
    HealthSmall,
    MegaHealth,
    Armor,
    /// Przestarzały wariant ze starszych plików mapy `.json` — w grze zamieniany deterministycznie na amunicję jednej broni.
    Ammo,
    AmmoShellsSmall,
    AmmoShells,
    AmmoNailsSmall,
    AmmoNails,
    AmmoRocketsSmall,
    AmmoRockets,
    AmmoCellsSmall,
    AmmoCells,
    Backpack,
    WeaponShotgun,
    WeaponNailgun,
    WeaponRocketLauncher,
    WeaponRailgun,
    KeyRed,
    KeyBlue,
    KeyGold,
    QuadDamage,
    Haste,
}

impl PickupKind {
    pub const ALL: [PickupKind; 22] = [
        PickupKind::Health,
        PickupKind::HealthSmall,
        PickupKind::MegaHealth,
        PickupKind::Armor,
        PickupKind::Backpack,
        PickupKind::AmmoShellsSmall,
        PickupKind::AmmoShells,
        PickupKind::AmmoNailsSmall,
        PickupKind::AmmoNails,
        PickupKind::AmmoRocketsSmall,
        PickupKind::AmmoRockets,
        PickupKind::AmmoCellsSmall,
        PickupKind::AmmoCells,
        PickupKind::WeaponShotgun,
        PickupKind::WeaponNailgun,
        PickupKind::WeaponRocketLauncher,
        PickupKind::WeaponRailgun,
        PickupKind::KeyRed,
        PickupKind::KeyBlue,
        PickupKind::KeyGold,
        PickupKind::QuadDamage,
        PickupKind::Haste,
    ];

    /// Zwraca konkretny typ amunicji jednej broni (stary `PickupKind::Ammo` rozdziela się deterministycznie wg slotu).
    pub fn resolved_ammo_kind(self, slot_idx: usize) -> Option<PickupKind> {
        match self {
            PickupKind::AmmoShellsSmall
            | PickupKind::AmmoShells
            | PickupKind::AmmoNailsSmall
            | PickupKind::AmmoNails
            | PickupKind::AmmoRocketsSmall
            | PickupKind::AmmoRockets
            | PickupKind::AmmoCellsSmall
            | PickupKind::AmmoCells => Some(self),
            PickupKind::Ammo => Some(
                [
                    PickupKind::AmmoShellsSmall,
                    PickupKind::AmmoNailsSmall,
                    PickupKind::AmmoRocketsSmall,
                    PickupKind::AmmoCellsSmall,
                ][slot_idx % 4],
            ),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PickupKind::Health => "Apteczka (+25 HP)",
            PickupKind::HealthSmall => "Mała apteczka (+10 HP)",
            PickupKind::MegaHealth => "Mega Apteczka (+100 HP)",
            PickupKind::Armor => "Pancerz (+25 AP)",
            PickupKind::Ammo => "Amunicja (Starszy format)",
            PickupKind::AmmoShellsSmall => "Amunicja: Shotgun mała (+8)",
            PickupKind::AmmoShells => "Amunicja: Shotgun duża (+16)",
            PickupKind::AmmoNailsSmall => "Amunicja: Nailgun mała (+20)",
            PickupKind::AmmoNails => "Amunicja: Nailgun duża (+40)",
            PickupKind::AmmoRocketsSmall => "Amunicja: Rocket mała (+3)",
            PickupKind::AmmoRockets => "Amunicja: Rocket duża (+6)",
            PickupKind::AmmoCellsSmall => "Amunicja: Railgun mała (+4)",
            PickupKind::AmmoCells => "Amunicja: Railgun duża (+8)",
            PickupKind::Backpack => "Plecak z amunicją",
            PickupKind::WeaponShotgun => "Broń: Shotgun",
            PickupKind::WeaponNailgun => "Broń: Nailgun",
            PickupKind::WeaponRocketLauncher => "Broń: Rocket Launcher",
            PickupKind::WeaponRailgun => "Broń: Railgun",
            PickupKind::KeyRed => "Czerwona karta dostępu",
            PickupKind::KeyBlue => "Niebieska karta dostępu",
            PickupKind::KeyGold => "Złota karta dostępu",
            PickupKind::QuadDamage => "Quad Damage (4× Obrażenia)",
            PickupKind::Haste => "Haste (Przyspieszenie)",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PickupSpawn {
    pub id: u64,
    pub position: [f32; 3],
    pub kind: PickupKind,
}

fn default_portal_tex_frame() -> u32 {
    TextureKind::GothicRune as u32
}
fn default_portal_tex_base() -> u32 {
    TextureKind::Obsidian as u32
}
fn default_portal_tex_trim() -> u32 {
    TextureKind::BrassTrim as u32
}
fn default_portal_tex_core() -> u32 {
    TextureKind::Slipgate as u32
}
fn default_portal_tex_accent() -> u32 {
    TextureKind::PlasmaCore as u32
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LevelExit {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub next_map: String,
    #[serde(default = "default_portal_tex_frame")]
    pub tex_frame: u32,
    #[serde(default = "default_portal_tex_base")]
    pub tex_base: u32,
    #[serde(default = "default_portal_tex_trim")]
    pub tex_trim: u32,
    #[serde(default = "default_portal_tex_core")]
    pub tex_core: u32,
    #[serde(default = "default_portal_tex_accent")]
    pub tex_accent: u32,
    #[serde(default)]
    pub frame_detached: bool,
    #[serde(default)]
    pub required_key: Option<KeyColor>,
}

impl LevelExit {
    pub fn simple(id: u64, min: [f32; 3], max: [f32; 3], next_map: String) -> Self {
        Self {
            id,
            name: String::new(),
            min,
            max,
            next_map,
            tex_frame: default_portal_tex_frame(),
            tex_base: default_portal_tex_base(),
            tex_trim: default_portal_tex_trim(),
            tex_core: default_portal_tex_core(),
            tex_accent: default_portal_tex_accent(),
            frame_detached: false,
            required_key: None,
        }
    }
}

fn default_jump_pad_radius() -> f32 {
    1.15
}
fn default_jp_tex_sides() -> u32 {
    TextureKind::TechTrim as u32
}
fn default_jp_tex_top() -> u32 {
    TextureKind::HazardFloor as u32
}
fn default_jp_tex_core() -> u32 {
    TextureKind::Lava as u32
}

fn default_teleport_radius() -> f32 {
    1.05
}
fn default_tp_tex_pillars() -> u32 {
    TextureKind::GothicRune as u32
}
fn default_tp_tex_base() -> u32 {
    TextureKind::DarkStone as u32
}
fn default_tp_tex_core() -> u32 {
    TextureKind::Slipgate as u32
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct JumpPad {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    #[serde(default = "default_jump_pad_radius")]
    pub radius: f32,
    #[serde(default = "default_jp_tex_sides")]
    pub tex_sides: u32,
    #[serde(default = "default_jp_tex_top")]
    pub tex_top: u32,
    #[serde(default = "default_jp_tex_core")]
    pub tex_core: u32,
    #[serde(default)]
    pub base_detached: bool,
}

impl JumpPad {
    pub fn simple(id: u64, position: [f32; 3], velocity: [f32; 3], radius: f32) -> Self {
        Self {
            id,
            name: String::new(),
            position,
            velocity,
            radius,
            tex_sides: default_jp_tex_sides(),
            tex_top: default_jp_tex_top(),
            tex_core: default_jp_tex_core(),
            base_detached: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Teleporter {
    pub id: u64,
    #[serde(default)]
    pub name: String,
    pub source: [f32; 3],
    pub target: [f32; 3],
    #[serde(default)]
    pub target_yaw: f32,
    #[serde(default = "default_teleport_radius")]
    pub radius: f32,
    #[serde(default = "default_tp_tex_pillars")]
    pub tex_pillars: u32,
    #[serde(default = "default_tp_tex_base")]
    pub tex_base: u32,
    #[serde(default = "default_tp_tex_core")]
    pub tex_core: u32,
    #[serde(default)]
    pub frame_detached: bool,
}

impl Teleporter {
    pub fn simple(id: u64, source: [f32; 3], target: [f32; 3], target_yaw: f32, radius: f32) -> Self {
        Self {
            id,
            name: String::new(),
            source,
            target,
            target_yaw,
            radius,
            tex_pillars: default_tp_tex_pillars(),
            tex_base: default_tp_tex_base(),
            tex_core: default_tp_tex_core(),
            frame_detached: false,
        }
    }
}

fn default_time_hour() -> f32 {
    20.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSpawnPoint {
    pub id: u64,
    pub position: [f32; 3],
    #[serde(default)]
    pub yaw: f32,
    #[serde(default)]
    pub team: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlagSpawn {
    pub id: u64,
    pub team: u8, // 1 = Red, 2 = Blue
    pub position: [f32; 3],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Level {
    pub name: String,
    pub player_spawn: [f32; 3],
    pub player_yaw: f32,
    #[serde(default)]
    pub player_spawns: Vec<PlayerSpawnPoint>,
    #[serde(default)]
    pub flags: Vec<FlagSpawn>,
    #[serde(default = "default_time_hour")]
    pub time_hour: f32,
    pub blocks: Vec<Block>,
    pub lights: Vec<PointLight>,
    #[serde(default)]
    pub movers: Vec<Mover>,
    #[serde(default)]
    pub triggers: Vec<TriggerButton>,
    #[serde(default)]
    pub enemies: Vec<EnemySpawn>,
    #[serde(default)]
    pub pickups: Vec<PickupSpawn>,
    #[serde(default)]
    pub exits: Vec<LevelExit>,
    #[serde(default)]
    pub jump_pads: Vec<JumpPad>,
    #[serde(default)]
    pub teleporters: Vec<Teleporter>,
    #[serde(default)]
    pub destructibles: Vec<DestructibleSpawn>,
    next_id: u64,
}

impl Level {
    pub fn empty(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            player_spawn: [0.0, 1.0, 0.0],
            player_yaw: 0.0,
            player_spawns: Vec::new(),
            flags: Vec::new(),
            time_hour: default_time_hour(),
            blocks: Vec::new(),
            lights: Vec::new(),
            movers: Vec::new(),
            triggers: Vec::new(),
            enemies: Vec::new(),
            pickups: Vec::new(),
            exits: Vec::new(),
            jump_pads: Vec::new(),
            teleporters: Vec::new(),
            destructibles: Vec::new(),
            next_id: 1,
        }
    }

    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn add_block(
        &mut self,
        min: [f32; 3],
        max: [f32; 3],
        tex_sides: u32,
        tex_top: u32,
        tex_bottom: u32,
    ) -> u64 {
        self.add_shaped_block(min, max, tex_sides, tex_top, tex_bottom, BlockShape::Box)
    }

    pub fn add_shaped_block(
        &mut self,
        min: [f32; 3],
        max: [f32; 3],
        tex_sides: u32,
        tex_top: u32,
        tex_bottom: u32,
        shape: BlockShape,
    ) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.blocks.push(Block::with_shape(
            id,
            min,
            max,
            tex_sides,
            tex_top,
            tex_bottom,
            shape,
        ));
        id
    }

    pub fn insert_block(&mut self, mut block: Block) -> u64 {
        if block.id == 0 || self.blocks.iter().any(|b| b.id == block.id) {
            block.id = self.next_id;
            self.next_id += 1;
        } else if block.id >= self.next_id {
            self.next_id = block.id + 1;
        }
        let id = block.id;
        self.blocks.push(block);
        id
    }

    pub fn remove_block(&mut self, id: u64) -> Option<Block> {
        let idx = self.blocks.iter().position(|b| b.id == id)?;
        Some(self.blocks.remove(idx))
    }

    pub fn get_block(&self, id: u64) -> Option<&Block> {
        self.blocks.iter().find(|b| b.id == id)
    }

    #[allow(dead_code)]
    pub fn get_block_mut(&mut self, id: u64) -> Option<&mut Block> {
        self.blocks.iter_mut().find(|b| b.id == id)
    }

    pub fn save_to_file(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create dir: {e}"))?;
        }
        let json =
            serde_json::to_string_pretty(self).map_err(|e| format!("Serialize error: {e}"))?;
        fs::write(path, json).map_err(|e| format!("Write error: {e}"))
    }

    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| format!("Read error: {e}"))?;
        let mut level: Self =
            serde_json::from_str(&text).map_err(|e| format!("Parse error: {e}"))?;
        let max_block = level.blocks.iter().map(|b| b.id).max().unwrap_or(0);
        let max_mover = level.movers.iter().map(|m| m.id).max().unwrap_or(0);
        let max_trig = level.triggers.iter().map(|t| t.id).max().unwrap_or(0);
        let max_enemy = level.enemies.iter().map(|e| e.id).max().unwrap_or(0);
        let max_pick = level.pickups.iter().map(|p| p.id).max().unwrap_or(0);
        let max_exit = level.exits.iter().map(|x| x.id).max().unwrap_or(0);
        let max_id = max_block
            .max(max_mover)
            .max(max_trig)
            .max(max_enemy)
            .max(max_pick)
            .max(max_exit);
        level.next_id = level.next_id.max(max_id + 1);
        Ok(level)
    }

    /// Lists all `.json` map files inside `dir`, sorted alphabetically.
    pub fn list_level_files(dir: &Path) -> Vec<PathBuf> {
        let Ok(rd) = fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut out: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            })
            .collect();
        out.sort();
        out
    }

    /// Starter Quake-inspired test arena with stairs, bridge, pillars, and lava pit.
    pub fn default_arena() -> Self {
        let mut lvl = Self::empty("Quake Test Arena");
        lvl.player_spawn = [0.0, 0.5, 8.0];
        lvl.player_yaw = 0.0;
        for (pos, yaw, team) in [
            ([10.5, 0.5, -10.5], 0.78, 2),
            ([-10.5, 0.5, -10.5], -0.78, 2),
            ([11.0, 0.5, 11.0], 0.65, 1),
        ] {
            let sid = lvl.alloc_id();
            lvl.player_spawns.push(PlayerSpawnPoint {
                id: sid,
                position: pos,
                yaw,
                team,
            });
        }
        for (team, pos) in [(1_u8, [0.0, 0.5, 11.5]), (2_u8, [0.0, 2.95, -11.0])] {
            let fid = lvl.alloc_id();
            lvl.flags.push(FlagSpawn { id: fid, team, position: pos });
        }

        let brick = TextureKind::StoneBrick as u32;
        let dark = TextureKind::DarkStone as u32;
        let rust = TextureKind::RustMetal as u32;
        let trim = TextureKind::TechTrim as u32;
        let hazard = TextureKind::HazardFloor as u32;
        let lava = TextureKind::Lava as u32;

        // Main arena floor
        lvl.add_block([-14.0, -1.0, -14.0], [14.0, 0.0, 14.0], dark, dark, dark);

        // Outer perimeter walls (east wall leaves an opening at z=6..10 hidden by a Wolf3D SecretWall)
        lvl.add_block([-15.0, 0.0, -15.0], [-14.0, 9.0, 15.0], brick, dark, dark);
        lvl.add_block([14.0, 0.0, -15.0], [15.0, 9.0, 6.0], brick, dark, dark);
        lvl.add_block([14.0, 3.2, 6.0], [15.0, 9.0, 10.0], brick, dark, dark);
        lvl.add_block([14.0, 0.0, 10.0], [15.0, 9.0, 15.0], brick, dark, dark);
        // Secret room chamber behind east wall
        lvl.add_block([14.0, -1.0, 5.0], [19.0, 0.0, 11.0], dark, dark, dark);
        lvl.add_block([14.0, 3.2, 5.0], [19.0, 4.0, 11.0], brick, dark, dark);
        lvl.add_block([18.0, 0.0, 5.0], [19.0, 3.5, 11.0], brick, dark, dark);
        lvl.add_block([15.0, 0.0, 5.0], [18.0, 3.5, 6.0], brick, dark, dark);
        lvl.add_block([15.0, 0.0, 10.0], [18.0, 3.5, 11.0], brick, dark, dark);
        lvl.add_block([-14.0, 0.0, -15.0], [14.0, 9.0, -14.0], brick, dark, dark);
        lvl.add_block([-14.0, 0.0, 14.0], [14.0, 9.0, 15.0], brick, dark, dark);

        let secret_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: secret_id,
            tag: "secret_east".to_string(),
            kind: MoverKind::SecretWall,
            min: [14.0, 0.0, 6.0],
            max: [15.0, 3.2, 10.0],
            open_offset: [2.8, 0.0, 3.8],
            speed: 2.8,
            wait_time: 9999.0,
            auto_open: false,
            tex_sides: brick,
            tex_top: dark,
            tex_bottom: dark,
            required_key: None,
        });

        // Swimming pool with animated water surface (Space = swim up, Ctrl/C = dive)
        let water = TextureKind::WaterSurface as u32;
        let toxic = TextureKind::ToxicSlime as u32;
        lvl.add_block([-13.0, 0.0, 5.0], [-7.5, 1.4, 5.4], trim, rust, dark);
        lvl.add_block([-13.0, 0.0, 9.6], [-7.5, 1.4, 10.0], trim, rust, dark);
        lvl.add_block([-13.0, 0.0, 5.4], [-12.6, 1.4, 9.6], trim, rust, dark);
        lvl.add_block([-7.9, 0.0, 5.4], [-7.5, 1.4, 9.6], trim, rust, dark);
        lvl.add_block([-7.5, 0.0, 6.2], [-6.6, 0.7, 8.8], trim, rust, dark);
        lvl.add_block([-12.6, 0.0, 5.4], [-7.9, 1.32, 9.6], water, water, water);

        // Glowing Green Toxic Slime pool on the east courtyard (corrosive swimmable 3rd liquid)
        lvl.add_block([10.0, 0.0, 5.0], [15.5, 1.4, 5.4], trim, dark, dark);
        lvl.add_block([10.0, 0.0, 9.6], [15.5, 1.4, 10.0], trim, dark, dark);
        lvl.add_block([10.0, 0.0, 5.4], [10.4, 1.4, 9.6], trim, dark, dark);
        lvl.add_block([15.1, 0.0, 5.4], [15.5, 1.4, 9.6], trim, dark, dark);
        lvl.add_block([9.1, 0.0, 6.2], [10.0, 0.7, 8.8], trim, dark, dark);
        lvl.add_block([10.4, 0.0, 5.4], [15.1, 1.32, 9.6], toxic, toxic, toxic);

        // Raised back platform + bridge
        lvl.add_block([-12.0, 0.0, -12.0], [12.0, 2.5, -6.0], brick, hazard, dark);
        lvl.add_block([-2.5, 2.0, -6.0], [2.5, 2.5, 2.0], trim, rust, dark);

        // Quake-style stepped staircase on the left side (0.4 unit steps for smooth step-up!)
        for i in 0..6 {
            let y_top = (i as f32 + 1.0) * 0.416;
            let z_max = -6.0 + (6 - i) as f32 * 1.0;
            let z_min = z_max - 1.0;
            lvl.add_block([-10.0, 0.0, z_min], [-6.0, y_top, z_max], trim, rust, dark);
        }

        // Jump pads / strafe-jump crates on the right + sleek slide ramp up to the platform
        lvl.add_block([6.0, 0.0, 2.0], [9.0, 1.0, 5.0], rust, hazard, dark);
        lvl.add_block([6.5, 0.0, -3.0], [9.5, 2.0, -0.5], rust, hazard, dark);
        lvl.add_shaped_block(
            [10.0, 0.0, -6.0],
            [13.0, 2.5, 1.0],
            trim,
            hazard,
            dark,
            BlockShape::RampNegZ,
        );

        // Central pillars + gatehouse frame with interactive blast door
        lvl.add_block([-5.5, 0.0, 3.0], [-1.6, 4.0, 4.5], trim, dark, dark);
        lvl.add_block([1.6, 0.0, 3.0], [5.5, 4.0, 4.5], trim, dark, dark);
        lvl.add_block([-5.5, 2.8, 3.0], [5.5, 4.2, 4.5], brick, dark, dark);

        let door_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: door_id,
            tag: "gate_door".to_string(),
            kind: MoverKind::Door,
            min: [-1.6, 0.0, 3.45],
            max: [1.6, 2.8, 4.05],
            open_offset: [0.0, 2.65, 0.0],
            speed: 4.5,
            wait_time: 2.5,
            auto_open: true,
            tex_sides: rust,
            tex_top: trim,
            tex_bottom: dark,
            required_key: None,
        });

        // Side elevator (lift) on the left wall + activation button
        let lift_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: lift_id,
            tag: "west_lift".to_string(),
            kind: MoverKind::Lift,
            min: [-13.5, 0.0, -3.5],
            max: [-10.5, 0.45, -0.5],
            open_offset: [0.0, 3.2, 0.0],
            speed: 3.0,
            wait_time: 3.0,
            auto_open: false,
            tex_sides: trim,
            tex_top: hazard,
            tex_bottom: dark,
            required_key: None,
        });
        // East patrolling loop platform gliding above the right ramp
        let loop_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: loop_id,
            tag: "east_patrol".to_string(),
            kind: MoverKind::LoopPlatform,
            min: [10.0, 2.65, -7.0],
            max: [13.0, 3.05, -4.0],
            open_offset: [-5.5, 0.0, 0.0],
            speed: 2.4,
            wait_time: 0.65,
            auto_open: false,
            tex_sides: trim,
            tex_top: hazard,
            tex_bottom: dark,
            required_key: None,
        });
        let btn_id = lvl.alloc_id();
        lvl.triggers.push(TriggerButton {
            id: btn_id,
            position: [-13.7, 1.3, 0.5],
            target_tag: "west_lift".to_string(),
            kind: TriggerKind::UseButton,
            one_shot: false,
            yaw: -std::f32::consts::FRAC_PI_2,
        });
        // Walkway ledge reachable from the west lift
        lvl.add_block([-14.0, 3.1, -12.0], [-10.5, 3.65, -3.5], trim, hazard, dark);

        // Enemies patrolling / guarding the arena
        let e1 = lvl.alloc_id();
        let e2 = lvl.alloc_id();
        let e3 = lvl.alloc_id();
        let e4 = lvl.alloc_id();
        lvl.enemies = vec![
            EnemySpawn {
                id: e1,
                position: [-3.5, 2.55, -8.5],
                yaw: 0.0,
                kind: EnemyKind::Grunt,
            },
            EnemySpawn {
                id: e2,
                position: [7.5, 0.05, -5.0],
                yaw: -0.4,
                kind: EnemyKind::Grunt,
            },
            EnemySpawn {
                id: e3,
                position: [0.0, 2.55, -1.5],
                yaw: 0.0,
                kind: EnemyKind::Fiend,
            },
            EnemySpawn {
                id: e4,
                position: [6.5, 2.55, -9.0],
                yaw: 0.2,
                kind: EnemyKind::Ogre,
            },
            EnemySpawn {
                id: lvl.alloc_id(),
                position: [-10.25, 0.0, 7.5],
                yaw: 0.0,
                kind: EnemyKind::Titan,
            },
        ];

        // Pickups (health, armor, ammo, haste powerup + secret room Quad Damage)
        let p1 = lvl.alloc_id();
        let p2 = lvl.alloc_id();
        let p3 = lvl.alloc_id();
        let p4 = lvl.alloc_id();
        let p5 = lvl.alloc_id();
        let p6 = lvl.alloc_id();
        let p7 = lvl.alloc_id();
        let p8 = lvl.alloc_id();
        lvl.pickups = vec![
            PickupSpawn {
                id: p1,
                position: [-8.0, 0.4, 2.0],
                kind: PickupKind::AmmoShells,
            },
            PickupSpawn {
                id: lvl.alloc_id(),
                position: [-8.0, 0.4, -1.2],
                kind: PickupKind::AmmoNailsSmall,
            },
            PickupSpawn {
                id: lvl.alloc_id(),
                position: [8.0, 2.45, 1.2],
                kind: PickupKind::AmmoRocketsSmall,
            },
            PickupSpawn {
                id: lvl.alloc_id(),
                position: [-12.2, 4.1, -1.5],
                kind: PickupKind::AmmoCellsSmall,
            },
            PickupSpawn {
                id: p2,
                position: [7.5, 1.4, 3.5],
                kind: PickupKind::Armor,
            },
            PickupSpawn {
                id: p3,
                position: [0.0, 2.9, -10.0],
                kind: PickupKind::Health,
            },
            PickupSpawn {
                id: p4,
                position: [-12.2, 4.1, -9.5],
                kind: PickupKind::Haste,
            },
            PickupSpawn {
                id: p5,
                position: [16.5, 0.55, 8.0],
                kind: PickupKind::QuadDamage,
            },
            PickupSpawn {
                id: p6,
                position: [-8.0, 0.45, -3.5],
                kind: PickupKind::WeaponNailgun,
            },
            PickupSpawn {
                id: p7,
                position: [8.0, 2.45, -1.8],
                kind: PickupKind::WeaponRocketLauncher,
            },
            PickupSpawn {
                id: p8,
                position: [-12.2, 4.1, -4.8],
                kind: PickupKind::WeaponRailgun,
            },
        ];

        // Destructible crates and explosive barrels
        for (pos, kind) in [
            ([6.2, 0.0, -4.5], DestructibleKind::Barrel),
            ([-2.2, 2.55, -8.2], DestructibleKind::Barrel),
            ([-5.5, 0.0, 2.5], DestructibleKind::Crate),
            ([5.5, 0.0, 2.2], DestructibleKind::Crate),
        ] {
            let did = lvl.alloc_id();
            lvl.destructibles.push(DestructibleSpawn {
                id: did,
                position: pos,
                kind,
            });
        }

        // Glowing lava trough in the middle
        lvl.add_block([-3.0, -0.2, -3.0], [3.0, 0.1, -0.5], trim, lava, dark);

        // Partial ceiling beams for atmosphere
        lvl.add_block([-14.0, 8.0, -14.0], [14.0, 9.0, -8.0], dark, dark, dark);
        lvl.add_block([-14.0, 8.0, 8.0], [14.0, 9.0, 14.0], dark, dark, dark);

        // Slipgate portal on the raised back platform -> leads to citadel.json
        let exit_id = lvl.alloc_id();
        lvl.exits.push(LevelExit::simple(
            exit_id,
            [-1.2, 2.5, -13.4],
            [1.2, 5.1, -12.7],
            "citadel.json".to_string(),
        ));

        // Quake-style Jump Pad launching onto the raised back platform + side Teleporter onto the west catwalk
        let jpid = lvl.alloc_id();
        lvl.jump_pads.push(JumpPad::simple(
            jpid,
            [4.8, 0.02, 0.8],
            [0.0, 13.8, -5.6],
            1.15,
        ));
        let tpid = lvl.alloc_id();
        lvl.teleporters.push(Teleporter::simple(
            tpid,
            [-11.8, 0.02, 11.2],
            [-12.2, 3.7, -5.5],
            0.0,
            1.05,
        ));

        lvl.lights = vec![
            PointLight {
                position: [0.0, 2.2, -1.7],
                color: [1.0, 0.42, 0.12],
                intensity: 2.2,
                radius: 13.0,
            },
            PointLight {
                position: [-8.0, 5.0, -9.0],
                color: [0.65, 0.78, 1.0],
                intensity: 1.5,
                radius: 16.0,
            },
            PointLight {
                position: [7.5, 5.0, 4.0],
                color: [1.0, 0.85, 0.65],
                intensity: 1.4,
                radius: 16.0,
            },
            PointLight {
                position: [0.0, 6.0, 9.0],
                color: [0.85, 0.9, 1.0],
                intensity: 1.3,
                radius: 15.0,
            },
        ];

        lvl
    }

    /// Second playable Quake-style map: a sunken lava courtyard with twin ramps and a lift tower.
    pub fn citadel_demo() -> Self {
        let mut lvl = Self::empty("Crimson Citadel");
        lvl.player_spawn = [0.0, 0.5, 13.0];
        lvl.player_yaw = 0.0;
        for (pos, yaw, team) in [
            ([-13.5, 3.6, -15.5], -2.35, 2),
            ([13.5, 3.6, -15.5], 2.35, 2),
            ([-9.0, 0.5, 13.0], -0.45, 1),
        ] {
            let sid = lvl.alloc_id();
            lvl.player_spawns.push(PlayerSpawnPoint {
                id: sid,
                position: pos,
                yaw,
                team,
            });
        }
        for (team, pos) in [(1_u8, [0.0, 0.5, 15.2]), (2_u8, [0.0, 3.95, -12.5])] {
            let fid = lvl.alloc_id();
            lvl.flags.push(FlagSpawn { id: fid, team, position: pos });
        }

        let brick = TextureKind::BloodBrick as u32;
        let moss = TextureKind::MossStone as u32;
        let dark = TextureKind::DarkStone as u32;
        let rust = TextureKind::RustMetal as u32;
        let trim = TextureKind::TechTrim as u32;
        let hazard = TextureKind::HazardFloor as u32;
        let lava = TextureKind::Lava as u32;

        // Outer floor & sunken lava moat + swamp pool + Wolf3D secret alcove
        lvl.add_block([-18.0, -1.0, -18.0], [18.0, 0.0, 18.0], dark, moss, dark);
        lvl.add_block([-18.0, 0.0, -18.0], [-17.0, 10.0, 18.0], brick, dark, dark);
        lvl.add_block([17.0, 0.0, -18.0], [18.0, 10.0, -3.5], brick, dark, dark);
        lvl.add_block([17.0, 3.2, -3.5], [18.0, 10.0, 0.5], brick, dark, dark);
        lvl.add_block([17.0, 0.0, 0.5], [18.0, 10.0, 18.0], brick, dark, dark);
        lvl.add_block([17.0, -1.0, -4.5], [22.0, 0.0, 1.5], dark, dark, dark);
        lvl.add_block([17.0, 3.2, -4.5], [22.0, 4.0, 1.5], brick, dark, dark);
        lvl.add_block([21.0, 0.0, -4.5], [22.0, 3.5, 1.5], brick, dark, dark);
        lvl.add_block([18.0, 0.0, -4.5], [21.0, 3.5, -3.5], brick, dark, dark);
        lvl.add_block([18.0, 0.0, 0.5], [21.0, 3.5, 1.5], brick, dark, dark);
        let c_secret = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: c_secret,
            tag: "citadel_secret".to_string(),
            kind: MoverKind::SecretWall,
            min: [17.0, 0.0, -3.5],
            max: [18.0, 3.2, 0.5],
            open_offset: [2.8, 0.0, -3.6],
            speed: 2.8,
            wait_time: 9999.0,
            auto_open: false,
            tex_sides: brick,
            tex_top: dark,
            tex_bottom: dark,
            required_key: None,
        });
        lvl.add_block([-17.0, 0.0, -18.0], [17.0, 10.0, -17.0], brick, dark, dark);
        lvl.add_block([-17.0, 0.0, 17.0], [17.0, 10.0, 18.0], brick, dark, dark);

        // Deep Swamp Basin on the west courtyard + Green Toxic Slime basin on the east courtyard
        let swamp = TextureKind::SwampMurk as u32;
        let toxic = TextureKind::ToxicSlime as u32;
        lvl.add_block([-16.0, 0.0, 1.5], [-10.5, 1.35, 2.0], moss, dark, dark);
        lvl.add_block([-16.0, 0.0, 6.5], [-10.5, 1.35, 7.0], moss, dark, dark);
        lvl.add_block([-16.0, 0.0, 2.0], [-15.5, 1.35, 6.5], moss, dark, dark);
        lvl.add_block([-11.0, 0.0, 2.0], [-10.5, 1.35, 6.5], moss, dark, dark);
        lvl.add_block([-10.5, 0.0, 3.0], [-9.6, 0.65, 5.5], moss, dark, dark);
        lvl.add_block([-15.5, 0.0, 2.0], [-11.0, 1.28, 6.5], swamp, swamp, swamp);

        lvl.add_block([10.5, 0.0, 1.5], [16.0, 1.35, 2.0], trim, dark, dark);
        lvl.add_block([10.5, 0.0, 6.5], [16.0, 1.35, 7.0], trim, dark, dark);
        lvl.add_block([15.5, 0.0, 2.0], [16.0, 1.35, 6.5], trim, dark, dark);
        lvl.add_block([10.5, 0.0, 2.0], [11.0, 1.35, 6.5], trim, dark, dark);
        lvl.add_block([9.6, 0.0, 3.0], [10.5, 0.65, 5.5], trim, dark, dark);
        lvl.add_block([11.0, 0.0, 2.0], [15.5, 1.28, 6.5], toxic, toxic, toxic);

        // Lava moat strips on left & right
        lvl.add_block([-11.0, -0.1, -6.0], [-6.0, 0.15, 6.0], trim, lava, dark);
        lvl.add_block([6.0, -0.1, -6.0], [11.0, 0.15, 6.0], trim, lava, dark);

        // Central citadel keep + upper balcony
        lvl.add_block([-5.0, 0.0, -14.0], [5.0, 3.5, -5.0], brick, hazard, dark);
        lvl.add_block([-3.0, 0.0, -5.0], [3.0, 0.35, 7.0], trim, rust, dark);

        // Twin wide slide-ramps flanking the keep
        lvl.add_shaped_block(
            [-15.5, 0.0, -14.0],
            [-11.5, 3.5, -4.0],
            trim,
            hazard,
            dark,
            BlockShape::RampNegZ,
        );
        lvl.add_shaped_block(
            [11.5, 0.0, -14.0],
            [15.5, 3.5, -4.0],
            trim,
            hazard,
            dark,
            BlockShape::RampNegZ,
        );
        // Connecting catwalks
        lvl.add_block([-16.0, 3.0, -16.0], [-5.0, 3.5, -14.0], trim, rust, dark);
        lvl.add_block([5.0, 3.0, -16.0], [16.0, 3.5, -14.0], trim, rust, dark);

        // Central tower lift + spinning hazard rotor + keycard vault door
        let lift_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: lift_id,
            tag: "citadel_lift".to_string(),
            kind: MoverKind::Lift,
            min: [-2.0, 0.0, -5.0],
            max: [2.0, 0.5, -2.0],
            open_offset: [0.0, 3.05, 0.0],
            speed: 3.2,
            wait_time: 3.0,
            auto_open: false,
            tex_sides: trim,
            tex_top: hazard,
            tex_bottom: dark,
            required_key: None,
        });
        let trap_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: trap_id,
            tag: "citadel_blades".to_string(),
            kind: MoverKind::SpinningTrap,
            min: [-1.8, 0.35, -0.4],
            max: [1.8, 1.35, 3.2],
            open_offset: [0.0, 0.0, 0.0],
            speed: 2.5,
            wait_time: 0.0,
            auto_open: false,
            tex_sides: rust,
            tex_top: hazard,
            tex_bottom: dark,
            required_key: None,
        });
        // Locked vault alcove on the right wall holding Quad Damage
        lvl.add_block([11.5, 0.0, 8.5], [17.0, 3.6, 9.2], brick, dark, dark);
        lvl.add_block([11.5, 0.0, 14.5], [17.0, 3.6, 15.2], brick, dark, dark);
        let vault_door_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: vault_door_id,
            tag: "red_vault".to_string(),
            kind: MoverKind::Door,
            min: [11.5, 0.0, 9.2],
            max: [12.1, 3.2, 14.5],
            open_offset: [0.0, 3.1, 0.0],
            speed: 4.0,
            wait_time: 4.0,
            auto_open: true,
            tex_sides: TextureKind::CrimsonPortal as u32,
            tex_top: trim,
            tex_bottom: dark,
            required_key: Some(KeyColor::Red),
        });
        let btn_id = lvl.alloc_id();
        lvl.triggers.push(TriggerButton {
            id: btn_id,
            position: [2.6, 1.2, -3.5],
            target_tag: "citadel_lift".to_string(),
            kind: TriggerKind::UseButton,
            one_shot: false,
            yaw: 0.0,
        });

        // Enemies (including aquatic/toxic Chthon lurking in the east toxic pool)
        for (pos, kind) in [
            ([0.0, 3.55, -9.0], EnemyKind::Ogre),
            ([-13.5, 3.55, -15.0], EnemyKind::Enforcer),
            ([13.5, 3.55, -15.0], EnemyKind::Grunt),
            ([0.0, 0.4, 2.0], EnemyKind::Fiend),
            ([0.0, 3.55, -14.0], EnemyKind::Cyborg),
            ([13.25, 0.0, 4.25], EnemyKind::Titan),
        ] {
            let id = lvl.alloc_id();
            lvl.enemies.push(EnemySpawn {
                id,
                position: pos,
                yaw: 0.0,
                kind,
            });
        }

        // Pickups (including weapon spawners, Red Keycard & Quad Damage)
        for (pos, kind) in [
            ([0.0, 0.7, 9.0], PickupKind::AmmoShells),
            ([-13.5, 3.9, -15.0], PickupKind::Armor),
            ([13.5, 3.9, -15.0], PickupKind::Health),
            ([0.0, 3.9, -12.0], PickupKind::AmmoCells),
            ([-3.5, 0.45, 4.0], PickupKind::WeaponNailgun),
            ([-3.5, 0.45, 6.2], PickupKind::AmmoNails),
            ([3.5, 0.45, 4.0], PickupKind::WeaponRocketLauncher),
            ([3.5, 0.45, 6.2], PickupKind::AmmoRockets),
            ([0.0, 3.9, -7.0], PickupKind::WeaponRailgun),
            ([-13.5, 0.55, 11.5], PickupKind::KeyRed),
            ([14.5, 0.55, 11.8], PickupKind::QuadDamage),
            ([19.5, 0.55, -1.5], PickupKind::Armor),
            ([19.5, 0.55, -2.5], PickupKind::AmmoCellsSmall),
        ] {
            let id = lvl.alloc_id();
            lvl.pickups.push(PickupSpawn {
                id,
                position: pos,
                kind,
            });
        }

        // Destructible crates & barrels
        for (pos, kind) in [
            ([1.8, 3.5, -8.5], DestructibleKind::Barrel),
            ([-13.2, 3.5, -13.5], DestructibleKind::Barrel),
            ([13.2, 3.5, -13.5], DestructibleKind::Crate),
            ([-3.5, 0.0, 10.5], DestructibleKind::Crate),
        ] {
            let did = lvl.alloc_id();
            lvl.destructibles.push(DestructibleSpawn {
                id: did,
                position: pos,
                kind,
            });
        }

        // Slipgate portal at the back of the Citadel -> loops back to arena.json
        let exit_id = lvl.alloc_id();
        lvl.exits.push(LevelExit::simple(
            exit_id,
            [-1.2, 3.5, -16.6],
            [1.2, 6.1, -15.9],
            "arena.json".to_string(),
        ));

        let c_jpid = lvl.alloc_id();
        lvl.jump_pads.push(JumpPad::simple(
            c_jpid,
            [0.0, 0.02, -2.5],
            [0.0, 14.5, -5.5],
            1.2,
        ));
        let c_tpid = lvl.alloc_id();
        lvl.teleporters.push(Teleporter::simple(
            c_tpid,
            [-11.5, 0.02, 8.5],
            [-13.5, 3.6, -11.5],
            0.0,
            1.05,
        ));

        lvl.lights = vec![
            PointLight {
                position: [-8.5, 2.5, 0.0],
                color: [1.0, 0.38, 0.12],
                intensity: 2.4,
                radius: 15.0,
            },
            PointLight {
                position: [8.5, 2.5, 0.0],
                color: [1.0, 0.38, 0.12],
                intensity: 2.4,
                radius: 15.0,
            },
            PointLight {
                position: [0.0, 7.0, -9.0],
                color: [0.65, 0.8, 1.0],
                intensity: 1.8,
                radius: 20.0,
            },
            PointLight {
                position: [0.0, 5.5, 11.0],
                color: [0.9, 0.85, 0.75],
                intensity: 1.5,
                radius: 16.0,
            },
        ];

        lvl
    }
}

#[derive(Copy, Clone, Debug)]
enum FaceDir {
    PosX,
    NegX,
    PosY,
    NegY,
    PosZ,
    NegZ,
}

const EPS: f32 = 1e-4;

fn is_face_occluded(block: &Block, face: FaceDir, others: &[&Block]) -> bool {
    if block.is_rotated() {
        return false;
    }
    let [x0, y0, z0] = block.min;
    let [x1, y1, z1] = block.max;

    for &other in others {
        if std::ptr::eq(other, block) || other.shape != BlockShape::Box || other.is_rotated() {
            continue;
        }
        let [ox0, oy0, oz0] = other.min;
        let [ox1, oy1, oz1] = other.max;

        let covered = match face {
            FaceDir::PosX => {
                (ox0 - x1).abs() < EPS
                    && ox1 > x1 + EPS
                    && oy0 <= y0 + EPS
                    && oy1 >= y1 - EPS
                    && oz0 <= z0 + EPS
                    && oz1 >= z1 - EPS
            }
            FaceDir::NegX => {
                (ox1 - x0).abs() < EPS
                    && ox0 < x0 - EPS
                    && oy0 <= y0 + EPS
                    && oy1 >= y1 - EPS
                    && oz0 <= z0 + EPS
                    && oz1 >= z1 - EPS
            }
            FaceDir::PosY => {
                (oy0 - y1).abs() < EPS
                    && oy1 > y1 + EPS
                    && ox0 <= x0 + EPS
                    && ox1 >= x1 - EPS
                    && oz0 <= z0 + EPS
                    && oz1 >= z1 - EPS
            }
            FaceDir::NegY => {
                (oy1 - y0).abs() < EPS
                    && oy0 < y0 - EPS
                    && ox0 <= x0 + EPS
                    && ox1 >= x1 - EPS
                    && oz0 <= z0 + EPS
                    && oz1 >= z1 - EPS
            }
            FaceDir::PosZ => {
                (oz0 - z1).abs() < EPS
                    && oz1 > z1 + EPS
                    && ox0 <= x0 + EPS
                    && ox1 >= x1 - EPS
                    && oy0 <= y0 + EPS
                    && oy1 >= y1 - EPS
            }
            FaceDir::NegZ => {
                (oz1 - z0).abs() < EPS
                    && oz0 < z0 - EPS
                    && ox0 <= x0 + EPS
                    && ox1 >= x1 - EPS
                    && oy0 <= y0 + EPS
                    && oy1 >= y1 - EPS
            }
        };
        if covered {
            return true;
        }
    }
    false
}

pub fn push_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    positions: [[f32; 3]; 4],
    normal: [f32; 3],
    uvs: [[f32; 2]; 4],
    tex_index: u32,
) {
    let base = vertices.len() as u32;
    for i in 0..4 {
        vertices.push(Vertex {
            position: positions[i],
            normal,
            uv: uvs[i],
            tex_index,
        });
    }
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

fn push_tri(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    positions: [[f32; 3]; 3],
    normal: [f32; 3],
    uvs: [[f32; 2]; 3],
    tex_index: u32,
) {
    let base = vertices.len() as u32;
    for i in 0..3 {
        vertices.push(Vertex {
            position: positions[i],
            normal,
            uv: uvs[i],
            tex_index,
        });
    }
    indices.extend_from_slice(&[base, base + 1, base + 2]);
}

fn rotate_vertices(vertices: &mut [Vertex], center: Vec3, q: Quat) {
    for v in vertices {
        let p = center + q * (Vec3::from_array(v.position) - center);
        let n = (q * Vec3::from_array(v.normal)).normalize_or_zero();
        v.position = p.to_array();
        v.normal = n.to_array();
    }
}

fn push_block_mesh_rec(
    block: &Block,
    occlusion_leaves: &[&Block],
    in_rotated_parent: bool,
    s: f32,
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
) {
    let v_start = vertices.len();
    let rotated_here = block.is_rotated();
    let check_occ: &[&Block] = if in_rotated_parent || rotated_here {
        &[]
    } else {
        occlusion_leaves
    };

    if !block.parts.is_empty() {
        for part in &block.parts {
            push_block_mesh_rec(
                part,
                occlusion_leaves,
                in_rotated_parent || rotated_here,
                s,
                vertices,
                indices,
            );
        }
    } else {
        let [x0, y0, z0] = block.min;
        let [x1, y1, z1] = block.max;
        let su = s * block.tex_scale[0].clamp(0.05, 16.0);
        let sv = s * block.tex_scale[1].clamp(0.05, 16.0);

        if (x1 - x0) >= EPS && (y1 - y0) >= EPS && (z1 - z0) >= EPS {
            if block.shape != BlockShape::Box {
                if block.shape.is_ramp() {
                    push_ramp_mesh(block, check_occ, su, sv, vertices, indices);
                } else if let Some(pts) = block.xz_polygon() {
                    push_polygon_mesh(block, &pts, su, sv, vertices, indices);
                } else if let Some(sectors) = block.ring_sectors() {
                    push_ring_mesh(block, &sectors, su, sv, vertices, indices);
                }
            } else {
                // +Z
                if !is_face_occluded(block, FaceDir::PosZ, check_occ) {
                    push_quad(
                        vertices,
                        indices,
                        [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
                        [0.0, 0.0, 1.0],
                        [
                            [x0 * su, -y0 * sv],
                            [x1 * su, -y0 * sv],
                            [x1 * su, -y1 * sv],
                            [x0 * su, -y1 * sv],
                        ],
                        block.face_tex(0),
                    );
                }

                // -Z
                if !is_face_occluded(block, FaceDir::NegZ, check_occ) {
                    push_quad(
                        vertices,
                        indices,
                        [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
                        [0.0, 0.0, -1.0],
                        [
                            [-x1 * su, -y0 * sv],
                            [-x0 * su, -y0 * sv],
                            [-x0 * su, -y1 * sv],
                            [-x1 * su, -y1 * sv],
                        ],
                        block.face_tex(1),
                    );
                }

                // +X
                if !is_face_occluded(block, FaceDir::PosX, check_occ) {
                    push_quad(
                        vertices,
                        indices,
                        [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
                        [1.0, 0.0, 0.0],
                        [
                            [-z1 * su, -y0 * sv],
                            [-z0 * su, -y0 * sv],
                            [-z0 * su, -y1 * sv],
                            [-z1 * su, -y1 * sv],
                        ],
                        block.face_tex(2),
                    );
                }

                // -X
                if !is_face_occluded(block, FaceDir::NegX, check_occ) {
                    push_quad(
                        vertices,
                        indices,
                        [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
                        [-1.0, 0.0, 0.0],
                        [
                            [z0 * su, -y0 * sv],
                            [z1 * su, -y0 * sv],
                            [z1 * su, -y1 * sv],
                            [z0 * su, -y1 * sv],
                        ],
                        block.face_tex(3),
                    );
                }

                // +Y
                if !is_face_occluded(block, FaceDir::PosY, check_occ) {
                    push_quad(
                        vertices,
                        indices,
                        [[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]],
                        [0.0, 1.0, 0.0],
                        [
                            [x0 * su, z1 * sv],
                            [x1 * su, z1 * sv],
                            [x1 * su, z0 * sv],
                            [x0 * su, z0 * sv],
                        ],
                        block.face_tex(4),
                    );
                }

                // -Y
                if !is_face_occluded(block, FaceDir::NegY, check_occ) {
                    push_quad(
                        vertices,
                        indices,
                        [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
                        [0.0, -1.0, 0.0],
                        [
                            [x0 * su, -z0 * sv],
                            [x1 * su, -z0 * sv],
                            [x1 * su, -z1 * sv],
                            [x0 * su, -z1 * sv],
                        ],
                        block.face_tex(5),
                    );
                }
            }
        }
    }

    if rotated_here && vertices.len() > v_start {
        rotate_vertices(&mut vertices[v_start..], block.center(), block.rotation_quat());
    }
}

/// Converts all blocks (including compound `parts` and 3-axis rotations) into an indexed triangle mesh with world-space UVs.
pub fn build_level_mesh(level: &Level) -> (Vec<Vertex>, Vec<u32>) {
    let mut occlusion_leaves: Vec<&Block> = Vec::with_capacity(level.blocks.len());
    for block in &level.blocks {
        if !block.is_rotated() {
            block.collect_leaves(&mut occlusion_leaves);
        }
    }
    occlusion_leaves.retain(|b| !b.is_rotated());

    let mut vertices = Vec::with_capacity(level.blocks.len() * 24);
    let mut indices = Vec::with_capacity(level.blocks.len() * 36);
    let s = 1.0 / UV_TILE_SIZE;

    for block in &level.blocks {
        push_block_mesh_rec(block, &occlusion_leaves, false, s, &mut vertices, &mut indices);
    }

    (vertices, indices)
}

fn push_ramp_mesh(
    block: &Block,
    all_blocks: &[&Block],
    su: f32,
    sv: f32,
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
) {
    let [x0, y0, z0] = block.min;
    let [x1, y1, z1] = block.max;
    let slope_n = block
        .slope_plane()
        .map(|(n, _)| n.to_array())
        .unwrap_or([0.0, 1.0, 0.0]);

    // Bottom (-Y) is always a full rectangle.
    if !is_face_occluded(block, FaceDir::NegY, all_blocks) {
        push_quad(
            vertices,
            indices,
            [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
            [0.0, -1.0, 0.0],
            [
                [x0 * su, -z0 * sv],
                [x1 * su, -z0 * sv],
                [x1 * su, -z1 * sv],
                [x0 * su, -z1 * sv],
            ],
            block.tex_bottom,
        );
    }

    match block.shape {
        BlockShape::Box
        | BlockShape::Triangle
        | BlockShape::Pentagon
        | BlockShape::Hexagon
        | BlockShape::Octagon
        | BlockShape::Cylinder
        | BlockShape::Ring => {}
        BlockShape::RampPosX => {
            // Back (+X)
            if !is_face_occluded(block, FaceDir::PosX, all_blocks) {
                push_quad(
                    vertices,
                    indices,
                    [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
                    [1.0, 0.0, 0.0],
                    [[-z1 * su, -y0 * sv], [-z0 * su, -y0 * sv], [-z0 * su, -y1 * sv], [-z1 * su, -y1 * sv]],
                    block.tex_sides,
                );
            }
            // Slope
            push_quad(
                vertices,
                indices,
                [[x0, y0, z1], [x1, y1, z1], [x1, y1, z0], [x0, y0, z0]],
                slope_n,
                [[x0 * su, z1 * sv], [x1 * su, z1 * sv], [x1 * su, z0 * sv], [x0 * su, z0 * sv]],
                block.tex_top,
            );
            // Side triangles (+Z, -Z)
            push_tri(
                vertices,
                indices,
                [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1]],
                [0.0, 0.0, 1.0],
                [[x0 * su, -y0 * sv], [x1 * su, -y0 * sv], [x1 * su, -y1 * sv]],
                block.tex_sides,
            );
            push_tri(
                vertices,
                indices,
                [[x1, y0, z0], [x0, y0, z0], [x1, y1, z0]],
                [0.0, 0.0, -1.0],
                [[-x1 * su, -y0 * sv], [-x0 * su, -y0 * sv], [-x1 * su, -y1 * sv]],
                block.tex_sides,
            );
        }
        BlockShape::RampNegX => {
            // Back (-X)
            if !is_face_occluded(block, FaceDir::NegX, all_blocks) {
                push_quad(
                    vertices,
                    indices,
                    [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
                    [-1.0, 0.0, 0.0],
                    [[z0 * su, -y0 * sv], [z1 * su, -y0 * sv], [z1 * su, -y1 * sv], [z0 * su, -y1 * sv]],
                    block.tex_sides,
                );
            }
            // Slope
            push_quad(
                vertices,
                indices,
                [[x0, y1, z1], [x1, y0, z1], [x1, y0, z0], [x0, y1, z0]],
                slope_n,
                [[x0 * su, z1 * sv], [x1 * su, z1 * sv], [x1 * su, z0 * sv], [x0 * su, z0 * sv]],
                block.tex_top,
            );
            // Side triangles (+Z, -Z)
            push_tri(
                vertices,
                indices,
                [[x0, y0, z1], [x1, y0, z1], [x0, y1, z1]],
                [0.0, 0.0, 1.0],
                [[x0 * su, -y0 * sv], [x1 * su, -y0 * sv], [x0 * su, -y1 * sv]],
                block.tex_sides,
            );
            push_tri(
                vertices,
                indices,
                [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0]],
                [0.0, 0.0, -1.0],
                [[-x1 * su, -y0 * sv], [-x0 * su, -y0 * sv], [-x0 * su, -y1 * sv]],
                block.tex_sides,
            );
        }
        BlockShape::RampPosZ => {
            // Back (+Z)
            if !is_face_occluded(block, FaceDir::PosZ, all_blocks) {
                push_quad(
                    vertices,
                    indices,
                    [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
                    [0.0, 0.0, 1.0],
                    [[x0 * su, -y0 * sv], [x1 * su, -y0 * sv], [x1 * su, -y1 * sv], [x0 * su, -y1 * sv]],
                    block.tex_sides,
                );
            }
            // Slope
            push_quad(
                vertices,
                indices,
                [[x0, y0, z0], [x0, y1, z1], [x1, y1, z1], [x1, y0, z0]],
                slope_n,
                [[x0 * su, z0 * sv], [x0 * su, z1 * sv], [x1 * su, z1 * sv], [x1 * su, z0 * sv]],
                block.tex_top,
            );
            // Side triangles (+X, -X)
            push_tri(
                vertices,
                indices,
                [[x1, y0, z1], [x1, y0, z0], [x1, y1, z1]],
                [1.0, 0.0, 0.0],
                [[-z1 * su, -y0 * sv], [-z0 * su, -y0 * sv], [-z1 * su, -y1 * sv]],
                block.tex_sides,
            );
            push_tri(
                vertices,
                indices,
                [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1]],
                [-1.0, 0.0, 0.0],
                [[z0 * su, -y0 * sv], [z1 * su, -y0 * sv], [z1 * su, -y1 * sv]],
                block.tex_sides,
            );
        }
        BlockShape::RampNegZ => {
            // Back (-Z)
            if !is_face_occluded(block, FaceDir::NegZ, all_blocks) {
                push_quad(
                    vertices,
                    indices,
                    [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
                    [0.0, 0.0, -1.0],
                    [[-x1 * su, -y0 * sv], [-x0 * su, -y0 * sv], [-x0 * su, -y1 * sv], [-x1 * su, -y1 * sv]],
                    block.tex_sides,
                );
            }
            // Slope
            push_quad(
                vertices,
                indices,
                [[x0, y1, z0], [x0, y0, z1], [x1, y0, z1], [x1, y1, z0]],
                slope_n,
                [[x0 * su, z0 * sv], [x0 * su, z1 * sv], [x1 * su, z1 * sv], [x1 * su, z0 * sv]],
                block.tex_top,
            );
            // Side triangles (+X, -X)
            push_tri(
                vertices,
                indices,
                [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0]],
                [1.0, 0.0, 0.0],
                [[-z1 * su, -y0 * sv], [-z0 * su, -y0 * sv], [-z0 * su, -y1 * sv]],
                block.tex_sides,
            );
            push_tri(
                vertices,
                indices,
                [[x0, y0, z0], [x0, y0, z1], [x0, y1, z0]],
                [-1.0, 0.0, 0.0],
                [[z0 * su, -y0 * sv], [z1 * su, -y0 * sv], [z0 * su, -y1 * sv]],
                block.tex_sides,
            );
        }
    }
}

fn push_polygon_mesh(
    block: &Block,
    pts: &[[f32; 2]],
    su: f32,
    sv: f32,
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
) {
    if pts.len() < 3 {
        return;
    }
    let y0 = block.min[1];
    let y1 = block.max[1];
    let mut cx = 0.0_f32;
    let mut cz = 0.0_f32;
    for p in pts {
        cx += p[0];
        cz += p[1];
    }
    cx /= pts.len() as f32;
    cz /= pts.len() as f32;

    let mut u_acc = 0.0_f32;
    for i in 0..pts.len() {
        let p0 = pts[i];
        let p1 = pts[(i + 1) % pts.len()];
        let ex = p1[0] - p0[0];
        let ez = p1[1] - p0[1];
        let edge_len = (ex * ex + ez * ez).sqrt();
        let n = Vec3::new(-ez, 0.0, ex).normalize_or(Vec3::X).to_array();

        // Top (+Y)
        push_tri(
            vertices,
            indices,
            [[cx, y1, cz], [p0[0], y1, p0[1]], [p1[0], y1, p1[1]]],
            [0.0, 1.0, 0.0],
            [[cx * su, cz * sv], [p0[0] * su, p0[1] * sv], [p1[0] * su, p1[1] * sv]],
            block.tex_top,
        );
        // Bottom (-Y)
        push_tri(
            vertices,
            indices,
            [[cx, y0, cz], [p1[0], y0, p1[1]], [p0[0], y0, p0[1]]],
            [0.0, -1.0, 0.0],
            [[cx * su, -cz * sv], [p1[0] * su, -p1[1] * sv], [p0[0] * su, -p0[1] * sv]],
            block.tex_bottom,
        );
        // Side wall
        let u0 = u_acc * su;
        let u1 = (u_acc + edge_len) * su;
        push_quad(
            vertices,
            indices,
            [
                [p0[0], y0, p0[1]],
                [p1[0], y0, p1[1]],
                [p1[0], y1, p1[1]],
                [p0[0], y1, p0[1]],
            ],
            n,
            [[u0, -y0 * sv], [u1, -y0 * sv], [u1, -y1 * sv], [u0, -y1 * sv]],
            block.tex_sides,
        );
        u_acc += edge_len;
    }
}

fn push_ring_mesh(
    block: &Block,
    sectors: &[[[f32; 2]; 4]],
    su: f32,
    sv: f32,
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
) {
    let y0 = block.min[1];
    let y1 = block.max[1];
    let mut u_out = 0.0_f32;
    let mut u_in = 0.0_f32;

    for sec in sectors {
        let [o0, o1, i1, i0] = *sec;
        // Top (+Y)
        push_quad(
            vertices,
            indices,
            [
                [o0[0], y1, o0[1]],
                [o1[0], y1, o1[1]],
                [i1[0], y1, i1[1]],
                [i0[0], y1, i0[1]],
            ],
            [0.0, 1.0, 0.0],
            [
                [o0[0] * su, o0[1] * sv],
                [o1[0] * su, o1[1] * sv],
                [i1[0] * su, i1[1] * sv],
                [i0[0] * su, i0[1] * sv],
            ],
            block.tex_top,
        );
        // Bottom (-Y)
        push_quad(
            vertices,
            indices,
            [
                [i0[0], y0, i0[1]],
                [i1[0], y0, i1[1]],
                [o1[0], y0, o1[1]],
                [o0[0], y0, o0[1]],
            ],
            [0.0, -1.0, 0.0],
            [
                [i0[0] * su, -i0[1] * sv],
                [i1[0] * su, -i1[1] * sv],
                [o1[0] * su, -o1[1] * sv],
                [o0[0] * su, -o0[1] * sv],
            ],
            block.tex_bottom,
        );
        // Outer curved wall
        let len_out = ((o1[0] - o0[0]).hypot(o1[1] - o0[1])).max(1e-4);
        let n_out = Vec3::new(-(o1[1] - o0[1]), 0.0, o1[0] - o0[0])
            .normalize_or(Vec3::X)
            .to_array();
        push_quad(
            vertices,
            indices,
            [
                [o0[0], y0, o0[1]],
                [o1[0], y0, o1[1]],
                [o1[0], y1, o1[1]],
                [o0[0], y1, o0[1]],
            ],
            n_out,
            [
                [u_out * su, -y0 * sv],
                [(u_out + len_out) * su, -y0 * sv],
                [(u_out + len_out) * su, -y1 * sv],
                [u_out * su, -y1 * sv],
            ],
            block.tex_sides,
        );
        u_out += len_out;

        // Inner hole wall
        let len_in = ((i0[0] - i1[0]).hypot(i0[1] - i1[1])).max(1e-4);
        let n_in = Vec3::new(-(i0[1] - i1[1]), 0.0, i0[0] - i1[0])
            .normalize_or(Vec3::X)
            .to_array();
        push_quad(
            vertices,
            indices,
            [
                [i1[0], y0, i1[1]],
                [i0[0], y0, i0[1]],
                [i0[0], y1, i0[1]],
                [i1[0], y1, i1[1]],
            ],
            n_in,
            [
                [u_in * su, -y0 * sv],
                [(u_in + len_in) * su, -y0 * sv],
                [(u_in + len_in) * su, -y1 * sv],
                [u_in * su, -y1 * sv],
            ],
            block.tex_sides,
        );
        u_in += len_in;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level_json_round_trip() {
        let level = Level::default_arena();
        let json = serde_json::to_string(&level).unwrap();
        let decoded: Level = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.name, level.name);
        assert_eq!(decoded.blocks.len(), level.blocks.len());
        assert_eq!(decoded.lights.len(), level.lights.len());
    }

    #[test]
    fn adjacent_equal_blocks_cull_shared_faces() {
        let mut lvl = Level::empty("test");
        lvl.add_block([0.0, 0.0, 0.0], [1.0, 1.0, 1.0], 0, 0, 0);
        lvl.add_block([1.0, 0.0, 0.0], [2.0, 1.0, 1.0], 0, 0, 0);
        let (verts, idx) = build_level_mesh(&lvl);
        // Two cubes share 2 coplanar faces (+X of cube 1 and -X of cube 2), so 10 faces remain.
        assert_eq!(verts.len(), 10 * 4);
        assert_eq!(idx.len(), 10 * 6);
    }

    #[test]
    fn per_face_block_textures_emit_distinct_indices() {
        let mut lvl = Level::empty("face_tex");
        let id = lvl.add_block([0.0, 0.0, 0.0], [2.0, 2.0, 2.0], 0, 1, 2);
        lvl.get_block_mut(id).unwrap().set_face_tex(0, 41); // +Z = PlasmaCore
        lvl.get_block_mut(id).unwrap().set_face_tex(4, 44); // +Y = GoldRune
        let (verts, _) = build_level_mesh(&lvl);
        assert!(verts.iter().any(|v| v.tex_index == 41));
        assert!(verts.iter().any(|v| v.tex_index == 44));
        assert!(verts.iter().any(|v| v.tex_index == 2));
    }

    #[test]
    fn compound_block_parts_translate_and_round_trip() {
        let mut lvl = Level::empty("compound");
        let mut grp = Block::new(0, [0.0, 0.0, 0.0], [3.0, 2.0, 3.0], 1, 2, 3);
        grp.name = "L-Wall".to_string();
        grp.parts = vec![
            Block::new(0, [0.0, 0.0, 0.0], [3.0, 2.0, 1.0], 1, 2, 3),
            Block::new(0, [0.0, 0.0, 1.0], [1.0, 2.0, 3.0], 4, 2, 3),
        ];
        grp.recompute_bounds_from_parts();
        let gid = lvl.insert_block(grp);

        lvl.get_block_mut(gid).unwrap().translate([2.0, 0.0, -1.0]);
        assert_eq!(lvl.get_block(gid).unwrap().min, [2.0, 0.0, -1.0]);
        assert_eq!(lvl.get_block(gid).unwrap().parts[0].min, [2.0, 0.0, -1.0]);

        let json = serde_json::to_string(&lvl).unwrap();
        let decoded: Level = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.blocks[0].parts.len(), 2);

        let (verts, idx) = build_level_mesh(&decoded);
        assert!(!verts.is_empty() && !idx.is_empty());
        assert!(verts.iter().any(|v| v.tex_index == 4));
    }

    #[test]
    fn rotated_block_round_trip_and_mesh_transforms_vertices() {
        let mut lvl = Level::empty("rot_mesh");
        let id = lvl.add_block([-2.0, 0.0, -0.5], [2.0, 2.0, 0.5], 0, 1, 2);
        lvl.get_block_mut(id).unwrap().rotation_deg = [0.0, 90.0, 0.0];

        let (lo, hi) = lvl.get_block(id).unwrap().rotated_aabb();
        assert!((lo.x - -0.5).abs() < 0.02 && (hi.x - 0.5).abs() < 0.02);
        assert!((lo.z - -2.0).abs() < 0.02 && (hi.z - 2.0).abs() < 0.02);

        let json = serde_json::to_string(&lvl).unwrap();
        let decoded: Level = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.blocks[0].rotation_deg, [0.0, 90.0, 0.0]);

        let (verts, _) = build_level_mesh(&decoded);
        assert!(verts.iter().any(|v| v.position[2].abs() > 1.9));
    }

    #[test]
    fn block_tex_scale_controls_uv_tiling_and_persists() {
        let mut lvl = Level::empty("uv_scale_test");
        let id = lvl.add_block([0.0, 0.0, 0.0], [4.0, 2.0, 2.0], 0, 1, 2);
        let (verts_default, _) = build_level_mesh(&lvl);
        let max_u_def = verts_default
            .iter()
            .filter(|v| v.normal[2] > 0.9)
            .map(|v| v.uv[0])
            .fold(0.0_f32, f32::max);

        lvl.get_block_mut(id).unwrap().set_tex_scale([3.0, 0.5]);
        let json = serde_json::to_string(&lvl).unwrap();
        let decoded: Level = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.blocks[0].tex_scale, [3.0, 0.5]);

        let (verts_scaled, _) = build_level_mesh(&decoded);
        let max_u_scaled = verts_scaled
            .iter()
            .filter(|v| v.normal[2] > 0.9)
            .map(|v| v.uv[0])
            .fold(0.0_f32, f32::max);
        let min_v_scaled = verts_scaled
            .iter()
            .filter(|v| v.normal[2] > 0.9)
            .map(|v| v.uv[1])
            .fold(0.0_f32, f32::min);
        assert!((max_u_scaled - max_u_def * 3.0).abs() < 1e-4);
        assert!((min_v_scaled + 0.5).abs() < 1e-4);
    }
}
