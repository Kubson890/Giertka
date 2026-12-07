pub mod topdown;

use std::path::PathBuf;

use glam::Vec3;

use crate::level::textures::{load_all_textures, TextureCategory, TextureKind, TEX_SIZE};
use crate::level::{
    Block, BlockShape, DestructibleKind, DestructibleSpawn, EnemyKind, EnemySpawn, JumpPad,
    KeyColor, Level, LevelExit, Mover, MoverKind, PickupKind, PickupSpawn, PointLight, Teleporter,
    TriggerButton, TriggerKind,
};
use crate::physics::{ray_aabb, raycast_blocks, RayHit};
use crate::renderer::{
    push_cross_marker, push_face_highlight, push_wire_box, Camera, LineVertex, RetroResolution,
};
use topdown::{draw_ortho_canvas, draw_topdown_canvas, OrthoPlane, TopDownState};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorViewMode {
    View3D,
    TopDown2D,
    Side2D,
    Split,
    HammerQuad,
}

impl EditorViewMode {
    pub fn label(self) -> &'static str {
        match self {
            EditorViewMode::View3D => "3D",
            EditorViewMode::TopDown2D => "2D Z góry",
            EditorViewMode::Side2D => "2D Z boku",
            EditorViewMode::Split => "3D + 2D",
            EditorViewMode::HammerQuad => "Hammer 4x",
        }
    }

    pub fn has_3d(self) -> bool {
        !matches!(self, EditorViewMode::TopDown2D | EditorViewMode::Side2D)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceSide {
    pub axis: usize,
    pub is_max: bool,
}

impl FaceSide {
    pub fn from_normal(n: Vec3) -> Self {
        let ax = n.x.abs();
        let ay = n.y.abs();
        let az = n.z.abs();
        if ax >= ay && ax >= az {
            Self {
                axis: 0,
                is_max: n.x >= 0.0,
            }
        } else if ay >= ax && ay >= az {
            Self {
                axis: 1,
                is_max: n.y >= 0.0,
            }
        } else {
            Self {
                axis: 2,
                is_max: n.z >= 0.0,
            }
        }
    }

    pub fn normal(self) -> Vec3 {
        let mut v = Vec3::ZERO;
        v[self.axis] = if self.is_max { 1.0 } else { -1.0 };
        v
    }

    pub fn label(self) -> &'static str {
        match (self.axis, self.is_max) {
            (0, false) => "-X",
            (0, true) => "+X",
            (1, false) => "-Y",
            (1, true) => "+Y",
            (2, false) => "-Z",
            _ => "+Z",
        }
    }
}

#[derive(Debug, Clone)]
pub struct FaceDragState {
    pub block_id: u64,
    pub side: FaceSide,
    pub anchor_point: Vec3,
    pub orig_min: [f32; 3],
    pub orig_max: [f32; 3],
    pub snapshot: Level,
    pub undo_pushed: bool,
    pub modal: bool,
}

#[derive(Debug, Clone)]
pub struct EntityDragState {
    pub entity: SelectedEntity,
    pub anchor_xz: Vec3,
    pub orig_a: [f32; 3],
    pub orig_b: [f32; 3],
    pub axis_lock: Option<usize>, // None = XZ plane, Some(1) = vertical Y
    pub snapshot: Level,
    pub undo_pushed: bool,
    pub modal: bool,
}

#[derive(Debug, Clone)]
pub struct WallDragState {
    pub anchor_xz: [f32; 2],
    pub press_plane_xz: [f32; 2],
    pub cur_xz: [f32; 2],
    pub y0: f32,
    pub height: f32,
    pub initial_bounds: ([f32; 3], [f32; 3]),
    pub dragging: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditorTool {
    PlaceBlock,
    SelectEdit,
    PlaceLight,
    SetSpawn,
    PlaceMover,
    PlaceTrigger,
    PlaceEnemy,
    PlacePickup,
    PlaceExit,
    PlaceJumpPad,
    PlaceTeleporter,
    PlaceDestructible,
}

impl EditorTool {
    pub fn label(self) -> &'static str {
        match self {
            EditorTool::PlaceBlock => "[1] Stawiaj blok",
            EditorTool::SelectEdit => "[2] Zaznacz / Edytuj",
            EditorTool::PlaceLight => "[3] Światło",
            EditorTool::SetSpawn => "[4] Spawn gracza",
            EditorTool::PlaceMover => "[5] Drzwi / Winda / Pułapka",
            EditorTool::PlaceTrigger => "[6] Przycisk / Trigger",
            EditorTool::PlaceEnemy => "[7] Przeciwnik",
            EditorTool::PlacePickup => "[8] Przedmiot / Klucz / Buff",
            EditorTool::PlaceExit => "[9] Portal (Zmiana poziomu)",
            EditorTool::PlaceJumpPad => "[0] Jump Pad (Skocznia)",
            EditorTool::PlaceTeleporter => "[-] Teleporter (Na mapie)",
            EditorTool::PlaceDestructible => "[B] Skrzynka / Beczka",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectedEntity {
    PlayerSpawn(usize),
    Light(usize),
    Enemy(usize),
    Pickup(usize),
    Destructible(usize),
    Trigger(usize),
    Mover(usize),
    Exit(usize),
    JumpPad(usize),
    Teleporter(usize),
}

pub enum EditorCommand {
    None,
    StartPlay { from_camera: bool },
    SaveLevel,
    LoadLevel(PathBuf),
    NewEmptyLevel,
    ResetArena,
    BackToMenu,
}

pub struct EditorState {
    pub view_mode: EditorViewMode,
    pub tool: EditorTool,
    pub grid_step: f32,
    pub grid_y: f32,
    pub brush_size: [f32; 3],
    pub brush_shape: BlockShape,
    pub active_tex: u32,
    pub selected_block: Option<u64>,
    pub selected_blocks: Vec<u64>,
    pub selected_entity: Option<SelectedEntity>,
    pub face_drag: Option<FaceDragState>,
    pub entity_drag: Option<EntityDragState>,
    pub wall_drag: Option<WallDragState>,
    pub topdown: TopDownState,

    pub new_light_color: [f32; 3],
    pub new_light_intensity: f32,
    pub new_light_radius: f32,

    pub new_mover_kind: MoverKind,
    pub new_mover_tag: String,
    pub new_mover_offset: [f32; 3],
    pub new_mover_auto: bool,
    pub new_mover_key: Option<KeyColor>,

    pub new_trigger_kind: TriggerKind,
    pub new_trigger_tag: String,

    pub new_enemy_kind: EnemyKind,
    pub new_pickup_kind: PickupKind,
    pub new_destructible_kind: DestructibleKind,
    pub new_exit_next_map: String,
    pub new_jump_pad_vel: [f32; 3],
    pub new_jump_pad_radius: f32,
    pub new_teleporter_target: [f32; 3],
    pub new_teleporter_yaw: f32,
    pub new_spawn_add_extra: bool,
    pub new_spawn_team: u8,

    pub gen_stairs_steps: usize,
    pub gen_stairs_width: f32,
    pub gen_stairs_height: f32,
    pub gen_stairs_depth: f32,
    pub gen_stairs_dir: usize,
    pub gen_circle_segments: usize,
    pub gen_circle_radius: f32,
    pub gen_circle_height: f32,
    pub gen_circle_arc_deg: f32,
    pub gen_circle_floor: bool,

    pub last_ray: Option<(Vec3, Vec3)>,
    pub hover_hit: Option<RayHit>,
    pub hover_plane_point: Option<Vec3>,
    pub level_path: PathBuf,
    pub level_name_input: String,
    pub available_maps: Vec<PathBuf>,
    pub status_msg: String,

    pub mesh_dirty: bool,
    pub show_explorer: bool,
    pub explorer_filter: String,
    pub pending_focus: bool,
    pub rotation_preview_active: bool,
    pending_inspector_undo: Option<Level>,
    undo_stack: Vec<Level>,
    redo_stack: Vec<Level>,
    tex_entries: Vec<(egui::TextureHandle, String, TextureCategory)>,
    tex_groups: Vec<String>,
    tex_group_names: Vec<String>,
    tex_filter: String,
    tex_selected_group: String,
}

impl Default for EditorState {
    fn default() -> Self {
        let mut s = Self {
            view_mode: EditorViewMode::View3D,
            tool: EditorTool::PlaceBlock,
            grid_step: 1.0,
            grid_y: 0.0,
            brush_size: [1.0, 1.0, 1.0],
            brush_shape: BlockShape::Box,
            active_tex: TextureKind::StoneBrick as u32,
            selected_block: None,
            selected_blocks: Vec::new(),
            selected_entity: None,
            face_drag: None,
            entity_drag: None,
            wall_drag: None,
            topdown: TopDownState::default(),
            new_light_color: [1.0, 0.78, 0.5],
            new_light_intensity: 1.8,
            new_light_radius: 14.0,
            new_mover_kind: MoverKind::Door,
            new_mover_tag: "gate_1".to_string(),
            new_mover_offset: [0.0, 2.6, 0.0],
            new_mover_auto: true,
            new_mover_key: None,
            new_trigger_kind: TriggerKind::UseButton,
            new_trigger_tag: "gate_1".to_string(),
            new_enemy_kind: EnemyKind::Grunt,
            new_pickup_kind: PickupKind::Health,
            new_destructible_kind: DestructibleKind::Crate,
            new_exit_next_map: "citadel.json".to_string(),
            new_jump_pad_vel: [0.0, 14.0, -5.0],
            new_jump_pad_radius: 1.15,
            new_teleporter_target: [0.0, 0.2, 0.0],
            new_teleporter_yaw: 0.0,
            new_spawn_add_extra: true,
            new_spawn_team: 0,
            gen_stairs_steps: 6,
            gen_stairs_width: 3.0,
            gen_stairs_height: 3.0,
            gen_stairs_depth: 0.75,
            gen_stairs_dir: 0,
            gen_circle_segments: 12,
            gen_circle_radius: 6.0,
            gen_circle_height: 4.0,
            gen_circle_arc_deg: 360.0,
            gen_circle_floor: true,
            last_ray: None,
            hover_hit: None,
            hover_plane_point: None,
            level_path: PathBuf::from("assets/levels/arena.json"),
            level_name_input: "arena".to_string(),
            available_maps: Vec::new(),
            status_msg: "Gotowy. PPM+WASD: lot | LPM: akcja | G: Rozciągnij | T: Maluj ściankę | F: Fokus | End: Oprzyj | F5: Graj".to_string(),
            mesh_dirty: true,
            show_explorer: true,
            explorer_filter: String::new(),
            pending_focus: false,
            rotation_preview_active: false,
            pending_inspector_undo: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            tex_entries: Vec::new(),
            tex_groups: Vec::new(),
            tex_group_names: Vec::new(),
            tex_filter: String::new(),
            tex_selected_group: String::new(),
        };
        s.refresh_map_list();
        s
    }
}

impl EditorState {
    pub fn refresh_map_list(&mut self) {
        self.available_maps = Level::list_level_files(std::path::Path::new("assets/levels"));
    }

    pub fn push_undo(&mut self, level: &Level) {
        self.undo_stack.push(level.clone());
        if self.undo_stack.len() > 50 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self, level: &mut Level) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(level.clone());
            *level = prev;
            self.clear_block_selection();
            self.selected_entity = None;
            self.mesh_dirty = true;
            self.status_msg = "Cofnięto zmianę".to_string();
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self, level: &mut Level) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(level.clone());
            *level = next;
            self.clear_block_selection();
            self.selected_entity = None;
            self.mesh_dirty = true;
            self.status_msg = "Ponowiono zmianę".to_string();
            true
        } else {
            false
        }
    }

    pub fn clear_block_selection(&mut self) {
        self.selected_block = None;
        self.selected_blocks.clear();
    }

    pub fn select_single_block(&mut self, id: u64) {
        self.selected_block = Some(id);
        self.selected_blocks = vec![id];
        self.selected_entity = None;
    }

    pub fn toggle_block_selection(&mut self, id: u64) {
        if let Some(prev) = self.selected_block {
            if !self.selected_blocks.contains(&prev) {
                self.selected_blocks.push(prev);
            }
        }
        self.selected_entity = None;
        if let Some(pos) = self.selected_blocks.iter().position(|&x| x == id) {
            self.selected_blocks.remove(pos);
            if self.selected_block == Some(id) {
                self.selected_block = self.selected_blocks.last().copied();
            }
        } else {
            self.selected_blocks.push(id);
            self.selected_block = Some(id);
        }
    }

    pub fn is_block_selected(&self, id: u64) -> bool {
        self.selected_block == Some(id) || self.selected_blocks.contains(&id)
    }

    pub fn selected_block_ids(&self) -> Vec<u64> {
        let mut out = Vec::new();
        if let Some(primary) = self.selected_block {
            out.push(primary);
        }
        for &id in &self.selected_blocks {
            if !out.contains(&id) {
                out.push(id);
            }
        }
        out
    }

    /// Selects touching/adjacent wall or geometry blocks of matching elevation/vertical overlap.
    pub fn select_touching_blocks(&mut self, level: &Level) -> usize {
        let seeds = self.selected_block_ids();
        if seeds.is_empty() {
            self.status_msg = "Zaznacz najpierw co najmniej 1 bryłę".to_string();
            return 0;
        }
        let mut selected = seeds.clone();
        let mut queue = seeds;
        let eps = 0.06_f32;
        while let Some(cur_id) = queue.pop() {
            let Some(cur) = level.get_block(cur_id) else {
                continue;
            };
            for other in &level.blocks {
                if selected.contains(&other.id) {
                    continue;
                }
                let touches_x = other.min[0] <= cur.max[0] + eps && other.max[0] >= cur.min[0] - eps;
                let touches_y = other.min[1] <= cur.max[1] + eps && other.max[1] >= cur.min[1] - eps;
                let touches_z = other.min[2] <= cur.max[2] + eps && other.max[2] >= cur.min[2] - eps;
                if !(touches_x && touches_y && touches_z) {
                    continue;
                }
                // Match blocks on the same structural band so walls don't flood into the floor beneath.
                let same_band = (cur.min[1] - other.min[1]).abs() <= 0.25
                    && (cur.max[1] - other.max[1]).abs() <= 0.25;
                let side_overlap_y = (cur.max[1].min(other.max[1]) - cur.min[1].max(other.min[1])) > 0.2;
                if same_band || side_overlap_y {
                    selected.push(other.id);
                    queue.push(other.id);
                }
            }
        }
        self.selected_blocks = selected;
        self.selected_block = self.selected_blocks.first().copied();
        self.selected_entity = None;
        let count = self.selected_blocks.len();
        self.status_msg = format!("Zaznaczono {count} stykających się brył (Ctrl+M: scal)");
        count
    }

    /// Merges currently selected blocks either into one clean bounding `Box` (`flatten_box=true`)
    /// or one compound `Block` preserving shapes and textures in `parts` (`flatten_box=false`).
    pub fn merge_selected_blocks(&mut self, level: &mut Level, flatten_box: bool) -> bool {
        let ids = self.selected_block_ids();
        let mut collected: Vec<Block> = Vec::new();
        for id in &ids {
            if let Some(b) = level.get_block(*id) {
                collected.push(b.clone());
            }
        }
        if collected.len() < 2 {
            self.status_msg =
                "Zaznacz min. 2 bryły (Shift+LPM lub 'Zaznacz stykające się'), aby je scalić"
                    .to_string();
            return false;
        }

        self.push_undo(level);
        let primary = &collected[0];
        let mut umin = [f32::MAX; 3];
        let mut umax = [f32::MIN; 3];
        for b in &collected {
            let (lo, hi) = b.rotated_aabb();
            for a in 0..3 {
                umin[a] = umin[a].min(lo[a]);
                umax[a] = umax[a].max(hi[a]);
            }
        }

        let merged = if flatten_box {
            let mut b = Block::with_shape(
                0,
                umin,
                umax,
                primary.tex_sides,
                primary.tex_top,
                primary.tex_bottom,
                BlockShape::Box,
            );
            b.tex_per_face = primary.tex_per_face;
            b.name = if !primary.name.is_empty() {
                primary.name.clone()
            } else {
                format!("Ściana (scalono {})", collected.len())
            };
            b
        } else {
            let mut flat_parts: Vec<Block> = Vec::new();
            for item in &collected {
                if item.parts.is_empty() {
                    let mut leaf = item.clone();
                    leaf.id = 0;
                    flat_parts.push(leaf);
                } else {
                    for sub in &item.parts {
                        let mut leaf = sub.clone();
                        leaf.id = 0;
                        flat_parts.push(leaf);
                    }
                }
            }
            let part_count = flat_parts.len();
            let mut b = Block::with_shape(
                0,
                umin,
                umax,
                primary.tex_sides,
                primary.tex_top,
                primary.tex_bottom,
                BlockShape::Box,
            );
            b.parts = flat_parts;
            b.recompute_bounds_from_parts();
            b.name = if !primary.name.is_empty() {
                primary.name.clone()
            } else {
                format!("Grupa ({part_count} części)")
            };
            b
        };

        let merged_count = collected.len();
        for id in &ids {
            level.remove_block(*id);
        }
        let new_id = level.insert_block(merged);
        self.select_single_block(new_id);
        self.mesh_dirty = true;
        self.status_msg = if flatten_box {
            format!("Scalono {merged_count} brył w 1 blok #{new_id}!")
        } else {
            format!("Scalono {merged_count} brył w obiekt grupowy #{new_id}!")
        };
        true
    }

    pub fn update_hover(&mut self, camera: &Camera, ndc_x: f32, ndc_y: f32, aspect: f32, level: &Level) {
        let (origin, dir) = camera.screen_ray(ndc_x, ndc_y, aspect);
        self.last_ray = Some((origin, dir));
        self.hover_hit = raycast_blocks(origin, dir, 120.0, &level.blocks);

        // Intersect with horizontal grid plane y = grid_y as fallback.
        if dir.y.abs() > 1e-4 {
            let t = (self.grid_y - origin.y) / dir.y;
            if t > 0.0 && t < 120.0 {
                self.hover_plane_point = Some(origin + dir * t);
            } else {
                self.hover_plane_point = None;
            }
        } else {
            self.hover_plane_point = None;
        }
    }

    fn snap_floor(&self, v: f32) -> f32 {
        let s = self.grid_step.max(0.125);
        (v / s).floor() * s
    }

    fn snap_round(&self, v: f32) -> f32 {
        let s = self.grid_step.max(0.125);
        (v / s).round() * s
    }

    fn snap_if_close(&self, v: f32) -> f32 {
        let r = self.snap_round(v);
        if (v - r).abs() < 0.015 {
            r
        } else {
            v
        }
    }

    /// Computes `[min, max]` for the block that would be placed at the current hover point,
    /// ensuring outward placement never embeds into the hit face or adjacent solid blocks.
    pub fn preview_place_bounds(&self, level: &Level) -> Option<([f32; 3], [f32; 3])> {
        let [w, h, d] = self.brush_size;
        let (mut bmin, mut bmax, hit_normal, ref_pt) = if let Some(hit) = self.hover_hit {
            let n = hit.normal.normalize_or_zero();
            let p = hit.point + n * 0.02;
            let x0 = if n.x < -0.5 {
                self.snap_if_close(hit.point.x) - w
            } else if n.x > 0.5 {
                self.snap_if_close(hit.point.x)
            } else {
                self.snap_floor(p.x)
            };
            let y0 = if n.y < -0.5 {
                self.snap_if_close(hit.point.y) - h
            } else if n.y > 0.5 {
                self.snap_if_close(hit.point.y)
            } else {
                self.snap_floor(p.y)
            };
            let z0 = if n.z < -0.5 {
                self.snap_if_close(hit.point.z) - d
            } else if n.z > 0.5 {
                self.snap_if_close(hit.point.z)
            } else {
                self.snap_floor(p.z)
            };
            let mut lo = Vec3::new(x0, y0, z0);
            let mut hi = lo + Vec3::new(w, h, d);
            // For oblique faces (rotated walls or ramp slopes), shift the box onto the
            // outward half-space of (hit.point, n) so no corner penetrates behind the face.
            if n.length_squared() > 0.5 {
                let back_corner = Vec3::new(
                    if n.x >= 0.0 { lo.x } else { hi.x },
                    if n.y >= 0.0 { lo.y } else { hi.y },
                    if n.z >= 0.0 { lo.z } else { hi.z },
                );
                let pen = (hit.point - back_corner).dot(n);
                if pen > 1e-4 {
                    let push = n * pen;
                    lo += push;
                    hi += push;
                }
            }
            (lo, hi, Some(n), p)
        } else if let Some(plane_pt) = self.hover_plane_point {
            let x0 = self.snap_floor(plane_pt.x);
            let y0 = self.grid_y;
            let z0 = self.snap_floor(plane_pt.z);
            let lo = Vec3::new(x0, y0, z0);
            (lo, lo + Vec3::new(w, h, d), None, plane_pt + Vec3::Y * (0.5 * h))
        } else {
            return None;
        };

        // Depenetrate against adjacent solid blocks (both unrotated and rotated / compound).
        let is_liquid = |blk: &Block| -> bool {
            crate::physics::is_water_block(blk) || blk.tex_top == TextureKind::Lava as u32
        };
        struct SolidObb {
            center: Vec3,
            half: Vec3,
            axes: [Vec3; 3],
        }
        fn collect_solid_obbs(
            blk: &Block,
            parent_q: glam::Quat,
            parent_pivot: Vec3,
            is_liquid: &dyn Fn(&Block) -> bool,
            out: &mut Vec<SolidObb>,
        ) {
            if is_liquid(blk) {
                return;
            }
            let c = blk.center();
            let q = blk.rotation_quat();
            let xf_center = |p: Vec3| -> Vec3 {
                let rp = if blk.is_rotated() { c + q * (p - c) } else { p };
                parent_pivot + parent_q * (rp - parent_pivot)
            };
            let total_q = parent_q * q;
            if !blk.parts.is_empty() {
                for part in &blk.parts {
                    let mut child_obbs = Vec::new();
                    collect_solid_obbs(part, glam::Quat::IDENTITY, Vec3::ZERO, is_liquid, &mut child_obbs);
                    for ch in child_obbs {
                        out.push(SolidObb {
                            center: xf_center(ch.center),
                            half: ch.half,
                            axes: ch.axes.map(|a| (total_q * a).normalize_or_zero()),
                        });
                    }
                }
                return;
            }
            let half = (blk.max_vec() - blk.min_vec()) * 0.5;
            if half.x < 1e-4 || half.y < 1e-4 || half.z < 1e-4 {
                return;
            }
            out.push(SolidObb {
                center: parent_pivot + parent_q * (c - parent_pivot),
                half,
                axes: [
                    (total_q * Vec3::X).normalize_or_zero(),
                    (total_q * Vec3::Y).normalize_or_zero(),
                    (total_q * Vec3::Z).normalize_or_zero(),
                ],
            });
        }

        let mut solid_obbs = Vec::with_capacity(level.blocks.len());
        for blk in &level.blocks {
            collect_solid_obbs(blk, glam::Quat::IDENTITY, Vec3::ZERO, &is_liquid, &mut solid_obbs);
        }

        let obb_overlap_and_pushes = |lo: Vec3, hi: Vec3, obb: &SolidObb| -> Option<Vec<Vec3>> {
            let cb = (lo + hi) * 0.5;
            let hb = (hi - lo) * 0.5;
            let d = cb - obb.center;
            let e_axes = [Vec3::X, Vec3::Y, Vec3::Z];

            let mut test_axes = Vec::with_capacity(15);
            test_axes.extend_from_slice(&e_axes);
            test_axes.extend_from_slice(&obb.axes);
            for ea in &e_axes {
                for ua in &obb.axes {
                    let cr = ea.cross(*ua);
                    if cr.length_squared() > 1e-5 {
                        test_axes.push(cr.normalize());
                    }
                }
            }

            for axis in &test_axes {
                let rb = hb.x * axis.x.abs() + hb.y * axis.y.abs() + hb.z * axis.z.abs();
                let re = obb.half.x * axis.dot(obb.axes[0]).abs()
                    + obb.half.y * axis.dot(obb.axes[1]).abs()
                    + obb.half.z * axis.dot(obb.axes[2]).abs();
                let pen = (rb + re) - d.dot(*axis).abs();
                if pen <= 0.01 {
                    return None;
                }
            }

            let mut pushes = Vec::with_capacity(12);
            for axis in e_axes.iter().chain(obb.axes.iter()) {
                let rb = hb.x * axis.x.abs() + hb.y * axis.y.abs() + hb.z * axis.z.abs();
                let re = obb.half.x * axis.dot(obb.axes[0]).abs()
                    + obb.half.y * axis.dot(obb.axes[1]).abs()
                    + obb.half.z * axis.dot(obb.axes[2]).abs();
                let dist = d.dot(*axis);
                let span_b = rb * 2.0;
                let shift_pos = (rb + re) - dist;
                let shift_neg = -((rb + re) + dist);
                if shift_pos.abs() <= span_b + 0.05 {
                    pushes.push(*axis * shift_pos);
                }
                if shift_neg.abs() <= span_b + 0.05 {
                    pushes.push(*axis * shift_neg);
                }
            }
            Some(pushes)
        };

        for _ in 0..3 {
            let mut moved = false;
            for obb in &solid_obbs {
                let Some(candidates) = obb_overlap_and_pushes(bmin, bmax, obb) else {
                    continue;
                };
                let mut best: Option<((i32, f32, f32), Vec3)> = None;
                for dv in candidates {
                    if let Some(n) = hit_normal {
                        if dv.dot(n) < -0.01 {
                            continue;
                        }
                    }
                    let slo = bmin + dv;
                    let shi = bmax + dv;
                    let clamped = ref_pt.clamp(slo, shi);
                    let dist_ref = ref_pt.distance(clamped);
                    let ref_outside = if dist_ref > 0.02 { 1 } else { 0 };
                    let score = (ref_outside, dist_ref, dv.length());
                    if best.is_none_or(|(bscore, _)| score < bscore) {
                        best = Some((score, dv));
                    }
                }
                if let Some((_, dv)) = best {
                    bmin += dv;
                    bmax += dv;
                    moved = true;
                }
            }
            if !moved {
                break;
            }
        }

        Some((bmin.to_array(), bmax.to_array()))
    }

    pub fn selected_entity_label(sel: SelectedEntity) -> &'static str {
        match sel {
            SelectedEntity::PlayerSpawn(_) => "Spawn gracza (MP)",
            SelectedEntity::Light(_) => "Światło",
            SelectedEntity::Enemy(_) => "Przeciwnik",
            SelectedEntity::Pickup(_) => "Przedmiot",
            SelectedEntity::Destructible(_) => "Skrzynia / Beczka",
            SelectedEntity::Trigger(_) => "Przycisk / Trigger",
            SelectedEntity::Mover(_) => "Drzwi / Winda / Pułapka",
            SelectedEntity::Exit(_) => "Portal wyjścia",
            SelectedEntity::JumpPad(_) => "Jump Pad",
            SelectedEntity::Teleporter(_) => "Teleporter",
        }
    }

    pub fn pick_entity_along_ray(
        &self,
        origin: Vec3,
        dir: Vec3,
        max_t: f32,
        level: &Level,
    ) -> Option<(SelectedEntity, f32)> {
        let mut best: Option<(SelectedEntity, f32)> = None;
        let mut check_box = |ent: SelectedEntity, bmin: Vec3, bmax: Vec3| {
            let cap = best.map(|b| b.1).unwrap_or(max_t);
            if let Some((t, _)) = ray_aabb(origin, dir, bmin, bmax, cap) {
                best = Some((ent, t));
            }
        };

        for (i, m) in level.movers.iter().enumerate() {
            check_box(
                SelectedEntity::Mover(i),
                Vec3::from_array(m.min),
                Vec3::from_array(m.max),
            );
        }
        for (i, ex) in level.exits.iter().enumerate() {
            check_box(
                SelectedEntity::Exit(i),
                Vec3::from_array(ex.min),
                Vec3::from_array(ex.max),
            );
        }
        for (i, e) in level.enemies.iter().enumerate() {
            let p = Vec3::from_array(e.position);
            check_box(
                SelectedEntity::Enemy(i),
                p + Vec3::new(-0.48, 0.0, -0.48),
                p + Vec3::new(0.48, 1.75, 0.48),
            );
        }
        for (i, p) in level.pickups.iter().enumerate() {
            let c = Vec3::from_array(p.position);
            check_box(
                SelectedEntity::Pickup(i),
                c - Vec3::splat(0.42),
                c + Vec3::splat(0.42),
            );
        }
        for (i, d) in level.destructibles.iter().enumerate() {
            let p = Vec3::from_array(d.position);
            check_box(
                SelectedEntity::Destructible(i),
                p + Vec3::new(-0.46, 0.0, -0.46),
                p + Vec3::new(0.46, 1.05, 0.46),
            );
        }
        for (i, t) in level.triggers.iter().enumerate() {
            let c = Vec3::from_array(t.position);
            check_box(
                SelectedEntity::Trigger(i),
                c - Vec3::splat(0.4),
                c + Vec3::splat(0.4),
            );
        }
        for (i, pad) in level.jump_pads.iter().enumerate() {
            let c = Vec3::from_array(pad.position);
            let r = pad.radius.max(0.5);
            check_box(
                SelectedEntity::JumpPad(i),
                c - Vec3::new(r, 0.1, r),
                c + Vec3::new(r, 0.55, r),
            );
        }
        for (i, tp) in level.teleporters.iter().enumerate() {
            let c = Vec3::from_array(tp.source);
            let r = tp.radius.max(0.5);
            check_box(
                SelectedEntity::Teleporter(i),
                c - Vec3::new(r, 0.1, r),
                c + Vec3::new(r, 1.9, r),
            );
        }
        for (i, sp) in level.player_spawns.iter().enumerate() {
            let p = Vec3::from_array(sp.position);
            check_box(
                SelectedEntity::PlayerSpawn(i),
                p + Vec3::new(-0.38, 0.0, -0.38),
                p + Vec3::new(0.38, 1.8, 0.38),
            );
        }
        for (i, l) in level.lights.iter().enumerate() {
            let c = Vec3::from_array(l.position);
            check_box(
                SelectedEntity::Light(i),
                c - Vec3::splat(0.42),
                c + Vec3::splat(0.42),
            );
        }

        best
    }

    pub fn remove_selected_entity(&mut self, level: &mut Level) -> bool {
        let Some(sel) = self.selected_entity.take() else {
            return false;
        };
        self.push_undo(level);
        let label = Self::selected_entity_label(sel);
        match sel {
            SelectedEntity::PlayerSpawn(i) if i < level.player_spawns.len() => {
                level.player_spawns.remove(i);
            }
            SelectedEntity::Light(i) if i < level.lights.len() => {
                level.lights.remove(i);
            }
            SelectedEntity::Enemy(i) if i < level.enemies.len() => {
                level.enemies.remove(i);
            }
            SelectedEntity::Pickup(i) if i < level.pickups.len() => {
                level.pickups.remove(i);
            }
            SelectedEntity::Destructible(i) if i < level.destructibles.len() => {
                level.destructibles.remove(i);
            }
            SelectedEntity::Trigger(i) if i < level.triggers.len() => {
                level.triggers.remove(i);
            }
            SelectedEntity::Mover(i) if i < level.movers.len() => {
                level.movers.remove(i);
            }
            SelectedEntity::Exit(i) if i < level.exits.len() => {
                level.exits.remove(i);
            }
            SelectedEntity::JumpPad(i) if i < level.jump_pads.len() => {
                level.jump_pads.remove(i);
            }
            SelectedEntity::Teleporter(i) if i < level.teleporters.len() => {
                level.teleporters.remove(i);
            }
            _ => return false,
        }
        self.status_msg = format!("Usunięto encję: {label}");
        true
    }

    pub fn duplicate_selected_block(&mut self, level: &mut Level) -> bool {
        self.duplicate_selected_along(level, 0)
    }

    pub fn duplicate_selected_along(&mut self, level: &mut Level, axis: usize) -> bool {
        let axis = axis.min(2);
        let ids = self.selected_block_ids();
        if ids.is_empty() {
            return false;
        }
        let mut originals = Vec::new();
        let mut umin_a = f32::MAX;
        let mut umax_a = f32::MIN;
        for id in &ids {
            if let Some(b) = level.get_block(*id) {
                let (lo, hi) = b.rotated_aabb();
                umin_a = umin_a.min(lo[axis]);
                umax_a = umax_a.max(hi[axis]);
                originals.push(b.clone());
            }
        }
        if originals.is_empty() {
            return false;
        }
        self.push_undo(level);
        let step = (umax_a - umin_a).max(self.grid_step);
        let mut delta = [0.0_f32; 3];
        delta[axis] = step;
        let mut new_ids = Vec::with_capacity(originals.len());
        for mut dup in originals {
            dup.id = 0;
            dup.translate(delta);
            new_ids.push(level.insert_block(dup));
        }
        self.selected_blocks = new_ids.clone();
        self.selected_block = new_ids.last().copied();
        self.selected_entity = None;
        self.mesh_dirty = true;
        let axis_name = ["X", "Y", "Z"][axis];
        self.status_msg = format!("Zduplikowano {} brył(y) wzdłuż +{axis_name}", new_ids.len());
        true
    }

    pub fn nudge_selected(&mut self, level: &mut Level, dir: [i32; 3]) -> bool {
        let step = self.grid_step.max(0.125);
        let dx = dir[0] as f32 * step;
        let dy = dir[1] as f32 * step;
        let dz = dir[2] as f32 * step;

        let ids = self.selected_block_ids();
        if !ids.is_empty() {
            let mut moved = 0;
            self.push_undo(level);
            for id in &ids {
                if let Some(b) = level.get_block_mut(*id) {
                    b.translate([dx, dy, dz]);
                    moved += 1;
                }
            }
            if moved > 0 {
                self.mesh_dirty = true;
                self.status_msg = format!("Przesunięto {moved} brył(y)");
                return true;
            }
        }

        if let Some(sel_ent) = self.selected_entity {
            self.push_undo(level);
            match sel_ent {
                SelectedEntity::PlayerSpawn(i) if i < level.player_spawns.len() => {
                    let p = &mut level.player_spawns[i].position;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                SelectedEntity::Light(i) if i < level.lights.len() => {
                    let p = &mut level.lights[i].position;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                SelectedEntity::Enemy(i) if i < level.enemies.len() => {
                    let p = &mut level.enemies[i].position;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                SelectedEntity::Pickup(i) if i < level.pickups.len() => {
                    let p = &mut level.pickups[i].position;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                SelectedEntity::Destructible(i) if i < level.destructibles.len() => {
                    let p = &mut level.destructibles[i].position;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                SelectedEntity::Trigger(i) if i < level.triggers.len() => {
                    let p = &mut level.triggers[i].position;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                SelectedEntity::Mover(i) if i < level.movers.len() => {
                    let m = &mut level.movers[i];
                    m.min[0] += dx; m.max[0] += dx;
                    m.min[1] += dy; m.max[1] += dy;
                    m.min[2] += dz; m.max[2] += dz;
                }
                SelectedEntity::Exit(i) if i < level.exits.len() => {
                    let ex = &mut level.exits[i];
                    ex.min[0] += dx; ex.max[0] += dx;
                    ex.min[1] += dy; ex.max[1] += dy;
                    ex.min[2] += dz; ex.max[2] += dz;
                }
                SelectedEntity::JumpPad(i) if i < level.jump_pads.len() => {
                    let p = &mut level.jump_pads[i].position;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                SelectedEntity::Teleporter(i) if i < level.teleporters.len() => {
                    let p = &mut level.teleporters[i].source;
                    p[0] += dx; p[1] += dy; p[2] += dz;
                }
                _ => return false,
            }
            self.status_msg = format!("Przesunięto: {}", Self::selected_entity_label(sel_ent));
            return true;
        }
        false
    }

    /// Splits a composite entity (Portal, Teleporter, JumpPad, Mover) or merged compound block into individual Blocks.
    pub fn ungroup_selected_entity(&mut self, level: &mut Level) -> bool {
        if let Some(sel_id) = self.selected_block {
            if let Some(grp) = level.get_block(sel_id).cloned() {
                if !grp.parts.is_empty() {
                    self.push_undo(level);
                    level.remove_block(sel_id);
                    let mut restored = Vec::with_capacity(grp.parts.len());
                    for mut p in grp.parts {
                        p.id = 0;
                        restored.push(level.insert_block(p));
                    }
                    self.selected_blocks = restored.clone();
                    self.selected_block = restored.last().copied();
                    self.selected_entity = None;
                    self.mesh_dirty = true;
                    self.status_msg = format!(
                        "Rozdzielono grupę #{sel_id} na {} pojedynczych brył!",
                        restored.len()
                    );
                    return true;
                }
            }
        }
        let Some(sel) = self.selected_entity else {
            return false;
        };
        let mut first_block_id = None;
        match sel {
            SelectedEntity::Exit(i) if i < level.exits.len() && !level.exits[i].frame_detached => {
                self.push_undo(level);
                let ex = level.exits[i].clone();
                let [x0, y0, z0] = ex.min;
                let [x1, y1, z1] = ex.max;
                let cx = (x0 + x1) * 0.5;
                let cz = (z0 + z1) * 0.5;
                let w = (x1 - x0).max(0.8);
                let pw = (w * 0.13).clamp(0.16, 0.30);
                let gold = TextureKind::GoldRune as u32;

                let parts: Vec<(&str, [f32; 3], [f32; 3], u32, u32, u32)> = vec![
                    ("Portal: Podest", [x0 - 0.16, y0, z0 - 0.12], [x1 + 0.16, y0 + 0.14, z1 + 0.12], ex.tex_base, ex.tex_trim, ex.tex_base),
                    ("Portal: Kolumna L", [x0 - 0.08, y0 + 0.14, z0 - 0.08], [x0 - 0.08 + pw, y1 + 0.08, z1 + 0.08], ex.tex_frame, ex.tex_trim, ex.tex_base),
                    ("Portal: Kolumna P", [x1 + 0.08 - pw, y0 + 0.14, z0 - 0.08], [x1 + 0.08, y1 + 0.08, z1 + 0.08], ex.tex_frame, ex.tex_trim, ex.tex_base),
                    ("Portal: Kryształ L", [x0 - 0.05, y1 + 0.08, cz - 0.10], [x0 - 0.05 + pw * 0.7, y1 + 0.28, cz + 0.10], ex.tex_accent, ex.tex_accent, ex.tex_accent),
                    ("Portal: Kryształ P", [x1 + 0.05 - pw * 0.7, y1 + 0.08, cz - 0.10], [x1 + 0.05, y1 + 0.28, cz + 0.10], ex.tex_accent, ex.tex_accent, ex.tex_accent),
                    ("Portal: Nadproże", [x0 - 0.12, y1 - 0.10, z0 - 0.10], [x1 + 0.12, y1 + 0.12, z1 + 0.10], ex.tex_trim, ex.tex_base, ex.tex_frame),
                    ("Portal: Zwornik", [cx - 0.22, y1 - 0.16, z0 - 0.14], [cx + 0.22, y1 + 0.22, z1 + 0.14], gold, gold, ex.tex_trim),
                ];
                for (name, pmin, pmax, ts, tt, tb) in parts {
                    let mut b = Block::new(0, pmin, pmax, ts, tt, tb);
                    b.name = name.to_string();
                    let bid = level.insert_block(b);
                    if first_block_id.is_none() {
                        first_block_id = Some(bid);
                    }
                }
                level.exits[i].frame_detached = true;
                self.mesh_dirty = true;
                self.selected_entity = None;
                self.select_single_block(first_block_id.unwrap_or(0));
                self.status_msg = "Rozdzielono portal na 7 pojedynczych brył!".to_string();
                true
            }
            SelectedEntity::Teleporter(i)
                if i < level.teleporters.len() && !level.teleporters[i].frame_detached =>
            {
                self.push_undo(level);
                let tp = level.teleporters[i].clone();
                let s = Vec3::from_array(tp.source);
                let r = tp.radius.max(0.5);
                let parts = [
                    ("Teleporter: Podstawa", [s.x - r, s.y, s.z - r], [s.x + r, s.y + 0.14, s.z + r], tp.tex_base, tp.tex_core, tp.tex_base),
                    ("Teleporter: Pylon L", [s.x - r, s.y, s.z - 0.14], [s.x - r + 0.2, s.y + 1.45, s.z + 0.14], tp.tex_pillars, TextureKind::PlasmaCore as u32, tp.tex_base),
                    ("Teleporter: Pylon P", [s.x + r - 0.2, s.y, s.z - 0.14], [s.x + r, s.y + 1.45, s.z + 0.14], tp.tex_pillars, TextureKind::PlasmaCore as u32, tp.tex_base),
                ];
                for (name, pmin, pmax, ts, tt, tb) in parts {
                    let mut b = Block::new(0, pmin, pmax, ts, tt, tb);
                    b.name = name.to_string();
                    let bid = level.insert_block(b);
                    if first_block_id.is_none() {
                        first_block_id = Some(bid);
                    }
                }
                level.teleporters[i].frame_detached = true;
                self.mesh_dirty = true;
                self.selected_entity = None;
                self.select_single_block(first_block_id.unwrap_or(0));
                self.status_msg = "Rozdzielono teleporter na 3 pojedyncze bryły!".to_string();
                true
            }
            SelectedEntity::JumpPad(i)
                if i < level.jump_pads.len() && !level.jump_pads[i].base_detached =>
            {
                self.push_undo(level);
                let pad = level.jump_pads[i].clone();
                let p = Vec3::from_array(pad.position);
                let r = pad.radius.max(0.5);
                let mut b = Block::new(
                    0,
                    [p.x - r, p.y, p.z - r],
                    [p.x + r, p.y + 0.14, p.z + r],
                    pad.tex_sides,
                    pad.tex_top,
                    TextureKind::DarkStone as u32,
                );
                b.name = "JumpPad: Podstawa".to_string();
                let bid = level.insert_block(b);
                level.jump_pads[i].base_detached = true;
                self.mesh_dirty = true;
                self.selected_entity = None;
                self.selected_block = Some(bid);
                self.status_msg = "Wydzielono podstawę Jump Pada jako oddzielną bryłę!".to_string();
                true
            }
            SelectedEntity::Mover(i) if i < level.movers.len() => {
                self.push_undo(level);
                let m = level.movers.remove(i);
                let mut b = Block::new(0, m.min, m.max, m.tex_sides, m.tex_top, m.tex_bottom);
                b.name = format!("{}: {}", m.kind.label(), m.tag);
                let bid = level.insert_block(b);
                self.mesh_dirty = true;
                self.selected_entity = None;
                self.selected_block = Some(bid);
                self.status_msg = "Zamieniono drzwi/windę na statyczną bryłę".to_string();
                true
            }
            _ => false,
        }
    }

    /// Paints only the currently hovered face (`+Z/-Z/+X/-X/+Y/-Y`) of a block with `active_tex`.
    pub fn paint_hovered_face(&mut self, level: &mut Level) -> bool {
        let Some(hit) = self.hover_hit else {
            return false;
        };
        let face_idx = if hit.normal.z > 0.5 {
            0
        } else if hit.normal.z < -0.5 {
            1
        } else if hit.normal.x > 0.5 {
            2
        } else if hit.normal.x < -0.5 {
            3
        } else if hit.normal.y > 0.5 {
            4
        } else {
            5
        };
        if level.get_block(hit.block_id).is_some() {
            self.push_undo(level);
            if let Some(b) = level.get_block_mut(hit.block_id) {
                b.set_face_tex(face_idx, self.active_tex);
            }
            self.selected_block = Some(hit.block_id);
            self.selected_entity = None;
            self.mesh_dirty = true;
            let fname = ["+Z", "-Z", "+X", "-X", "+Y", "-Y"][face_idx];
            self.status_msg = format!("Pomalowano ściankę {fname} bloku #{}", hit.block_id);
            return true;
        }
        false
    }

    pub fn paint_hovered_whole_block(&mut self, level: &mut Level) -> bool {
        let Some(hit) = self.hover_hit else {
            return false;
        };
        if level.get_block(hit.block_id).is_some() {
                self.push_undo(level);
                if let Some(b) = level.get_block_mut(hit.block_id) {
                    b.set_uniform_tex(self.active_tex);
                }
                self.select_single_block(hit.block_id);
                self.mesh_dirty = true;
            self.status_msg = format!("Pomalowano cały blok #{}", hit.block_id);
            return true;
        }
        false
    }

    pub fn eyedropper_from_hovered(&mut self, level: &Level) -> bool {
        if let Some(hit) = self.hover_hit {
            if let Some(b) = level.get_block(hit.block_id) {
                let face_idx = if hit.normal.z > 0.5 {
                    0
                } else if hit.normal.z < -0.5 {
                    1
                } else if hit.normal.x > 0.5 {
                    2
                } else if hit.normal.x < -0.5 {
                    3
                } else if hit.normal.y > 0.5 {
                    4
                } else {
                    5
                };
                self.active_tex = b.face_tex(face_idx);
                let name = self
                    .tex_entries
                    .get(self.active_tex as usize)
                    .map(|(_, n, _)| n.as_str())
                    .unwrap_or("Tekstura");
                self.status_msg = format!("Pipeta: pobrano teksturę '{name}'");
                return true;
            }
        }
        false
    }

    pub fn focus_target_point(&self, level: &Level) -> Option<Vec3> {
        if let Some(sel_id) = self.selected_block {
            if let Some(b) = level.get_block(sel_id) {
                return Some(b.center());
            }
        }
        if let Some(ent) = self.selected_entity {
            return match ent {
                SelectedEntity::PlayerSpawn(i) => level.player_spawns.get(i).map(|s| Vec3::from_array(s.position) + Vec3::Y * 0.9),
                SelectedEntity::Light(i) => level.lights.get(i).map(|l| Vec3::from_array(l.position)),
                SelectedEntity::Enemy(i) => level.enemies.get(i).map(|e| Vec3::from_array(e.position) + Vec3::Y * 0.9),
                SelectedEntity::Pickup(i) => level.pickups.get(i).map(|p| Vec3::from_array(p.position)),
                SelectedEntity::Destructible(i) => level.destructibles.get(i).map(|d| Vec3::from_array(d.position) + Vec3::Y * 0.5),
                SelectedEntity::Trigger(i) => level.triggers.get(i).map(|t| Vec3::from_array(t.position)),
                SelectedEntity::Mover(i) => level.movers.get(i).map(|m| (Vec3::from_array(m.min) + Vec3::from_array(m.max)) * 0.5),
                SelectedEntity::Exit(i) => level.exits.get(i).map(|e| (Vec3::from_array(e.min) + Vec3::from_array(e.max)) * 0.5),
                SelectedEntity::JumpPad(i) => level.jump_pads.get(i).map(|j| Vec3::from_array(j.position)),
                SelectedEntity::Teleporter(i) => level.teleporters.get(i).map(|t| Vec3::from_array(t.source) + Vec3::Y * 0.8),
            };
        }
        None
    }

    pub fn focus_camera_on_selected(&mut self, level: &Level, camera: &mut Camera) -> bool {
        let Some(target) = self.focus_target_point(level) else {
            return false;
        };
        let back = camera.forward().normalize_or(Vec3::NEG_Z);
        camera.position = target - back * 6.0 + Vec3::Y * 1.2;
        self.topdown.center_xz = [target.x, target.z];
        self.status_msg = format!("Skupiono kamerę na ({:.1}, {:.1}, {:.1})", target.x, target.y, target.z);
        true
    }

    pub fn snap_selected_to_floor(&mut self, level: &mut Level) -> bool {
        let ids = self.selected_block_ids();
        if !ids.is_empty() {
            let mut snapped = 0;
            let others: Vec<Block> = level
                .blocks
                .iter()
                .filter(|o| !ids.contains(&o.id))
                .cloned()
                .collect();
            let mut deltas: Vec<(u64, f32)> = Vec::new();
            for id in &ids {
                if let Some(b) = level.get_block(*id) {
                    let c = b.center();
                    if let Some(hit) =
                        raycast_blocks(Vec3::new(c.x, b.min[1] + 0.05, c.z), Vec3::NEG_Y, 80.0, &others)
                    {
                        deltas.push((*id, hit.point.y - b.min[1]));
                    }
                }
            }
            if !deltas.is_empty() {
                self.push_undo(level);
                for (id, dy) in deltas {
                    if let Some(bm) = level.get_block_mut(id) {
                        bm.translate([0.0, dy, 0.0]);
                        snapped += 1;
                    }
                }
                self.mesh_dirty = true;
                self.status_msg = format!("Oparto {snapped} brył(y) o podłoże");
                return true;
            }
        }
        if let Some(ent) = self.selected_entity {
            if let Some(pt) = self.focus_target_point(level) {
                if let Some(hit) = raycast_blocks(pt + Vec3::Y * 0.2, Vec3::NEG_Y, 80.0, &level.blocks) {
                    self.push_undo(level);
                    match ent {
                        SelectedEntity::PlayerSpawn(i) if i < level.player_spawns.len() => level.player_spawns[i].position[1] = hit.point.y + 0.05,
                        SelectedEntity::Enemy(i) if i < level.enemies.len() => level.enemies[i].position[1] = hit.point.y + 0.02,
                        SelectedEntity::Pickup(i) if i < level.pickups.len() => level.pickups[i].position[1] = hit.point.y + 0.45,
                        SelectedEntity::JumpPad(i) if i < level.jump_pads.len() => level.jump_pads[i].position[1] = hit.point.y + 0.02,
                        SelectedEntity::Teleporter(i) if i < level.teleporters.len() => level.teleporters[i].source[1] = hit.point.y + 0.02,
                        _ => return false,
                    }
                    self.status_msg = format!("Oparto encję na y={:.2}", hit.point.y);
                    return true;
                }
            }
        }
        false
    }

    pub fn handle_primary_press(&mut self, level: &mut Level, shift_held: bool) {
        // Confirm active modal grab if open
        if let Some(drag) = &self.face_drag {
            if drag.modal {
                self.end_face_drag();
                return;
            }
        }
        if let Some(drag) = &self.entity_drag {
            if drag.modal {
                self.end_entity_drag();
                return;
            }
        }

        match self.tool {
            EditorTool::PlaceBlock => {
                if let Some((min, max)) = self.preview_place_bounds(level) {
                    let hit_n = self.hover_hit.map(|h| h.normal).unwrap_or(Vec3::Y);
                    let ax = if hit_n.x < -0.5 { max[0] } else { min[0] };
                    let az = if hit_n.z < -0.5 { max[2] } else { min[2] };
                    let press_plane_xz = self
                        .last_ray
                        .and_then(|(ro, rd)| self.intersect_horizontal_plane(ro, rd, min[1]))
                        .map(|hp| [self.snap_round(hp.x), self.snap_round(hp.z)])
                        .unwrap_or([ax, az]);
                    self.wall_drag = Some(WallDragState {
                        anchor_xz: [ax, az],
                        press_plane_xz,
                        cur_xz: [ax, az],
                        y0: min[1],
                        height: (max[1] - min[1]).max(0.25),
                        initial_bounds: (min, max),
                        dragging: false,
                    });
                }
            }
            EditorTool::SelectEdit => {
                let block_t = self.hover_hit.map(|h| h.distance + 0.05).unwrap_or(120.0);
                if let Some((origin, dir)) = self.last_ray {
                    if let Some((ent, hit_t)) = self.pick_entity_along_ray(origin, dir, block_t, level)
                    {
                        self.clear_block_selection();
                        self.selected_entity = Some(ent);
                        let hit_pt = origin + dir * hit_t;
                        if let Some((orig_a, orig_b)) = Self::entity_pos_pair(level, ent) {
                            let mut anchor = hit_pt;
                            anchor.y = orig_a[1];
                            self.entity_drag = Some(EntityDragState {
                                entity: ent,
                                anchor_xz: anchor,
                                orig_a,
                                orig_b,
                                axis_lock: None,
                                snapshot: level.clone(),
                                undo_pushed: false,
                                modal: false,
                            });
                        }
                        self.status_msg = format!(
                            "Zaznaczono: {} (przeciągnij LPM, G: przesuń, Del/X: usuń)",
                            Self::selected_entity_label(ent)
                        );
                        return;
                    }
                }
                if let Some(hit) = self.hover_hit {
                    self.selected_entity = None;
                    if shift_held {
                        self.toggle_block_selection(hit.block_id);
                        let n = self.selected_block_ids().len();
                        self.status_msg = if n >= 2 {
                            format!("Multi-zaznaczenie: {n} brył (Ctrl+M: scal w 1 blok | Ctrl+Shift+M: grupa)")
                        } else if n == 1 {
                            format!("Zaznaczono blok #{} (Shift+LPM: dodaj kolejne)", hit.block_id)
                        } else {
                            "Odznaczono bloki".to_string()
                        };
                    } else if self.selected_block == Some(hit.block_id) && self.selected_blocks.len() <= 1 {
                        if let Some(b) = level.get_block(hit.block_id).cloned() {
                            let side = FaceSide::from_normal(hit.normal);
                            self.face_drag = Some(FaceDragState {
                                block_id: hit.block_id,
                                side,
                                anchor_point: hit.point,
                                orig_min: b.min,
                                orig_max: b.max,
                                snapshot: level.clone(),
                                undo_pushed: false,
                                modal: false,
                            });
                            self.status_msg = format!(
                                "Rozciąganie ścianki {} bloku #{}",
                                side.label(),
                                hit.block_id
                            );
                        }
                    } else {
                        self.select_single_block(hit.block_id);
                        self.status_msg = format!(
                            "Zaznaczono blok #{} (Shift+LPM: multi-zaznaczenie | przeciągnij ściankę LPM lub G)",
                            hit.block_id
                        );
                    }
                } else if !shift_held {
                    self.clear_block_selection();
                    self.selected_entity = None;
                }
            }
            EditorTool::PlaceLight => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.6
                } else if let Some(p) = self.hover_plane_point {
                    p + Vec3::new(0.0, 1.5, 0.0)
                } else {
                    return;
                };
                self.push_undo(level);
                level.lights.push(PointLight {
                    position: pos.to_array(),
                    color: self.new_light_color,
                    intensity: self.new_light_intensity,
                    radius: self.new_light_radius,
                });
                self.selected_entity = Some(SelectedEntity::Light(level.lights.len() - 1));
                self.selected_block = None;
                self.status_msg = format!("Dodano światło #{}", level.lights.len());
            }
            EditorTool::SetSpawn => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.05
                } else if let Some(p) = self.hover_plane_point {
                    p
                } else {
                    return;
                };
                self.push_undo(level);
                if self.new_spawn_add_extra {
                    let id = level.alloc_id();
                    level.player_spawns.push(crate::level::PlayerSpawnPoint {
                        id,
                        position: pos.to_array(),
                        yaw: level.player_yaw,
                        team: self.new_spawn_team,
                    });
                    self.selected_entity = Some(SelectedEntity::PlayerSpawn(level.player_spawns.len() - 1));
                    self.status_msg = format!(
                        "Dodano spawn MP #{}: ({:.1}, {:.1}, {:.1})",
                        level.player_spawns.len() + 1,
                        pos.x,
                        pos.y,
                        pos.z
                    );
                } else {
                    level.player_spawn = pos.to_array();
                    self.status_msg = format!(
                        "Ustawiono główny spawn: ({:.1}, {:.1}, {:.1})",
                        pos.x, pos.y, pos.z
                    );
                }
            }
            EditorTool::PlaceMover => {
                if let Some((min, max)) = self.preview_place_bounds(level) {
                    self.push_undo(level);
                    let id = level.alloc_id();
                    level.movers.push(Mover {
                        id,
                        tag: self.new_mover_tag.clone(),
                        kind: self.new_mover_kind,
                        min,
                        max,
                        open_offset: self.new_mover_offset,
                        speed: 3.5,
                        wait_time: 2.5,
                        auto_open: self.new_mover_auto,
                        tex_sides: self.active_tex,
                        tex_top: self.active_tex,
                        tex_bottom: self.active_tex,
                        required_key: self.new_mover_key,
                    });
                    self.status_msg = format!(
                        "Dodano {} #{} [tag: {}]",
                        self.new_mover_kind.label(),
                        id,
                        self.new_mover_tag
                    );
                }
            }
            EditorTool::PlaceTrigger => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.15
                } else if let Some(p) = self.hover_plane_point {
                    p + Vec3::new(0.0, 1.0, 0.0)
                } else {
                    return;
                };
                self.push_undo(level);
                let id = level.alloc_id();
                level.triggers.push(TriggerButton {
                    id,
                    position: pos.to_array(),
                    target_tag: self.new_trigger_tag.clone(),
                    kind: self.new_trigger_kind,
                    one_shot: false,
                    yaw: 0.0,
                });
                self.status_msg = format!(
                    "Dodano {} -> [{}]",
                    self.new_trigger_kind.label(),
                    self.new_trigger_tag
                );
            }
            EditorTool::PlaceEnemy => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.05
                } else if let Some(p) = self.hover_plane_point {
                    p
                } else {
                    return;
                };
                self.push_undo(level);
                let id = level.alloc_id();
                level.enemies.push(EnemySpawn {
                    id,
                    position: pos.to_array(),
                    yaw: 0.0,
                    kind: self.new_enemy_kind,
                });
                self.status_msg = format!("Dodano przeciwnika: {}", self.new_enemy_kind.label());
            }
            EditorTool::PlacePickup => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.45
                } else if let Some(p) = self.hover_plane_point {
                    p + Vec3::new(0.0, 0.45, 0.0)
                } else {
                    return;
                };
                self.push_undo(level);
                let id = level.alloc_id();
                level.pickups.push(PickupSpawn {
                    id,
                    position: pos.to_array(),
                    kind: self.new_pickup_kind,
                });
                self.status_msg = format!("Dodano przedmiot: {}", self.new_pickup_kind.label());
            }
            EditorTool::PlaceExit => {
                if let Some((min, max)) = self.preview_place_bounds(level) {
                    self.push_undo(level);
                    let id = level.alloc_id();
                    level.exits.push(LevelExit::simple(
                        id,
                        min,
                        max,
                        self.new_exit_next_map.clone(),
                    ));
                    self.selected_entity = Some(SelectedEntity::Exit(level.exits.len() - 1));
                    self.selected_block = None;
                    self.status_msg =
                        format!("Dodano portal wyjścia -> {}", self.new_exit_next_map);
                }
            }
            EditorTool::PlaceJumpPad => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.03
                } else if let Some(p) = self.hover_plane_point {
                    p
                } else {
                    return;
                };
                self.push_undo(level);
                let id = level.alloc_id();
                level.jump_pads.push(JumpPad::simple(
                    id,
                    pos.to_array(),
                    self.new_jump_pad_vel,
                    self.new_jump_pad_radius,
                ));
                self.selected_entity = Some(SelectedEntity::JumpPad(level.jump_pads.len() - 1));
                self.selected_block = None;
                self.status_msg = format!(
                    "Dodano Jump Pad ({:.1}, {:.1}, {:.1})",
                    pos.x, pos.y, pos.z
                );
            }
            EditorTool::PlaceTeleporter => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.03
                } else if let Some(p) = self.hover_plane_point {
                    p
                } else {
                    return;
                };
                self.push_undo(level);
                let id = level.alloc_id();
                level.teleporters.push(Teleporter::simple(
                    id,
                    pos.to_array(),
                    self.new_teleporter_target,
                    self.new_teleporter_yaw,
                    1.05,
                ));
                self.selected_entity =
                    Some(SelectedEntity::Teleporter(level.teleporters.len() - 1));
                self.selected_block = None;
                self.status_msg = format!(
                    "Dodano Teleporter w ({:.1}, {:.1}, {:.1}) -> cel ({:.1}, {:.1}, {:.1})",
                    pos.x,
                    pos.y,
                    pos.z,
                    self.new_teleporter_target[0],
                    self.new_teleporter_target[1],
                    self.new_teleporter_target[2]
                );
            }
            EditorTool::PlaceDestructible => {
                let pos = if let Some(hit) = self.hover_hit {
                    hit.point + hit.normal * 0.02
                } else if let Some(p) = self.hover_plane_point {
                    p
                } else {
                    return;
                };
                self.push_undo(level);
                let id = level.alloc_id();
                level.destructibles.push(DestructibleSpawn {
                    id,
                    position: pos.to_array(),
                    kind: self.new_destructible_kind,
                });
                self.selected_entity =
                    Some(SelectedEntity::Destructible(level.destructibles.len() - 1));
                self.selected_block = None;
                self.status_msg = format!("Dodano: {}", self.new_destructible_kind.label());
            }
        }
    }

    pub fn generate_stairs(&mut self, level: &mut Level, camera: &Camera) {
        let steps = self.gen_stairs_steps.clamp(2, 24);
        let total_h = self.gen_stairs_height.clamp(0.5, 24.0);
        let width = self.gen_stairs_width.clamp(0.5, 16.0);
        let depth = self.gen_stairs_depth.clamp(0.25, 4.0);
        let step_h = total_h / steps as f32;

        let forward = Vec3::new(camera.yaw.sin(), 0.0, -camera.yaw.cos()).normalize_or(Vec3::NEG_Z);
        let base = camera.position + forward * 4.5;
        let ox = self.snap_round(base.x);
        let oz = self.snap_round(base.z);
        let oy = self.grid_y;

        self.push_undo(level);
        for si in 0..steps {
            let y1 = oy + step_h * (si as f32 + 1.0);
            let f0 = (si as f32) * depth;
            let f1 = f0 + depth;
            let (bmin, bmax) = match self.gen_stairs_dir {
                0 => ([ox - width * 0.5, oy, oz - f1], [ox + width * 0.5, y1, oz - f0]), // -Z
                1 => ([ox - width * 0.5, oy, oz + f0], [ox + width * 0.5, y1, oz + f1]), // +Z
                2 => ([ox - f1, oy, oz - width * 0.5], [ox - f0, y1, oz + width * 0.5]), // -X
                _ => ([ox + f0, oy, oz - width * 0.5], [ox + f1, y1, oz + width * 0.5]), // +X
            };
            level.add_block(bmin, bmax, self.active_tex, self.active_tex, self.active_tex);
        }
        self.mesh_dirty = true;
        self.status_msg = format!("Wygenerowano schody ({steps} stopni) na Y={oy:.1}");
    }

    pub fn generate_circle_room(&mut self, level: &mut Level, camera: &Camera) {
        let segs = self.gen_circle_segments.clamp(5, 32);
        let radius = self.gen_circle_radius.clamp(2.5, 24.0);
        let height = self.gen_circle_height.clamp(1.0, 16.0);
        let arc_rad = self.gen_circle_arc_deg.clamp(45.0, 360.0).to_radians();

        let forward = Vec3::new(camera.yaw.sin(), 0.0, -camera.yaw.cos()).normalize_or(Vec3::NEG_Z);
        let center_p = camera.position + forward * (radius + 2.5);
        let cx = self.snap_round(center_p.x);
        let cz = self.snap_round(center_p.z);
        let oy = self.grid_y;

        self.push_undo(level);
        let dtheta = arc_rad / segs as f32;
        let wall_thick = 0.65_f32;
        let chord = 2.0 * radius * (dtheta * 0.5).sin() + wall_thick * 0.45;

        for si in 0..segs {
            let theta = (si as f32 + 0.5) * dtheta;
            let px = cx + radius * theta.cos();
            let pz = cz + radius * theta.sin();
            let id = level.alloc_id();
            let mut b = Block::new(
                id,
                [px - wall_thick * 0.5, oy, pz - chord * 0.5],
                [px + wall_thick * 0.5, oy + height, pz + chord * 0.5],
                self.active_tex,
                self.active_tex,
                self.active_tex,
            );
            b.rotation_deg = [0.0, theta.to_degrees(), 0.0];
            level.insert_block(b);
        }

        if self.gen_circle_floor {
            let r_floor = radius + wall_thick * 0.45;
            level.add_shaped_block(
                [cx - r_floor, oy - 0.5, cz - r_floor],
                [cx + r_floor, oy, cz + r_floor],
                self.active_tex,
                self.active_tex,
                self.active_tex,
                BlockShape::Cylinder,
            );
        }
        self.mesh_dirty = true;
        self.status_msg = format!("Wygenerowano salę/łuk ({segs} ścian, R={radius:.1})");
    }

    pub fn begin_modal_grab(
        &mut self,
        level: &Level,
        camera: &Camera,
        ndc_x: f32,
        ndc_y: f32,
        aspect: f32,
    ) {
        if let Some(ent) = self.selected_entity {
            if let Some((orig_a, orig_b)) = Self::entity_pos_pair(level, ent) {
                let (ray_o, ray_d) = camera.screen_ray(ndc_x, ndc_y, aspect);
                let anchor = self
                    .intersect_horizontal_plane(ray_o, ray_d, orig_a[1])
                    .unwrap_or_else(|| Vec3::from_array(orig_a));
                self.entity_drag = Some(EntityDragState {
                    entity: ent,
                    anchor_xz: anchor,
                    orig_a,
                    orig_b,
                    axis_lock: None,
                    snapshot: level.clone(),
                    undo_pushed: false,
                    modal: true,
                });
                self.status_msg = format!(
                    "Przesuwanie: {} (Y: pionowo | LPM/Enter: zatwierdź | Esc/PPM: anuluj)",
                    Self::selected_entity_label(ent)
                );
                return;
            }
        }
        let Some(sel_id) = self.selected_block else {
            return;
        };
        let Some(b) = level.get_block(sel_id).cloned() else {
            return;
        };

        let (side, anchor) = if let Some(hit) = self.hover_hit.filter(|h| h.block_id == sel_id) {
            (FaceSide::from_normal(hit.normal), hit.point)
        } else {
            // Default to the face facing the camera most closely
            let to_cam = (camera.position - b.center()).normalize_or(Vec3::Y);
            let side = FaceSide::from_normal(to_cam);
            let mut center = b.center();
            center[side.axis] = if side.is_max {
                b.max[side.axis]
            } else {
                b.min[side.axis]
            };
            let (ray_o, ray_d) = camera.screen_ray(ndc_x, ndc_y, aspect);
            let anchor = self
                .intersect_axis_drag_plane(camera, ray_o, ray_d, center, side.axis)
                .unwrap_or(center);
            (side, anchor)
        };

        self.face_drag = Some(FaceDragState {
            block_id: sel_id,
            side,
            anchor_point: anchor,
            orig_min: b.min,
            orig_max: b.max,
            snapshot: level.clone(),
            undo_pushed: false,
            modal: true,
        });
        self.status_msg = format!(
            "Rozciąganie ścianki {} bloku #{} (X/Y/Z: oś | LPM/Enter: zatwierdź | Esc/PPM: anuluj)",
            side.label(),
            sel_id
        );
    }

    pub fn switch_grab_axis(&mut self, level: &mut Level, axis: usize) {
        if let Some(drag) = self.entity_drag.as_mut() {
            if drag.modal {
                drag.axis_lock = if drag.axis_lock == Some(axis) {
                    None
                } else {
                    Some(axis)
                };
                let label = match drag.axis_lock {
                    Some(0) => "Oś X",
                    Some(1) => "Oś Y (pion)",
                    Some(2) => "Oś Z",
                    _ => "Płaszczyzna XZ",
                };
                self.status_msg = format!("Tryb przesuwania encji: {label}");
                return;
            }
        }
        let Some(drag) = self.face_drag.as_mut() else {
            return;
        };
        if !drag.modal {
            return;
        }
        // Reset previous axis edit before switching
        if let Some(b) = level.get_block_mut(drag.block_id) {
            b.apply_bounds(drag.orig_min, drag.orig_max);
            self.mesh_dirty = true;
        }
        drag.side = if drag.side.axis == axis {
            FaceSide {
                axis,
                is_max: !drag.side.is_max,
            }
        } else {
            FaceSide { axis, is_max: true }
        };
        self.status_msg = format!(
            "Oś rozciągania: {} bloku #{}",
            drag.side.label(),
            drag.block_id
        );
    }

    fn intersect_axis_drag_plane(
        &self,
        camera: &Camera,
        ray_origin: Vec3,
        ray_dir: Vec3,
        anchor: Vec3,
        axis: usize,
    ) -> Option<Vec3> {
        let axis_dir = Vec3::AXES[axis];
        let cam_fwd = camera.forward();
        let mut tangent = axis_dir.cross(cam_fwd);
        if tangent.length_squared() < 1e-4 {
            tangent = axis_dir.cross(if axis == 1 { Vec3::X } else { Vec3::Y });
        }
        let plane_normal = tangent.cross(axis_dir).normalize_or(cam_fwd);
        let denom = ray_dir.dot(plane_normal);
        if denom.abs() < 1e-5 {
            return None;
        }
        let t = (anchor - ray_origin).dot(plane_normal) / denom;
        if t > 0.0 && t < 300.0 {
            Some(ray_origin + ray_dir * t)
        } else {
            None
        }
    }

    pub fn update_face_drag(
        &mut self,
        camera: &Camera,
        ndc_x: f32,
        ndc_y: f32,
        aspect: f32,
        level: &mut Level,
    ) {
        let Some(drag) = self.face_drag.clone() else {
            return;
        };
        let (ray_o, ray_d) = camera.screen_ray(ndc_x, ndc_y, aspect);
        let Some(hit_pt) =
            self.intersect_axis_drag_plane(camera, ray_o, ray_d, drag.anchor_point, drag.side.axis)
        else {
            return;
        };

        let axis = drag.side.axis;
        let delta = (hit_pt - drag.anchor_point).dot(Vec3::AXES[axis]);
        let min_size = self.grid_step.max(0.125);

        let mut new_min = drag.orig_min;
        let mut new_max = drag.orig_max;
        if drag.side.is_max {
            new_max[axis] = self
                .snap_round(drag.orig_max[axis] + delta)
                .max(drag.orig_min[axis] + min_size);
        } else {
            new_min[axis] = self
                .snap_round(drag.orig_min[axis] + delta)
                .min(drag.orig_max[axis] - min_size);
        }

        let mut changed = false;
        if let Some(b) = level.get_block_mut(drag.block_id) {
            if b.min != new_min || b.max != new_max {
                b.apply_bounds(new_min, new_max);
                changed = true;
            }
        }

        if changed {
            if !drag.undo_pushed {
                self.push_undo(&drag.snapshot);
                if let Some(d) = self.face_drag.as_mut() {
                    d.undo_pushed = true;
                }
            }
            self.mesh_dirty = true;
            self.status_msg = format!(
                "Blok #{}: {:.2} x {:.2} x {:.2} (ścianka {})",
                drag.block_id,
                new_max[0] - new_min[0],
                new_max[1] - new_min[1],
                new_max[2] - new_min[2],
                drag.side.label()
            );
        }
    }

    pub fn end_face_drag(&mut self) {
        if let Some(drag) = self.face_drag.take() {
            if drag.undo_pushed {
                self.status_msg = format!("Zatwierdzono rozmiar bloku #{}", drag.block_id);
            }
        }
    }

    pub fn entity_pos_pair(level: &Level, ent: SelectedEntity) -> Option<([f32; 3], [f32; 3])> {
        match ent {
            SelectedEntity::PlayerSpawn(i) => level.player_spawns.get(i).map(|s| (s.position, [0.0; 3])),
            SelectedEntity::Exit(i) => level.exits.get(i).map(|e| (e.min, e.max)),
            SelectedEntity::Mover(i) => level.movers.get(i).map(|m| (m.min, m.max)),
            SelectedEntity::JumpPad(i) => level.jump_pads.get(i).map(|p| (p.position, [0.0; 3])),
            SelectedEntity::Teleporter(i) => level.teleporters.get(i).map(|t| (t.source, [0.0; 3])),
            SelectedEntity::Enemy(i) => level.enemies.get(i).map(|e| (e.position, [0.0; 3])),
            SelectedEntity::Pickup(i) => level.pickups.get(i).map(|p| (p.position, [0.0; 3])),
            SelectedEntity::Destructible(i) => level.destructibles.get(i).map(|d| (d.position, [0.0; 3])),
            SelectedEntity::Trigger(i) => level.triggers.get(i).map(|t| (t.position, [0.0; 3])),
            SelectedEntity::Light(i) => level.lights.get(i).map(|l| (l.position, [0.0; 3])),
        }
    }

    fn intersect_horizontal_plane(&self, ray_origin: Vec3, ray_dir: Vec3, plane_y: f32) -> Option<Vec3> {
        if ray_dir.y.abs() < 1e-4 {
            return None;
        }
        let t = (plane_y - ray_origin.y) / ray_dir.y;
        if t > 0.0 && t < 300.0 {
            Some(ray_origin + ray_dir * t)
        } else {
            None
        }
    }

    pub fn update_entity_drag(
        &mut self,
        camera: &Camera,
        ndc_x: f32,
        ndc_y: f32,
        aspect: f32,
        level: &mut Level,
    ) {
        let Some(drag) = self.entity_drag.clone() else {
            return;
        };
        let (ray_o, ray_d) = camera.screen_ray(ndc_x, ndc_y, aspect);
        let (dx, dy, dz) = if let Some(axis) = drag.axis_lock {
            let Some(hit_pt) =
                self.intersect_axis_drag_plane(camera, ray_o, ray_d, drag.anchor_xz, axis)
            else {
                return;
            };
            let v = self.snap_round(hit_pt[axis] - drag.anchor_xz[axis]);
            match axis {
                0 => (v, 0.0, 0.0),
                1 => (0.0, v, 0.0),
                _ => (0.0, 0.0, v),
            }
        } else {
            let Some(hit_pt) = self.intersect_horizontal_plane(ray_o, ray_d, drag.anchor_xz.y) else {
                return;
            };
            (
                self.snap_round(hit_pt.x - drag.anchor_xz.x),
                0.0,
                self.snap_round(hit_pt.z - drag.anchor_xz.z),
            )
        };

        if dx.abs() < 1e-4 && dy.abs() < 1e-4 && dz.abs() < 1e-4 && !drag.undo_pushed {
            return;
        }

        if !drag.undo_pushed {
            self.push_undo(&drag.snapshot);
            if let Some(d) = self.entity_drag.as_mut() {
                d.undo_pushed = true;
            }
        }

        let oa = drag.orig_a;
        let ob = drag.orig_b;
        let apply_pt = |p: &mut [f32; 3]| {
            *p = [oa[0] + dx, oa[1] + dy, oa[2] + dz];
        };
        match drag.entity {
            SelectedEntity::PlayerSpawn(i) if i < level.player_spawns.len() => apply_pt(&mut level.player_spawns[i].position),
            SelectedEntity::Exit(i) if i < level.exits.len() => {
                level.exits[i].min = [oa[0] + dx, oa[1] + dy, oa[2] + dz];
                level.exits[i].max = [ob[0] + dx, ob[1] + dy, ob[2] + dz];
            }
            SelectedEntity::Mover(i) if i < level.movers.len() => {
                level.movers[i].min = [oa[0] + dx, oa[1] + dy, oa[2] + dz];
                level.movers[i].max = [ob[0] + dx, ob[1] + dy, ob[2] + dz];
            }
            SelectedEntity::JumpPad(i) if i < level.jump_pads.len() => apply_pt(&mut level.jump_pads[i].position),
            SelectedEntity::Teleporter(i) if i < level.teleporters.len() => apply_pt(&mut level.teleporters[i].source),
            SelectedEntity::Enemy(i) if i < level.enemies.len() => apply_pt(&mut level.enemies[i].position),
            SelectedEntity::Pickup(i) if i < level.pickups.len() => apply_pt(&mut level.pickups[i].position),
            SelectedEntity::Destructible(i) if i < level.destructibles.len() => apply_pt(&mut level.destructibles[i].position),
            SelectedEntity::Trigger(i) if i < level.triggers.len() => apply_pt(&mut level.triggers[i].position),
            SelectedEntity::Light(i) if i < level.lights.len() => apply_pt(&mut level.lights[i].position),
            _ => {}
        }
        self.status_msg = format!(
            "Przesuwanie: {} ({:+.1}, {:+.1}, {:+.1})",
            Self::selected_entity_label(drag.entity),
            dx,
            dy,
            dz
        );
    }

    pub fn end_entity_drag(&mut self) {
        if let Some(drag) = self.entity_drag.take() {
            if drag.undo_pushed {
                self.status_msg = format!(
                    "Przeniesiono: {}",
                    Self::selected_entity_label(drag.entity)
                );
            }
        }
    }

    pub fn update_wall_drag(
        &mut self,
        camera: &Camera,
        ndc_x: f32,
        ndc_y: f32,
        aspect: f32,
    ) {
        let Some(mut drag) = self.wall_drag.clone() else {
            return;
        };
        let (ray_o, ray_d) = camera.screen_ray(ndc_x, ndc_y, aspect);
        let Some(hit_pt) = self.intersect_horizontal_plane(ray_o, ray_d, drag.y0) else {
            return;
        };
        let cx = self.snap_round(hit_pt.x);
        let cz = self.snap_round(hit_pt.z);
        drag.cur_xz = [cx, cz];
        let step = self.grid_step.max(0.25);
        if (cx - drag.press_plane_xz[0]).abs() >= step
            || (cz - drag.press_plane_xz[1]).abs() >= step
        {
            drag.dragging = true;
        }
        let bounds = Self::wall_drag_bounds(&drag, step);
        if drag.dragging {
            self.status_msg = format!(
                "Rysowanie ściany: {:.2} x {:.2} x {:.2} (puść LPM aby postawić)",
                bounds.1[0] - bounds.0[0],
                bounds.1[1] - bounds.0[1],
                bounds.1[2] - bounds.0[2],
            );
        }
        self.wall_drag = Some(drag);
    }

    fn wall_drag_bounds(drag: &WallDragState, step: f32) -> ([f32; 3], [f32; 3]) {
        if !drag.dragging {
            return drag.initial_bounds;
        }
        let x0 = drag.anchor_xz[0].min(drag.cur_xz[0]);
        let mut x1 = drag.anchor_xz[0].max(drag.cur_xz[0]);
        let z0 = drag.anchor_xz[1].min(drag.cur_xz[1]);
        let mut z1 = drag.anchor_xz[1].max(drag.cur_xz[1]);
        if (x1 - x0) < step * 0.5 {
            x1 = x0 + step;
        }
        if (z1 - z0) < step * 0.5 {
            z1 = z0 + step;
        }
        ([x0, drag.y0, z0], [x1, drag.y0 + drag.height, z1])
    }

    pub fn finish_wall_drag(&mut self, level: &mut Level) {
        let Some(drag) = self.wall_drag.take() else {
            return;
        };
        let step = self.grid_step.max(0.25);
        let (min, max) = Self::wall_drag_bounds(&drag, step);
        self.push_undo(level);
        let id = level.add_shaped_block(
            min,
            max,
            self.active_tex,
            self.active_tex,
            self.active_tex,
            self.brush_shape,
        );
        self.select_single_block(id);
        self.mesh_dirty = true;
        self.status_msg = if drag.dragging {
            format!(
                "Postawiono ścianę #{id} ({:.1}×{:.1}×{:.1})",
                max[0] - min[0],
                max[1] - min[1],
                max[2] - min[2],
            )
        } else {
            format!("Dodano {} #{id}", self.brush_shape.label())
        };
    }

    pub fn cancel_face_drag(&mut self, level: &mut Level) -> bool {
        if self.wall_drag.take().is_some() {
            self.status_msg = "Anulowano rysowanie ściany".to_string();
            return true;
        }
        if let Some(drag) = self.entity_drag.take() {
            if drag.undo_pushed {
                *level = drag.snapshot;
                self.undo_stack.pop();
            }
            self.status_msg = "Anulowano przesuwanie encji".to_string();
            return true;
        }
        let Some(drag) = self.face_drag.take() else {
            return false;
        };
        if drag.undo_pushed {
            *level = drag.snapshot;
            self.undo_stack.pop();
            self.mesh_dirty = true;
        }
        self.status_msg = "Anulowano rozciąganie ścianki".to_string();
        true
    }

    pub fn rotate_ramp(&mut self, level: &mut Level) {
        if self.tool == EditorTool::SelectEdit {
            if let Some(sel_id) = self.selected_block {
                if let Some(b) = level.get_block(sel_id).cloned() {
                    self.push_undo(level);
                    if b.shape.is_ramp() && !b.is_rotated() && b.parts.is_empty() {
                        if let Some(bm) = level.get_block_mut(sel_id) {
                            bm.shape = bm.shape.rotate_cw();
                            self.status_msg = format!("Obrócono #{sel_id} -> {}", bm.shape.label());
                        }
                    } else if let Some(bm) = level.get_block_mut(sel_id) {
                        bm.rotation_deg[1] = (bm.rotation_deg[1] + 15.0).rem_euclid(360.0);
                        self.status_msg = format!(
                            "Obrót Y bloku #{sel_id}: {:.0}°",
                            bm.rotation_deg[1]
                        );
                    }
                    self.mesh_dirty = true;
                    return;
                }
            }
        }
        if !self.brush_shape.is_ramp() {
            self.brush_shape = BlockShape::RampPosX;
        } else {
            self.brush_shape = self.brush_shape.rotate_cw();
        }
        self.status_msg = format!("Kształt pędzla: {}", self.brush_shape.label());
    }

    pub fn delete_hovered_or_selected(&mut self, level: &mut Level) {
        if self.tool == EditorTool::SelectEdit && self.selected_entity.is_some() {
            self.remove_selected_entity(level);
            return;
        }
        let multi = self.selected_block_ids();
        if self.tool == EditorTool::SelectEdit && multi.len() > 1 {
            self.push_undo(level);
            let mut removed = 0;
            for id in &multi {
                if level.remove_block(*id).is_some() {
                    removed += 1;
                }
            }
            self.clear_block_selection();
            self.mesh_dirty = true;
            self.status_msg = format!("Usunięto {removed} zaznaczonych brył");
            return;
        }
        let target = match self.tool {
            EditorTool::SelectEdit => self
                .selected_block
                .or_else(|| self.hover_hit.map(|h| h.block_id)),
            _ => self
                .hover_hit
                .map(|h| h.block_id)
                .or(self.selected_block),
        };

        if let Some(id) = target {
            self.push_undo(level);
            if level.remove_block(id).is_some() {
                if self.selected_block == Some(id) || self.selected_blocks.contains(&id) {
                    self.selected_blocks.retain(|&x| x != id);
                    if self.selected_block == Some(id) {
                        self.selected_block = self.selected_blocks.last().copied();
                    }
                }
                self.mesh_dirty = true;
                self.status_msg = format!("Usunięto blok #{id}");
            }
        }
    }

    pub fn build_gizmo_lines(&self, level: &Level) -> Vec<LineVertex> {
        let mut lines = Vec::with_capacity(512);

        // Construction grid at y = grid_y (-16..16 every 2 units)
        let grid_color = [0.28, 0.34, 0.4, 0.45];
        let extent = 16;
        for i in (-extent..=extent).step_by(2) {
            let f = i as f32;
            lines.push(LineVertex {
                position: [f, self.grid_y + 0.005, -extent as f32],
                color: grid_color,
            });
            lines.push(LineVertex {
                position: [f, self.grid_y + 0.005, extent as f32],
                color: grid_color,
            });
            lines.push(LineVertex {
                position: [-extent as f32, self.grid_y + 0.005, f],
                color: grid_color,
            });
            lines.push(LineVertex {
                position: [extent as f32, self.grid_y + 0.005, f],
                color: grid_color,
            });
        }

        // Selected blocks outline (primary + multi-selected) + face-pull highlight
        let push_obb_wire = |lines: &mut Vec<LineVertex>, b: &Block, pad: f32, col: [f32; 4]| {
            if !b.is_rotated() {
                push_wire_box(lines, b.min_vec() - Vec3::splat(pad), b.max_vec() + Vec3::splat(pad), col);
                return;
            }
            let c = b.center();
            let q = b.rotation_quat();
            let lo = b.min_vec() - Vec3::splat(pad);
            let hi = b.max_vec() + Vec3::splat(pad);
            let pts = [
                Vec3::new(lo.x, lo.y, lo.z),
                Vec3::new(hi.x, lo.y, lo.z),
                Vec3::new(hi.x, hi.y, lo.z),
                Vec3::new(lo.x, hi.y, lo.z),
                Vec3::new(lo.x, lo.y, hi.z),
                Vec3::new(hi.x, lo.y, hi.z),
                Vec3::new(hi.x, hi.y, hi.z),
                Vec3::new(lo.x, hi.y, hi.z),
            ]
            .map(|p| (c + q * (p - c)).to_array());
            let edges = [
                (0, 1), (1, 2), (2, 3), (3, 0),
                (4, 5), (5, 6), (6, 7), (7, 4),
                (0, 4), (1, 5), (2, 6), (3, 7),
            ];
            for (a, b_idx) in edges {
                lines.push(LineVertex { position: pts[a], color: col });
                lines.push(LineVertex { position: pts[b_idx], color: col });
            }
        };

        let sel_ids = self.selected_block_ids();
        for &bid in &sel_ids {
            if let Some(b) = level.get_block(bid) {
                let is_primary = self.selected_block == Some(bid);
                let col = if is_primary {
                    [1.0, 0.85, 0.15, 1.0]
                } else {
                    [0.25, 0.9, 1.0, 0.95]
                };
                push_obb_wire(&mut lines, b, 0.015, col);
                if !b.parts.is_empty() {
                    for part in &b.parts {
                        if !b.is_rotated() {
                            push_obb_wire(&mut lines, part, 0.006, [0.95, 0.55, 0.2, 0.65]);
                        }
                    }
                }
                if is_primary {
                    // Draw local 3D XYZ axis gizmo (+ rotation preview ring only while dragging rotation)
                    let c = b.center();
                    let q = b.rotation_quat();
                    let axis_len = 0.95_f32;
                    for (dir, acol) in [
                        (Vec3::X, [1.0, 0.28, 0.28, 1.0]),
                        (Vec3::Y, [0.30, 1.0, 0.40, 1.0]),
                        (Vec3::Z, [0.32, 0.65, 1.0, 1.0]),
                    ] {
                        let tip = c + q * (dir * axis_len);
                        lines.push(LineVertex { position: c.to_array(), color: acol });
                        lines.push(LineVertex { position: tip.to_array(), color: acol });
                    }
                    if self.rotation_preview_active {
                        let half_ext = (b.max_vec() - b.min_vec()) * 0.5;
                        let ring_r = (half_ext.x.max(half_ext.z) * 1.15).max(1.0);
                        let ring_col = [1.0, 0.85, 0.25, 0.85];
                        let segs = 24usize;
                        for si in 0..segs {
                            let a0 = (si as f32 / segs as f32) * std::f32::consts::TAU;
                            let a1 = ((si + 1) as f32 / segs as f32) * std::f32::consts::TAU;
                            let p0 = c + q * Vec3::new(a0.cos() * ring_r, 0.0, a0.sin() * ring_r);
                            let p1 = c + q * Vec3::new(a1.cos() * ring_r, 0.0, a1.sin() * ring_r);
                            lines.push(LineVertex { position: p0.to_array(), color: ring_col });
                            lines.push(LineVertex { position: p1.to_array(), color: ring_col });
                        }
                    }
                }
                if is_primary && !b.is_rotated() {
                    if let Some(drag) = &self.face_drag {
                        if drag.block_id == bid {
                            push_face_highlight(
                                &mut lines,
                                b.min_vec(),
                                b.max_vec(),
                                drag.side.normal(),
                                [0.2, 1.0, 0.9, 1.0],
                            );
                        }
                    } else if self.tool == EditorTool::SelectEdit && sel_ids.len() == 1 {
                        if let Some(hit) = self.hover_hit.filter(|h| h.block_id == bid) {
                            push_face_highlight(
                                &mut lines,
                                b.min_vec(),
                                b.max_vec(),
                                hit.normal,
                                [0.35, 0.9, 1.0, 1.0],
                            );
                        }
                    }
                }
            }
        }

        // Hovered block or placement preview (including live 3D wall drag)
        if let Some(wdrag) = &self.wall_drag {
            let step = self.grid_step.max(0.25);
            let (bmin, bmax) = Self::wall_drag_bounds(wdrag, step);
            push_wire_box(
                &mut lines,
                Vec3::from_array(bmin),
                Vec3::from_array(bmax),
                [0.2, 1.0, 0.55, 1.0],
            );
        } else if self.tool == EditorTool::PlaceBlock
            || self.tool == EditorTool::PlaceMover
            || self.tool == EditorTool::PlaceExit
        {
            if let Some((bmin, bmax)) = self.preview_place_bounds(level) {
                let col = match self.tool {
                    EditorTool::PlaceMover => [0.9, 0.35, 1.0, 0.95],
                    EditorTool::PlaceExit => [0.25, 0.75, 1.0, 0.95],
                    _ => [0.2, 1.0, 0.45, 0.95],
                };
                push_wire_box(
                    &mut lines,
                    Vec3::from_array(bmin),
                    Vec3::from_array(bmax),
                    col,
                );
            }
        } else if let Some(hit) = self.hover_hit {
            let skip_hover_box =
                self.tool == EditorTool::SelectEdit && sel_ids.contains(&hit.block_id);
            if !skip_hover_box {
                if let Some(b) = level.get_block(hit.block_id) {
                    let col = if self.tool == EditorTool::SelectEdit {
                        [0.35, 0.8, 1.0, 0.85]
                    } else {
                        [1.0, 0.4, 0.25, 0.85]
                    };
                    push_obb_wire(&mut lines, b, 0.01, col);
                }
            }
        }

        // Player spawn AABB preview (primary + additional MP spawns)
        let sp = Vec3::from_array(level.player_spawn);
        push_wire_box(
            &mut lines,
            sp + Vec3::new(-0.35, 0.0, -0.35),
            sp + Vec3::new(0.35, 1.8, 0.35),
            [0.2, 0.95, 0.3, 0.9],
        );
        let fwd = Vec3::new(level.player_yaw.sin(), 0.0, -level.player_yaw.cos());
        lines.push(LineVertex {
            position: (sp + Vec3::new(0.0, 1.4, 0.0)).to_array(),
            color: [0.2, 0.95, 0.3, 1.0],
        });
        lines.push(LineVertex {
            position: (sp + Vec3::new(0.0, 1.4, 0.0) + fwd * 1.1).to_array(),
            color: [0.2, 0.95, 0.3, 1.0],
        });
        for (idx_s, extra) in level.player_spawns.iter().enumerate() {
            let ep = Vec3::from_array(extra.position);
            let col = if self.selected_entity == Some(SelectedEntity::PlayerSpawn(idx_s)) {
                [1.0, 1.0, 0.2, 1.0]
            } else {
                match extra.team {
                    1 => [0.95, 0.3, 0.3, 0.95],
                    2 => [0.3, 0.6, 1.0, 0.95],
                    _ => [0.2, 0.9, 0.75, 0.9],
                }
            };
            push_wire_box(
                &mut lines,
                ep + Vec3::new(-0.35, 0.0, -0.35),
                ep + Vec3::new(0.35, 1.8, 0.35),
                col,
            );
            let efwd = Vec3::new(extra.yaw.sin(), 0.0, -extra.yaw.cos());
            lines.push(LineVertex {
                position: (ep + Vec3::new(0.0, 1.4, 0.0)).to_array(),
                color: col,
            });
            lines.push(LineVertex {
                position: (ep + Vec3::new(0.0, 1.4, 0.0) + efwd * 1.1).to_array(),
                color: col,
            });
        }
        for flag in &level.flags {
            let fp = Vec3::from_array(flag.position);
            let col = if flag.team == 1 {
                [1.0, 0.22, 0.22, 1.0]
            } else {
                [0.25, 0.58, 1.0, 1.0]
            };
            push_wire_box(
                &mut lines,
                fp + Vec3::new(-0.4, 0.0, -0.4),
                fp + Vec3::new(0.4, 2.2, 0.4),
                col,
            );
            push_cross_marker(&mut lines, fp + Vec3::new(0.0, 1.9, 0.0), 0.55, [1.0, 0.95, 0.4, 1.0]);
        }

        // Light markers
        for (idx, light) in level.lights.iter().enumerate() {
            let c = if self.selected_entity == Some(SelectedEntity::Light(idx)) {
                [1.0, 1.0, 0.2, 1.0]
            } else {
                [light.color[0], light.color[1], light.color[2], 0.95]
            };
            push_cross_marker(&mut lines, Vec3::from_array(light.position), 0.35, c);
        }

        // Jump Pad launch vectors & selection highlight
        for (idx, pad) in level.jump_pads.iter().enumerate() {
            let p = Vec3::from_array(pad.position);
            let col = if self.selected_entity == Some(SelectedEntity::JumpPad(idx)) {
                [1.0, 1.0, 0.2, 1.0]
            } else {
                [1.0, 0.55, 0.15, 0.95]
            };
            lines.push(LineVertex {
                position: (p + Vec3::Y * 0.25).to_array(),
                color: col,
            });
            lines.push(LineVertex {
                position: (p + Vec3::from_array(pad.velocity) * 0.22).to_array(),
                color: col,
            });
            if self.selected_entity == Some(SelectedEntity::JumpPad(idx)) {
                let r = pad.radius;
                push_wire_box(&mut lines, p - Vec3::new(r, 0.05, r), p + Vec3::new(r, 0.5, r), col);
            }
        }

        // Teleporter source->target link & selection highlight
        for (idx, tp) in level.teleporters.iter().enumerate() {
            let s = Vec3::from_array(tp.source);
            let d = Vec3::from_array(tp.target);
            let col = if self.selected_entity == Some(SelectedEntity::Teleporter(idx)) {
                [1.0, 1.0, 0.2, 1.0]
            } else {
                [0.25, 0.9, 1.0, 0.95]
            };
            lines.push(LineVertex {
                position: (s + Vec3::Y * 0.9).to_array(),
                color: col,
            });
            lines.push(LineVertex {
                position: (d + Vec3::Y * 0.9).to_array(),
                color: col,
            });
            push_cross_marker(&mut lines, d + Vec3::Y * 0.4, 0.35, col);
        }

        // Selected entity highlight box (enemy/pickup/trigger/mover/exit)
        if let Some(sel) = self.selected_entity {
            let yellow = [1.0, 1.0, 0.15, 1.0];
            match sel {
                SelectedEntity::Enemy(i) => {
                    if let Some(e) = level.enemies.get(i) {
                        let p = Vec3::from_array(e.position);
                        push_wire_box(
                            &mut lines,
                            p + Vec3::new(-0.5, 0.0, -0.5),
                            p + Vec3::new(0.5, 1.8, 0.5),
                            yellow,
                        );
                    }
                }
                SelectedEntity::Pickup(i) => {
                    if let Some(p) = level.pickups.get(i) {
                        let c = Vec3::from_array(p.position);
                        push_wire_box(&mut lines, c - Vec3::splat(0.45), c + Vec3::splat(0.45), yellow);
                    }
                }
                SelectedEntity::Destructible(i) => {
                    if let Some(d) = level.destructibles.get(i) {
                        let p = Vec3::from_array(d.position);
                        push_wire_box(
                            &mut lines,
                            p + Vec3::new(-0.48, 0.0, -0.48),
                            p + Vec3::new(0.48, 1.06, 0.48),
                            yellow,
                        );
                    }
                }
                SelectedEntity::Trigger(i) => {
                    if let Some(t) = level.triggers.get(i) {
                        let c = Vec3::from_array(t.position);
                        push_wire_box(&mut lines, c - Vec3::splat(0.4), c + Vec3::splat(0.4), yellow);
                    }
                }
                SelectedEntity::Mover(i) => {
                    if let Some(m) = level.movers.get(i) {
                        push_wire_box(
                            &mut lines,
                            Vec3::from_array(m.min) - Vec3::splat(0.03),
                            Vec3::from_array(m.max) + Vec3::splat(0.03),
                            yellow,
                        );
                    }
                }
                SelectedEntity::Exit(i) => {
                    if let Some(ex) = level.exits.get(i) {
                        push_wire_box(
                            &mut lines,
                            Vec3::from_array(ex.min) - Vec3::splat(0.03),
                            Vec3::from_array(ex.max) + Vec3::splat(0.03),
                            yellow,
                        );
                    }
                }
                SelectedEntity::PlayerSpawn(_)
                | SelectedEntity::Light(_)
                | SelectedEntity::JumpPad(_)
                | SelectedEntity::Teleporter(_) => {}
            }
        }

        lines
    }

    fn ensure_tex_handles(&mut self, ctx: &egui::Context) {
        if !self.tex_entries.is_empty() {
            return;
        }
        for (i, entry) in load_all_textures().into_iter().enumerate() {
            let color_image = egui::ColorImage::from_rgba_unmultiplied(
                [TEX_SIZE as usize, TEX_SIZE as usize],
                &entry.pixels,
            );
            let handle = ctx.load_texture(
                format!("tile_{i}"),
                color_image,
                egui::TextureOptions::NEAREST,
            );
            if !self.tex_group_names.iter().any(|g| g == &entry.group) {
                self.tex_group_names.push(entry.group.clone());
            }
            self.tex_groups.push(entry.group);
            self.tex_entries.push((handle, entry.name, entry.category));
        }
    }

    fn tex_combo_box(&self, ui: &mut egui::Ui, id_salt: &str, current: &mut u32) -> bool {
        let cur_name = self
            .tex_entries
            .get(*current as usize)
            .map(|(_, n, _)| n.as_str())
            .unwrap_or("Tekstura");
        let mut changed = false;
        egui::ComboBox::from_id_salt(id_salt)
            .selected_text(cur_name)
            .show_ui(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(240.0)
                    .show_rows(ui, 22.0, self.tex_entries.len(), |ui, row_range| {
                        for i in row_range {
                            if let Some((h, name, _)) = self.tex_entries.get(i) {
                                ui.horizontal(|ui| {
                                    ui.image((h.id(), egui::vec2(16.0, 16.0)));
                                    if ui.selectable_label(*current == i as u32, name).clicked() {
                                        *current = i as u32;
                                        changed = true;
                                    }
                                });
                            }
                        }
                    });
            });
        changed
    }

    fn draw_selection_properties(
        &mut self,
        ui: &mut egui::Ui,
        level: &mut Level,
        camera_3d: &Camera,
    ) {
        self.rotation_preview_active = false;
        if let Some(sel_ent) = self.selected_entity {
            ui.heading(format!("◆ {}", Self::selected_entity_label(sel_ent)));
            match sel_ent {
                SelectedEntity::PlayerSpawn(i) if i < level.player_spawns.len() => {
                    let s = &mut level.player_spawns[i];
                    ui.label("Pozycja:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            ui.add(egui::DragValue::new(&mut s.position[a]).speed(0.25));
                        }
                    });
                    let mut deg = s.yaw.to_degrees().rem_euclid(360.0);
                    if ui
                        .add(egui::Slider::new(&mut deg, 0.0..=360.0).suffix("°").text("Obrót Y"))
                        .changed()
                    {
                        s.yaw = deg.to_radians();
                    }
                    ui.label("Drużyna (TDM/CTF):");
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut s.team, 0, "Dowolny");
                        ui.selectable_value(&mut s.team, 1, "Czerwoni");
                        ui.selectable_value(&mut s.team, 2, "Niebiescy");
                    });
                }
                SelectedEntity::Light(i) if i < level.lights.len() => {
                    let l = &mut level.lights[i];
                    ui.label("Pozycja:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            ui.add(egui::DragValue::new(&mut l.position[a]).speed(0.25));
                        }
                    });
                    ui.color_edit_button_rgb(&mut l.color);
                    ui.add(egui::Slider::new(&mut l.intensity, 0.1..=6.0).text("Moc"));
                    ui.add(egui::Slider::new(&mut l.radius, 2.0..=32.0).text("Zasięg"));
                }
                SelectedEntity::Enemy(i) if i < level.enemies.len() => {
                    let e = &mut level.enemies[i];
                    for ek in EnemyKind::ALL {
                        ui.selectable_value(&mut e.kind, ek, ek.label());
                    }
                    ui.label("Pozycja:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            ui.add(egui::DragValue::new(&mut e.position[a]).speed(0.25));
                        }
                    });
                    let mut deg = e.yaw.to_degrees().rem_euclid(360.0);
                    if ui
                        .add(egui::Slider::new(&mut deg, 0.0..=360.0).suffix("°").text("Obrót Y"))
                        .changed()
                    {
                        e.yaw = deg.to_radians();
                    }
                }
                SelectedEntity::Pickup(i) if i < level.pickups.len() => {
                    let p = &mut level.pickups[i];
                    for pk in PickupKind::ALL {
                        ui.selectable_value(&mut p.kind, pk, pk.label());
                    }
                    ui.label("Pozycja:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            ui.add(egui::DragValue::new(&mut p.position[a]).speed(0.25));
                        }
                    });
                }
                SelectedEntity::Destructible(i) if i < level.destructibles.len() => {
                    let d = &mut level.destructibles[i];
                    for dk in DestructibleKind::ALL {
                        ui.selectable_value(&mut d.kind, dk, dk.label());
                    }
                    ui.label("Pozycja:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            ui.add(egui::DragValue::new(&mut d.position[a]).speed(0.25));
                        }
                    });
                }
                SelectedEntity::Trigger(i) if i < level.triggers.len() => {
                    let t = &mut level.triggers[i];
                    ui.horizontal(|ui| {
                        ui.label("Tag:");
                        ui.text_edit_singleline(&mut t.target_tag);
                    });
                    for tk in [TriggerKind::UseButton, TriggerKind::TouchZone] {
                        ui.selectable_value(&mut t.kind, tk, tk.label());
                    }
                    ui.checkbox(&mut t.one_shot, "Jednorazowy");
                    ui.label("Pozycja:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            ui.add(egui::DragValue::new(&mut t.position[a]).speed(0.25));
                        }
                    });
                    let mut deg = t.yaw.to_degrees().rem_euclid(360.0);
                    if ui
                        .add(egui::Slider::new(&mut deg, 0.0..=360.0).suffix("°").text("Kierunek przodu"))
                        .changed()
                    {
                        t.yaw = deg.to_radians();
                    }
                    ui.horizontal(|ui| {
                        if ui.button("↺ -90°").clicked() {
                            t.yaw -= std::f32::consts::FRAC_PI_2;
                        }
                        if ui.button("↻ +90°").clicked() {
                            t.yaw += std::f32::consts::FRAC_PI_2;
                        }
                    });
                }
                SelectedEntity::Mover(i) if i < level.movers.len() => {
                    let m = &mut level.movers[i];
                    ui.horizontal(|ui| {
                        ui.label("Typ:");
                        for mk in MoverKind::ALL {
                            ui.selectable_value(&mut m.kind, mk, mk.label());
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Tag:");
                        ui.text_edit_singleline(&mut m.tag);
                    });
                    ui.horizontal(|ui| {
                        ui.label("Wymagany klucz:");
                        ui.selectable_value(&mut m.required_key, None, "Brak");
                        for k in KeyColor::ALL {
                            ui.selectable_value(&mut m.required_key, Some(k), k.label());
                        }
                    });
                    ui.checkbox(&mut m.auto_open, "Otwieraj przy podejściu");
                    ui.add(egui::Slider::new(&mut m.speed, 0.5..=12.0).text("Prędkość"));
                    ui.label("Przesunięcie (X, Y, Z):");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            ui.add(egui::DragValue::new(&mut m.open_offset[a]).speed(0.25));
                        }
                    });
                    ui.label("Tekstury części:");
                    let mut slots = [m.tex_sides, m.tex_top, m.tex_bottom];
                    let labels = ["Boki", "Góra", "Dół"];
                    let mut changed = false;
                    for (si, lbl) in labels.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(*lbl);
                            if self.tex_combo_box(ui, &format!("mover_tex_{i}_{si}"), &mut slots[si]) {
                                changed = true;
                            }
                            if ui.small_button("Aktywna").clicked() {
                                slots[si] = self.active_tex;
                                changed = true;
                            }
                        });
                    }
                    if changed {
                        level.movers[i].tex_sides = slots[0];
                        level.movers[i].tex_top = slots[1];
                        level.movers[i].tex_bottom = slots[2];
                    }
                }
                SelectedEntity::Exit(i) if i < level.exits.len() => {
                    let mut ex = level.exits[i].clone();
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        ui.label("Nazwa:");
                        if ui.text_edit_singleline(&mut ex.name).changed() {
                            changed = true;
                        }
                    });
                    ui.label("Docelowa mapa:");
                    if ui.text_edit_singleline(&mut ex.next_map).changed() {
                        changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label("Wymagany klucz:");
                        if ui.selectable_value(&mut ex.required_key, None, "Brak").clicked() {
                            changed = true;
                        }
                        for k in KeyColor::ALL {
                            if ui.selectable_value(&mut ex.required_key, Some(k), k.label()).clicked() {
                                changed = true;
                            }
                        }
                    });
                    ui.label("Szybki styl portalu:");
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("✦ Kosmiczny").clicked() {
                            ex.tex_base = TextureKind::Obsidian as u32;
                            ex.tex_frame = TextureKind::GothicRune as u32;
                            ex.tex_trim = TextureKind::BrassTrim as u32;
                            ex.tex_core = TextureKind::Slipgate as u32;
                            ex.tex_accent = TextureKind::PlasmaCore as u32;
                            changed = true;
                        }
                        if ui.small_button("◆ Piekielny").clicked() {
                            ex.tex_base = TextureKind::Obsidian as u32;
                            ex.tex_frame = TextureKind::BloodBrick as u32;
                            ex.tex_trim = TextureKind::MagmaCracks as u32;
                            ex.tex_core = TextureKind::CrimsonPortal as u32;
                            ex.tex_accent = TextureKind::Lava as u32;
                            changed = true;
                        }
                        if ui.small_button("★ Złoty").clicked() {
                            ex.tex_base = TextureKind::MarbleVein as u32;
                            ex.tex_frame = TextureKind::CathedralArch as u32;
                            ex.tex_trim = TextureKind::BrassTrim as u32;
                            ex.tex_core = TextureKind::GoldRune as u32;
                            ex.tex_accent = TextureKind::GoldRune as u32;
                            changed = true;
                        }
                        if ui.small_button("❖ Lodowy").clicked() {
                            ex.tex_base = TextureKind::SteelPlates as u32;
                            ex.tex_frame = TextureKind::IceCrystal as u32;
                            ex.tex_trim = TextureKind::NeonTech as u32;
                            ex.tex_core = TextureKind::PlasmaCore as u32;
                            ex.tex_accent = TextureKind::NeonTech as u32;
                            changed = true;
                        }
                    });
                    ui.label("Tekstury części portalu:");
                    let mut slots = [ex.tex_base, ex.tex_frame, ex.tex_trim, ex.tex_core, ex.tex_accent];
                    let labels = ["Podest", "Kolumny", "Nadproże", "Wir", "Kryształy"];
                    for (si, lbl) in labels.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(*lbl);
                            if self.tex_combo_box(ui, &format!("ex_tex_{i}_{si}"), &mut slots[si]) {
                                changed = true;
                            }
                            if ui.small_button("Aktywna").clicked() {
                                slots[si] = self.active_tex;
                                changed = true;
                            }
                        });
                    }
                    if changed {
                        self.push_undo(level);
                        ex.tex_base = slots[0];
                        ex.tex_frame = slots[1];
                        ex.tex_trim = slots[2];
                        ex.tex_core = slots[3];
                        ex.tex_accent = slots[4];
                        level.exits[i] = ex;
                    }
                }
                SelectedEntity::JumpPad(i) if i < level.jump_pads.len() => {
                    let mut pad = level.jump_pads[i].clone();
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        ui.label("Nazwa:");
                        if ui.text_edit_singleline(&mut pad.name).changed() {
                            changed = true;
                        }
                    });
                    ui.label("Pozycja:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            if ui.add(egui::DragValue::new(&mut pad.position[a]).speed(0.25)).changed() {
                                changed = true;
                            }
                        }
                    });
                    ui.label("Prędkość wybicia:");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            if ui.add(egui::DragValue::new(&mut pad.velocity[a]).speed(0.5)).changed() {
                                changed = true;
                            }
                        }
                    });
                    if ui.add(egui::Slider::new(&mut pad.radius, 0.5..=3.0).text("Promień")).changed() {
                        changed = true;
                    }
                    ui.label("Tekstury części:");
                    let mut slots = [pad.tex_sides, pad.tex_top, pad.tex_core];
                    for (si, lbl) in ["Boki", "Góra", "Rdzeń"].iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(*lbl);
                            if self.tex_combo_box(ui, &format!("jp_tex_{i}_{si}"), &mut slots[si]) {
                                changed = true;
                            }
                            if ui.small_button("Aktywna").clicked() {
                                slots[si] = self.active_tex;
                                changed = true;
                            }
                        });
                    }
                    if changed {
                        pad.tex_sides = slots[0];
                        pad.tex_top = slots[1];
                        pad.tex_core = slots[2];
                        level.jump_pads[i] = pad;
                    }
                }
                SelectedEntity::Teleporter(i) if i < level.teleporters.len() => {
                    let mut tp = level.teleporters[i].clone();
                    let mut changed = false;
                    ui.horizontal(|ui| {
                        ui.label("Nazwa:");
                        if ui.text_edit_singleline(&mut tp.name).changed() {
                            changed = true;
                        }
                    });
                    ui.label("Wejście (X, Y, Z):");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            if ui.add(egui::DragValue::new(&mut tp.source[a]).speed(0.25)).changed() {
                                changed = true;
                            }
                        }
                    });
                    ui.label("Wyjście (X, Y, Z):");
                    ui.horizontal(|ui| {
                        for a in 0..3 {
                            if ui.add(egui::DragValue::new(&mut tp.target[a]).speed(0.25)).changed() {
                                changed = true;
                            }
                        }
                    });
                    if ui.button("⊕ Wyjście = pozycja kamery").clicked() {
                        tp.target = camera_3d.position.to_array();
                        tp.target_yaw = camera_3d.yaw;
                        changed = true;
                    }
                    let mut tp_deg = tp.target_yaw.to_degrees().rem_euclid(360.0);
                    if ui
                        .add(
                            egui::Slider::new(&mut tp_deg, 0.0..=360.0)
                                .suffix("°")
                                .text("Kierunek wyjścia"),
                        )
                        .changed()
                    {
                        tp.target_yaw = tp_deg.to_radians();
                        changed = true;
                    }
                    ui.label("Tekstury części:");
                    let mut slots = [tp.tex_base, tp.tex_pillars, tp.tex_core];
                    for (si, lbl) in ["Podstawa", "Pylony", "Wir"].iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(*lbl);
                            if self.tex_combo_box(ui, &format!("tp_tex_{i}_{si}"), &mut slots[si]) {
                                changed = true;
                            }
                            if ui.small_button("Aktywna").clicked() {
                                slots[si] = self.active_tex;
                                changed = true;
                            }
                        });
                    }
                    if changed {
                        tp.tex_base = slots[0];
                        tp.tex_pillars = slots[1];
                        tp.tex_core = slots[2];
                        level.teleporters[i] = tp;
                    }
                }
                _ => {}
            }
            let can_ungroup = matches!(
                sel_ent,
                SelectedEntity::Exit(i) if level.exits.get(i).is_some_and(|e| !e.frame_detached)
            ) || matches!(
                sel_ent,
                SelectedEntity::Teleporter(i) if level.teleporters.get(i).is_some_and(|t| !t.frame_detached)
            ) || matches!(
                sel_ent,
                SelectedEntity::JumpPad(i) if level.jump_pads.get(i).is_some_and(|j| !j.base_detached)
            ) || matches!(sel_ent, SelectedEntity::Mover(_));
            if can_ungroup
                && ui
                    .button("❖ Rozdziel na pojedyncze bryły (Ctrl+U)")
                    .clicked()
            {
                self.ungroup_selected_entity(level);
            }
            ui.horizontal(|ui| {
                if ui.button("⊕ Pokaż (F)").clicked() {
                    self.pending_focus = true;
                }
                if ui.button("↓ Oprzyj (End)").clicked() {
                    self.snap_selected_to_floor(level);
                }
            });
            if ui.button("✕ Usuń zaznaczoną encję (Del)").clicked() {
                self.remove_selected_entity(level);
            }
            return;
        }

        let multi_ids = self.selected_block_ids();
        if multi_ids.len() >= 2 && self.selected_entity.is_none() {
            ui.heading(format!("❖ Zaznaczono {} brył", multi_ids.len()));
            ui.label("Scal lub edytuj wiele obiektów naraz:");
            if ui
                .button("■ Scal w 1 blok / ścianę (Ctrl+M)")
                .on_hover_text("Łączy zaznaczone bryły w jeden prosty blok (AABB) - idealne do ścian!")
                .clicked()
            {
                self.merge_selected_blocks(level, true);
                return;
            }
            if ui
                .button("◇ Scal w grupę / zachowaj kształty (Ctrl+Shift+M)")
                .on_hover_text("Łączy różne kształty i tekstury (np. narożnik, kolumny + łuk) w 1 obiekt grupowy")
                .clicked()
            {
                self.merge_selected_blocks(level, false);
                return;
            }
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("+ Dobierz stykające się").clicked() {
                    self.select_touching_blocks(level);
                }
                if ui.small_button("✦ Pomaluj aktywną").clicked() {
                    self.push_undo(level);
                    for id in &multi_ids {
                        if let Some(b) = level.get_block_mut(*id) {
                            b.set_uniform_tex(self.active_tex);
                        }
                    }
                    self.mesh_dirty = true;
                    self.status_msg = format!("Pomalowano {} brył", multi_ids.len());
                }
            });
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("↑ Wyrównaj górę").clicked() {
                    let top_y = multi_ids
                        .iter()
                        .filter_map(|id| level.get_block(*id).map(|b| b.max[1]))
                        .fold(f32::MIN, f32::max);
                    if top_y > f32::MIN {
                        self.push_undo(level);
                        for id in &multi_ids {
                            if let Some(b) = level.get_block_mut(*id) {
                                let mut nmax = b.max;
                                nmax[1] = top_y.max(b.min[1] + 0.125);
                                b.apply_bounds(b.min, nmax);
                            }
                        }
                        self.mesh_dirty = true;
                    }
                }
                if ui.small_button("↓ Wyrównaj dół").clicked() {
                    let bot_y = multi_ids
                        .iter()
                        .filter_map(|id| level.get_block(*id).map(|b| b.min[1]))
                        .fold(f32::MAX, f32::min);
                    if bot_y < f32::MAX {
                        self.push_undo(level);
                        for id in &multi_ids {
                            if let Some(b) = level.get_block_mut(*id) {
                                let mut nmin = b.min;
                                nmin[1] = bot_y.min(b.max[1] - 0.125);
                                b.apply_bounds(nmin, b.max);
                            }
                        }
                        self.mesh_dirty = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Duplikuj (Ctrl+D)").clicked() {
                    self.duplicate_selected_block(level);
                }
                if ui.button("✕ Usuń zaznaczone").clicked() {
                    self.delete_hovered_or_selected(level);
                }
            });
            if ui.button("× Odznacz wszystkie").clicked() {
                self.clear_block_selection();
            }
            return;
        }

        if let Some(sel_id) = self.selected_block {
            if let Some(idx) = level.blocks.iter().position(|b| b.id == sel_id) {
                let mut block_copy = level.blocks[idx].clone();
                let mut changed = false;
                let title = if !block_copy.parts.is_empty() {
                    let name = if block_copy.name.is_empty() {
                        format!("Grupa ({} części)", block_copy.parts.len())
                    } else {
                        block_copy.name.clone()
                    };
                    format!("◇ {name} (#{sel_id})")
                } else if block_copy.name.is_empty() {
                    format!("◆ Blok #{sel_id}")
                } else {
                    format!("◆ {} (#{sel_id})", block_copy.name)
                };
                ui.heading(title);
                if block_copy.is_group() {
                    ui.colored_label(
                        egui::Color32::from_rgb(130, 220, 255),
                        format!("Obiekt scalony z {} części", block_copy.parts.len()),
                    );
                    if ui.button("❖ Rozdziel grupę (Ctrl+U)").clicked() {
                        self.ungroup_selected_entity(level);
                        return;
                    }
                } else if ui
                    .button("+ Zaznacz stykające się (do scalenia)")
                    .clicked()
                {
                    self.select_touching_blocks(level);
                    return;
                }

                ui.horizontal(|ui| {
                    ui.label("Nazwa:");
                    if ui.text_edit_singleline(&mut block_copy.name).changed() {
                        changed = true;
                    }
                });

                ui.label("Min (X, Y, Z):");
                let mut bounds_changed = false;
                let mut continuous_changed = false;
                let mut continuous_stopped = false;
                fn track_resp(
                    pending_undo: &mut Option<Level>,
                    level_before: &Level,
                    resp: &egui::Response,
                    discrete_changed: &mut bool,
                    cont_changed: &mut bool,
                    cont_stopped: &mut bool,
                ) {
                    if (resp.drag_started() || resp.gained_focus()) && pending_undo.is_none() {
                        *pending_undo = Some(level_before.clone());
                    }
                    if resp.drag_stopped() || resp.lost_focus() {
                        *cont_stopped = true;
                    }
                    if resp.changed() {
                        if resp.dragged() || resp.has_focus() || pending_undo.is_some() {
                            *cont_changed = true;
                        } else {
                            *discrete_changed = true;
                        }
                    }
                }
                ui.horizontal(|ui| {
                    for a in 0..3 {
                        let resp = ui.add(
                            egui::DragValue::new(&mut block_copy.min[a])
                                .speed(self.grid_step * 0.25),
                        );
                        if resp.changed() {
                            bounds_changed = true;
                        }
                        track_resp(
                            &mut self.pending_inspector_undo,
                            level,
                            &resp,
                            &mut changed,
                            &mut continuous_changed,
                            &mut continuous_stopped,
                        );
                    }
                });

                ui.label("Max (X, Y, Z):");
                ui.horizontal(|ui| {
                    for a in 0..3 {
                        let resp = ui.add(
                            egui::DragValue::new(&mut block_copy.max[a])
                                .speed(self.grid_step * 0.25),
                        );
                        if resp.changed() {
                            bounds_changed = true;
                        }
                        track_resp(
                            &mut self.pending_inspector_undo,
                            level,
                            &resp,
                            &mut changed,
                            &mut continuous_changed,
                            &mut continuous_stopped,
                        );
                    }
                });

                    ui.label("Rotacja X / Y / Z (°):");
                    for (axis_i, (axis_lbl, col)) in [
                        ("Oś X", egui::Color32::from_rgb(245, 95, 95)),
                        ("Oś Y", egui::Color32::from_rgb(100, 235, 115)),
                        ("Oś Z", egui::Color32::from_rgb(95, 165, 255)),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        ui.horizontal(|ui| {
                            ui.colored_label(col, axis_lbl);
                            let resp = ui.add(
                                egui::Slider::new(&mut block_copy.rotation_deg[axis_i], -180.0..=180.0)
                                    .step_by(1.0)
                                    .suffix("°"),
                            );
                            if resp.dragged() {
                                self.rotation_preview_active = true;
                                if resp.changed() {
                                    self.status_msg = format!(
                                        "Podgląd obrotu {axis_lbl}: {:.0}° (puść mysz aby zatwierdzić)",
                                        block_copy.rotation_deg[axis_i]
                                    );
                                }
                            }
                            track_resp(
                                &mut self.pending_inspector_undo,
                                level,
                                &resp,
                                &mut changed,
                                &mut continuous_changed,
                                &mut continuous_stopped,
                            );
                        });
                        ui.horizontal(|ui| {
                            for (lbl, delta) in [("-90°", -90.0_f32), ("-15°", -15.0), ("+15°", 15.0), ("+90°", 90.0)] {
                                if ui.small_button(lbl).clicked() {
                                    let mut v = block_copy.rotation_deg[axis_i] + delta;
                                    while v > 180.0 { v -= 360.0; }
                                    while v < -180.0 { v += 360.0; }
                                    block_copy.rotation_deg[axis_i] = v;
                                    changed = true;
                                }
                            }
                            if ui.small_button("0°").clicked() {
                                block_copy.rotation_deg[axis_i] = 0.0;
                                changed = true;
                            }
                        });
                    }
                    if block_copy.is_rotated() && ui.small_button("↺ Wyzeruj rotację (X=Y=Z=0°)").clicked() {
                        block_copy.rotation_deg = [0.0, 0.0, 0.0];
                        changed = true;
                    }

                if block_copy.parts.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label("Kształt:");
                        egui::ComboBox::from_id_salt("sel_block_shape")
                            .selected_text(block_copy.shape.label())
                            .show_ui(ui, |ui| {
                                for s in BlockShape::ALL {
                                    if ui
                                        .selectable_value(&mut block_copy.shape, s, s.label())
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                        if block_copy.shape.is_ramp() && ui.button("↻ (R)").clicked() {
                            block_copy.shape = block_copy.shape.rotate_cw();
                            changed = true;
                        }
                    });
                }

                ui.separator();
                ui.label("Tekstura całego bloku / elementów:");
                let mut all_tex = block_copy.tex_sides;
                if self.tex_combo_box(ui, &format!("blk_all_tex_{sel_id}"), &mut all_tex) {
                    block_copy.set_uniform_tex(all_tex);
                    changed = true;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Aktywna (Wszystkie)").clicked() {
                        block_copy.set_uniform_tex(self.active_tex);
                        changed = true;
                    }
                    if ui.small_button("Boki").clicked() {
                        block_copy.tex_sides = self.active_tex;
                        block_copy.tex_per_face = None;
                        for p in &mut block_copy.parts {
                            p.tex_sides = self.active_tex;
                            p.tex_per_face = None;
                        }
                        changed = true;
                    }
                    if ui.small_button("Góra").clicked() {
                        block_copy.tex_top = self.active_tex;
                        block_copy.tex_per_face = None;
                        for p in &mut block_copy.parts {
                            p.tex_top = self.active_tex;
                            p.tex_per_face = None;
                        }
                        changed = true;
                    }
                });
                if block_copy.parts.is_empty() && block_copy.shape == BlockShape::Box {
                    ui.label("Osobna ścianka (aktywną lub T):");
                    ui.horizontal_wrapped(|ui| {
                        for (fi, flabel) in
                            [(0, "+Z"), (1, "-Z"), (2, "+X"), (3, "-X"), (4, "+Y"), (5, "-Y")]
                        {
                            if ui.small_button(flabel).clicked() {
                                block_copy.set_face_tex(fi, self.active_tex);
                                changed = true;
                            }
                        }
                    });
                }

                ui.separator();
                ui.label("Powtarzalność tekstury (Skala UV):");
                ui.small("<1.0 = rozciągnięta  |  >1.0 = więcej kafelków");
                let mut uni_scale = (block_copy.tex_scale[0] + block_copy.tex_scale[1]) * 0.5;
                let mut tex_scale_changed = false;
                let resp_uni = ui.add(
                    egui::Slider::new(&mut uni_scale, 0.1..=8.0)
                        .logarithmic(true)
                        .suffix("×")
                        .text("Kafelki"),
                );
                if resp_uni.changed() {
                    block_copy.set_tex_scale([uni_scale, uni_scale]);
                    tex_scale_changed = true;
                }
                track_resp(
                    &mut self.pending_inspector_undo,
                    level,
                    &resp_uni,
                    &mut changed,
                    &mut continuous_changed,
                    &mut continuous_stopped,
                );
                ui.horizontal(|ui| {
                    ui.label("U / V:");
                    for axis in 0..2 {
                        let resp_uv = ui.add(
                            egui::DragValue::new(&mut block_copy.tex_scale[axis])
                                .speed(0.05)
                                .range(0.05..=16.0)
                                .suffix("×"),
                        );
                        if resp_uv.changed() {
                            tex_scale_changed = true;
                        }
                        track_resp(
                            &mut self.pending_inspector_undo,
                            level,
                            &resp_uv,
                            &mut changed,
                            &mut continuous_changed,
                            &mut continuous_stopped,
                        );
                    }
                    if tex_scale_changed {
                        block_copy.set_tex_scale(block_copy.tex_scale);
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for preset in [0.25_f32, 0.5, 1.0, 2.0, 4.0] {
                        if ui.small_button(format!("{preset}×")).clicked() {
                            block_copy.set_tex_scale([preset, preset]);
                            changed = true;
                        }
                    }
                });

                if changed || continuous_changed {
                    if changed && !continuous_changed {
                        self.push_undo(level);
                    }
                    let target_min = block_copy.min;
                    let target_max = block_copy.max;
                    let mut updated = level.blocks[idx].clone();
                    updated.name = block_copy.name;
                    updated.shape = block_copy.shape;
                    updated.rotation_deg = block_copy.rotation_deg;
                    updated.tex_sides = block_copy.tex_sides;
                    updated.tex_top = block_copy.tex_top;
                    updated.tex_bottom = block_copy.tex_bottom;
                    updated.tex_per_face = block_copy.tex_per_face;
                    updated.tex_scale = block_copy.tex_scale;
                    updated.parts = block_copy.parts;
                    if bounds_changed {
                        updated.apply_bounds(target_min, target_max);
                    }
                    level.blocks[idx] = updated;
                    self.mesh_dirty = true;
                }
                if continuous_stopped {
                    if let Some(snap) = self.pending_inspector_undo.take() {
                        self.push_undo(&snap);
                        self.status_msg = format!("Zatwierdzono zmiany bloku #{sel_id}");
                    }
                }

                ui.horizontal(|ui| {
                    if ui.button("⊕ Pokaż (F)").clicked() {
                        self.pending_focus = true;
                    }
                    if ui.button("↓ Oprzyj (End)").clicked() {
                        self.snap_selected_to_floor(level);
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("Duplikuj (Ctrl+D)").clicked() {
                        self.duplicate_selected_block(level);
                    }
                    if ui.small_button("+X").on_hover_text("Powiel stykająco w osi +X").clicked() {
                        self.duplicate_selected_along(level, 0);
                    }
                    if ui.small_button("+Y").on_hover_text("Powiel stykająco w górę (+Y)").clicked() {
                        self.duplicate_selected_along(level, 1);
                    }
                    if ui.small_button("+Z").on_hover_text("Powiel stykająco w osi +Z").clicked() {
                        self.duplicate_selected_along(level, 2);
                    }
                });
                if ui.button("✕ Usuń (Del)").clicked() {
                    self.push_undo(level);
                    level.remove_block(sel_id);
                    self.clear_block_selection();
                    self.mesh_dirty = true;
                }
            }
        } else {
            ui.weak("Zaznacz obiekt w 3D (Shift+LPM: wiele), 2D lub w Eksploratorze powyżej.");
        }
    }

    pub fn draw_ui(
        &mut self,
        ctx: &egui::Context,
        level: &mut Level,
        camera_3d: &Camera,
        retro_res: &mut RetroResolution,
        dither: &mut bool,
        fps: f32,
        offscreen_dims: (u32, u32),
    ) -> (EditorCommand, Option<egui::Rect>) {
        self.ensure_tex_handles(ctx);
        // Safety commit if mouse button released outside slider widget
        if self.pending_inspector_undo.is_some()
            && !ctx.input(|i| i.pointer.primary_down())
            && !ctx.wants_keyboard_input()
        {
            if let Some(snap) = self.pending_inspector_undo.take() {
                self.push_undo(&snap);
            }
        }
        let mut cmd = EditorCommand::None;

        egui::TopBottomPanel::top("editor_top_bar").show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("GIERTKA EDYTOR");
                ui.separator();

                if ui.button("▶ Graj ze spawnu (F5)").clicked() {
                    cmd = EditorCommand::StartPlay { from_camera: false };
                }
                if ui.button("▶ Graj stąd (F6)").clicked() {
                    cmd = EditorCommand::StartPlay { from_camera: true };
                }
                if ui.button("☰ Menu").clicked() {
                    cmd = EditorCommand::BackToMenu;
                }
                ui.separator();

                ui.label("Widok:");
                for vm in [
                    EditorViewMode::View3D,
                    EditorViewMode::TopDown2D,
                    EditorViewMode::Side2D,
                    EditorViewMode::Split,
                    EditorViewMode::HammerQuad,
                ] {
                    ui.selectable_value(&mut self.view_mode, vm, vm.label());
                }
                ui.toggle_value(&mut self.show_explorer, "❖ Eksplorator");
                ui.separator();

                if ui.button("★ Zapisz").clicked() {
                    let clean = self.level_name_input.trim();
                    if !clean.is_empty() {
                        let fname = if clean.ends_with(".json") {
                            clean.to_string()
                        } else {
                            format!("{clean}.json")
                        };
                        self.level_path = PathBuf::from("assets/levels").join(fname);
                    }
                    cmd = EditorCommand::SaveLevel;
                }
                ui.add(
                    egui::TextEdit::singleline(&mut self.level_name_input)
                        .desired_width(90.0)
                        .hint_text("nazwa_mapy"),
                );

                egui::ComboBox::from_id_salt("map_picker")
                    .selected_text("☰ Mapy")
                    .show_ui(ui, |ui| {
                        if ui.button("+ Nowa pusta mapa").clicked() {
                            cmd = EditorCommand::NewEmptyLevel;
                        }
                        if ui.button("↺ Arena startowa").clicked() {
                            cmd = EditorCommand::ResetArena;
                        }
                        ui.separator();
                        for map_path in self.available_maps.clone() {
                            let label = map_path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .unwrap_or("mapa");
                            if ui.button(label).clicked() {
                                cmd = EditorCommand::LoadLevel(map_path);
                            }
                        }
                    });
                ui.separator();

                if ui
                    .add_enabled(!self.undo_stack.is_empty(), egui::Button::new("↶ Cofnij"))
                    .clicked()
                {
                    self.undo(level);
                }
                if ui
                    .add_enabled(!self.redo_stack.is_empty(), egui::Button::new("↷ Ponów"))
                    .clicked()
                {
                    self.redo(level);
                }
                ui.separator();

                egui::ComboBox::from_id_salt("retro_res")
                    .selected_text(retro_res.label())
                    .show_ui(ui, |ui| {
                        for r in RetroResolution::ALL {
                            ui.selectable_value(retro_res, r, r.label());
                        }
                    });

                ui.checkbox(dither, "Dithering");
                ui.separator();
                ui.label("Czas:");
                if ui.selectable_label((level.time_hour - 13.0).abs() < 2.0, "☼ Dzień").clicked() {
                    self.push_undo(level);
                    level.time_hour = 13.0;
                }
                if ui.selectable_label((level.time_hour - 20.0).abs() < 1.0, "★ Zmierzch").clicked() {
                    self.push_undo(level);
                    level.time_hour = 20.0;
                }
                if ui.selectable_label(level.time_hour >= 22.0 || level.time_hour <= 4.0, "☾ Noc").clicked() {
                    self.push_undo(level);
                    level.time_hour = 0.5;
                }
                ui.separator();
                ui.label(format!(
                    "{:.0} FPS | {}x{} | Bloki: {}",
                    fps,
                    offscreen_dims.0,
                    offscreen_dims.1,
                    level.blocks.len()
                ));
            });
        });

        egui::SidePanel::left("editor_sidebar")
            .default_width(250.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.heading("Narzędzia");
                    for t in [
                        EditorTool::PlaceBlock,
                        EditorTool::SelectEdit,
                        EditorTool::PlaceLight,
                        EditorTool::SetSpawn,
                        EditorTool::PlaceMover,
                        EditorTool::PlaceTrigger,
                        EditorTool::PlaceEnemy,
                        EditorTool::PlacePickup,
                        EditorTool::PlaceExit,
                        EditorTool::PlaceJumpPad,
                        EditorTool::PlaceTeleporter,
                        EditorTool::PlaceDestructible,
                    ] {
                        ui.selectable_value(&mut self.tool, t, t.label());
                    }

                    ui.separator();
                    ui.heading("Czas dnia / Niebo");
                    let pre_time = level.clone();
                    let time_resp = ui.add(
                        egui::Slider::new(&mut level.time_hour, 0.0..=24.0)
                            .step_by(0.25)
                            .text("Godzina"),
                    );
                    if time_resp.drag_started() && self.pending_inspector_undo.is_none() {
                        self.pending_inspector_undo = Some(pre_time);
                    }
                    if time_resp.drag_stopped() {
                        if let Some(snap) = self.pending_inspector_undo.take() {
                            self.push_undo(&snap);
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        for (label, hour) in [
                            ("☼ Świt", 6.0_f32),
                            ("☀ Dzień", 13.0),
                            ("★ Zachód", 18.5),
                            ("☆ Zmierzch", 20.0),
                            ("☾ Noc", 0.5),
                        ] {
                            if ui
                                .selectable_label((level.time_hour - hour).abs() < 0.8, label)
                                .clicked()
                            {
                                self.push_undo(level);
                                level.time_hour = hour;
                            }
                        }
                    });

                    ui.separator();
                    ui.heading("Siatka i Pędzel");
                    ui.horizontal(|ui| {
                        ui.label("Krok siatki:");
                        for step in [0.25_f32, 0.5, 1.0, 2.0] {
                            if ui
                                .selectable_label((self.grid_step - step).abs() < 0.01, format!("{step}"))
                                .clicked()
                            {
                                self.grid_step = step;
                            }
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Poziom Y:");
                        ui.add(egui::DragValue::new(&mut self.grid_y).speed(0.25));
                        if ui.button("-").clicked() {
                            self.grid_y -= self.grid_step;
                        }
                        if ui.button("+").clicked() {
                            self.grid_y += self.grid_step;
                        }
                    });

                    ui.label("Rozmiar nowego bloku (X, Y, Z):");
                    ui.horizontal(|ui| {
                        for axis in 0..3 {
                            ui.add(
                                egui::DragValue::new(&mut self.brush_size[axis])
                                    .speed(0.25)
                                    .range(0.25..=32.0),
                            );
                        }
                    });
                    ui.horizontal_wrapped(|ui| {
                        for (lbl, sz) in [
                            ("1×1", [1.0, 1.0, 1.0]),
                            ("■ Ściana 4×3", [4.0, 3.0, 1.0]),
                            ("■ Ściana Z", [1.0, 3.0, 4.0]),
                            ("▬ Podłoga 4×4", [4.0, 0.5, 4.0]),
                            ("▮ Kolumna", [1.0, 4.0, 1.0]),
                        ] {
                            if ui.small_button(lbl).clicked() {
                                self.brush_size = sz;
                                self.brush_shape = BlockShape::Box;
                                self.tool = EditorTool::PlaceBlock;
                            }
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Kształt:");
                        egui::ComboBox::from_id_salt("brush_shape")
                            .selected_text(self.brush_shape.label())
                            .show_ui(ui, |ui| {
                                for s in BlockShape::ALL {
                                    ui.selectable_value(&mut self.brush_shape, s, s.label());
                                }
                            });
                    });

                    ui.separator();
                    ui.heading(format!("Tekstury ({})", self.tex_entries.len()));
                    if let Some((handle, name, _)) = self.tex_entries.get(self.active_tex as usize) {
                        let grp = self
                            .tex_groups
                            .get(self.active_tex as usize)
                            .map(String::as_str)
                            .unwrap_or("");
                        ui.horizontal(|ui| {
                            ui.image((handle.id(), egui::vec2(28.0, 28.0)));
                            ui.vertical(|ui| {
                                ui.strong(format!("{name} (#{})", self.active_tex));
                                if !grp.is_empty() {
                                    ui.small(grp);
                                }
                            });
                        });
                    }
                    ui.horizontal(|ui| {
                        let sel_label = if self.tex_selected_group.is_empty() {
                            "Wszystkie pakiety".to_string()
                        } else {
                            self.tex_selected_group.clone()
                        };
                        egui::ComboBox::from_id_salt("tex_group_filter")
                            .width(155.0)
                            .selected_text(sel_label)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.tex_selected_group,
                                    String::new(),
                                    format!("Wszystkie ({})", self.tex_entries.len()),
                                );
                                for grp in &self.tex_group_names {
                                    let count =
                                        self.tex_groups.iter().filter(|g| *g == grp).count();
                                    ui.selectable_value(
                                        &mut self.tex_selected_group,
                                        grp.clone(),
                                        format!("{grp} ({count})"),
                                    );
                                }
                            });
                    });
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.tex_filter)
                                .hint_text("Szukaj tekstury...")
                                .desired_width(165.0),
                        );
                        if !self.tex_filter.is_empty() && ui.small_button("✕").clicked() {
                            self.tex_filter.clear();
                        }
                    });
                    let q_lower = self.tex_filter.trim().to_ascii_lowercase();
                    let filtered_indices: Vec<usize> = self
                        .tex_entries
                        .iter()
                        .enumerate()
                        .filter(|(i, (_, name, _))| {
                            let group_ok = self.tex_selected_group.is_empty()
                                || self
                                    .tex_groups
                                    .get(*i)
                                    .is_some_and(|g| g == &self.tex_selected_group);
                            let name_ok = q_lower.is_empty()
                                || name.to_ascii_lowercase().contains(&q_lower);
                            group_ok && name_ok
                        })
                        .map(|(i, _)| i)
                        .collect();
                    ui.small(format!("Pasujących: {}", filtered_indices.len()));
                    let row_count = filtered_indices.len().div_ceil(2);
                    egui::ScrollArea::vertical()
                        .id_salt("tex_browser_scroll")
                        .max_height(260.0)
                        .auto_shrink([false, false])
                        .show_rows(ui, 32.0, row_count, |ui, row_range| {
                            for r in row_range {
                                ui.horizontal(|ui| {
                                    for c in 0..2 {
                                        let slot = r * 2 + c;
                                        let Some(&idx) = filtered_indices.get(slot) else {
                                            continue;
                                        };
                                        let (handle, name, _) = &self.tex_entries[idx];
                                        let grp = self
                                            .tex_groups
                                            .get(idx)
                                            .map(String::as_str)
                                            .unwrap_or("");
                                        let selected = self.active_tex == idx as u32;
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(108.0, 30.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.image((handle.id(), egui::vec2(26.0, 26.0)));
                                                let resp = ui
                                                    .add(egui::SelectableLabel::new(selected, name))
                                                    .on_hover_text(format!("{name} (#{idx}) [{grp}]"));
                                                if resp.clicked() {
                                                    self.active_tex = idx as u32;
                                                }
                                            },
                                        );
                                    }
                                });
                            }
                        });

                    ui.separator();
                    if self.tool == EditorTool::PlaceLight {
                        ui.heading("Nowe światło");
                        ui.color_edit_button_rgb(&mut self.new_light_color);
                        ui.add(
                            egui::Slider::new(&mut self.new_light_intensity, 0.2..=5.0)
                                .text("Moc"),
                        );
                        ui.add(
                            egui::Slider::new(&mut self.new_light_radius, 2.0..=32.0)
                                .text("Zasięg"),
                        );
                    } else if self.tool == EditorTool::PlaceMover {
                        ui.heading("Nowe Drzwi / Winda / Pułapka");
                        ui.horizontal_wrapped(|ui| {
                            for mk in MoverKind::ALL {
                                ui.selectable_value(&mut self.new_mover_kind, mk, mk.label());
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Tag:");
                            ui.text_edit_singleline(&mut self.new_mover_tag);
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Klucz:");
                            ui.selectable_value(&mut self.new_mover_key, None, "Brak");
                            for k in KeyColor::ALL {
                                ui.selectable_value(&mut self.new_mover_key, Some(k), k.label());
                            }
                        });
                        ui.checkbox(&mut self.new_mover_auto, "Otwieraj przy podejściu");
                        ui.label("Przesunięcie otwarcia (X, Y, Z):");
                        ui.horizontal(|ui| {
                            for a in 0..3 {
                                ui.add(egui::DragValue::new(&mut self.new_mover_offset[a]).speed(0.25));
                            }
                        });
                    } else if self.tool == EditorTool::PlaceTrigger {
                        ui.heading("Nowy Przycisk / Trigger");
                        ui.horizontal(|ui| {
                            ui.selectable_value(
                                &mut self.new_trigger_kind,
                                TriggerKind::UseButton,
                                "Przycisk (E)",
                            );
                            ui.selectable_value(
                                &mut self.new_trigger_kind,
                                TriggerKind::TouchZone,
                                "Strefa",
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label("Cel (tag):");
                            ui.text_edit_singleline(&mut self.new_trigger_tag);
                        });
                    } else if self.tool == EditorTool::PlaceEnemy {
                        ui.heading("Nowy Przeciwnik");
                        for ek in EnemyKind::ALL {
                            ui.selectable_value(&mut self.new_enemy_kind, ek, ek.label());
                        }
                    } else if self.tool == EditorTool::PlacePickup {
                        ui.heading("Nowy Przedmiot / Klucz / Buff");
                        for pk in PickupKind::ALL {
                            ui.selectable_value(&mut self.new_pickup_kind, pk, pk.label());
                        }
                    } else if self.tool == EditorTool::PlaceExit {
                        ui.heading("Portal zmiany poziomu");
                        ui.label("Docelowa mapa:");
                        ui.text_edit_singleline(&mut self.new_exit_next_map);
                        egui::ComboBox::from_id_salt("exit_map_pick")
                            .selected_text("Wybierz z zapisanych...")
                            .show_ui(ui, |ui| {
                                for map_path in &self.available_maps {
                                    if let Some(fname) = map_path.file_name().and_then(|s| s.to_str()) {
                                        if ui.button(fname).clicked() {
                                            self.new_exit_next_map = fname.to_string();
                                        }
                                    }
                                }
                            });
                    } else if self.tool == EditorTool::PlaceJumpPad {
                        ui.heading("Nowy Jump Pad");
                        ui.label("Prędkość wybicia (X, Y, Z):");
                        ui.horizontal(|ui| {
                            for a in 0..3 {
                                ui.add(egui::DragValue::new(&mut self.new_jump_pad_vel[a]).speed(0.5));
                            }
                        });
                        ui.add(
                            egui::Slider::new(&mut self.new_jump_pad_radius, 0.5..=3.0)
                                .text("Promień"),
                        );
                    } else if self.tool == EditorTool::PlaceTeleporter {
                        ui.heading("Nowy Teleporter");
                        ui.label("Cel teleportacji (X, Y, Z):");
                        ui.horizontal(|ui| {
                            for a in 0..3 {
                                ui.add(egui::DragValue::new(&mut self.new_teleporter_target[a]).speed(0.25));
                            }
                        });
                        if ui.button("⊕ Ustaw cel z pozycji kamery").clicked() {
                            self.new_teleporter_target = camera_3d.position.to_array();
                            self.new_teleporter_yaw = camera_3d.yaw;
                        }
                        ui.add(
                            egui::Slider::new(&mut self.new_teleporter_yaw, -std::f32::consts::PI..=std::f32::consts::PI)
                                .text("Kierunek po skoku"),
                        );
                    } else if self.tool == EditorTool::SetSpawn {
                        ui.heading("Spawn gracza & Flagi CTF");
                        ui.radio_value(
                            &mut self.new_spawn_add_extra,
                            true,
                            "Dodaj kolejny spawn MP (+)",
                        );
                        ui.radio_value(
                            &mut self.new_spawn_add_extra,
                            false,
                            "Przesuń główny spawn (#1)",
                        );
                        if self.new_spawn_add_extra {
                            ui.label("Drużyna nowego spawnu:");
                            ui.horizontal(|ui| {
                                ui.selectable_value(&mut self.new_spawn_team, 0, "Dowolna");
                                ui.selectable_value(&mut self.new_spawn_team, 1, "Czerwoni");
                                ui.selectable_value(&mut self.new_spawn_team, 2, "Niebiescy");
                            });
                        }
                        ui.label(format!(
                            "Spawny na mapie: {} (1 główny + {} dod.)",
                            level.player_spawns.len() + 1,
                            level.player_spawns.len()
                        ));
                        ui.separator();
                        ui.strong(format!("Flagi CTF na mapie ({}):", level.flags.len()));
                        ui.horizontal(|ui| {
                            if ui.button("+ Flaga Czerwona").clicked() {
                                self.push_undo(level);
                                let id = level.alloc_id();
                                let pos = camera_3d.position + camera_3d.forward_flat() * 2.5;
                                level.flags.retain(|f| f.team != 1);
                                level.flags.push(crate::level::FlagSpawn {
                                    id,
                                    team: 1,
                                    position: [pos.x, self.grid_y + 0.05, pos.z],
                                });
                            }
                            if ui.button("+ Flaga Niebieska").clicked() {
                                self.push_undo(level);
                                let id = level.alloc_id();
                                let pos = camera_3d.position + camera_3d.forward_flat() * 2.5;
                                level.flags.retain(|f| f.team != 2);
                                level.flags.push(crate::level::FlagSpawn {
                                    id,
                                    team: 2,
                                    position: [pos.x, self.grid_y + 0.05, pos.z],
                                });
                            }
                        });
                        let mut del_flag: Option<usize> = None;
                        for (fi, f) in level.flags.iter_mut().enumerate() {
                            ui.horizontal(|ui| {
                                ui.label(if f.team == 1 { "⚑ Red" } else { "⚑ Blue" });
                                for a in 0..3 {
                                    ui.add(egui::DragValue::new(&mut f.position[a]).speed(0.2));
                                }
                                if ui.small_button("×").clicked() {
                                    del_flag = Some(fi);
                                }
                            });
                        }
                        if let Some(fi) = del_flag {
                            self.push_undo(level);
                            level.flags.remove(fi);
                        }
                    } else if self.tool == EditorTool::PlaceDestructible {
                        ui.heading("Nowa Skrzynka / Beczka");
                        for dk in DestructibleKind::ALL {
                            ui.selectable_value(&mut self.new_destructible_kind, dk, dk.label());
                        }
                    }

                    ui.separator();
                    egui::CollapsingHeader::new("▲ Generatory (Schody / Okrąg)")
                        .default_open(false)
                        .show(ui, |ui| {
                            ui.strong("Generator schodów:");
                            ui.horizontal(|ui| {
                                ui.label("Stopnie:");
                                ui.add(egui::DragValue::new(&mut self.gen_stairs_steps).range(2..=24));
                                ui.label("Wys.:");
                                ui.add(egui::DragValue::new(&mut self.gen_stairs_height).speed(0.25).range(0.5..=24.0));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Szer.:");
                                ui.add(egui::DragValue::new(&mut self.gen_stairs_width).speed(0.25).range(0.5..=16.0));
                                ui.label("Głęb.:");
                                ui.add(egui::DragValue::new(&mut self.gen_stairs_depth).speed(0.1).range(0.25..=4.0));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Kier.:");
                                for (di, dl) in ["-Z", "+Z", "-X", "+X"].iter().enumerate() {
                                    ui.selectable_value(&mut self.gen_stairs_dir, di, *dl);
                                }
                            });
                            if ui.button("▲ Postaw schody przed kamerą").clicked() {
                                self.generate_stairs(level, camera_3d);
                            }

                            ui.separator();
                            ui.strong("Generator okrągłej sali / łuku:");
                            ui.horizontal(|ui| {
                                ui.label("Ściany:");
                                ui.add(egui::DragValue::new(&mut self.gen_circle_segments).range(5..=32));
                                ui.label("Promień:");
                                ui.add(egui::DragValue::new(&mut self.gen_circle_radius).speed(0.25).range(2.5..=24.0));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Wys.:");
                                ui.add(egui::DragValue::new(&mut self.gen_circle_height).speed(0.25).range(1.0..=16.0));
                                ui.label("Kąt°:");
                                ui.add(egui::DragValue::new(&mut self.gen_circle_arc_deg).speed(5.0).range(45.0..=360.0));
                            });
                            ui.checkbox(&mut self.gen_circle_floor, "Dodaj okrągłą podłogę");
                            if ui.button("◯ Postaw salę / łuk przed kamerą").clicked() {
                                self.generate_circle_room(level, camera_3d);
                            }
                        });

                    if !self.show_explorer && (self.selected_entity.is_some() || self.selected_block.is_some()) {
                        ui.separator();
                        self.draw_selection_properties(ui, level, camera_3d);
                    }
                });
            });

        egui::TopBottomPanel::bottom("editor_status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(&self.status_msg);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(format!("Plik: {}", self.level_path.display()));
                });
            });
        });

        // Roblox Studio-style Explorer (top) + Properties (bottom) panel on the right
        if self.show_explorer {
            egui::SidePanel::right("roblox_explorer")
                .default_width(250.0)
                .min_width(205.0)
                .show(ctx, |ui| {
                    ui.heading("❖ Eksplorator");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.explorer_filter)
                                .desired_width(175.0)
                                .hint_text("Szukaj obiektu..."),
                        );
                        if !self.explorer_filter.is_empty() && ui.small_button("✕").clicked() {
                            self.explorer_filter.clear();
                        }
                    });
                    ui.separator();

                    let q = self.explorer_filter.trim().to_ascii_lowercase();
                    let matches_q = |text: &str| q.is_empty() || text.to_ascii_lowercase().contains(&q);

                    let avail_h = ui.available_height();
                    let tree_max_h = (avail_h * 0.46).max(160.0);

                    egui::ScrollArea::vertical()
                        .id_salt("roblox_exp_tree_scroll")
                        .max_height(tree_max_h)
                        .show(ui, |ui| {
                        // World & Spawn(s)
                        let mut del_spawn: Option<usize> = None;
                        egui::CollapsingHeader::new(format!(
                            "◎ Świat i Spawny ({})",
                            level.player_spawns.len() + 1
                        ))
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.label(format!("◆ {}", level.name));
                            ui.horizontal(|ui| {
                                ui.label("▶ Spawn #1 (Główny)");
                                if ui.small_button("⊕").clicked() {
                                    self.tool = EditorTool::SetSpawn;
                                    self.new_spawn_add_extra = false;
                                    self.topdown.center_xz =
                                        [level.player_spawn[0], level.player_spawn[2]];
                                }
                            });
                            for (i, _sp) in level.player_spawns.iter().enumerate() {
                                let label = format!("▶ Spawn #{} (MP)", i + 2);
                                if !matches_q(&label) {
                                    continue;
                                }
                                let is_sel =
                                    self.selected_entity == Some(SelectedEntity::PlayerSpawn(i));
                                ui.horizontal(|ui| {
                                    if ui.selectable_label(is_sel, &label).clicked() {
                                        self.selected_entity = Some(SelectedEntity::PlayerSpawn(i));
                                        self.selected_block = None;
                                        self.tool = EditorTool::SelectEdit;
                                    }
                                    if ui.small_button("⊕").clicked() {
                                        self.selected_entity = Some(SelectedEntity::PlayerSpawn(i));
                                        self.selected_block = None;
                                        self.pending_focus = true;
                                    }
                                    if ui.small_button("×").clicked() {
                                        del_spawn = Some(i);
                                    }
                                });
                            }
                        });
                        if let Some(i) = del_spawn {
                            self.push_undo(level);
                            level.player_spawns.remove(i);
                            self.selected_entity = None;
                        }

                        // Blocks / Geometry (with multi-select checkboxes + merge bar)
                        let mut del_block: Option<u64> = None;
                        let shift_mod = ui.input(|i| i.modifiers.shift);
                        egui::CollapsingHeader::new(format!("■ Bryły ({})", level.blocks.len()))
                            .default_open(true)
                            .show(ui, |ui| {
                                let sel_count = self.selected_block_ids().len();
                                if sel_count >= 2 {
                                    ui.horizontal_wrapped(|ui| {
                                        if ui.small_button("■ Scal (Ctrl+M)").clicked() {
                                            self.merge_selected_blocks(level, true);
                                        }
                                        if ui.small_button("◇ Grupa").clicked() {
                                            self.merge_selected_blocks(level, false);
                                        }
                                        if ui.small_button("✕").clicked() {
                                            self.clear_block_selection();
                                        }
                                    });
                                }
                                for b in &level.blocks {
                                    let tex_name = self
                                        .tex_entries
                                        .get(b.tex_sides as usize)
                                        .map(|(_, n, _)| n.as_str())
                                        .unwrap_or("Tex");
                                    let label = if !b.parts.is_empty() {
                                        let nm = if b.name.is_empty() { "Grupa" } else { b.name.as_str() };
                                        format!("◇ {nm} ({} cz.) #{}", b.parts.len(), b.id)
                                    } else if b.name.is_empty() {
                                        format!("{} #{} ({tex_name})", b.shape.label(), b.id)
                                    } else {
                                        format!("{} #{}", b.name, b.id)
                                    };
                                    if !matches_q(&label) {
                                        continue;
                                    }
                                    let mut checked = self.is_block_selected(b.id);
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut checked, "").on_hover_text("Zaznacz wiele do scalenia").changed() {
                                            self.toggle_block_selection(b.id);
                                            self.tool = EditorTool::SelectEdit;
                                        }
                                        if let Some((h, _, _)) = self.tex_entries.get(b.tex_sides as usize) {
                                            ui.image((h.id(), egui::vec2(15.0, 15.0)));
                                        }
                                        let is_sel = self.is_block_selected(b.id);
                                        if ui.selectable_label(is_sel, &label).clicked() {
                                            if shift_mod {
                                                self.toggle_block_selection(b.id);
                                            } else {
                                                self.select_single_block(b.id);
                                            }
                                            self.tool = EditorTool::SelectEdit;
                                        }
                                        if ui.small_button("⊕").clicked() {
                                            self.select_single_block(b.id);
                                            self.pending_focus = true;
                                        }
                                        if ui.small_button("×").clicked() {
                                            del_block = Some(b.id);
                                        }
                                    });
                                }
                            });
                        if let Some(bid) = del_block {
                            self.push_undo(level);
                            level.remove_block(bid);
                            self.selected_blocks.retain(|&x| x != bid);
                            if self.selected_block == Some(bid) {
                                self.selected_block = self.selected_blocks.last().copied();
                            }
                            self.mesh_dirty = true;
                        }

                        // Portals (Exits)
                        let mut del_exit: Option<usize> = None;
                        let mut ungroup_target: Option<SelectedEntity> = None;
                        if !level.exits.is_empty() {
                            egui::CollapsingHeader::new(format!("◎ Portale ({})", level.exits.len()))
                                .default_open(true)
                                .show(ui, |ui| {
                                    for (i, ex) in level.exits.iter().enumerate() {
                                        let base_n = if ex.name.is_empty() {
                                            format!("Portal -> {}", ex.next_map)
                                        } else {
                                            ex.name.clone()
                                        };
                                        let label = if ex.frame_detached {
                                            format!("{base_n} [Rozdzielony]")
                                        } else {
                                            base_n
                                        };
                                        if !matches_q(&label) {
                                            continue;
                                        }
                                        let is_sel = self.selected_entity == Some(SelectedEntity::Exit(i));
                                        ui.horizontal(|ui| {
                                            if let Some((h, _, _)) = self.tex_entries.get(ex.tex_core as usize) {
                                                ui.image((h.id(), egui::vec2(15.0, 15.0)));
                                            }
                                            if ui.selectable_label(is_sel, &label).clicked() {
                                                self.selected_entity = Some(SelectedEntity::Exit(i));
                                                self.selected_block = None;
                                                self.tool = EditorTool::SelectEdit;
                                            }
                                            if !ex.frame_detached && ui.small_button("❖").on_hover_text("Rozdziel na bryły").clicked() {
                                                self.selected_entity = Some(SelectedEntity::Exit(i));
                                                ungroup_target = Some(SelectedEntity::Exit(i));
                                            }
                                            if ui.small_button("⊕").clicked() {
                                                self.selected_entity = Some(SelectedEntity::Exit(i));
                                                self.selected_block = None;
                                                self.pending_focus = true;
                                            }
                                            if ui.small_button("×").clicked() {
                                                del_exit = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                        if let Some(i) = del_exit {
                            self.push_undo(level);
                            level.exits.remove(i);
                            self.selected_entity = None;
                        }

                        // Teleporters & Jump Pads
                        let mut del_tp: Option<usize> = None;
                        let mut del_jp: Option<usize> = None;
                        if !level.teleporters.is_empty() || !level.jump_pads.is_empty() {
                            egui::CollapsingHeader::new(format!(
                                "⚡ Teleportery i Jump Pady ({})",
                                level.teleporters.len() + level.jump_pads.len()
                            ))
                            .default_open(true)
                            .show(ui, |ui| {
                                for (i, tp) in level.teleporters.iter().enumerate() {
                                    let label = if tp.name.is_empty() {
                                        format!("◎ Teleporter #{i}")
                                    } else {
                                        format!("◎ {}", tp.name)
                                    };
                                    if !matches_q(&label) {
                                        continue;
                                    }
                                    let is_sel = self.selected_entity == Some(SelectedEntity::Teleporter(i));
                                    ui.horizontal(|ui| {
                                        if ui.selectable_label(is_sel, &label).clicked() {
                                            self.selected_entity = Some(SelectedEntity::Teleporter(i));
                                            self.selected_block = None;
                                            self.tool = EditorTool::SelectEdit;
                                        }
                                        if !tp.frame_detached && ui.small_button("❖").on_hover_text("Rozdziel na bryły").clicked() {
                                            ungroup_target = Some(SelectedEntity::Teleporter(i));
                                        }
                                        if ui.small_button("⊕").clicked() {
                                            self.selected_entity = Some(SelectedEntity::Teleporter(i));
                                            self.selected_block = None;
                                            self.pending_focus = true;
                                        }
                                        if ui.small_button("×").clicked() {
                                            del_tp = Some(i);
                                        }
                                    });
                                }
                                for (i, pad) in level.jump_pads.iter().enumerate() {
                                    let label = if pad.name.is_empty() {
                                        format!("▲ JumpPad #{i}")
                                    } else {
                                        format!("▲ {}", pad.name)
                                    };
                                    if !matches_q(&label) {
                                        continue;
                                    }
                                    let is_sel = self.selected_entity == Some(SelectedEntity::JumpPad(i));
                                    ui.horizontal(|ui| {
                                        if ui.selectable_label(is_sel, &label).clicked() {
                                            self.selected_entity = Some(SelectedEntity::JumpPad(i));
                                            self.selected_block = None;
                                            self.tool = EditorTool::SelectEdit;
                                        }
                                        if !pad.base_detached && ui.small_button("❖").on_hover_text("Wydziel podstawę").clicked() {
                                            ungroup_target = Some(SelectedEntity::JumpPad(i));
                                        }
                                        if ui.small_button("⊕").clicked() {
                                            self.selected_entity = Some(SelectedEntity::JumpPad(i));
                                            self.selected_block = None;
                                            self.pending_focus = true;
                                        }
                                        if ui.small_button("×").clicked() {
                                            del_jp = Some(i);
                                        }
                                    });
                                }
                            });
                        }
                        if let Some(i) = del_tp {
                            self.push_undo(level);
                            level.teleporters.remove(i);
                            self.selected_entity = None;
                        }
                        if let Some(i) = del_jp {
                            self.push_undo(level);
                            level.jump_pads.remove(i);
                            self.selected_entity = None;
                        }
                        if let Some(ut) = ungroup_target {
                            self.selected_entity = Some(ut);
                            self.ungroup_selected_entity(level);
                        }

                        // Movers
                        let mut del_mover: Option<usize> = None;
                        if !level.movers.is_empty() {
                            egui::CollapsingHeader::new(format!("◇ Drzwi / Windy ({})", level.movers.len()))
                                .default_open(true)
                                .show(ui, |ui| {
                                    for (i, m) in level.movers.iter().enumerate() {
                                        let icon = match m.kind {
                                            MoverKind::Door => "◇",
                                            MoverKind::Lift => "▲",
                                            MoverKind::LoopPlatform => "►",
                                            MoverKind::SpinningTrap => "✦",
                                            MoverKind::SecretWall => "★",
                                        };
                                        let label = format!("{icon} {} [{}]", m.kind.label(), m.tag);
                                        if !matches_q(&label) {
                                            continue;
                                        }
                                        let is_sel = self.selected_entity == Some(SelectedEntity::Mover(i));
                                        ui.horizontal(|ui| {
                                            if let Some((h, _, _)) = self.tex_entries.get(m.tex_sides as usize) {
                                                ui.image((h.id(), egui::vec2(15.0, 15.0)));
                                            }
                                            if ui.selectable_label(is_sel, &label).clicked() {
                                                self.selected_entity = Some(SelectedEntity::Mover(i));
                                                self.selected_block = None;
                                                self.tool = EditorTool::SelectEdit;
                                            }
                                            if ui.small_button("⊕").clicked() {
                                                self.selected_entity = Some(SelectedEntity::Mover(i));
                                                self.selected_block = None;
                                                self.pending_focus = true;
                                            }
                                            if ui.small_button("×").clicked() {
                                                del_mover = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                        if let Some(i) = del_mover {
                            self.push_undo(level);
                            level.movers.remove(i);
                            self.selected_entity = None;
                        }

                        // Enemies
                        let mut del_enemy: Option<usize> = None;
                        if !level.enemies.is_empty() {
                            egui::CollapsingHeader::new(format!("◆ Przeciwnicy ({})", level.enemies.len()))
                                .default_open(true)
                                .show(ui, |ui| {
                                    for (i, e) in level.enemies.iter().enumerate() {
                                        let icon = match e.kind {
                                            EnemyKind::Grunt => "•",
                                            EnemyKind::Fiend => "◆",
                                            EnemyKind::Ogre => "▲",
                                            EnemyKind::Shambler => "★",
                                            EnemyKind::Enforcer => "►",
                                            EnemyKind::Cyborg => "❖",
                                            EnemyKind::Titan => "☼",
                                            EnemyKind::Fish => "~",
                                        };
                                        let label = format!("{icon} #{} {}", e.id, e.kind.label());
                                        if !matches_q(&label) {
                                            continue;
                                        }
                                        let is_sel = self.selected_entity == Some(SelectedEntity::Enemy(i));
                                        ui.horizontal(|ui| {
                                            if ui.selectable_label(is_sel, &label).clicked() {
                                                self.selected_entity = Some(SelectedEntity::Enemy(i));
                                                self.selected_block = None;
                                                self.tool = EditorTool::SelectEdit;
                                            }
                                            if ui.small_button("⊕").clicked() {
                                                self.selected_entity = Some(SelectedEntity::Enemy(i));
                                                self.selected_block = None;
                                                self.pending_focus = true;
                                            }
                                            if ui.small_button("×").clicked() {
                                                del_enemy = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                        if let Some(i) = del_enemy {
                            self.push_undo(level);
                            level.enemies.remove(i);
                            self.selected_entity = None;
                        }

                        // Pickups
                        let mut del_pick: Option<usize> = None;
                        if !level.pickups.is_empty() {
                            egui::CollapsingHeader::new(format!("✦ Pickupy ({})", level.pickups.len()))
                                .default_open(false)
                                .show(ui, |ui| {
                                    for (i, p) in level.pickups.iter().enumerate() {
                                        let icon = match p.kind {
                                            PickupKind::Health | PickupKind::HealthSmall | PickupKind::MegaHealth => "+",
                                            PickupKind::Armor => "◆",
                                            PickupKind::Ammo
                                            | PickupKind::AmmoShellsSmall
                                            | PickupKind::AmmoShells
                                            | PickupKind::AmmoNailsSmall
                                            | PickupKind::AmmoNails
                                            | PickupKind::AmmoRocketsSmall
                                            | PickupKind::AmmoRockets
                                            | PickupKind::AmmoCellsSmall
                                            | PickupKind::AmmoCells => "■",
                                            PickupKind::WeaponShotgun
                                            | PickupKind::WeaponNailgun
                                            | PickupKind::WeaponRocketLauncher
                                            | PickupKind::WeaponRailgun => "⚔",
                                            PickupKind::KeyRed | PickupKind::KeyBlue | PickupKind::KeyGold => "★",
                                            PickupKind::QuadDamage => "❖",
                                            PickupKind::Haste => "⚡",
                                            PickupKind::Backpack => "🎒",
                                        };
                                        let label = format!("{icon} {}", p.kind.label());
                                        if !matches_q(&label) {
                                            continue;
                                        }
                                        let is_sel = self.selected_entity == Some(SelectedEntity::Pickup(i));
                                        ui.horizontal(|ui| {
                                            if ui.selectable_label(is_sel, &label).clicked() {
                                                self.selected_entity = Some(SelectedEntity::Pickup(i));
                                                self.selected_block = None;
                                                self.tool = EditorTool::SelectEdit;
                                            }
                                            if ui.small_button("×").clicked() {
                                                del_pick = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                        if let Some(i) = del_pick {
                            self.push_undo(level);
                            level.pickups.remove(i);
                            self.selected_entity = None;
                        }

                        // Destructibles (Crates & Barrels)
                        let mut del_dest: Option<usize> = None;
                        if !level.destructibles.is_empty() {
                            egui::CollapsingHeader::new(format!("■ Skrzynki / Beczki ({})", level.destructibles.len()))
                                .default_open(false)
                                .show(ui, |ui| {
                                    for (i, d) in level.destructibles.iter().enumerate() {
                                        let icon = if d.kind == DestructibleKind::Barrel { "●" } else { "■" };
                                        let label = format!("{icon} #{} {}", d.id, d.kind.label());
                                        if !matches_q(&label) {
                                            continue;
                                        }
                                        let is_sel = self.selected_entity == Some(SelectedEntity::Destructible(i));
                                        ui.horizontal(|ui| {
                                            if ui.selectable_label(is_sel, &label).clicked() {
                                                self.selected_entity = Some(SelectedEntity::Destructible(i));
                                                self.selected_block = None;
                                                self.tool = EditorTool::SelectEdit;
                                            }
                                            if ui.small_button("⊕").clicked() {
                                                self.selected_entity = Some(SelectedEntity::Destructible(i));
                                                self.selected_block = None;
                                                self.pending_focus = true;
                                            }
                                            if ui.small_button("×").clicked() {
                                                del_dest = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                        if let Some(i) = del_dest {
                            self.push_undo(level);
                            level.destructibles.remove(i);
                            self.selected_entity = None;
                        }

                        // Triggers
                        let mut del_trig: Option<usize> = None;
                        if !level.triggers.is_empty() {
                            egui::CollapsingHeader::new(format!("● Triggery ({})", level.triggers.len()))
                                .default_open(false)
                                .show(ui, |ui| {
                                    for (i, t) in level.triggers.iter().enumerate() {
                                        let label = format!("● [{}]", t.target_tag);
                                        if !matches_q(&label) {
                                            continue;
                                        }
                                        let is_sel = self.selected_entity == Some(SelectedEntity::Trigger(i));
                                        ui.horizontal(|ui| {
                                            if ui.selectable_label(is_sel, &label).clicked() {
                                                self.selected_entity = Some(SelectedEntity::Trigger(i));
                                                self.selected_block = None;
                                                self.tool = EditorTool::SelectEdit;
                                            }
                                            if ui.small_button("×").clicked() {
                                                del_trig = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                        if let Some(i) = del_trig {
                            self.push_undo(level);
                            level.triggers.remove(i);
                            self.selected_entity = None;
                        }

                        // Lights
                        let mut del_light: Option<usize> = None;
                        if !level.lights.is_empty() {
                            egui::CollapsingHeader::new(format!("☼ Światła ({})", level.lights.len()))
                                .default_open(false)
                                .show(ui, |ui| {
                                    for (i, l) in level.lights.iter().enumerate() {
                                        let label = format!("☼ Światło #{i} ({:.1}m)", l.radius);
                                        if !matches_q(&label) {
                                            continue;
                                        }
                                        let is_sel = self.selected_entity == Some(SelectedEntity::Light(i));
                                        ui.horizontal(|ui| {
                                            if ui.selectable_label(is_sel, &label).clicked() {
                                                self.selected_entity = Some(SelectedEntity::Light(i));
                                                self.selected_block = None;
                                                self.tool = EditorTool::SelectEdit;
                                            }
                                            if ui.small_button("⊕").clicked() {
                                                self.selected_entity = Some(SelectedEntity::Light(i));
                                                self.selected_block = None;
                                                self.pending_focus = true;
                                            }
                                            if ui.small_button("×").clicked() {
                                                del_light = Some(i);
                                            }
                                        });
                                    }
                                });
                        }
                        if let Some(i) = del_light {
                            self.push_undo(level);
                            level.lights.remove(i);
                            self.selected_entity = None;
                        }
                    });

                    ui.separator();
                    ui.strong("◆ Właściwości (Properties)");
                    egui::ScrollArea::vertical()
                        .id_salt("roblox_props_scroll")
                        .show(ui, |ui| {
                            self.draw_selection_properties(ui, level, camera_3d);
                        });
                });
        }

        let mut topdown = std::mem::take(&mut self.topdown);
        let viewport_3d_rect = match self.view_mode {
            EditorViewMode::View3D => Some(ctx.available_rect()),
            EditorViewMode::TopDown2D => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        draw_topdown_canvas(ui, self, &mut topdown, level, camera_3d);
                    });
                None
            }
            EditorViewMode::Side2D => {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Rzut:");
                            ui.selectable_value(
                                &mut topdown.active_side_plane,
                                OrthoPlane::FrontXY,
                                "Od przodu (X/Y)",
                            );
                            ui.selectable_value(
                                &mut topdown.active_side_plane,
                                OrthoPlane::SideZY,
                                "Od boku (Z/Y)",
                            );
                        });
                        let p = topdown.active_side_plane;
                        draw_ortho_canvas(ui, self, &mut topdown, level, camera_3d, p);
                    });
                None
            }
            EditorViewMode::Split => {
                let avail_w = ctx.available_rect().width();
                egui::SidePanel::right("topdown_2d_panel")
                    .default_width((avail_w * 0.48).max(260.0))
                    .min_width(220.0)
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        ui.horizontal(|ui| {
                            ui.selectable_value(&mut topdown.active_split_plane, OrthoPlane::TopXZ, "Z góry (XZ)");
                            ui.selectable_value(&mut topdown.active_split_plane, OrthoPlane::FrontXY, "Przód (XY)");
                            ui.selectable_value(&mut topdown.active_split_plane, OrthoPlane::SideZY, "Bok (ZY)");
                        });
                        let p = topdown.active_split_plane;
                        draw_ortho_canvas(ui, self, &mut topdown, level, camera_3d, p);
                    });
                Some(ctx.available_rect())
            }
            EditorViewMode::HammerQuad => {
                let avail = ctx.available_rect();
                egui::TopBottomPanel::bottom("hammer_bot_row")
                    .exact_height((avail.height() * 0.48).max(170.0))
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        ui.columns(2, |cols| {
                            draw_ortho_canvas(
                                &mut cols[0],
                                self,
                                &mut topdown,
                                level,
                                camera_3d,
                                OrthoPlane::FrontXY,
                            );
                            draw_ortho_canvas(
                                &mut cols[1],
                                self,
                                &mut topdown,
                                level,
                                camera_3d,
                                OrthoPlane::SideZY,
                            );
                        });
                    });
                egui::SidePanel::right("hammer_top_right")
                    .exact_width((avail.width() * 0.48).max(220.0))
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| {
                        draw_ortho_canvas(
                            ui,
                            self,
                            &mut topdown,
                            level,
                            camera_3d,
                            OrthoPlane::TopXZ,
                        );
                    });
                Some(ctx.available_rect())
            }
        };
        self.topdown = topdown;

        (cmd, viewport_3d_rect)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_gizmo_wireframe_follows_block_rotation_and_skips_selected() {
        let mut level = Level::empty("rot_hover_test");
        let mut block = Block::new(10, [-5.0, 0.0, -0.25], [5.0, 2.0, 0.25], 0, 0, 0);
        block.rotation_deg = [0.0, 90.0, 0.0];
        level.blocks.push(block);

        let mut editor = EditorState::default();
        editor.tool = EditorTool::SelectEdit;
        editor.hover_hit = Some(RayHit {
            distance: 5.0,
            point: Vec3::ZERO,
            normal: Vec3::X,
            block_id: 10,
        });

        let lines = editor.build_gizmo_lines(&level);
        let hover_col = [0.35_f32, 0.8, 1.0, 0.85];
        let hover_verts: Vec<[f32; 3]> = lines
            .iter()
            .filter(|v| v.color == hover_col)
            .map(|v| v.position)
            .collect();
        assert!(!hover_verts.is_empty());
        // With 90 deg Y rotation, the long +/-5m extent is along Z, not X.
        for p in &hover_verts {
            assert!(p[0].abs() < 0.3, "unexpected unrotated X extent: {p:?}");
            assert!(p[2].abs() > 4.9, "expected rotated Z extent: {p:?}");
        }

        // Selecting the block in SelectEdit suppresses redundant hover cyan box over selection yellow OBB
        editor.select_single_block(10);
        let lines_selected = editor.build_gizmo_lines(&level);
        assert!(lines_selected.iter().all(|v| v.color != hover_col));
    }

    #[test]
    fn place_bounds_stay_flush_outside_non_grid_walls_adjacent_walls_and_rotated_faces() {
        let mut level = Level::empty("place_flush_test");
        // Wall at x = [1.5..2.0], y = [0.0..4.0], z = [-2.0..2.0] and floor [-5..5, -1..0, -5..5]
        level.add_block([1.5, 0.0, -2.0], [2.0, 4.0, 2.0], 0, 0, 0);
        level.add_block([-5.0, -1.0, -5.0], [5.0, 0.0, 5.0], 0, 0, 0);

        let mut editor = EditorState::default();
        editor.grid_step = 1.0;
        editor.brush_size = [1.0, 1.0, 1.0];

        // 1. Clicking -X face at x = 1.5 must NOT snap_round(1.5) to 2.0 inside the wall!
        editor.hover_hit = Some(RayHit {
            distance: 3.0,
            point: Vec3::new(1.5, 0.5, 0.2),
            normal: Vec3::NEG_X,
            block_id: 1,
        });
        let (pmin, pmax) = editor.preview_place_bounds(&level).unwrap();
        assert!((pmax[0] - 1.5).abs() < 1e-4, "max.x={:?} clipped into wall", pmax[0]);
        assert!((pmin[0] - 0.5).abs() < 1e-4);

        // 2. Clicking floor at x = 1.2 near the wall at x = 1.5 pushes out along -X instead of embedding
        editor.hover_hit = Some(RayHit {
            distance: 3.0,
            point: Vec3::new(1.2, 0.0, 0.5),
            normal: Vec3::Y,
            block_id: 2,
        });
        let (fmin, fmax) = editor.preview_place_bounds(&level).unwrap();
        assert!(fmax[0] <= 1.5001, "floor placement clipped into adjacent wall: {fmin:?}..{fmax:?}");
        assert!((fmin[1] - 0.0).abs() < 1e-4);

        // 3. Clicking an oblique 45-deg rotated wall stays in front of its hit plane
        let n_oblique = Vec3::new(-1.0, 0.0, 1.0).normalize();
        let hp = Vec3::new(-1.0, 1.0, 1.0);
        editor.hover_hit = Some(RayHit {
            distance: 2.0,
            point: hp,
            normal: n_oblique,
            block_id: 99,
        });
        let (rmin, rmax) = editor.preview_place_bounds(&level).unwrap();
        for cx in [rmin[0], rmax[0]] {
            for cz in [rmin[2], rmax[2]] {
                let d = (Vec3::new(cx, rmin[1], cz) - hp).dot(n_oblique);
                assert!(d >= -1e-4, "corner ({cx}, {cz}) penetrated oblique hit face: {d}");
            }
        }

        // 4. Clicking on floor right next to a 45-deg rotated solid wall depenetrates outside the rotated wall
        let mut rot_wall = Block::new(100, [0.5, 0.0, -2.0], [1.5, 3.0, 2.0], 0, 0, 0);
        rot_wall.rotation_deg = [0.0, 45.0, 0.0];
        level.blocks.push(rot_wall.clone());
        editor.hover_hit = Some(RayHit {
            distance: 3.0,
            point: Vec3::new(0.2, 0.0, 0.2),
            normal: Vec3::Y,
            block_id: 2,
        });
        let (rfmin, rfmax) = editor.preview_place_bounds(&level).unwrap();
        // Placed box must not overlap the rotated wall's interior in local OBB coordinates
        let q_inv = rot_wall.rotation_quat().inverse();
        let rc = rot_wall.center();
        let lo = Vec3::from_array(rfmin);
        let hi = Vec3::from_array(rfmax);
        let center_local = rc + q_inv * ((lo + hi) * 0.5 - rc);
        let half_local_x = (hi.x - lo.x) * 0.5 * q_inv.mul_vec3(Vec3::X).x.abs()
            + (hi.z - lo.z) * 0.5 * q_inv.mul_vec3(Vec3::Z).x.abs();
        let wall_half_x = (rot_wall.max[0] - rot_wall.min[0]) * 0.5;
        assert!(
            (center_local.x - rc.x).abs() >= half_local_x + wall_half_x - 0.02,
            "placed box penetrated rotated wall: center_local={center_local:?}"
        );
    }
}
