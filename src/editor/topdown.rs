use crate::level::textures::TextureKind;
use crate::level::{
    Block, BlockShape, DestructibleKind, DestructibleSpawn, EnemySpawn, JumpPad, Level, LevelExit,
    Mover, PickupKind, PickupSpawn, PointLight, Teleporter, TriggerButton,
};
use crate::renderer::Camera;

use super::{EditorState, EditorTool, SelectedEntity};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrthoPlane {
    TopXZ,
    FrontXY,
    SideZY,
}

impl OrthoPlane {
    pub fn u_axis(self) -> usize {
        match self {
            OrthoPlane::TopXZ | OrthoPlane::FrontXY => 0,
            OrthoPlane::SideZY => 2,
        }
    }

    pub fn v_axis(self) -> usize {
        match self {
            OrthoPlane::TopXZ => 2,
            OrthoPlane::FrontXY | OrthoPlane::SideZY => 1,
        }
    }

    /// +1.0 when larger world V goes down (+Z in TopXZ), -1.0 when larger world V goes up (+Y in Front/Side).
    pub fn v_sign(self) -> f32 {
        match self {
            OrthoPlane::TopXZ => 1.0,
            OrthoPlane::FrontXY | OrthoPlane::SideZY => -1.0,
        }
    }

    pub fn w_axis(self) -> usize {
        match self {
            OrthoPlane::TopXZ => 1,
            OrthoPlane::FrontXY => 2,
            OrthoPlane::SideZY => 0,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OrthoPlane::TopXZ => "2D Z GÓRY (X/Z)",
            OrthoPlane::FrontXY => "2D Z PRZODU (X/Y)",
            OrthoPlane::SideZY => "2D Z BOKU (Z/Y)",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct OrthoViewport {
    pub center: [f32; 2],
    pub zoom: f32,
}

/// Bitmask for which UV edges of a block are being stretched in an orthographic Hammer view.
const EDGE_MIN_U: u8 = 1 << 0;
const EDGE_MAX_U: u8 = 1 << 1;
const EDGE_MIN_V: u8 = 1 << 2;
const EDGE_MAX_V: u8 = 1 << 3;

#[derive(Debug, Clone)]
enum TopDownDrag {
    CreateBox {
        plane: OrthoPlane,
        start_uv: [f32; 2],
        cur_uv: [f32; 2],
    },
    StretchEdges {
        plane: OrthoPlane,
        block_id: u64,
        mask: u8,
        orig_min: [f32; 3],
        orig_max: [f32; 3],
        snapshot: Level,
        undo_pushed: bool,
    },
    MoveBlock {
        plane: OrthoPlane,
        block_id: u64,
        grab_uv: [f32; 2],
        orig_min: [f32; 3],
        orig_max: [f32; 3],
        snapshot: Level,
        undo_pushed: bool,
    },
    MoveEntity {
        plane: OrthoPlane,
        entity: SelectedEntity,
        grab_uv: [f32; 2],
        orig_a: [f32; 3],
        orig_b: [f32; 3],
        snapshot: Level,
        undo_pushed: bool,
    },
}

pub struct TopDownState {
    pub center_xz: [f32; 2],
    pub zoom: f32,
    pub front_xy: OrthoViewport,
    pub side_zy: OrthoViewport,
    pub active_side_plane: OrthoPlane,
    pub active_split_plane: OrthoPlane,
    drag: Option<TopDownDrag>,
}

impl Default for TopDownState {
    fn default() -> Self {
        Self {
            center_xz: [0.0, 0.0],
            zoom: 16.0,
            front_xy: OrthoViewport {
                center: [0.0, 2.0],
                zoom: 16.0,
            },
            side_zy: OrthoViewport {
                center: [0.0, 2.0],
                zoom: 16.0,
            },
            active_side_plane: OrthoPlane::FrontXY,
            active_split_plane: OrthoPlane::TopXZ,
            drag: None,
        }
    }
}

impl TopDownState {
    fn viewport_for(&self, plane: OrthoPlane) -> OrthoViewport {
        match plane {
            OrthoPlane::TopXZ => OrthoViewport {
                center: self.center_xz,
                zoom: self.zoom,
            },
            OrthoPlane::FrontXY => self.front_xy,
            OrthoPlane::SideZY => self.side_zy,
        }
    }

    fn viewport_mut(&mut self, plane: OrthoPlane) -> (&mut [f32; 2], &mut f32) {
        match plane {
            OrthoPlane::TopXZ => (&mut self.center_xz, &mut self.zoom),
            OrthoPlane::FrontXY => (&mut self.front_xy.center, &mut self.front_xy.zoom),
            OrthoPlane::SideZY => (&mut self.side_zy.center, &mut self.side_zy.zoom),
        }
    }

    fn uv_to_screen(&self, rect: egui::Rect, plane: OrthoPlane, wu: f32, wv: f32) -> egui::Pos2 {
        let vp = self.viewport_for(plane);
        let sx = rect.center().x + (wu - vp.center[0]) * vp.zoom;
        let sy = rect.center().y + (wv - vp.center[1]) * plane.v_sign() * vp.zoom;
        egui::pos2(sx, sy)
    }

    fn world3_to_screen(&self, rect: egui::Rect, plane: OrthoPlane, p: [f32; 3]) -> egui::Pos2 {
        self.uv_to_screen(rect, plane, p[plane.u_axis()], p[plane.v_axis()])
    }

    fn screen_to_uv(&self, rect: egui::Rect, plane: OrthoPlane, pos: egui::Pos2) -> [f32; 2] {
        let vp = self.viewport_for(plane);
        let wu = vp.center[0] + (pos.x - rect.center().x) / vp.zoom;
        let wv = vp.center[1] + ((pos.y - rect.center().y) / vp.zoom) * plane.v_sign();
        [wu, wv]
    }

    fn bounds_screen_rect(
        &self,
        rect: egui::Rect,
        plane: OrthoPlane,
        lo: [f32; 3],
        hi: [f32; 3],
    ) -> egui::Rect {
        let p0 = self.world3_to_screen(rect, plane, lo);
        let p1 = self.world3_to_screen(rect, plane, hi);
        egui::Rect::from_two_pos(p0, p1)
    }

    fn block_screen_rect(&self, rect: egui::Rect, plane: OrthoPlane, b: &Block) -> egui::Rect {
        let (lo, hi) = b.rotated_aabb();
        self.bounds_screen_rect(rect, plane, lo.to_array(), hi.to_array())
    }

    /// Screen-space positions of a block's 4 mid-depth corners in `plane`:
    /// `[0]=(min_u, min_v), [1]=(max_u, min_v), [2]=(max_u, max_v), [3]=(min_u, max_v)`.
    fn rotated_plane_screen_corners(
        &self,
        rect: egui::Rect,
        plane: OrthoPlane,
        b: &Block,
    ) -> [egui::Pos2; 4] {
        let ua = plane.u_axis();
        let va = plane.v_axis();
        let wa = plane.w_axis();
        let c = b.center();
        let q = b.rotation_quat();
        [
            (b.min[ua], b.min[va]),
            (b.max[ua], b.min[va]),
            (b.max[ua], b.max[va]),
            (b.min[ua], b.max[va]),
        ]
        .map(|(u, v)| {
            let mut local = [0.0_f32; 3];
            local[ua] = u;
            local[va] = v;
            local[wa] = c[wa];
            let wp = if b.is_rotated() {
                c + q * (glam::Vec3::from_array(local) - c)
            } else {
                glam::Vec3::from_array(local)
            };
            self.world3_to_screen(rect, plane, wp.to_array())
        })
    }

    fn hit_test_rotated_edges(
        &self,
        rect: egui::Rect,
        plane: OrthoPlane,
        b: &Block,
        pointer: egui::Pos2,
    ) -> u8 {
        const CORNER_OUTER_TOL: f32 = 16.0;
        const EDGE_OUTER_TOL: f32 = 14.0;
        const INNER_TOL_MAX: f32 = 8.0;

        let [c00, c10, c11, c01] = self.rotated_plane_screen_corners(rect, plane, b);
        // Compute outward signed distance & inner tolerance per edge: [MIN_U, MAX_U, MIN_V, MAX_V]
        let edge_stats = |ea: egui::Pos2, eb: egui::Pos2, oa: egui::Pos2, ob: egui::Pos2| -> Option<(f32, f32)> {
            let edge_vec = eb - ea;
            let len = edge_vec.length();
            if len < 1e-3 {
                return None;
            }
            let t = edge_vec / len;
            let edge_mid = ea.lerp(eb, 0.5);
            let opp_mid = oa.lerp(ob, 0.5);
            let mut n = egui::vec2(-t.y, t.x);
            if (edge_mid - opp_mid).dot(n) < 0.0 {
                n = -n;
            }
            let signed_out = (pointer - ea).dot(n);
            let span_thick = (edge_mid - opp_mid).dot(n).abs();
            let inner_tol = (span_thick * 0.30).clamp(2.5, INNER_TOL_MAX);
            Some((signed_out, inner_tol))
        };

        let s_min_u = edge_stats(c00, c01, c10, c11);
        let s_max_u = edge_stats(c10, c11, c00, c01);
        let s_min_v = edge_stats(c00, c10, c01, c11);
        let s_max_v = edge_stats(c01, c11, c00, c10);

        let edge_ok = |st: Option<(f32, f32)>, outer_tol: f32| -> bool {
            st.is_some_and(|(so, inner)| so <= outer_tol && so >= -inner)
        };
        let within_outer = |st: Option<(f32, f32)>, outer_tol: f32| -> bool {
            st.is_some_and(|(so, _)| so <= outer_tol)
        };

        // 1. Prioritize enlarged corner grab zones
        let corner_defs = [
            (EDGE_MIN_U | EDGE_MIN_V, c00, s_min_u, s_min_v),
            (EDGE_MAX_U | EDGE_MIN_V, c10, s_max_u, s_min_v),
            (EDGE_MAX_U | EDGE_MAX_V, c11, s_max_u, s_max_v),
            (EDGE_MIN_U | EDGE_MAX_V, c01, s_min_u, s_max_v),
        ];
        let mut best_corner: Option<(u8, f32)> = None;
        for (cmask, pos, su, sv) in corner_defs {
            if edge_ok(su, CORNER_OUTER_TOL)
                && edge_ok(sv, CORNER_OUTER_TOL)
                && pointer.distance(pos) <= CORNER_OUTER_TOL * 1.6
            {
                let d = pointer.distance(pos);
                if best_corner.is_none_or(|(_, bd)| d < bd) {
                    best_corner = Some((cmask, d));
                }
            }
        }
        if let Some((cmask, _)) = best_corner {
            return cmask;
        }

        // 2. Fallback to rotated edge zones when pointer spans between opposite edges
        if !(within_outer(s_min_u, EDGE_OUTER_TOL)
            && within_outer(s_max_u, EDGE_OUTER_TOL)
            && within_outer(s_min_v, EDGE_OUTER_TOL)
            && within_outer(s_max_v, EDGE_OUTER_TOL))
        {
            return 0;
        }

        let mut mask = 0;
        let min_u_hit = edge_ok(s_min_u, EDGE_OUTER_TOL);
        let max_u_hit = edge_ok(s_max_u, EDGE_OUTER_TOL);
        if min_u_hit
            && (!max_u_hit
                || s_min_u.map_or(f32::MAX, |v| v.0.abs())
                    <= s_max_u.map_or(f32::MAX, |v| v.0.abs()))
        {
            mask |= EDGE_MIN_U;
        } else if max_u_hit {
            mask |= EDGE_MAX_U;
        }

        let min_v_hit = edge_ok(s_min_v, EDGE_OUTER_TOL);
        let max_v_hit = edge_ok(s_max_v, EDGE_OUTER_TOL);
        if min_v_hit
            && (!max_v_hit
                || s_min_v.map_or(f32::MAX, |v| v.0.abs())
                    <= s_max_v.map_or(f32::MAX, |v| v.0.abs()))
        {
            mask |= EDGE_MIN_V;
        } else if max_v_hit {
            mask |= EDGE_MAX_V;
        }
        mask
    }

    pub fn stretch_block_bounds(
        b: &Block,
        plane: OrthoPlane,
        mask: u8,
        orig_min: [f32; 3],
        orig_max: [f32; 3],
        world_uv: [f32; 2],
        min_size: f32,
        grid_step: f32,
    ) -> ([f32; 3], [f32; 3]) {
        let ua = plane.u_axis();
        let va = plane.v_axis();
        let snap = |v: f32| -> f32 {
            let s = grid_step.max(0.125);
            (v / s).round() * s
        };
        if !b.is_rotated() {
            let mut nmin = orig_min;
            let mut nmax = orig_max;
            if mask & EDGE_MIN_U != 0 {
                nmin[ua] = snap(world_uv[0]).min(orig_max[ua] - min_size);
            }
            if mask & EDGE_MAX_U != 0 {
                nmax[ua] = snap(world_uv[0]).max(orig_min[ua] + min_size);
            }
            if mask & EDGE_MIN_V != 0 {
                nmin[va] = snap(world_uv[1]).min(orig_max[va] - min_size);
            }
            if mask & EDGE_MAX_V != 0 {
                nmax[va] = snap(world_uv[1]).max(orig_min[va] + min_size);
            }
            return (nmin, nmax);
        }

        let orig_min_v = glam::Vec3::from_array(orig_min);
        let orig_max_v = glam::Vec3::from_array(orig_max);
        let c0 = (orig_min_v + orig_max_v) * 0.5;
        let q = b.rotation_quat();

        let mut world_pt = c0;
        world_pt[ua] = world_uv[0];
        world_pt[va] = world_uv[1];
        let local_pt = c0 + q.inverse() * (world_pt - c0);

        let mut local_nmin = orig_min;
        let mut local_nmax = orig_max;
        if mask & EDGE_MIN_U != 0 {
            let target = orig_min[ua] + snap(local_pt[ua] - orig_min[ua]);
            local_nmin[ua] = target.min(orig_max[ua] - min_size);
        }
        if mask & EDGE_MAX_U != 0 {
            let target = orig_max[ua] + snap(local_pt[ua] - orig_max[ua]);
            local_nmax[ua] = target.max(orig_min[ua] + min_size);
        }
        if mask & EDGE_MIN_V != 0 {
            let target = orig_min[va] + snap(local_pt[va] - orig_min[va]);
            local_nmin[va] = target.min(orig_max[va] - min_size);
        }
        if mask & EDGE_MAX_V != 0 {
            let target = orig_max[va] + snap(local_pt[va] - orig_max[va]);
            local_nmax[va] = target.max(orig_min[va] + min_size);
        }
        if local_nmin == orig_min && local_nmax == orig_max {
            return (orig_min, orig_max);
        }

        let nmin_v = glam::Vec3::from_array(local_nmin);
        let nmax_v = glam::Vec3::from_array(local_nmax);
        let local_center_shift = ((nmin_v + nmax_v) - (orig_min_v + orig_max_v)) * 0.5;
        let new_half = (nmax_v - nmin_v) * 0.5;
        let new_center = c0 + q * local_center_shift;
        (
            (new_center - new_half).to_array(),
            (new_center + new_half).to_array(),
        )
    }

    fn hit_test_edges(&self, rect: egui::Rect, plane: OrthoPlane, b: &Block, pointer: egui::Pos2) -> u8 {
        if b.is_rotated() {
            return self.hit_test_rotated_edges(rect, plane, b, pointer);
        }
        let p_lo = self.world3_to_screen(rect, plane, b.min);
        let p_hi = self.world3_to_screen(rect, plane, b.max);
        let r = egui::Rect::from_two_pos(p_lo, p_hi);

        const CORNER_OUTER_TOL: f32 = 16.0;
        const EDGE_OUTER_TOL: f32 = 14.0;
        const INNER_TOL_MAX: f32 = 8.0;

        if !r.expand(CORNER_OUTER_TOL).contains(pointer) {
            return 0;
        }

        let inner_u = (r.width() * 0.30).clamp(2.5, INNER_TOL_MAX);
        let inner_v = (r.height() * 0.30).clamp(2.5, INNER_TOL_MAX);

        let axis_hit = |val: f32, target: f32, other: f32, outer_tol: f32, inner_tol: f32| -> bool {
            let signed_out = if target <= other {
                target - val
            } else {
                val - target
            };
            // Positive signed_out => outside edge; negative => inside block
            signed_out <= outer_tol && signed_out >= -inner_tol
        };

        // Prioritize the enlarged corner grab zones (slightly larger outside wall corners)
        let mut best_corner: Option<(u8, f32)> = None;
        for &(mu, ux) in &[(EDGE_MIN_U, p_lo.x), (EDGE_MAX_U, p_hi.x)] {
            for &(mv, vy) in &[(EDGE_MIN_V, p_lo.y), (EDGE_MAX_V, p_hi.y)] {
                let near_u = axis_hit(pointer.x, ux, if mu == EDGE_MIN_U { p_hi.x } else { p_lo.x }, CORNER_OUTER_TOL, inner_u);
                let near_v = axis_hit(pointer.y, vy, if mv == EDGE_MIN_V { p_hi.y } else { p_lo.y }, CORNER_OUTER_TOL, inner_v);
                if near_u && near_v {
                    let dist = pointer.distance(egui::pos2(ux, vy));
                    if best_corner.is_none_or(|(_, best_d)| dist < best_d) {
                        best_corner = Some((mu | mv, dist));
                    }
                }
            }
        }
        if let Some((corner_mask, _)) = best_corner {
            return corner_mask;
        }

        // Fall back to enlarged edge zones when pointer spans along the edge
        if !r.expand(EDGE_OUTER_TOL).contains(pointer) {
            return 0;
        }
        let mut mask = 0;
        let min_u_hit = axis_hit(pointer.x, p_lo.x, p_hi.x, EDGE_OUTER_TOL, inner_u);
        let max_u_hit = axis_hit(pointer.x, p_hi.x, p_lo.x, EDGE_OUTER_TOL, inner_u);
        if min_u_hit && (!max_u_hit || (pointer.x - p_lo.x).abs() <= (pointer.x - p_hi.x).abs()) {
            mask |= EDGE_MIN_U;
        } else if max_u_hit {
            mask |= EDGE_MAX_U;
        }

        let min_v_hit = axis_hit(pointer.y, p_lo.y, p_hi.y, EDGE_OUTER_TOL, inner_v);
        let max_v_hit = axis_hit(pointer.y, p_hi.y, p_lo.y, EDGE_OUTER_TOL, inner_v);
        if min_v_hit && (!max_v_hit || (pointer.y - p_lo.y).abs() <= (pointer.y - p_hi.y).abs()) {
            mask |= EDGE_MIN_V;
        } else if max_v_hit {
            mask |= EDGE_MAX_V;
        }
        mask
    }

    fn pick_entity_at(
        &self,
        rect: egui::Rect,
        plane: OrthoPlane,
        level: &Level,
        ptr: egui::Pos2,
    ) -> Option<SelectedEntity> {
        let pick_tol = 11.0_f32;
        for (i, ex) in level.exits.iter().enumerate() {
            let er = self.bounds_screen_rect(rect, plane, ex.min, ex.max).expand(4.0);
            if er.contains(ptr) {
                return Some(SelectedEntity::Exit(i));
            }
        }
        for (i, pad) in level.jump_pads.iter().enumerate() {
            if self.world3_to_screen(rect, plane, pad.position).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::JumpPad(i));
            }
        }
        for (i, tp) in level.teleporters.iter().enumerate() {
            if self.world3_to_screen(rect, plane, tp.source).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::Teleporter(i));
            }
        }
        for (i, m) in level.movers.iter().enumerate() {
            let mr = self.bounds_screen_rect(rect, plane, m.min, m.max).expand(3.0);
            if mr.contains(ptr) {
                return Some(SelectedEntity::Mover(i));
            }
        }
        for (i, e) in level.enemies.iter().enumerate() {
            let center_p = [e.position[0], e.position[1] + 0.8, e.position[2]];
            let check = if plane == OrthoPlane::TopXZ {
                e.position
            } else {
                center_p
            };
            if self.world3_to_screen(rect, plane, check).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::Enemy(i));
            }
        }
        for (i, p) in level.pickups.iter().enumerate() {
            if self.world3_to_screen(rect, plane, p.position).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::Pickup(i));
            }
        }
        for (i, d) in level.destructibles.iter().enumerate() {
            if self.world3_to_screen(rect, plane, d.position).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::Destructible(i));
            }
        }
        for (i, t) in level.triggers.iter().enumerate() {
            if self.world3_to_screen(rect, plane, t.position).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::Trigger(i));
            }
        }
        for (i, sp) in level.player_spawns.iter().enumerate() {
            if self.world3_to_screen(rect, plane, sp.position).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::PlayerSpawn(i));
            }
        }
        for (i, l) in level.lights.iter().enumerate() {
            if self.world3_to_screen(rect, plane, l.position).distance(ptr) <= pick_tol {
                return Some(SelectedEntity::Light(i));
            }
        }
        None
    }

    fn entity_orig_pair(level: &Level, ent: SelectedEntity) -> Option<([f32; 3], [f32; 3])> {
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

    fn pick_block_at<'a>(
        &self,
        rect: egui::Rect,
        plane: OrthoPlane,
        level: &'a Level,
        pointer: egui::Pos2,
    ) -> Option<&'a Block> {
        let ua = plane.u_axis();
        let va = plane.v_axis();
        let wa = plane.w_axis();
        let mut best: Option<&Block> = None;
        for b in &level.blocks {
            if self.block_screen_rect(rect, plane, b).contains(pointer) {
                let replace = match best {
                    None => true,
                    Some(prev) => {
                        let area = (b.max[ua] - b.min[ua]) * (b.max[va] - b.min[va]);
                        let prev_area = (prev.max[ua] - prev.min[ua]) * (prev.max[va] - prev.min[va]);
                        b.max[wa] > prev.max[wa] + 0.01
                            || ((b.max[wa] - prev.max[wa]).abs() <= 0.01 && area < prev_area)
                    }
                };
                if replace {
                    best = Some(b);
                }
            }
        }
        best
    }
}

pub fn draw_topdown_canvas(
    ui: &mut egui::Ui,
    editor: &mut EditorState,
    topdown: &mut TopDownState,
    level: &mut Level,
    camera_3d: &Camera,
) {
    draw_ortho_canvas(ui, editor, topdown, level, camera_3d, OrthoPlane::TopXZ);
}

pub fn draw_ortho_canvas(
    ui: &mut egui::Ui,
    editor: &mut EditorState,
    topdown: &mut TopDownState,
    level: &mut Level,
    camera_3d: &Camera,
    plane: OrthoPlane,
) {
    let available = ui.available_size();
    let (rect, response) =
        ui.allocate_exact_size(available, egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);

    let ua = plane.u_axis();
    let va = plane.v_axis();
    let wa = plane.w_axis();

    // Hammer-style dark background
    painter.rect_filled(rect, 0.0, egui::Color32::from_rgb(20, 22, 26));

    // Zoom with scroll wheel centered around pointer
    if response.hovered() {
        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
        if scroll.abs() > 0.1 {
            let pointer = response.hover_pos().unwrap_or(rect.center());
            let before = topdown.screen_to_uv(rect, plane, pointer);
            let factor = (1.0 + scroll * 0.0025).clamp(0.75, 1.35);
            {
                let (_, zoom) = topdown.viewport_mut(plane);
                *zoom = (*zoom * factor).clamp(4.0, 110.0);
            }
            let after = topdown.screen_to_uv(rect, plane, pointer);
            let (center, _) = topdown.viewport_mut(plane);
            center[0] += before[0] - after[0];
            center[1] += before[1] - after[1];
        }
    }

    // Pan with Right or Middle mouse drag
    if response.dragged_by(egui::PointerButton::Secondary)
        || response.dragged_by(egui::PointerButton::Middle)
    {
        let delta = response.drag_delta();
        let vsign = plane.v_sign();
        let (center, zoom) = topdown.viewport_mut(plane);
        center[0] -= delta.x / *zoom;
        center[1] -= (delta.y / *zoom) * vsign;
    }

    let vp = topdown.viewport_for(plane);

    // Draw Grid
    let c0 = topdown.screen_to_uv(rect, plane, rect.min);
    let c1 = topdown.screen_to_uv(rect, plane, rect.max);
    let u_min = c0[0].min(c1[0]);
    let u_max = c0[0].max(c1[0]);
    let v_min = c0[1].min(c1[1]);
    let v_max = c0[1].max(c1[1]);

    let step = editor.grid_step.max(0.25);
    let minor_px = step * vp.zoom;
    let draw_step = if minor_px < 10.0 {
        (step * 4.0).max(1.0)
    } else {
        step
    };

    let u_start = (u_min / draw_step).floor() as i32 - 1;
    let u_end = (u_max / draw_step).ceil() as i32 + 1;
    let v_start = (v_min / draw_step).floor() as i32 - 1;
    let v_end = (v_max / draw_step).ceil() as i32 + 1;

    let minor_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(32, 36, 42));
    let major_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(48, 54, 64));

    let u_axis_col = if ua == 0 {
        egui::Color32::from_rgb(200, 75, 75)
    } else {
        egui::Color32::from_rgb(70, 120, 210)
    };
    let v_axis_col = if va == 1 {
        egui::Color32::from_rgb(75, 195, 95)
    } else {
        egui::Color32::from_rgb(70, 120, 210)
    };

    for iu in u_start..=u_end {
        let wu = iu as f32 * draw_step;
        let sx = topdown.uv_to_screen(rect, plane, wu, 0.0).x;
        let is_major = (wu.rem_euclid(4.0)).abs() < 1e-3;
        let stroke = if wu.abs() < 1e-3 {
            egui::Stroke::new(1.5_f32, v_axis_col)
        } else if is_major {
            major_stroke
        } else {
            minor_stroke
        };
        painter.line_segment([egui::pos2(sx, rect.min.y), egui::pos2(sx, rect.max.y)], stroke);
    }

    for iv in v_start..=v_end {
        let wv = iv as f32 * draw_step;
        let sy = topdown.uv_to_screen(rect, plane, 0.0, wv).y;
        let is_major = (wv.rem_euclid(4.0)).abs() < 1e-3;
        let stroke = if wv.abs() < 1e-3 {
            egui::Stroke::new(1.5_f32, u_axis_col)
        } else if is_major {
            major_stroke
        } else {
            minor_stroke
        };
        painter.line_segment([egui::pos2(rect.min.x, sy), egui::pos2(rect.max.x, sy)], stroke);
    }

    // In Side/Front views, show horizontal grid_y level guide line!
    if plane != OrthoPlane::TopXZ {
        let gy = topdown.uv_to_screen(rect, plane, 0.0, editor.grid_y).y;
        if gy >= rect.min.y && gy <= rect.max.y {
            painter.line_segment(
                [egui::pos2(rect.min.x, gy), egui::pos2(rect.max.x, gy)],
                egui::Stroke::new(1.2_f32, egui::Color32::from_rgba_unmultiplied(120, 225, 255, 130)),
            );
        }
    }

    // Sort blocks back-to-front along depth axis
    let mut sorted_blocks: Vec<&Block> = level.blocks.iter().collect();
    sorted_blocks.sort_by(|a, b| {
        a.max[wa]
            .partial_cmp(&b.max[wa])
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    for b in &sorted_blocks {
        let br_rect = topdown.block_screen_rect(rect, plane, b);
        if !br_rect.intersects(rect) {
            continue;
        }
        let is_primary = editor.selected_block == Some(b.id);
        let is_selected = editor.is_block_selected(b.id);
        let is_lava = b.tex_top == TextureKind::Lava as u32;
        let depth_t = ((b.max[wa] - b.min[wa]) / 8.0).clamp(0.0, 1.0);

        let fill = if is_lava {
            egui::Color32::from_rgba_unmultiplied(210, 85, 25, 110)
        } else if is_primary {
            egui::Color32::from_rgba_unmultiplied(250, 210, 50, 65)
        } else if is_selected {
            egui::Color32::from_rgba_unmultiplied(70, 215, 255, 65)
        } else {
            let v = (50.0 + depth_t * 75.0) as u8;
            egui::Color32::from_rgba_unmultiplied(v, v + 12, v + 22, 65)
        };

        let outline = if is_primary {
            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 220, 45))
        } else if is_selected {
            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(70, 220, 255))
        } else if is_lava {
            egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(255, 120, 40))
        } else {
            let v = (110.0 + depth_t * 105.0) as u8;
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(v, v + 18, v + 30))
        };

        if b.is_rotated() {
            let corners = b.rotated_corners();
            let pts: Vec<egui::Pos2> = corners
                .iter()
                .map(|c| topdown.world3_to_screen(rect, plane, c.to_array()))
                .collect();
            let edges = [
                (0, 1), (1, 2), (2, 3), (3, 0),
                (4, 5), (5, 6), (6, 7), (7, 4),
                (0, 4), (1, 5), (2, 6), (3, 7),
            ];
            for (ea, eb) in edges {
                painter.line_segment([pts[ea], pts[eb]], outline);
            }
        } else if !b.parts.is_empty() {
            for part in &b.parts {
                let pr = topdown.block_screen_rect(rect, plane, part);
                painter.rect_filled(pr, 0.0, fill);
                painter.rect_stroke(
                    pr,
                    0.0,
                    egui::Stroke::new(1.0_f32, outline.color.gamma_multiply(0.7)),
                );
            }
            painter.rect_stroke(br_rect, 0.0, outline);
        } else if plane == OrthoPlane::TopXZ {
            if let Some(pts) = b.xz_polygon() {
                let screen_pts: Vec<egui::Pos2> = pts
                    .iter()
                    .map(|p| topdown.uv_to_screen(rect, plane, p[0], p[1]))
                    .collect();
                painter.add(egui::Shape::convex_polygon(screen_pts, fill, outline));
            } else if let Some(sectors) = b.ring_sectors() {
                for sec in &sectors {
                    let screen_pts: Vec<egui::Pos2> = sec
                        .iter()
                        .map(|p| topdown.uv_to_screen(rect, plane, p[0], p[1]))
                        .collect();
                    painter.add(egui::Shape::convex_polygon(screen_pts, fill, egui::Stroke::NONE));
                }
                let c = br_rect.center();
                let rad_out = br_rect.width().min(br_rect.height()) * 0.5;
                painter.circle_stroke(c, rad_out, outline);
                painter.circle_stroke(c, rad_out * 0.48, outline);
            } else {
                painter.rect_filled(br_rect, 0.0, fill);
                painter.rect_stroke(br_rect, 0.0, outline);
            }
        } else {
            // Side / Front profile of ramps or boxes
            if b.shape.is_ramp() {
                let p_bl = topdown.world3_to_screen(rect, plane, [b.min[0], b.min[1], b.min[2]]);
                let p_br = topdown.world3_to_screen(rect, plane, [b.max[0], b.min[1], b.max[2]]);
                let p_tl = topdown.world3_to_screen(rect, plane, [b.min[0], b.max[1], b.min[2]]);
                let p_tr = topdown.world3_to_screen(rect, plane, [b.max[0], b.max[1], b.max[2]]);
                let poly = match (plane, b.shape) {
                    (OrthoPlane::FrontXY, BlockShape::RampPosX) => vec![p_bl, p_br, p_tr],
                    (OrthoPlane::FrontXY, BlockShape::RampNegX) => vec![p_bl, p_br, p_tl],
                    (OrthoPlane::SideZY, BlockShape::RampPosZ) => vec![p_bl, p_br, p_tr],
                    (OrthoPlane::SideZY, BlockShape::RampNegZ) => vec![p_bl, p_br, p_tl],
                    _ => vec![p_bl, p_br, p_tr, p_tl],
                };
                painter.add(egui::Shape::convex_polygon(poly, fill, outline));
            } else {
                painter.rect_filled(br_rect, 0.0, fill);
                painter.rect_stroke(br_rect, 0.0, outline);
            }
        }

        // Draw uphill direction arrow for ramps in TopXZ
        if plane == OrthoPlane::TopXZ && b.shape.is_ramp() && !b.is_rotated() {
            let dir = match b.shape {
                BlockShape::RampPosX => egui::vec2(1.0, 0.0),
                BlockShape::RampNegX => egui::vec2(-1.0, 0.0),
                BlockShape::RampPosZ => egui::vec2(0.0, 1.0),
                BlockShape::RampNegZ => egui::vec2(0.0, -1.0),
                _ => egui::vec2(0.0, 0.0),
            };
            let c = br_rect.center();
            let half_len = (br_rect.width().min(br_rect.height()) * 0.32).clamp(4.0, 18.0);
            let tip = c + dir * half_len;
            let perp = egui::vec2(-dir.y, dir.x);
            let arrow_stroke = egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 200, 90));
            painter.line_segment([c - dir * half_len, tip], arrow_stroke);
            painter.line_segment([tip, tip - dir * 5.0 + perp * 4.0], arrow_stroke);
            painter.line_segment([tip, tip - dir * 5.0 - perp * 4.0], arrow_stroke);
        }

        // Show handle squares & slightly expanded corner grab areas on selected block
        if is_selected {
            let handle_col = egui::Color32::from_rgb(255, 235, 80);
            let handle_stroke = egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(35, 28, 12));
            let grab_halo = egui::Stroke::new(
                1.0_f32,
                egui::Color32::from_rgba_unmultiplied(255, 225, 90, 85),
            );
            let [c00, c10, c11, c01] = topdown.rotated_plane_screen_corners(rect, plane, b);
            let corner_pts = [c00, c10, c11, c01];
            for pt in corner_pts {
                painter.rect_stroke(
                    egui::Rect::from_center_size(pt, egui::vec2(18.0, 18.0)),
                    2.0,
                    grab_halo,
                );
                let box_r = egui::Rect::from_center_size(pt, egui::vec2(9.5, 9.5));
                painter.rect_filled(box_r, 1.5, handle_col);
                painter.rect_stroke(box_r, 1.5, handle_stroke);
            }
            let mid_pts = [
                c00.lerp(c01, 0.5),
                c10.lerp(c11, 0.5),
                c00.lerp(c10, 0.5),
                c01.lerp(c11, 0.5),
            ];
            for pt in mid_pts {
                let box_r = egui::Rect::from_center_size(pt, egui::vec2(7.5, 7.5));
                painter.rect_filled(box_r, 1.0, handle_col);
                painter.rect_stroke(box_r, 1.0, handle_stroke);
            }
        }
    }

    // Draw Movers (Doors & Lifts)
    for m in &level.movers {
        let mr = topdown.bounds_screen_rect(rect, plane, m.min, m.max);
        painter.rect_filled(
            mr,
            0.0,
            egui::Color32::from_rgba_unmultiplied(185, 80, 235, 95),
        );
        painter.rect_stroke(
            mr,
            0.0,
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(220, 120, 255)),
        );
    }

    // Draw Triggers
    for t in &level.triggers {
        let tp = topdown.world3_to_screen(rect, plane, t.position);
        painter.rect_filled(
            egui::Rect::from_center_size(tp, egui::vec2(8.0, 8.0)),
            1.0,
            egui::Color32::from_rgb(255, 110, 40),
        );
    }

    // Draw Enemies
    for e in &level.enemies {
        let ep = if plane == OrthoPlane::TopXZ {
            topdown.world3_to_screen(rect, plane, e.position)
        } else {
            topdown.world3_to_screen(rect, plane, [e.position[0], e.position[1] + 0.85, e.position[2]])
        };
        let (rad, col) = match e.kind {
            crate::level::EnemyKind::Grunt => (5.0, egui::Color32::from_rgb(235, 65, 55)),
            crate::level::EnemyKind::Fiend => (6.0, egui::Color32::from_rgb(215, 45, 95)),
            crate::level::EnemyKind::Ogre => (7.5, egui::Color32::from_rgb(235, 145, 40)),
            crate::level::EnemyKind::Shambler => (9.0, egui::Color32::from_rgb(245, 225, 215)),
            crate::level::EnemyKind::Enforcer => (6.5, egui::Color32::from_rgb(75, 210, 245)),
            crate::level::EnemyKind::Cyborg => (8.0, egui::Color32::from_rgb(180, 120, 255)),
            crate::level::EnemyKind::Titan => (10.5, egui::Color32::from_rgb(255, 200, 60)),
            crate::level::EnemyKind::Fish => (5.5, egui::Color32::from_rgb(65, 215, 190)),
        };
        painter.circle_filled(ep, rad, col);
        painter.circle_stroke(
            ep,
            rad,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(255, 190, 140)),
        );
    }

    // Draw Pickups
    for p in &level.pickups {
        let pp = topdown.world3_to_screen(rect, plane, p.position);
        let col = match p.kind {
            PickupKind::Health | PickupKind::HealthSmall => egui::Color32::from_rgb(255, 75, 95),
            PickupKind::MegaHealth => egui::Color32::from_rgb(255, 215, 65),
            PickupKind::Armor => egui::Color32::from_rgb(75, 190, 255),
            PickupKind::Ammo | PickupKind::AmmoShellsSmall | PickupKind::AmmoShells => {
                egui::Color32::from_rgb(255, 175, 70)
            }
            PickupKind::AmmoNailsSmall | PickupKind::AmmoNails => {
                egui::Color32::from_rgb(245, 210, 65)
            }
            PickupKind::AmmoRocketsSmall | PickupKind::AmmoRockets => {
                egui::Color32::from_rgb(255, 95, 55)
            }
            PickupKind::AmmoCellsSmall | PickupKind::AmmoCells => {
                egui::Color32::from_rgb(85, 225, 255)
            }
            PickupKind::WeaponShotgun => egui::Color32::from_rgb(255, 165, 75),
            PickupKind::WeaponNailgun => egui::Color32::from_rgb(245, 200, 95),
            PickupKind::WeaponRocketLauncher => egui::Color32::from_rgb(255, 95, 55),
            PickupKind::WeaponRailgun => egui::Color32::from_rgb(95, 235, 255),
            PickupKind::KeyRed => egui::Color32::from_rgb(255, 45, 55),
            PickupKind::KeyBlue => egui::Color32::from_rgb(55, 175, 255),
            PickupKind::KeyGold => egui::Color32::from_rgb(255, 200, 45),
            PickupKind::QuadDamage => egui::Color32::from_rgb(195, 75, 255),
            PickupKind::Haste => egui::Color32::from_rgb(75, 255, 220),
            PickupKind::Backpack => egui::Color32::from_rgb(245, 185, 80),
        };
        painter.rect_filled(
            egui::Rect::from_center_size(pp, egui::vec2(7.0, 7.0)),
            2.0,
            col,
        );
    }

    // Draw Destructibles (Crates & Barrels)
    for d in &level.destructibles {
        let dp = topdown.world3_to_screen(rect, plane, d.position);
        match d.kind {
            DestructibleKind::Crate => {
                painter.rect_filled(
                    egui::Rect::from_center_size(dp, egui::vec2(8.0, 8.0)),
                    1.0,
                    egui::Color32::from_rgb(165, 105, 55),
                );
            }
            DestructibleKind::Barrel => {
                painter.circle_filled(dp, 4.5, egui::Color32::from_rgb(235, 65, 45));
                painter.circle_stroke(dp, 4.5, egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(255, 220, 65)));
            }
        }
    }

    // Draw Level Exits (Slipgates)
    for ex in &level.exits {
        let er = topdown.bounds_screen_rect(rect, plane, ex.min, ex.max);
        painter.rect_filled(
            er,
            2.0,
            egui::Color32::from_rgba_unmultiplied(60, 175, 255, 115),
        );
        painter.rect_stroke(
            er,
            2.0,
            egui::Stroke::new(1.8_f32, egui::Color32::from_rgb(120, 225, 255)),
        );
        painter.text(
            er.center(),
            egui::Align2::CENTER_CENTER,
            &ex.next_map,
            egui::FontId::proportional(10.0),
            egui::Color32::WHITE,
        );
    }

    // Draw Lights
    for (idx, light) in level.lights.iter().enumerate() {
        let lp = topdown.world3_to_screen(rect, plane, light.position);
        let lc = egui::Color32::from_rgb(
            (light.color[0] * 255.0) as u8,
            (light.color[1] * 255.0) as u8,
            (light.color[2] * 255.0) as u8,
        );
        if editor.selected_entity == Some(SelectedEntity::Light(idx)) {
            painter.circle_stroke(
                lp,
                light.radius * vp.zoom,
                egui::Stroke::new(1.0_f32, lc.gamma_multiply(0.5)),
            );
            painter.circle_stroke(
                lp,
                8.0,
                egui::Stroke::new(2.0_f32, egui::Color32::YELLOW),
            );
        }
        painter.circle_filled(lp, 4.5, lc);
    }

    // Draw Jump Pads
    for (idx, pad) in level.jump_pads.iter().enumerate() {
        let pp = topdown.world3_to_screen(rect, plane, pad.position);
        let r_px = if plane == OrthoPlane::TopXZ {
            (pad.radius * vp.zoom).max(6.0)
        } else {
            6.5
        };
        painter.circle_filled(
            pp,
            r_px,
            egui::Color32::from_rgba_unmultiplied(255, 130, 35, 95),
        );
        painter.circle_stroke(
            pp,
            r_px,
            egui::Stroke::new(
                if editor.selected_entity == Some(SelectedEntity::JumpPad(idx)) {
                    2.5_f32
                } else {
                    1.5_f32
                },
                if editor.selected_entity == Some(SelectedEntity::JumpPad(idx)) {
                    egui::Color32::YELLOW
                } else {
                    egui::Color32::from_rgb(255, 175, 65)
                },
            ),
        );
    }

    // Draw Teleporters (Source pad -> Target crosshair)
    for (idx, tp) in level.teleporters.iter().enumerate() {
        let sp = topdown.world3_to_screen(rect, plane, tp.source);
        let dp = topdown.world3_to_screen(rect, plane, tp.target);
        let r_px = if plane == OrthoPlane::TopXZ {
            (tp.radius * vp.zoom).max(6.0)
        } else {
            6.5
        };
        let is_sel = editor.selected_entity == Some(SelectedEntity::Teleporter(idx));
        let col = if is_sel {
            egui::Color32::YELLOW
        } else {
            egui::Color32::from_rgb(70, 235, 255)
        };
        painter.line_segment([sp, dp], egui::Stroke::new(1.3_f32, col.gamma_multiply(0.75)));
        painter.circle_stroke(sp, r_px, egui::Stroke::new(2.0_f32, col));
        painter.circle_filled(sp, 4.0, col);
        painter.circle_stroke(dp, 5.0, egui::Stroke::new(1.5_f32, col));
    }

    // Highlight any other selected entity
    if let Some(sel) = editor.selected_entity {
        let sel_pos = match sel {
            SelectedEntity::Enemy(i) => level.enemies.get(i).map(|e| {
                if plane == OrthoPlane::TopXZ {
                    e.position
                } else {
                    [e.position[0], e.position[1] + 0.85, e.position[2]]
                }
            }),
            SelectedEntity::Pickup(i) => level.pickups.get(i).map(|p| p.position),
            SelectedEntity::Destructible(i) => level.destructibles.get(i).map(|d| d.position),
            SelectedEntity::Trigger(i) => level.triggers.get(i).map(|t| t.position),
            _ => None,
        };
        if let Some(pos) = sel_pos {
            let p = topdown.world3_to_screen(rect, plane, pos);
            painter.circle_stroke(p, 9.0, egui::Stroke::new(2.0_f32, egui::Color32::YELLOW));
        }
    }

    // Draw Player Spawns (Primary #1 + additional MP spawns)
    let draw_spawn_marker = |pos: [f32; 3], yaw: f32, col: egui::Color32, num: usize, selected: bool| {
        let p = topdown.world3_to_screen(rect, plane, pos);
        painter.circle_filled(p, 5.5, col);
        if selected {
            painter.circle_stroke(p, 9.0, egui::Stroke::new(2.0_f32, egui::Color32::YELLOW));
        }
        if plane == OrthoPlane::TopXZ {
            let dir = egui::vec2(yaw.sin(), -yaw.cos());
            painter.line_segment([p, p + dir * 16.0], egui::Stroke::new(2.0_f32, col));
        }
        painter.text(
            p + egui::vec2(7.0, -7.0),
            egui::Align2::LEFT_BOTTOM,
            format!("{num}"),
            egui::FontId::proportional(10.0),
            col,
        );
    };
    draw_spawn_marker(
        level.player_spawn,
        level.player_yaw,
        egui::Color32::from_rgb(60, 240, 90),
        1,
        false,
    );
    for (idx_s, extra) in level.player_spawns.iter().enumerate() {
        let team_col = match extra.team {
            1 => egui::Color32::from_rgb(245, 75, 75),
            2 => egui::Color32::from_rgb(75, 155, 255),
            _ => egui::Color32::from_rgb(55, 225, 195),
        };
        draw_spawn_marker(
            extra.position,
            extra.yaw,
            team_col,
            idx_s + 2,
            editor.selected_entity == Some(SelectedEntity::PlayerSpawn(idx_s)),
        );
    }
    for flag in &level.flags {
        let fp = topdown.world3_to_screen(rect, plane, flag.position);
        let fcol = if flag.team == 1 {
            egui::Color32::from_rgb(255, 65, 65)
        } else {
            egui::Color32::from_rgb(65, 150, 255)
        };
        let pts = vec![
            fp + egui::vec2(0.0, -8.0),
            fp + egui::vec2(7.0, 0.0),
            fp + egui::vec2(0.0, 8.0),
            fp + egui::vec2(-7.0, 0.0),
        ];
        painter.add(egui::Shape::convex_polygon(
            pts,
            fcol.linear_multiply(0.55),
            egui::Stroke::new(1.5_f32, fcol),
        ));
    }

    // Draw 3D Camera position (& FOV cone in TopXZ)
    let cam_p = topdown.world3_to_screen(rect, plane, camera_3d.position.to_array());
    if plane == OrthoPlane::TopXZ {
        let cam_fwd = camera_3d.forward_flat();
        let angle = cam_fwd.z.atan2(cam_fwd.x);
        let half_fov = (camera_3d.fov_y_deg * 0.5).to_radians();
        for sign in [-1.0_f32, 1.0] {
            let a = angle + sign * half_fov;
            let ray = egui::vec2(a.cos(), a.sin()) * 26.0;
            painter.line_segment(
                [cam_p, cam_p + ray],
                egui::Stroke::new(1.2_f32, egui::Color32::from_rgba_unmultiplied(220, 235, 255, 160)),
            );
        }
    }
    painter.circle_filled(cam_p, 4.0, egui::Color32::WHITE);

    // Handle pointer hover & Left-button interactions
    let pointer_pos = response.hover_pos().or_else(|| {
        if response.dragged_by(egui::PointerButton::Primary) {
            ui.input(|i| i.pointer.interact_pos())
        } else {
            None
        }
    });

    // Edge & corner hover highlight when in SelectEdit
    if topdown.drag.is_none() && editor.tool == EditorTool::SelectEdit {
        if let (Some(sel_id), Some(ptr)) = (editor.selected_block, pointer_pos) {
            if let Some(b) = level.get_block(sel_id) {
                let mask = topdown.hit_test_edges(rect, plane, b, ptr);
                if mask != 0 {
                    let [c00, c10, c11, c01] = topdown.rotated_plane_screen_corners(rect, plane, b);
                    let hl_col = egui::Color32::from_rgb(80, 235, 255);
                    let hl = egui::Stroke::new(3.5_f32, hl_col);
                    if mask & EDGE_MIN_U != 0 {
                        painter.line_segment([c00, c01], hl);
                    }
                    if mask & EDGE_MAX_U != 0 {
                        painter.line_segment([c10, c11], hl);
                    }
                    if mask & EDGE_MIN_V != 0 {
                        painter.line_segment([c00, c10], hl);
                    }
                    if mask & EDGE_MAX_V != 0 {
                        painter.line_segment([c01, c11], hl);
                    }
                    let u_hit = (mask & (EDGE_MIN_U | EDGE_MAX_U)) != 0;
                    let v_hit = (mask & (EDGE_MIN_V | EDGE_MAX_V)) != 0;
                    if u_hit && v_hit {
                        let corner = match (mask & EDGE_MAX_U != 0, mask & EDGE_MAX_V != 0) {
                            (false, false) => c00,
                            (true, false) => c10,
                            (true, true) => c11,
                            (false, true) => c01,
                        };
                        painter.rect_filled(
                            egui::Rect::from_center_size(corner, egui::vec2(13.0, 13.0)),
                            2.0,
                            hl_col,
                        );
                        painter.rect_stroke(
                            egui::Rect::from_center_size(corner, egui::vec2(20.0, 20.0)),
                            3.0,
                            egui::Stroke::new(1.5_f32, hl_col),
                        );
                        let center = egui::pos2((c00.x + c11.x) * 0.5, (c00.y + c11.y) * 0.5);
                        let dir = corner - center;
                        ui.ctx().set_cursor_icon(if dir.x * dir.y >= 0.0 {
                            egui::CursorIcon::ResizeNwSe
                        } else {
                            egui::CursorIcon::ResizeNeSw
                        });
                    } else if u_hit {
                        let outward = if mask & EDGE_MIN_U != 0 {
                            c00.lerp(c01, 0.5) - c10.lerp(c11, 0.5)
                        } else {
                            c10.lerp(c11, 0.5) - c00.lerp(c01, 0.5)
                        };
                        ui.ctx().set_cursor_icon(if outward.x.abs() >= outward.y.abs() {
                            egui::CursorIcon::ResizeHorizontal
                        } else {
                            egui::CursorIcon::ResizeVertical
                        });
                    } else if v_hit {
                        let outward = if mask & EDGE_MIN_V != 0 {
                            c00.lerp(c10, 0.5) - c01.lerp(c11, 0.5)
                        } else {
                            c01.lerp(c11, 0.5) - c00.lerp(c10, 0.5)
                        };
                        ui.ctx().set_cursor_icon(if outward.x.abs() >= outward.y.abs() {
                            egui::CursorIcon::ResizeHorizontal
                        } else {
                            egui::CursorIcon::ResizeVertical
                        });
                    }
                }
            }
        }
    }

    // Start Left-button drag or click
    if response.drag_started_by(egui::PointerButton::Primary) {
        if let Some(ptr) = pointer_pos {
            let world_uv = topdown.screen_to_uv(rect, plane, ptr);
            let snapped = [
                editor.snap_round(world_uv[0]),
                editor.snap_round(world_uv[1]),
            ];
            match editor.tool {
                EditorTool::PlaceBlock => {
                    topdown.drag = Some(TopDownDrag::CreateBox {
                        plane,
                        start_uv: snapped,
                        cur_uv: snapped,
                    });
                }
                EditorTool::SelectEdit => {
                    if let Some(sel_id) = editor.selected_block {
                        if let Some(b) = level.get_block(sel_id).cloned() {
                            let mask = topdown.hit_test_edges(rect, plane, &b, ptr);
                            if mask != 0 {
                                topdown.drag = Some(TopDownDrag::StretchEdges {
                                    plane,
                                    block_id: sel_id,
                                    mask,
                                    orig_min: b.min,
                                    orig_max: b.max,
                                    snapshot: level.clone(),
                                    undo_pushed: false,
                                });
                            } else if topdown.block_screen_rect(rect, plane, &b).contains(ptr) {
                                topdown.drag = Some(TopDownDrag::MoveBlock {
                                    plane,
                                    block_id: sel_id,
                                    grab_uv: world_uv,
                                    orig_min: b.min,
                                    orig_max: b.max,
                                    snapshot: level.clone(),
                                    undo_pushed: false,
                                });
                            }
                        }
                    }
                    if topdown.drag.is_none() {
                        if let Some(ent) = topdown.pick_entity_at(rect, plane, level, ptr) {
                            if let Some((orig_a, orig_b)) = TopDownState::entity_orig_pair(level, ent) {
                                editor.clear_block_selection();
                                editor.selected_entity = Some(ent);
                                editor.status_msg = format!(
                                    "Przeciąganie: {} ({})",
                                    EditorState::selected_entity_label(ent),
                                    plane.label()
                                );
                                topdown.drag = Some(TopDownDrag::MoveEntity {
                                    plane,
                                    entity: ent,
                                    grab_uv: world_uv,
                                    orig_a,
                                    orig_b,
                                    snapshot: level.clone(),
                                    undo_pushed: false,
                                });
                            }
                        } else if let Some(picked) = topdown.pick_block_at(rect, plane, level, ptr) {
                            let picked_id = picked.id;
                            let orig_min = picked.min;
                            let orig_max = picked.max;
                            let shift_mod = ui.input(|i| i.modifiers.shift);
                            if !shift_mod {
                                editor.select_single_block(picked_id);
                                editor.status_msg = format!("Zaznaczono blok #{picked_id} ({})", plane.label());
                                topdown.drag = Some(TopDownDrag::MoveBlock {
                                    plane,
                                    block_id: picked_id,
                                    grab_uv: world_uv,
                                    orig_min,
                                    orig_max,
                                    snapshot: level.clone(),
                                    undo_pushed: false,
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // Update active drag if started in THIS plane
    let mut create_preview: Option<(f32, f32, f32, f32)> = None;
    let active_matches_plane = match &topdown.drag {
        Some(TopDownDrag::CreateBox { plane: p, .. })
        | Some(TopDownDrag::StretchEdges { plane: p, .. })
        | Some(TopDownDrag::MoveBlock { plane: p, .. })
        | Some(TopDownDrag::MoveEntity { plane: p, .. }) => *p == plane,
        None => false,
    };

    if active_matches_plane && response.dragged_by(egui::PointerButton::Primary) {
        if let Some(ptr) = pointer_pos {
            let world_uv = topdown.screen_to_uv(rect, plane, ptr);
            let min_size = editor.grid_step.max(0.25);

            if let Some(drag) = topdown.drag.as_mut() {
                match drag {
                    TopDownDrag::CreateBox { start_uv, cur_uv, .. } => {
                        *cur_uv = [
                            editor.snap_round(world_uv[0]),
                            editor.snap_round(world_uv[1]),
                        ];
                        let u0 = start_uv[0].min(cur_uv[0]);
                        let u1 = start_uv[0].max(cur_uv[0]).max(u0 + min_size);
                        let v0 = start_uv[1].min(cur_uv[1]);
                        let v1 = start_uv[1].max(cur_uv[1]).max(v0 + min_size);
                        create_preview = Some((u0, v0, u1, v1));
                    }
                    TopDownDrag::StretchEdges {
                        plane: drag_plane,
                        block_id,
                        mask,
                        orig_min,
                        orig_max,
                        snapshot,
                        undo_pushed,
                    } => {
                        if let Some(b) = level.get_block_mut(*block_id) {
                            let (nmin, nmax) = TopDownState::stretch_block_bounds(
                                b,
                                *drag_plane,
                                *mask,
                                *orig_min,
                                *orig_max,
                                world_uv,
                                min_size,
                                editor.grid_step,
                            );
                            if nmin != b.min || nmax != b.max {
                                if !*undo_pushed {
                                    editor.push_undo(snapshot);
                                    *undo_pushed = true;
                                }
                                b.apply_bounds(nmin, nmax);
                                editor.mesh_dirty = true;
                                editor.status_msg = format!(
                                    "Rozciągnięto #{}: {:.2} x {:.2} x {:.2}",
                                    block_id,
                                    nmax[0] - nmin[0],
                                    nmax[1] - nmin[1],
                                    nmax[2] - nmin[2]
                                );
                            }
                        }
                    }
                    TopDownDrag::MoveBlock {
                        block_id,
                        grab_uv,
                        orig_min,
                        orig_max,
                        snapshot,
                        undo_pushed,
                        ..
                    } => {
                        let du = editor.snap_round(world_uv[0] - grab_uv[0]);
                        let dv = editor.snap_round(world_uv[1] - grab_uv[1]);
                        if let Some(b) = level.get_block_mut(*block_id) {
                            let mut nmin = *orig_min;
                            let mut nmax = *orig_max;
                            nmin[ua] += du;
                            nmax[ua] += du;
                            nmin[va] += dv;
                            nmax[va] += dv;
                            if nmin != b.min || nmax != b.max {
                                if !*undo_pushed {
                                    editor.push_undo(snapshot);
                                    *undo_pushed = true;
                                }
                                b.apply_bounds(nmin, nmax);
                                editor.mesh_dirty = true;
                                editor.status_msg = format!("Przesunięto blok #{block_id}");
                            }
                        }
                    }
                    TopDownDrag::MoveEntity {
                        entity,
                        grab_uv,
                        orig_a,
                        orig_b,
                        snapshot,
                        undo_pushed,
                        ..
                    } => {
                        let du = editor.snap_round(world_uv[0] - grab_uv[0]);
                        let dv = editor.snap_round(world_uv[1] - grab_uv[1]);
                        if du.abs() > 1e-4 || dv.abs() > 1e-4 {
                            if !*undo_pushed {
                                editor.push_undo(snapshot);
                                *undo_pushed = true;
                            }
                            let move_pt = |p: &mut [f32; 3]| {
                                *p = *orig_a;
                                p[ua] = orig_a[ua] + du;
                                p[va] = orig_a[va] + dv;
                            };
                            match *entity {
                                SelectedEntity::Exit(i) if i < level.exits.len() => {
                                    let mut nmin = *orig_a;
                                    let mut nmax = *orig_b;
                                    nmin[ua] += du; nmax[ua] += du;
                                    nmin[va] += dv; nmax[va] += dv;
                                    level.exits[i].min = nmin;
                                    level.exits[i].max = nmax;
                                }
                                SelectedEntity::Mover(i) if i < level.movers.len() => {
                                    let mut nmin = *orig_a;
                                    let mut nmax = *orig_b;
                                    nmin[ua] += du; nmax[ua] += du;
                                    nmin[va] += dv; nmax[va] += dv;
                                    level.movers[i].min = nmin;
                                    level.movers[i].max = nmax;
                                }
                                SelectedEntity::PlayerSpawn(i) if i < level.player_spawns.len() => move_pt(&mut level.player_spawns[i].position),
                                SelectedEntity::JumpPad(i) if i < level.jump_pads.len() => move_pt(&mut level.jump_pads[i].position),
                                SelectedEntity::Teleporter(i) if i < level.teleporters.len() => move_pt(&mut level.teleporters[i].source),
                                SelectedEntity::Enemy(i) if i < level.enemies.len() => move_pt(&mut level.enemies[i].position),
                                SelectedEntity::Pickup(i) if i < level.pickups.len() => move_pt(&mut level.pickups[i].position),
                                SelectedEntity::Destructible(i) if i < level.destructibles.len() => move_pt(&mut level.destructibles[i].position),
                                SelectedEntity::Trigger(i) if i < level.triggers.len() => move_pt(&mut level.triggers[i].position),
                                SelectedEntity::Light(i) if i < level.lights.len() => move_pt(&mut level.lights[i].position),
                                _ => {}
                            }
                            editor.status_msg = format!(
                                "Przesuwanie: {}",
                                EditorState::selected_entity_label(*entity)
                            );
                        }
                    }
                }
            }
        }
    }

    if let Some((u0, v0, u1, v1)) = create_preview {
        let preview_rect = egui::Rect::from_two_pos(
            topdown.uv_to_screen(rect, plane, u0, v0),
            topdown.uv_to_screen(rect, plane, u1, v1),
        );
        painter.rect_filled(
            preview_rect,
            0.0,
            egui::Color32::from_rgba_unmultiplied(60, 240, 110, 60),
        );
        painter.rect_stroke(
            preview_rect,
            0.0,
            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(90, 255, 130)),
        );
        painter.text(
            preview_rect.left_top() + egui::vec2(4.0, 4.0),
            egui::Align2::LEFT_TOP,
            format!("{:.2} x {:.2}", u1 - u0, v1 - v0),
            egui::FontId::monospace(12.0),
            egui::Color32::from_rgb(130, 255, 160),
        );
    }

    // Finish drag
    if active_matches_plane && response.drag_stopped_by(egui::PointerButton::Primary) {
        if let Some(drag) = topdown.drag.take() {
            if let TopDownDrag::CreateBox { start_uv, cur_uv, .. } = drag {
                let min_size = editor.grid_step.max(0.25);
                let u0 = start_uv[0].min(cur_uv[0]);
                let u1 = start_uv[0].max(cur_uv[0]).max(u0 + min_size);
                let v0 = start_uv[1].min(cur_uv[1]);
                let v1 = start_uv[1].max(cur_uv[1]).max(v0 + min_size);

                let mut bmin = [0.0_f32; 3];
                let mut bmax = [0.0_f32; 3];
                bmin[ua] = u0;
                bmax[ua] = u1;
                bmin[va] = v0;
                bmax[va] = v1;
                if wa == 1 {
                    bmin[1] = editor.grid_y;
                    bmax[1] = editor.grid_y + editor.brush_size[1].max(0.25);
                } else {
                    let half_w = editor.brush_size[wa].max(0.25) * 0.5;
                    let mid = editor.snap_round(camera_3d.position[wa]);
                    bmin[wa] = mid - half_w;
                    bmax[wa] = mid + half_w;
                }

                editor.push_undo(level);
                let id = level.add_shaped_block(
                    bmin,
                    bmax,
                    editor.active_tex,
                    editor.active_tex,
                    editor.active_tex,
                    editor.brush_shape,
                );
                editor.select_single_block(id);
                editor.mesh_dirty = true;
                editor.status_msg = format!(
                    "Dodano {} #{id} ({})",
                    editor.brush_shape.label(),
                    plane.label()
                );
            }
        }
    }

    // Single click (no drag) in 2D canvas
    if response.clicked_by(egui::PointerButton::Primary) {
        if let Some(ptr) = pointer_pos {
            let world_uv = topdown.screen_to_uv(rect, plane, ptr);
            let make_pos3 = |default_w: f32| -> [f32; 3] {
                let mut p = [0.0_f32; 3];
                p[ua] = editor.snap_round(world_uv[0]);
                p[va] = editor.snap_round(world_uv[1]);
                p[wa] = default_w;
                p
            };
            match editor.tool {
                EditorTool::PlaceBlock => {
                    let u0 = editor.snap_floor(world_uv[0]);
                    let v0 = editor.snap_floor(world_uv[1]);
                    let mut bmin = [0.0_f32; 3];
                    let mut bmax = [0.0_f32; 3];
                    bmin[ua] = u0;
                    bmax[ua] = u0 + editor.brush_size[ua];
                    bmin[va] = v0;
                    bmax[va] = v0 + editor.brush_size[va];
                    if wa == 1 {
                        bmin[1] = editor.grid_y;
                        bmax[1] = editor.grid_y + editor.brush_size[1];
                    } else {
                        let half_w = editor.brush_size[wa].max(0.25) * 0.5;
                        let mid = editor.snap_round(camera_3d.position[wa]);
                        bmin[wa] = mid - half_w;
                        bmax[wa] = mid + half_w;
                    }
                    editor.push_undo(level);
                    let id = level.add_shaped_block(
                        bmin,
                        bmax,
                        editor.active_tex,
                        editor.active_tex,
                        editor.active_tex,
                        editor.brush_shape,
                    );
                    editor.select_single_block(id);
                    editor.mesh_dirty = true;
                    editor.status_msg = format!("Dodano {} #{id}", editor.brush_shape.label());
                }
                EditorTool::SelectEdit => {
                    let hit_ent = topdown.pick_entity_at(rect, plane, level, ptr);
                    if let Some(ent) = hit_ent {
                        editor.clear_block_selection();
                        editor.selected_entity = Some(ent);
                        editor.status_msg = format!(
                            "Zaznaczono w 2D: {} (Del/X: usuń)",
                            EditorState::selected_entity_label(ent)
                        );
                    } else {
                        editor.selected_entity = None;
                        let shift_mod = ui.input(|i| i.modifiers.shift);
                        if let Some(id) = topdown.pick_block_at(rect, plane, level, ptr).map(|b| b.id) {
                            if shift_mod {
                                editor.toggle_block_selection(id);
                                let n = editor.selected_block_ids().len();
                                editor.status_msg = format!("Zaznaczono {n} brył (Ctrl+M: scal)");
                            } else {
                                editor.select_single_block(id);
                                editor.status_msg = format!("Zaznaczono blok #{id}");
                            }
                        } else if !shift_mod {
                            editor.clear_block_selection();
                        }
                    }
                }
                EditorTool::PlaceLight => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y + 2.0
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    level.lights.push(PointLight {
                        position: pos,
                        color: editor.new_light_color,
                        intensity: editor.new_light_intensity,
                        radius: editor.new_light_radius,
                    });
                    editor.selected_entity = Some(SelectedEntity::Light(level.lights.len() - 1));
                    editor.clear_block_selection();
                    editor.status_msg = format!("Dodano światło #{}", level.lights.len());
                }
                EditorTool::SetSpawn => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y + 0.05
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    if editor.new_spawn_add_extra {
                        let id = level.alloc_id();
                        level.player_spawns.push(crate::level::PlayerSpawnPoint {
                            id,
                            position: pos,
                            yaw: level.player_yaw,
                            team: editor.new_spawn_team,
                        });
                        editor.selected_entity =
                            Some(SelectedEntity::PlayerSpawn(level.player_spawns.len() - 1));
                        editor.status_msg = format!(
                            "Dodano spawn MP #{} (2D): ({:.1}, {:.1}, {:.1})",
                            level.player_spawns.len() + 1,
                            pos[0],
                            pos[1],
                            pos[2]
                        );
                    } else {
                        level.player_spawn = pos;
                        editor.status_msg = format!(
                            "Ustawiono główny spawn 2D: ({:.1}, {:.1}, {:.1})",
                            pos[0], pos[1], pos[2]
                        );
                    }
                }
                EditorTool::PlaceMover => {
                    let u0 = editor.snap_floor(world_uv[0]);
                    let v0 = editor.snap_floor(world_uv[1]);
                    let mut mmin = [0.0_f32; 3];
                    let mut mmax = [0.0_f32; 3];
                    mmin[ua] = u0; mmax[ua] = u0 + editor.brush_size[ua];
                    mmin[va] = v0; mmax[va] = v0 + editor.brush_size[va];
                    if wa == 1 {
                        mmin[1] = editor.grid_y;
                        mmax[1] = editor.grid_y + editor.brush_size[1];
                    } else {
                        let hw = editor.brush_size[wa] * 0.5;
                        let mid = editor.snap_round(camera_3d.position[wa]);
                        mmin[wa] = mid - hw;
                        mmax[wa] = mid + hw;
                    }
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.movers.push(Mover {
                        id,
                        tag: editor.new_mover_tag.clone(),
                        kind: editor.new_mover_kind,
                        min: mmin,
                        max: mmax,
                        open_offset: editor.new_mover_offset,
                        speed: 3.5,
                        wait_time: 2.5,
                        auto_open: editor.new_mover_auto,
                        tex_sides: editor.active_tex,
                        tex_top: editor.active_tex,
                        tex_bottom: editor.active_tex,
                        required_key: None,
                    });
                    editor.status_msg = format!("Dodano {} 2D", editor.new_mover_kind.label());
                }
                EditorTool::PlaceTrigger => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y + 1.1
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.triggers.push(TriggerButton {
                        id,
                        position: pos,
                        target_tag: editor.new_trigger_tag.clone(),
                        kind: editor.new_trigger_kind,
                        one_shot: false,
                        yaw: 0.0,
                    });
                    editor.status_msg = format!("Dodano trigger 2D -> [{}]", editor.new_trigger_tag);
                }
                EditorTool::PlaceEnemy => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y + 0.05
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.enemies.push(EnemySpawn {
                        id,
                        position: pos,
                        yaw: 0.0,
                        kind: editor.new_enemy_kind,
                    });
                    editor.status_msg = format!("Dodano przeciwnika 2D: {}", editor.new_enemy_kind.label());
                }
                EditorTool::PlacePickup => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y + 0.45
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.pickups.push(PickupSpawn {
                        id,
                        position: pos,
                        kind: editor.new_pickup_kind,
                    });
                    editor.status_msg = format!("Dodano pickup 2D: {}", editor.new_pickup_kind.label());
                }
                EditorTool::PlaceDestructible => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.destructibles.push(DestructibleSpawn {
                        id,
                        position: pos,
                        kind: editor.new_destructible_kind,
                    });
                    editor.status_msg = format!("Dodano 2D: {}", editor.new_destructible_kind.label());
                }
                EditorTool::PlaceExit => {
                    let u0 = editor.snap_floor(world_uv[0]);
                    let v0 = editor.snap_floor(world_uv[1]);
                    let mut emin = [0.0_f32; 3];
                    let mut emax = [0.0_f32; 3];
                    emin[ua] = u0; emax[ua] = u0 + editor.brush_size[ua];
                    emin[va] = v0; emax[va] = v0 + editor.brush_size[va];
                    if wa == 1 {
                        emin[1] = editor.grid_y;
                        emax[1] = editor.grid_y + editor.brush_size[1];
                    } else {
                        let hw = editor.brush_size[wa] * 0.5;
                        let mid = editor.snap_round(camera_3d.position[wa]);
                        emin[wa] = mid - hw;
                        emax[wa] = mid + hw;
                    }
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.exits.push(LevelExit::simple(
                        id,
                        emin,
                        emax,
                        editor.new_exit_next_map.clone(),
                    ));
                    editor.selected_entity = Some(SelectedEntity::Exit(level.exits.len() - 1));
                    editor.clear_block_selection();
                    editor.status_msg =
                        format!("Dodano portal 2D -> {}", editor.new_exit_next_map);
                }
                EditorTool::PlaceJumpPad => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y + 0.02
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.jump_pads.push(JumpPad::simple(
                        id,
                        pos,
                        editor.new_jump_pad_vel,
                        editor.new_jump_pad_radius,
                    ));
                    editor.selected_entity =
                        Some(SelectedEntity::JumpPad(level.jump_pads.len() - 1));
                    editor.clear_block_selection();
                    editor.status_msg = format!(
                        "Dodano Jump Pad 2D ({:.1}, {:.1}, {:.1})",
                        pos[0], pos[1], pos[2]
                    );
                }
                EditorTool::PlaceTeleporter => {
                    let pos = make_pos3(if wa == 1 {
                        editor.grid_y + 0.02
                    } else {
                        editor.snap_round(camera_3d.position[wa])
                    });
                    editor.push_undo(level);
                    let id = level.alloc_id();
                    level.teleporters.push(Teleporter::simple(
                        id,
                        pos,
                        editor.new_teleporter_target,
                        editor.new_teleporter_yaw,
                        1.05,
                    ));
                    editor.selected_entity =
                        Some(SelectedEntity::Teleporter(level.teleporters.len() - 1));
                    editor.clear_block_selection();
                    editor.status_msg = format!(
                        "Dodano Teleporter 2D ({:.1}, {:.1}, {:.1})",
                        pos[0], pos[1], pos[2]
                    );
                }
            }
        }
    }

    // Legend overlay in top-left of 2D canvas
    painter.text(
        rect.left_top() + egui::vec2(8.0, 8.0),
        egui::Align2::LEFT_TOP,
        format!(
            "HAMMER {} | PPM/ŚPM: Przesuwanie | Scroll: Zoom | LPM: Rysuj/Rozciągaj",
            plane.label()
        ),
        egui::FontId::proportional(11.5),
        egui::Color32::from_rgba_unmultiplied(210, 220, 230, 190),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enlarged_corner_and_edge_grab_zones_catch_outside_wall_outline() {
        let state = TopDownState::default(); // zoom = 24 px/m, center_xz = [0, 0]
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        // Thin vertical wall: X in [0.0..0.5] (12px wide), Z in [-2.0..2.0] (96px tall)
        let block = Block::new(1, [0.0, 0.0, -2.0], [0.5, 2.0, 2.0], 0, 0, 0);
        let scr = state.block_screen_rect(rect, OrthoPlane::TopXZ, &block);

        // 12px outside the top-right corner should grab BOTH MAX_U and MIN_V!
        let outside_tr = scr.right_top() + egui::vec2(12.0, -12.0);
        assert_eq!(
            state.hit_test_edges(rect, OrthoPlane::TopXZ, &block, outside_tr),
            EDGE_MAX_U | EDGE_MIN_V
        );

        // 11px outside the left edge center should grab EDGE_MIN_U
        let outside_left = egui::pos2(scr.left() - 11.0, scr.center().y);
        assert_eq!(
            state.hit_test_edges(rect, OrthoPlane::TopXZ, &block, outside_left),
            EDGE_MIN_U
        );

        // Dead center of a thin 12px wall remains free for MoveBlock (mask == 0)
        assert_eq!(
            state.hit_test_edges(rect, OrthoPlane::TopXZ, &block, scr.center()),
            0
        );
    }

    #[test]
    fn rotated_block_edge_hit_test_and_stretch_preserve_rotation_and_anchor() {
        let state = TopDownState::default();
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(800.0, 600.0));
        let mut block = Block::new(2, [0.0, 0.0, -0.5], [4.0, 2.0, 0.5], 0, 0, 0);
        block.rotation_deg = [0.0, 45.0, 0.0];

        let [_c00, c10, c11, _c01] = state.rotated_plane_screen_corners(rect, OrthoPlane::TopXZ, &block);
        let max_u_mid = c10.lerp(c11, 0.5);
        assert_eq!(
            state.hit_test_edges(rect, OrthoPlane::TopXZ, &block, max_u_mid),
            EDGE_MAX_U
        );
        assert_eq!(
            state.hit_test_edges(rect, OrthoPlane::TopXZ, &block, c10),
            EDGE_MAX_U | EDGE_MIN_V
        );
        assert_eq!(
            state.hit_test_edges(rect, OrthoPlane::TopXZ, &block, state.world3_to_screen(rect, OrthoPlane::TopXZ, block.center().to_array())),
            0
        );

        // Anchor world positions of the opposite (MIN_U) rotated face corners before stretching
        let c0 = block.center();
        let q = block.rotation_quat();
        let half0 = (block.max_vec() - block.min_vec()) * 0.5;
        let anchor_a = c0 + q * glam::Vec3::new(-half0.x, 0.0, -half0.z);
        let anchor_b = c0 + q * glam::Vec3::new(-half0.x, 0.0, half0.z);

        // Pull MAX_U outward by +2.0m along rotated +X
        let pull_world = c0 + q * glam::Vec3::new(half0.x + 2.0, 0.0, 0.0);
        let (nmin, nmax) = TopDownState::stretch_block_bounds(
            &block,
            OrthoPlane::TopXZ,
            EDGE_MAX_U,
            block.min,
            block.max,
            [pull_world.x, pull_world.z],
            0.25,
            1.0,
        );
        let mut stretched = block.clone();
        stretched.apply_bounds(nmin, nmax);

        assert_eq!(stretched.rotation_deg, [0.0, 45.0, 0.0]);
        assert!((stretched.max[0] - stretched.min[0] - 6.0).abs() < 1e-4);
        assert!((stretched.max[2] - stretched.min[2] - 1.0).abs() < 1e-4);

        let c1 = stretched.center();
        let q1 = stretched.rotation_quat();
        let half1 = (stretched.max_vec() - stretched.min_vec()) * 0.5;
        let new_anchor_a = c1 + q1 * glam::Vec3::new(-half1.x, 0.0, -half1.z);
        let new_anchor_b = c1 + q1 * glam::Vec3::new(-half1.x, 0.0, half1.z);
        assert!(new_anchor_a.distance(anchor_a) < 1e-4);
        assert!(new_anchor_b.distance(anchor_b) < 1e-4);
    }
}
