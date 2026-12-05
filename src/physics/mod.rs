use glam::{Quat, Vec3};

use crate::level::textures::TextureKind;
use crate::level::{polygon_side_planes, Block, BlockShape};

const SKIN: f32 = 0.001;

pub fn is_water_block(block: &Block) -> bool {
    let wt = TextureKind::WaterSurface as u32;
    let sw = TextureKind::SwampMurk as u32;
    let tx = TextureKind::ToxicSlime as u32;
    block.tex_top == wt
        || block.tex_top == sw
        || block.tex_top == tx
        || (!block.parts.is_empty() && block.parts.iter().any(is_water_block))
}

#[derive(Debug, Clone)]
pub struct PlayerConfig {
    pub half_extents: Vec3,
    pub eye_offset: f32,
    pub crouch_half_height: f32,
    pub crouch_eye_offset: f32,
    pub crouch_speed: f32,
    pub slide_trigger_speed: f32,
    pub slide_boost: f32,
    pub slide_max_duration: f32,
    pub slide_friction: f32,
    pub slide_cooldown: f32,
    pub max_speed: f32,
    pub ground_accel: f32,
    pub air_accel: f32,
    pub air_wish_cap: f32,
    pub friction: f32,
    pub gravity: f32,
    pub jump_speed: f32,
    pub step_height: f32,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            half_extents: Vec3::new(0.35, 0.9, 0.35),
            eye_offset: 0.7,
            crouch_half_height: 0.5,
            crouch_eye_offset: 0.35,
            crouch_speed: 4.5,
            slide_trigger_speed: 6.0,
            slide_boost: 4.8,
            slide_max_duration: 0.85,
            slide_friction: 1.5,
            slide_cooldown: 0.35,
            max_speed: 8.5,
            ground_accel: 10.0,
            air_accel: 12.0,
            air_wish_cap: 1.8,
            friction: 6.0,
            gravity: 22.0,
            jump_speed: 8.2,
            step_height: 0.55,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct PlayerInput {
    pub forward: f32,
    pub right: f32,
    pub jump_held: bool,
    pub crouch_held: bool,
    pub yaw: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct StepEvents {
    pub jumped: bool,
    pub landed: bool,
    pub started_slide: bool,
    pub entered_water: bool,
    pub impact_speed: f32,
}

#[derive(Debug, Clone)]
pub struct Player {
    pub center: Vec3,
    pub velocity: Vec3,
    pub grounded: bool,
    pub ground_normal: Vec3,
    pub crouching: bool,
    pub sliding: bool,
    pub in_water: bool,
    pub submerged: bool,
    pub in_swamp: bool,
    pub in_toxic: bool,
    pub slide_timer: f32,
    pub slide_cooldown_timer: f32,
    pub coyote_timer: f32,
    pub jump_buffer_timer: f32,
    prev_crouch_held: bool,
    prev_jump_held: bool,
    eye_height_above_feet: f32,
    pub bob_phase: f32,
    pub config: PlayerConfig,
}

impl Player {
    pub fn from_spawn(spawn_feet: Vec3) -> Self {
        let config = PlayerConfig::default();
        let eye_height_above_feet = config.half_extents.y + config.eye_offset;
        Self {
            center: Vec3::new(
                spawn_feet.x,
                spawn_feet.y + config.half_extents.y + 0.02,
                spawn_feet.z,
            ),
            velocity: Vec3::ZERO,
            grounded: false,
            ground_normal: Vec3::Y,
            crouching: false,
            sliding: false,
            in_water: false,
            submerged: false,
            in_swamp: false,
            in_toxic: false,
            slide_timer: 0.0,
            slide_cooldown_timer: 0.0,
            coyote_timer: 0.0,
            jump_buffer_timer: 0.0,
            prev_crouch_held: false,
            prev_jump_held: false,
            eye_height_above_feet,
            bob_phase: 0.0,
            config,
        }
    }

    pub fn current_half_extents(&self) -> Vec3 {
        Vec3::new(
            self.config.half_extents.x,
            if self.crouching {
                self.config.crouch_half_height
            } else {
                self.config.half_extents.y
            },
            self.config.half_extents.z,
        )
    }

    #[allow(dead_code)]
    pub fn feet_position(&self) -> Vec3 {
        Vec3::new(
            self.center.x,
            self.center.y - self.current_half_extents().y,
            self.center.z,
        )
    }

    pub fn eye_position(&self) -> Vec3 {
        let bob = if self.grounded && !self.sliding {
            let speed = Vec3::new(self.velocity.x, 0.0, self.velocity.z).length();
            (self.bob_phase.sin() * 0.045) * (speed / self.config.max_speed).min(1.0)
        } else {
            0.0
        };
        let feet_y = self.center.y - self.current_half_extents().y;
        Vec3::new(
            self.center.x,
            feet_y + self.eye_height_above_feet + bob,
            self.center.z,
        )
    }

    pub fn horizontal_speed(&self) -> f32 {
        Vec3::new(self.velocity.x, 0.0, self.velocity.z).length()
    }

    fn update_crouch_state(&mut self, crouch_held: bool, blocks: &[Block]) {
        let delta_h = self.config.half_extents.y - self.config.crouch_half_height;
        if crouch_held && !self.crouching {
            self.crouching = true;
            if self.grounded {
                // Keep feet planted on ground.
                self.center.y -= delta_h;
            } else {
                // Keep top fixed when crouching mid-air (classic Quake/HL crouch-jump).
                self.center.y += delta_h;
            }
        } else if !crouch_held && self.crouching {
            let candidate_center = Vec3::new(self.center.x, self.center.y + delta_h, self.center.z);
            if !overlaps_world(candidate_center, self.config.half_extents, blocks) {
                self.crouching = false;
                self.center = candidate_center;
            }
        }
    }

    /// Advances player physics by one fixed timestep `dt` using Quake-style pmove + crouch-slide.
    pub fn step(&mut self, input: PlayerInput, dt: f32, blocks: &[Block]) -> StepEvents {
        let mut events = StepEvents::default();
        if self.slide_cooldown_timer > 0.0 {
            self.slide_cooldown_timer = (self.slide_cooldown_timer - dt).max(0.0);
        }

        let crouch_just_pressed = input.crouch_held && !self.prev_crouch_held;
        self.prev_crouch_held = input.crouch_held;
        let jump_just_pressed = input.jump_held && !self.prev_jump_held;
        self.prev_jump_held = input.jump_held;

        if self.grounded {
            self.coyote_timer = 0.10;
        } else {
            self.coyote_timer = (self.coyote_timer - dt).max(0.0);
        }
        if jump_just_pressed {
            self.jump_buffer_timer = 0.12;
        } else {
            self.jump_buffer_timer = (self.jump_buffer_timer - dt).max(0.0);
        }

        let was_grounded = self.grounded;
        let pre_impact_vy = -self.velocity.y;
        let ground_walk = self.grounded && self.velocity.y <= 0.5;

        self.update_crouch_state(input.crouch_held, blocks);
        let half_extents = self.current_half_extents();

        // Resolve any pre-existing slight overlaps (e.g. from editor edits).
        self.center = resolve_overlaps(self.center, half_extents, blocks);

        // Detect water / swamp / green toxic slime volume overlap (for swimming & submerged HUD tint).
        let was_in_water = self.in_water;
        let eye_y = self.center.y - half_extents.y + self.eye_height_above_feet;
        let (in_water, submerged, in_swamp, in_toxic, water_top_y) =
            check_water_volume(self.center, half_extents, eye_y, blocks);
        self.in_water = in_water;
        self.submerged = submerged;
        self.in_swamp = in_swamp;
        self.in_toxic = in_toxic;
        if in_water && !was_in_water {
            events.entered_water = true;
            if self.velocity.y < -2.0 {
                self.velocity.y *= 0.38;
            }
        }

        // Compute horizontal wish direction from camera yaw.
        let fwd = Vec3::new(input.yaw.sin(), 0.0, -input.yaw.cos());
        let right = Vec3::new(input.yaw.cos(), 0.0, input.yaw.sin());
        let mut wish_dir = fwd * input.forward + right * input.right;
        if wish_dir.length_squared() > 1e-6 {
            wish_dir = wish_dir.normalize();
        }

        if self.in_water {
            self.sliding = false;
            self.grounded = false;
            self.ground_normal = Vec3::Y;
            self.apply_friction(3.8, dt);
            let swim_speed = if self.in_swamp {
                4.1
            } else if self.in_toxic {
                4.6
            } else {
                5.8
            };
            self.accelerate(wish_dir, swim_speed, 8.5, dt);

            let target_vy = if input.jump_held {
                if !self.submerged && water_top_y > -1e8 && self.center.y + 0.1 > water_top_y {
                    6.4 // Crest hop to easily climb onto ledges from water!
                } else {
                    5.2
                }
            } else if input.crouch_held {
                -4.6
            } else {
                -0.65
            };
            let blend = 1.0 - (-8.0 * dt).exp();
            self.velocity.y += (target_vy - self.velocity.y) * blend;

            let move_vel = self.velocity;
            let (new_center, new_vel) = step_slide_move(
                self.center,
                move_vel,
                half_extents,
                self.config.step_height,
                false,
                dt,
                blocks,
            );
            self.center = new_center;
            self.velocity = new_vel;
            let alpha = 1.0 - (-18.0 * dt).exp();
            let target_eye_h = self.config.half_extents.y + self.config.eye_offset;
            self.eye_height_above_feet += (target_eye_h - self.eye_height_above_feet) * alpha;
            return events;
        }

        // Trigger crouch-slide on crouch press at speed or on landing while holding crouch.
        if self.grounded && self.crouching && !self.sliding && self.slide_cooldown_timer <= 0.0 {
            let speed = self.horizontal_speed();
            if (crouch_just_pressed || !was_grounded) && speed >= self.config.slide_trigger_speed {
                let horiz = Vec3::new(self.velocity.x, 0.0, self.velocity.z).normalize_or(fwd);
                let boost_dir = if wish_dir.length_squared() > 1e-6 {
                    (horiz * 0.75 + wish_dir * 0.25).normalize()
                } else {
                    horiz
                };
                self.velocity.x += boost_dir.x * self.config.slide_boost;
                self.velocity.z += boost_dir.z * self.config.slide_boost;
                self.sliding = true;
                self.slide_timer = self.config.slide_max_duration;
                self.slide_cooldown_timer = self.config.slide_cooldown;
                events.started_slide = true;
            }
        }

        // Jump check before friction so bunny-hopping, coyote-time & jump-buffering preserve speed!
        let mut jumped = false;
        let can_bunny_hop = self.grounded && input.jump_held;
        let can_buffered_or_coyote =
            self.jump_buffer_timer > 0.0 && (self.grounded || self.coyote_timer > 0.0);
        if can_bunny_hop || can_buffered_or_coyote {
            self.velocity.y = self.config.jump_speed;
            self.grounded = false;
            self.ground_normal = Vec3::Y;
            self.coyote_timer = 0.0;
            self.jump_buffer_timer = 0.0;
            self.sliding = false;
            jumped = true;
            events.jumped = true;
        }

        let mut move_vel;
        if self.grounded {
            if self.sliding {
                self.slide_timer -= dt;
                self.apply_friction(self.config.slide_friction, dt);
                self.accelerate(
                    wish_dir,
                    self.config.max_speed,
                    self.config.air_accel * 0.65,
                    dt,
                );
                if self.slide_timer <= 0.0
                    || !self.crouching
                    || self.horizontal_speed() < 3.0
                {
                    self.sliding = false;
                }
            } else {
                self.apply_friction(self.config.friction, dt);
                let target_speed = if self.crouching {
                    self.config.crouch_speed
                } else {
                    self.config.max_speed
                };
                self.accelerate(wish_dir, target_speed, self.config.ground_accel, dt);
            }
            self.velocity.y = 0.0;
            move_vel = self.velocity;

            // Project ground velocity cleanly onto walkable ramp slope so climbing feels smooth & fast.
            let gn = self.ground_normal;
            let horiz = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
            let h_speed = horiz.length();
            if gn.y > 0.55 && gn.y < 0.999 && h_speed > 1e-4 {
                let along = Vec3::new(
                    horiz.x,
                    -(horiz.x * gn.x + horiz.z * gn.z) / gn.y,
                    horiz.z,
                );
                if !self.sliding {
                    let slope_factor = if along.y > 0.0 {
                        // Slightly tempered uphill speed (92-100%), never slow air-sliding.
                        0.88 + 0.12 * gn.y
                    } else {
                        1.0
                    };
                    move_vel = along.normalize_or_zero() * (h_speed * slope_factor);
                } else {
                    move_vel = along.normalize_or_zero() * h_speed;
                }
            }
        } else {
            self.sliding = false;
            // Quake 1 air acceleration: wish speed capped low so perpendicular strafing builds speed.
            let air_wish_speed = self.config.max_speed.min(self.config.air_wish_cap);
            self.accelerate(wish_dir, air_wish_speed, self.config.air_accel, dt);
            self.velocity.y -= self.config.gravity * dt;
            move_vel = self.velocity;
        }

        // Move & slide (with stair step-up when moving on ground or hitting low ledges).
        let ground_walking = ground_walk && !jumped;
        let (new_center, new_vel) = step_slide_move(
            self.center,
            move_vel,
            half_extents,
            self.config.step_height,
            ground_walking,
            dt,
            blocks,
        );
        self.center = new_center;
        self.velocity = new_vel;

        // Ground probe downward (always runs when walking on ground so climbing slopes keeps us grounded).
        let probe_dist = if ground_walking {
            0.28 + self.velocity.y.max(0.0) * dt + self.horizontal_speed() * dt * 0.5
        } else {
            0.05
        };
        if ground_walking || self.velocity.y <= 0.15 {
            if let Some(hit) = sweep_world(
                self.center,
                Vec3::new(0.0, -probe_dist, 0.0),
                half_extents,
                blocks,
            ) {
                if hit.normal.y > 0.55 {
                    self.center.y += -probe_dist * hit.fraction;
                    // Preserve 3D ramp walking momentum in horizontal components when climbing non-sliding.
                    if ground_walking && !self.sliding {
                        let full_speed = Vec3::new(self.velocity.x, self.velocity.y.max(0.0), self.velocity.z).length();
                        let h = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
                        if h.length_squared() > 1e-6 && full_speed > h.length() {
                            let h_dir = h.normalize();
                            self.velocity.x = h_dir.x * full_speed;
                            self.velocity.z = h_dir.z * full_speed;
                        }
                    }
                    self.velocity.y = 0.0;
                    self.grounded = true;
                    self.ground_normal = hit.normal;
                    self.coyote_timer = 0.10;
                    if !was_grounded {
                        events.landed = true;
                        events.impact_speed = pre_impact_vy.max(0.0);
                    }
                } else {
                    self.grounded = false;
                    self.ground_normal = Vec3::Y;
                }
            } else {
                self.grounded = false;
                self.ground_normal = Vec3::Y;
            }
        } else {
            self.grounded = false;
            self.ground_normal = Vec3::Y;
        }

        if self.grounded && !self.sliding {
            let horiz = self.horizontal_speed();
            if horiz > 0.4 {
                self.bob_phase += dt * horiz * 1.45;
            }
        }

        // Smooth camera eye height transition when crouching / sliding.
        let target_eye_h = if self.crouching {
            self.config.crouch_half_height + self.config.crouch_eye_offset
        } else {
            self.config.half_extents.y + self.config.eye_offset
        };
        let alpha = 1.0 - (-18.0 * dt).exp();
        self.eye_height_above_feet += (target_eye_h - self.eye_height_above_feet) * alpha;
        events
    }

    fn apply_friction(&mut self, friction: f32, dt: f32) {
        let horiz = Vec3::new(self.velocity.x, 0.0, self.velocity.z);
        let speed = horiz.length();
        if speed < 1e-4 {
            self.velocity.x = 0.0;
            self.velocity.z = 0.0;
            return;
        }
        let stop_speed = 2.0;
        let control = speed.max(stop_speed);
        let drop = control * friction * dt;
        let new_speed = (speed - drop).max(0.0) / speed;
        self.velocity.x *= new_speed;
        self.velocity.z *= new_speed;
    }

    fn accelerate(&mut self, wish_dir: Vec3, wish_speed: f32, accel: f32, dt: f32) {
        if wish_dir.length_squared() < 1e-6 {
            return;
        }
        let current_speed = self.velocity.x * wish_dir.x + self.velocity.z * wish_dir.z;
        let add_speed = wish_speed - current_speed;
        if add_speed <= 0.0 {
            return;
        }
        let accel_speed = (accel * wish_speed * dt).min(add_speed);
        self.velocity.x += accel_speed * wish_dir.x;
        self.velocity.z += accel_speed * wish_dir.z;
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct SweepHit {
    pub fraction: f32,
    pub normal: Vec3,
    pub block_id: u64,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct RayHit {
    pub distance: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub block_id: u64,
}

/// Raycasts against solid blocks and ramps (skipping water/swamp volumes so shots & vision pass through).
pub fn raycast_solid_blocks(
    origin: Vec3,
    dir: Vec3,
    max_distance: f32,
    blocks: &[Block],
) -> Option<RayHit> {
    let mut best: Option<RayHit> = None;
    let mut best_t = max_distance;

    for block in blocks {
        if is_water_block(block) {
            continue;
        }
        if let Some((t, normal)) = ray_block(origin, dir, block, best_t) {
            best_t = t;
            best = Some(RayHit {
                distance: t,
                point: origin + dir * t,
                normal,
                block_id: block.id,
            });
        }
    }

    best
}

fn check_water_volume(
    center: Vec3,
    half_extents: Vec3,
    eye_y: f32,
    blocks: &[Block],
) -> (bool, bool, bool, bool, f32) {
    let pmin = center - half_extents;
    let pmax = center + half_extents;
    let mut in_water = false;
    let mut submerged = false;
    let mut in_swamp = false;
    let mut in_toxic = false;
    let mut top_y = f32::NEG_INFINITY;
    let mut leaves = Vec::new();
    for b in blocks {
        if !is_water_block(b) {
            continue;
        }
        leaves.clear();
        b.collect_leaves(&mut leaves);
        for leaf in &leaves {
            if !is_water_block(leaf) {
                continue;
            }
            if pmax.x > leaf.min[0]
                && pmin.x < leaf.max[0]
                && pmax.y > leaf.min[1]
                && pmin.y < leaf.max[1]
                && pmax.z > leaf.min[2]
                && pmin.z < leaf.max[2]
            {
                in_water = true;
                top_y = top_y.max(leaf.max[1]);
                if leaf.tex_top == TextureKind::SwampMurk as u32 {
                    in_swamp = true;
                } else if leaf.tex_top == TextureKind::ToxicSlime as u32 {
                    in_toxic = true;
                }
                if eye_y >= leaf.min[1] && eye_y <= leaf.max[1] {
                    submerged = true;
                }
            }
        }
    }
    (in_water, submerged, in_swamp, in_toxic, top_y)
}

/// Raycasts against all blocks and ramps in the level (including water blocks for editor selection).
pub fn raycast_blocks(
    origin: Vec3,
    dir: Vec3,
    max_distance: f32,
    blocks: &[Block],
) -> Option<RayHit> {
    let mut best: Option<RayHit> = None;
    let mut best_t = max_distance;

    for block in blocks {
        if let Some((t, normal)) = ray_block(origin, dir, block, best_t) {
            best_t = t;
            best = Some(RayHit {
                distance: t,
                point: origin + dir * t,
                normal,
                block_id: block.id,
            });
        }
    }

    best
}

pub fn ray_aabb(
    origin: Vec3,
    dir: Vec3,
    bmin: Vec3,
    bmax: Vec3,
    max_t: f32,
) -> Option<(f32, Vec3)> {
    let block = Block::new(0, bmin.to_array(), bmax.to_array(), 0, 0, 0);
    ray_block(origin, dir, &block, max_t)
}

fn ray_convex_slab(
    origin: Vec3,
    dir: Vec3,
    max_t: f32,
    bmin: Vec3,
    bmax: Vec3,
    extra_planes: &[(Vec3, Vec3)],
) -> Option<(f32, Vec3)> {
    let mut t_min = 0.0_f32;
    let mut t_max = max_t;
    let mut hit_normal = Vec3::ZERO;

    for axis in 0..3 {
        let o = origin[axis];
        let d = dir[axis];
        let lo = bmin[axis];
        let hi = bmax[axis];

        if d.abs() < 1e-8 {
            if o < lo || o > hi {
                return None;
            }
        } else {
            let inv_d = 1.0 / d;
            let mut t1 = (lo - o) * inv_d;
            let mut t2 = (hi - o) * inv_d;
            let mut n = Vec3::ZERO;
            n[axis] = -d.signum();

            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }
            if t1 > t_min {
                t_min = t1;
                hit_normal = n;
            }
            t_max = t_max.min(t2);
            if t_min > t_max {
                return None;
            }
        }
    }

    for &(n_plane, p_plane) in extra_planes {
        let dist = n_plane.dot(origin - p_plane);
        let denom = n_plane.dot(dir);
        if denom.abs() < 1e-8 {
            if dist > 0.0 {
                return None;
            }
        } else {
            let t_plane = -dist / denom;
            if denom < 0.0 {
                if t_plane > t_min {
                    t_min = t_plane;
                    hit_normal = n_plane;
                }
            } else {
                t_max = t_max.min(t_plane);
            }
            if t_min > t_max {
                return None;
            }
        }
    }

    if t_min > 0.0 && t_min < max_t && hit_normal.length_squared() > 0.5 {
        Some((t_min, hit_normal))
    } else {
        None
    }
}

pub fn ray_block(
    origin: Vec3,
    dir: Vec3,
    block: &Block,
    max_t: f32,
) -> Option<(f32, Vec3)> {
    if block.is_rotated() {
        let c = block.center();
        let q = block.rotation_quat();
        let inv_q = q.inverse();
        let lo = c + inv_q * (origin - c);
        let ld = inv_q * dir;
        let (t, n_local) = ray_block_unrotated(lo, ld, block, max_t)?;
        return Some((t, (q * n_local).normalize_or_zero()));
    }
    ray_block_unrotated(origin, dir, block, max_t)
}

fn ray_block_unrotated(
    origin: Vec3,
    dir: Vec3,
    block: &Block,
    max_t: f32,
) -> Option<(f32, Vec3)> {
    let bmin = block.min_vec();
    let bmax = block.max_vec();
    let inside_outer = origin.x >= bmin.x
        && origin.x <= bmax.x
        && origin.y >= bmin.y
        && origin.y <= bmax.y
        && origin.z >= bmin.z
        && origin.z <= bmax.z;
    if !block.parts.is_empty() {
        if !inside_outer {
            ray_convex_slab(origin, dir, max_t, bmin, bmax, &[])?;
        }
        let mut best: Option<(f32, Vec3)> = None;
        let mut best_t = max_t;
        for part in &block.parts {
            if let Some((t, n)) = ray_block(origin, dir, part, best_t) {
                best_t = t;
                best = Some((t, n));
            }
        }
        return best;
    }
    match block.shape {
        BlockShape::Box => ray_convex_slab(origin, dir, max_t, bmin, bmax, &[]),
        _ if block.shape.is_ramp() => {
            if let Some(plane) = block.slope_plane() {
                ray_convex_slab(origin, dir, max_t, bmin, bmax, &[plane])
            } else {
                None
            }
        }
        BlockShape::Ring => {
            if !inside_outer {
                ray_convex_slab(origin, dir, max_t, bmin, bmax, &[])?;
            }
            let sectors = block.ring_sectors()?;
            let mut best: Option<(f32, Vec3)> = None;
            let mut best_t = max_t;
            for sec in &sectors {
                let mut sx0 = f32::MAX;
                let mut sx1 = f32::MIN;
                let mut sz0 = f32::MAX;
                let mut sz1 = f32::MIN;
                for pt in sec {
                    sx0 = sx0.min(pt[0]);
                    sx1 = sx1.max(pt[0]);
                    sz0 = sz0.min(pt[1]);
                    sz1 = sz1.max(pt[1]);
                }
                let smin = Vec3::new(sx0, bmin.y, sz0);
                let smax = Vec3::new(sx1, bmax.y, sz1);
                let planes = polygon_side_planes(sec, bmin.y);
                if let Some((t, n)) = ray_convex_slab(origin, dir, best_t, smin, smax, &planes) {
                    best_t = t;
                    best = Some((t, n));
                }
            }
            best
        }
        _ => {
            if let Some(pts) = block.xz_polygon() {
                let planes = polygon_side_planes(&pts, bmin.y);
                ray_convex_slab(origin, dir, max_t, bmin, bmax, &planes)
            } else {
                ray_convex_slab(origin, dir, max_t, bmin, bmax, &[])
            }
        }
    }
}

/// Sweeps an AABB with `half_extents` from `center` by `delta` against all blocks and ramps.
pub fn sweep_world(
    center: Vec3,
    delta: Vec3,
    half_extents: Vec3,
    blocks: &[Block],
) -> Option<SweepHit> {
    if delta.length_squared() < 1e-12 {
        return None;
    }

    let mut best: Option<SweepHit> = None;
    let mut best_frac = 1.0_f32;

    for block in blocks {
        if let Some((frac, normal)) = sweep_point_block(center, delta, block, half_extents) {
            if frac < best_frac {
                best_frac = frac;
                best = Some(SweepHit {
                    fraction: frac,
                    normal,
                    block_id: block.id,
                });
            }
        }
    }

    best
}

fn shift_plane(n: Vec3, p: Vec3, half_extents: Vec3) -> (Vec3, f32) {
    let support_offset =
        n.x.abs() * half_extents.x + n.y.abs() * half_extents.y + n.z.abs() * half_extents.z;
    (n, n.dot(p) + support_offset)
}

fn sweep_point_convex(
    origin: Vec3,
    delta: Vec3,
    slab_min: Vec3,
    slab_max: Vec3,
    shifted_planes: &[(Vec3, f32)],
    half_extents: Vec3,
) -> Option<(f32, Vec3)> {
    let bmin = slab_min - half_extents;
    let bmax = slab_max + half_extents;
    let mut t_enter = 0.0_f32;
    let mut t_exit = 1.0_f32;
    let mut hit_normal = Vec3::ZERO;

    for axis in 0..3 {
        let o = origin[axis];
        let d = delta[axis];
        let lo = bmin[axis];
        let hi = bmax[axis];

        if d.abs() < 1e-8 {
            if o <= lo || o >= hi {
                return None;
            }
        } else {
            let inv_d = 1.0 / d;
            let mut t1 = (lo - o) * inv_d;
            let mut t2 = (hi - o) * inv_d;
            let mut n = Vec3::ZERO;
            n[axis] = -d.signum();

            if t1 > t2 {
                std::mem::swap(&mut t1, &mut t2);
            }

            if t1 > t_enter {
                t_enter = t1;
                hit_normal = n;
            }
            t_exit = t_exit.min(t2);
            if t_enter > t_exit {
                return None;
            }
        }
    }

    for &(n_plane, shifted_d) in shifted_planes {
        let dist = n_plane.dot(origin) - shifted_d;
        let denom = n_plane.dot(delta);
        if denom.abs() < 1e-8 {
            if dist >= 0.0 {
                return None;
            }
        } else {
            let t_plane = -dist / denom;
            if denom < 0.0 {
                if t_plane > t_enter || (t_plane >= t_enter - 1e-5 && n_plane.y > hit_normal.y) {
                    t_enter = t_plane.max(0.0);
                    hit_normal = n_plane;
                }
            } else {
                t_exit = t_exit.min(t_plane);
            }
            if t_enter > t_exit {
                return None;
            }
        }
    }

    if t_enter >= 0.0 && t_enter < 1.0 && hit_normal.length_squared() > 0.5 {
        let safe_t = (t_enter - SKIN / delta.length().max(1e-4)).max(0.0);
        Some((safe_t, hit_normal))
    } else if t_enter == 0.0 && hit_normal.length_squared() < 0.5 && t_exit > 0.0 {
        let mut best_pen = f32::MAX;
        let mut best_normal = Vec3::ZERO;
        for axis in 0..3 {
            let d_lo = origin[axis] - bmin[axis];
            let d_hi = bmax[axis] - origin[axis];
            if d_lo < best_pen {
                best_pen = d_lo;
                best_normal = Vec3::ZERO;
                best_normal[axis] = -1.0;
            }
            if d_hi < best_pen {
                best_pen = d_hi;
                best_normal = Vec3::ZERO;
                best_normal[axis] = 1.0;
            }
        }
        for &(n_plane, shifted_d) in shifted_planes {
            let pen = shifted_d - n_plane.dot(origin);
            if pen < best_pen {
                best_pen = pen;
                best_normal = n_plane;
            }
        }
        if delta.dot(best_normal) < -1e-6 {
            Some((0.0, best_normal))
        } else {
            None
        }
    } else {
        None
    }
}

struct WorldConvexHull {
    wmin: Vec3,
    wmax: Vec3,
    planes: Vec<(Vec3, Vec3)>,
}

fn collect_rotated_hulls(
    block: &Block,
    parent_q: Quat,
    parent_pivot: Vec3,
    out: &mut Vec<WorldConvexHull>,
) {
    let local_c = block.center();
    let local_q = block.rotation_quat();
    let xf = |p: Vec3| -> Vec3 {
        let rp = if block.is_rotated() {
            local_c + local_q * (p - local_c)
        } else {
            p
        };
        parent_pivot + parent_q * (rp - parent_pivot)
    };
    let total_q = parent_q * local_q;

    if !block.parts.is_empty() {
        for part in &block.parts {
            // Compose parent transform cleanly with part
            let mut tmp_hulls = Vec::new();
            collect_rotated_hulls(part, Quat::IDENTITY, Vec3::ZERO, &mut tmp_hulls);
            for mut h in tmp_hulls {
                // Transform planes into outer rotated space around local_c then parent
                let c0 = Vec3::new(h.wmin.x, h.wmin.y, h.wmin.z);
                let c1 = Vec3::new(h.wmax.x, h.wmax.y, h.wmax.z);
                let mut lo = Vec3::splat(f32::MAX);
                let mut hi = Vec3::splat(f32::MIN);
                for sx in [c0.x, c1.x] {
                    for sy in [c0.y, c1.y] {
                        for sz in [c0.z, c1.z] {
                            let wp = xf(Vec3::new(sx, sy, sz));
                            lo = lo.min(wp);
                            hi = hi.max(wp);
                        }
                    }
                }
                h.wmin = lo;
                h.wmax = hi;
                for (n, pt) in &mut h.planes {
                    *n = (total_q * *n).normalize_or_zero();
                    *pt = xf(*pt);
                }
                out.push(h);
            }
        }
        return;
    }

    let bmin = block.min_vec();
    let bmax = block.max_vec();
    let mut push_hull_from_aabb_and_sides = |smin: Vec3, smax: Vec3, sides: &[(Vec3, Vec3)]| {
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for sx in [smin.x, smax.x] {
            for sy in [smin.y, smax.y] {
                for sz in [smin.z, smax.z] {
                    let wp = xf(Vec3::new(sx, sy, sz));
                    lo = lo.min(wp);
                    hi = hi.max(wp);
                }
            }
        }
        let mut planes = Vec::with_capacity(2 + sides.len());
        let mid = (smin + smax) * 0.5;
        planes.push((
            (total_q * Vec3::Y).normalize_or_zero(),
            xf(Vec3::new(mid.x, smax.y, mid.z)),
        ));
        planes.push((
            (total_q * Vec3::NEG_Y).normalize_or_zero(),
            xf(Vec3::new(mid.x, smin.y, mid.z)),
        ));
        for &(n, pt) in sides {
            planes.push(((total_q * n).normalize_or_zero(), xf(pt)));
        }
        out.push(WorldConvexHull {
            wmin: lo,
            wmax: hi,
            planes,
        });
    };

    if block.shape == BlockShape::Box || block.shape.is_ramp() {
        let mid = (bmin + bmax) * 0.5;
        let mut sides = vec![
            (Vec3::X, Vec3::new(bmax.x, mid.y, mid.z)),
            (Vec3::NEG_X, Vec3::new(bmin.x, mid.y, mid.z)),
            (Vec3::Z, Vec3::new(mid.x, mid.y, bmax.z)),
            (Vec3::NEG_Z, Vec3::new(mid.x, mid.y, bmin.z)),
        ];
        if let Some((sn, sp)) = block.slope_plane() {
            sides.push((sn, sp));
        }
        push_hull_from_aabb_and_sides(bmin, bmax, &sides);
    } else if block.shape == BlockShape::Ring {
        if let Some(sectors) = block.ring_sectors() {
            for sec in &sectors {
                let mut sx0 = f32::MAX;
                let mut sx1 = f32::MIN;
                let mut sz0 = f32::MAX;
                let mut sz1 = f32::MIN;
                for pt in sec {
                    sx0 = sx0.min(pt[0]);
                    sx1 = sx1.max(pt[0]);
                    sz0 = sz0.min(pt[1]);
                    sz1 = sz1.max(pt[1]);
                }
                let sides = polygon_side_planes(sec, bmin.y);
                push_hull_from_aabb_and_sides(
                    Vec3::new(sx0, bmin.y, sz0),
                    Vec3::new(sx1, bmax.y, sz1),
                    &sides,
                );
            }
        }
    } else if let Some(pts) = block.xz_polygon() {
        let sides = polygon_side_planes(&pts, bmin.y);
        push_hull_from_aabb_and_sides(bmin, bmax, &sides);
    }
}

fn sweep_point_block(
    origin: Vec3,
    delta: Vec3,
    block: &Block,
    half_extents: Vec3,
) -> Option<(f32, Vec3)> {
    if is_water_block(block) {
        return None;
    }
    if block.is_rotated() {
        let mut hulls = Vec::new();
        collect_rotated_hulls(block, Quat::IDENTITY, Vec3::ZERO, &mut hulls);
        let mut best: Option<(f32, Vec3)> = None;
        let mut best_frac = 1.0_f32;
        for h in &hulls {
            let shifted: Vec<(Vec3, f32)> = h
                .planes
                .iter()
                .map(|&(n, p)| shift_plane(n, p, half_extents))
                .collect();
            if let Some((f, n)) =
                sweep_point_convex(origin, delta, h.wmin, h.wmax, &shifted, half_extents)
            {
                if f < best_frac {
                    best_frac = f;
                    best = Some((f, n));
                }
            }
        }
        return best;
    }
    let bmin = block.min_vec();
    let bmax = block.max_vec();
    if !block.parts.is_empty() {
        sweep_point_convex(origin, delta, bmin, bmax, &[], half_extents)?;
        let mut best: Option<(f32, Vec3)> = None;
        let mut best_frac = 1.0_f32;
        for part in &block.parts {
            if let Some((f, n)) = sweep_point_block(origin, delta, part, half_extents) {
                if f < best_frac {
                    best_frac = f;
                    best = Some((f, n));
                }
            }
        }
        return best;
    }
    match block.shape {
        BlockShape::Box => sweep_point_convex(origin, delta, bmin, bmax, &[], half_extents),
        _ if block.shape.is_ramp() => {
            let sp = block
                .slope_plane()
                .map(|(n, p)| shift_plane(n, p, half_extents));
            if let Some(s) = sp {
                sweep_point_convex(origin, delta, bmin, bmax, &[s], half_extents)
            } else {
                None
            }
        }
        BlockShape::Ring => {
            sweep_point_convex(origin, delta, bmin, bmax, &[], half_extents)?;
            let sectors = block.ring_sectors()?;
            let mut best: Option<(f32, Vec3)> = None;
            let mut best_frac = 1.0_f32;
            for sec in &sectors {
                let mut sx0 = f32::MAX;
                let mut sx1 = f32::MIN;
                let mut sz0 = f32::MAX;
                let mut sz1 = f32::MIN;
                for pt in sec {
                    sx0 = sx0.min(pt[0]);
                    sx1 = sx1.max(pt[0]);
                    sz0 = sz0.min(pt[1]);
                    sz1 = sz1.max(pt[1]);
                }
                let smin = Vec3::new(sx0, bmin.y, sz0);
                let smax = Vec3::new(sx1, bmax.y, sz1);
                let shifted: Vec<(Vec3, f32)> = polygon_side_planes(sec, bmin.y)
                    .into_iter()
                    .map(|(n, p)| shift_plane(n, p, half_extents))
                    .collect();
                if let Some((f, n)) =
                    sweep_point_convex(origin, delta, smin, smax, &shifted, half_extents)
                {
                    if f < best_frac {
                        best_frac = f;
                        best = Some((f, n));
                    }
                }
            }
            best
        }
        _ => {
            if let Some(pts) = block.xz_polygon() {
                let shifted: Vec<(Vec3, f32)> = polygon_side_planes(&pts, bmin.y)
                    .into_iter()
                    .map(|(n, p)| shift_plane(n, p, half_extents))
                    .collect();
                sweep_point_convex(origin, delta, bmin, bmax, &shifted, half_extents)
            } else {
                sweep_point_convex(origin, delta, bmin, bmax, &[], half_extents)
            }
        }
    }
}

fn convex_overlap_push(
    center: Vec3,
    slab_min: Vec3,
    slab_max: Vec3,
    shifted_planes: &[(Vec3, f32)],
    half_extents: Vec3,
) -> Option<Vec3> {
    let exp_min = slab_min - half_extents;
    let exp_max = slab_max + half_extents;
    if !(center.x > exp_min.x
        && center.x < exp_max.x
        && center.y > exp_min.y
        && center.y < exp_max.y
        && center.z > exp_min.z
        && center.z < exp_max.z)
    {
        return None;
    }

    for &(n, d) in shifted_planes {
        if n.dot(center) >= d {
            return None;
        }
    }

    let d_lo = center - exp_min;
    let d_hi = exp_max - center;
    let mut best_pen = f32::MAX;
    let mut push = Vec3::ZERO;
    for axis in 0..3 {
        if d_lo[axis] < best_pen {
            best_pen = d_lo[axis];
            push = Vec3::ZERO;
            push[axis] = -(d_lo[axis] + SKIN);
        }
        if d_hi[axis] < best_pen {
            best_pen = d_hi[axis];
            push = Vec3::ZERO;
            push[axis] = d_hi[axis] + SKIN;
        }
    }
    for &(n, d) in shifted_planes {
        let pen = d - n.dot(center);
        if pen < best_pen {
            best_pen = pen;
            push = n * (pen + SKIN);
        }
    }
    Some(push)
}

fn block_overlap_push(center: Vec3, block: &Block, half_extents: Vec3) -> Option<Vec3> {
    if is_water_block(block) {
        return None;
    }
    if block.is_rotated() {
        let mut hulls = Vec::new();
        collect_rotated_hulls(block, Quat::IDENTITY, Vec3::ZERO, &mut hulls);
        for h in &hulls {
            let shifted: Vec<(Vec3, f32)> = h
                .planes
                .iter()
                .map(|&(n, p)| shift_plane(n, p, half_extents))
                .collect();
            if let Some(push) =
                convex_overlap_push(center, h.wmin, h.wmax, &shifted, half_extents)
            {
                return Some(push);
            }
        }
        return None;
    }
    let bmin = block.min_vec();
    let bmax = block.max_vec();
    if !block.parts.is_empty() {
        convex_overlap_push(center, bmin, bmax, &[], half_extents)?;
        for part in &block.parts {
            if let Some(push) = block_overlap_push(center, part, half_extents) {
                return Some(push);
            }
        }
        return None;
    }
    match block.shape {
        BlockShape::Box => convex_overlap_push(center, bmin, bmax, &[], half_extents),
        _ if block.shape.is_ramp() => {
            if let Some((n, p)) = block.slope_plane() {
                let s = shift_plane(n, p, half_extents);
                convex_overlap_push(center, bmin, bmax, &[s], half_extents)
            } else {
                convex_overlap_push(center, bmin, bmax, &[], half_extents)
            }
        }
        BlockShape::Ring => {
            convex_overlap_push(center, bmin, bmax, &[], half_extents)?;
            let sectors = block.ring_sectors()?;
            for sec in &sectors {
                let mut sx0 = f32::MAX;
                let mut sx1 = f32::MIN;
                let mut sz0 = f32::MAX;
                let mut sz1 = f32::MIN;
                for pt in sec {
                    sx0 = sx0.min(pt[0]);
                    sx1 = sx1.max(pt[0]);
                    sz0 = sz0.min(pt[1]);
                    sz1 = sz1.max(pt[1]);
                }
                let smin = Vec3::new(sx0, bmin.y, sz0);
                let smax = Vec3::new(sx1, bmax.y, sz1);
                let shifted: Vec<(Vec3, f32)> = polygon_side_planes(sec, bmin.y)
                    .into_iter()
                    .map(|(n, p)| shift_plane(n, p, half_extents))
                    .collect();
                if let Some(push) = convex_overlap_push(center, smin, smax, &shifted, half_extents)
                {
                    return Some(push);
                }
            }
            None
        }
        _ => {
            if let Some(pts) = block.xz_polygon() {
                let shifted: Vec<(Vec3, f32)> = polygon_side_planes(&pts, bmin.y)
                    .into_iter()
                    .map(|(n, p)| shift_plane(n, p, half_extents))
                    .collect();
                convex_overlap_push(center, bmin, bmax, &shifted, half_extents)
            } else {
                convex_overlap_push(center, bmin, bmax, &[], half_extents)
            }
        }
    }
}

pub fn overlaps_world(center: Vec3, half_extents: Vec3, blocks: &[Block]) -> bool {
    blocks
        .iter()
        .any(|block| block_overlap_push(center, block, half_extents).is_some())
}

pub fn resolve_overlaps(mut center: Vec3, half_extents: Vec3, blocks: &[Block]) -> Vec3 {
    for _ in 0..4 {
        let mut pushed = false;
        for block in blocks {
            if let Some(push) = block_overlap_push(center, block, half_extents) {
                center += push;
                pushed = true;
            }
        }
        if !pushed {
            break;
        }
    }
    center
}

fn clip_velocity(vel: Vec3, normal: Vec3) -> Vec3 {
    let backoff = vel.dot(normal);
    if backoff < 0.0 {
        vel - normal * backoff
    } else {
        vel
    }
}

pub fn slide_move(
    mut center: Vec3,
    mut velocity: Vec3,
    half_extents: Vec3,
    dt: f32,
    blocks: &[Block],
) -> (Vec3, Vec3, bool) {
    let mut time_left = dt;
    let mut hit_wall = false;

    for _ in 0..4 {
        if time_left <= 1e-6 || velocity.length_squared() < 1e-10 {
            break;
        }
        let delta = velocity * time_left;
        if let Some(hit) = sweep_world(center, delta, half_extents, blocks) {
            center += delta * hit.fraction;
            time_left *= 1.0 - hit.fraction;
            if hit.normal.y.abs() < 0.5 {
                hit_wall = true;
            }
            velocity = clip_velocity(velocity, hit.normal);
        } else {
            center += delta;
            break;
        }
    }

    (center, velocity, hit_wall)
}

pub fn step_slide_move(
    start_center: Vec3,
    start_vel: Vec3,
    half_extents: Vec3,
    step_height: f32,
    can_step: bool,
    dt: f32,
    blocks: &[Block],
) -> (Vec3, Vec3) {
    let (down_center, down_vel, hit_wall) =
        slide_move(start_center, start_vel, half_extents, dt, blocks);

    if !can_step || !hit_wall {
        return (down_center, down_vel);
    }

    // Try stepping up by `step_height`.
    let up_delta = Vec3::new(0.0, step_height, 0.0);
    let up_center = if let Some(hit) = sweep_world(start_center, up_delta, half_extents, blocks) {
        start_center + up_delta * hit.fraction
    } else {
        start_center + up_delta
    };

    let horiz_vel = Vec3::new(start_vel.x, 0.0, start_vel.z);
    let (stepped_center, stepped_vel, _) =
        slide_move(up_center, horiz_vel, half_extents, dt, blocks);

    // Push back down onto the step surface.
    let down_probe = Vec3::new(0.0, -(step_height + 0.05), 0.0);
    let final_center =
        if let Some(hit) = sweep_world(stepped_center, down_probe, half_extents, blocks) {
            if hit.normal.y > 0.55 {
                stepped_center + down_probe * hit.fraction
            } else {
                return (down_center, down_vel);
            }
        } else {
            return (down_center, down_vel);
        };

    let dist_down = Vec3::new(
        down_center.x - start_center.x,
        0.0,
        down_center.z - start_center.z,
    )
    .length_squared();
    let dist_step = Vec3::new(
        final_center.x - start_center.x,
        0.0,
        final_center.z - start_center.z,
    )
    .length_squared();

    if dist_step > dist_down + 1e-5 {
        (final_center, Vec3::new(stepped_vel.x, down_vel.y, stepped_vel.z))
    } else {
        (down_center, down_vel)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::textures::TextureKind;
    use crate::level::{BlockShape, Level};

    #[test]
    fn wall_slide_preserves_parallel_velocity() {
        let mut lvl = Level::empty("slide");
        lvl.add_block([-5.0, -1.0, -5.0], [5.0, 0.0, 5.0], 0, 0, 0);
        // Wall along X at Z = -2
        lvl.add_block([-5.0, 0.0, -3.0], [5.0, 4.0, -2.0], 0, 0, 0);

        let mut player = Player::from_spawn(Vec3::new(0.0, 0.0, -1.3));
        player.grounded = true;
        player.velocity = Vec3::new(5.0, 0.0, -5.0);

        let (new_pos, new_vel, hit_wall) = slide_move(
            player.center,
            player.velocity,
            player.config.half_extents,
            0.1,
            &lvl.blocks,
        );
        assert!(hit_wall);
        assert!((new_vel.x - 5.0).abs() < 1e-4);
        assert!(new_vel.z.abs() < 1e-4);
        assert!(new_pos.z >= -2.0 + player.config.half_extents.z - 0.01);
    }

    #[test]
    fn step_up_climbs_stairs() {
        let mut lvl = Level::empty("stairs");
        lvl.add_block([-5.0, -1.0, -20.0], [5.0, 0.0, 5.0], 0, 0, 0);
        // Step of height 0.45 (< step_height 0.55)
        lvl.add_block([-2.0, 0.0, -4.0], [2.0, 0.45, -1.0], 0, 0, 0);

        let mut player = Player::from_spawn(Vec3::new(0.0, 0.0, 0.0));
        let dt = 1.0 / 120.0;

        // Settle onto ground, then walk forward (-Z) onto the step.
        for _ in 0..50 {
            player.step(
                PlayerInput {
                    forward: 1.0,
                    right: 0.0,
                    jump_held: false,
                    crouch_held: false,
                    yaw: 0.0,
                },
                dt,
                &lvl.blocks,
            );
        }

        assert!(
            player.feet_position().z < -1.2 && player.feet_position().z > -3.8,
            "Player should step onto the stair, z={}",
            player.feet_position().z
        );
        assert!(
            (player.feet_position().y - 0.45).abs() < 0.05,
            "Player should stand on top of the 0.45 step, y={}",
            player.feet_position().y
        );
    }

    #[test]
    fn air_strafe_exceeds_ground_max_speed() {
        let mut lvl = Level::empty("strafe");
        lvl.blocks.push(Block::uniform(
            1,
            [-50.0, -1.0, -50.0],
            [50.0, 0.0, 50.0],
            TextureKind::DarkStone,
        ));
        let mut player = Player::from_spawn(Vec3::new(0.0, 0.0, 0.0));
        player.velocity = Vec3::new(0.0, 8.2, -8.5);
        player.grounded = false;

        let dt = 1.0 / 120.0;
        for _ in 0..60 {
            // Aim slightly ahead of velocity vector while holding D (strafe right).
            let vel_yaw = player.velocity.x.atan2(-player.velocity.z);
            player.step(
                PlayerInput {
                    forward: 0.0,
                    right: 1.0,
                    jump_held: false,
                    crouch_held: false,
                    yaw: vel_yaw,
                },
                dt,
                &lvl.blocks,
            );
        }

        assert!(
            player.horizontal_speed() > player.config.max_speed + 0.05,
            "Expected strafe jump speed gain above {}, got {}",
            player.config.max_speed,
            player.horizontal_speed()
        );
    }

    #[test]
    fn crouch_slide_boosts_and_glides() {
        let mut lvl = Level::empty("crouch_slide");
        lvl.blocks.push(Block::uniform(
            1,
            [-50.0, -1.0, -50.0],
            [50.0, 0.0, 50.0],
            TextureKind::DarkStone,
        ));

        let mut player = Player::from_spawn(Vec3::new(0.0, 0.0, 0.0));
        let dt = 1.0 / 120.0;

        // Run forward until full ground speed.
        for _ in 0..100 {
            player.step(
                PlayerInput {
                    forward: 1.0,
                    right: 0.0,
                    jump_held: false,
                    crouch_held: false,
                    yaw: 0.0,
                },
                dt,
                &lvl.blocks,
            );
        }
        let run_speed = player.horizontal_speed();
        assert!(run_speed > 7.5);

        // Press crouch to initiate slide.
        player.step(
            PlayerInput {
                forward: 1.0,
                right: 0.0,
                jump_held: false,
                crouch_held: true,
                yaw: 0.0,
            },
            dt,
            &lvl.blocks,
        );
        assert!(player.crouching);
        assert!(player.sliding);
        assert!(
            player.horizontal_speed() > run_speed + 2.0,
            "Slide should boost speed beyond run speed ({} -> {})",
            run_speed,
            player.horizontal_speed()
        );
    }

    #[test]
    fn cannot_stand_up_under_low_ceiling() {
        let mut lvl = Level::empty("tunnel");
        lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 0, 0, 0);
        // Ceiling at y = 1.3 (fits crouch height 1.0, blocks stand height 1.8)
        lvl.add_block([-10.0, 1.3, -10.0], [10.0, 2.5, 10.0], 0, 0, 0);

        let mut player = Player::from_spawn(Vec3::new(0.0, 0.0, 0.0));
        player.grounded = true;
        let dt = 1.0 / 120.0;

        // Crouch first
        player.step(
            PlayerInput {
                crouch_held: true,
                ..Default::default()
            },
            dt,
            &lvl.blocks,
        );
        assert!(player.crouching);

        // Release crouch under the low ceiling -> must stay crouched!
        player.step(
            PlayerInput {
                crouch_held: false,
                ..Default::default()
            },
            dt,
            &lvl.blocks,
        );
        assert!(player.crouching);
    }

    #[test]
    fn walk_up_ramp_and_raycast() {
        let mut lvl = Level::empty("ramp");
        lvl.add_block([-10.0, -1.0, -20.0], [10.0, 0.0, 10.0], 0, 0, 0);
        // Ramp rising along -Z from y=0 at z=0 to y=2 at z=-4
        lvl.add_shaped_block(
            [-2.0, 0.0, -4.0],
            [2.0, 2.0, 0.0],
            0,
            0,
            0,
            BlockShape::RampNegZ,
        );

        // Raycast straight down onto midpoint (0, 5, -2) should hit slope at y ~ 1.0
        let hit = raycast_blocks(
            Vec3::new(0.0, 5.0, -2.0),
            Vec3::new(0.0, -1.0, 0.0),
            20.0,
            &lvl.blocks,
        )
        .expect("Should hit ramp slope");
        assert!((hit.point.y - 1.0).abs() < 0.02, "hit.y={}", hit.point.y);
        assert!(hit.normal.z > 0.3 && hit.normal.y > 0.7);

        let mut player = Player::from_spawn(Vec3::new(0.0, 0.0, 2.0));
        let dt = 1.0 / 120.0;
        let mut was_grounded_on_ramp = false;
        for _ in 0..80 {
            player.step(
                PlayerInput {
                    forward: 1.0,
                    right: 0.0,
                    jump_held: false,
                    crouch_held: false,
                    yaw: 0.0,
                },
                dt,
                &lvl.blocks,
            );
            if player.feet_position().z < -0.5 {
                was_grounded_on_ramp = player.grounded;
            }
        }

        assert!(
            was_grounded_on_ramp && player.grounded,
            "Player should remain grounded while walking up ramp"
        );
        assert!(
            player.feet_position().z < -2.2 && player.feet_position().y > 1.1,
            "Player should climb fast & smoothly up the ramp, pos={:?}",
            player.feet_position()
        );
    }

    #[test]
    fn coyote_time_and_jump_buffer_work() {
        let mut lvl = Level::empty("coyote");
        lvl.add_block([-3.0, -1.0, -3.0], [3.0, 0.0, 3.0], 0, 0, 0);

        let mut player = Player::from_spawn(Vec3::new(0.0, 0.0, 2.8));
        let dt = 1.0 / 120.0;
        // Settle on ground, then run off +Z edge (edge support ends at z = 3.36).
        for _ in 0..10 {
            player.step(PlayerInput::default(), dt, &lvl.blocks);
        }
        assert!(player.grounded);

        for _ in 0..25 {
            player.step(
                PlayerInput {
                    forward: -1.0,
                    ..Default::default()
                },
                dt,
                &lvl.blocks,
            );
            if !player.grounded {
                break;
            }
        }
        assert!(!player.grounded);
        // Step 3 more frames in mid-air (< 0.10s coyote window) then trigger coyote jump.
        for _ in 0..3 {
            player.step(
                PlayerInput {
                    forward: -1.0,
                    ..Default::default()
                },
                dt,
                &lvl.blocks,
            );
        }
        let ev = player.step(
            PlayerInput {
                forward: -1.0,
                jump_held: true,
                ..Default::default()
            },
            dt,
            &lvl.blocks,
        );
        assert!(ev.jumped, "Coyote jump should trigger shortly after leaving ledge");
    }

    #[test]
    fn polygon_cylinder_and_ring_hole_collisions_work() {
        let mut lvl = Level::empty("shapes");
        // Ring (radius 4 -> outer [-4..4], inner hole [-1.92..1.92])
        lvl.add_shaped_block(
            [-4.0, 0.0, -4.0],
            [4.0, 3.0, 4.0],
            0,
            0,
            0,
            BlockShape::Ring,
        );
        // Triangle nearby
        lvl.add_shaped_block(
            [6.0, 0.0, -2.0],
            [10.0, 3.0, 2.0],
            0,
            0,
            0,
            BlockShape::Triangle,
        );
        // Cylinder nearby
        lvl.add_shaped_block(
            [-10.0, 0.0, -2.0],
            [-6.0, 3.0, 2.0],
            0,
            0,
            0,
            BlockShape::Cylinder,
        );

        let (verts, idx) = crate::level::build_level_mesh(&lvl);
        assert!(verts.len() > 100 && idx.len() > 100);

        // Ray straight through center hole of Ring should NOT hit the ring!
        assert!(raycast_blocks(
            Vec3::new(0.0, 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            20.0,
            &lvl.blocks,
        )
        .is_none());

        // Ray onto Ring solid rim (x = 3.0) MUST hit at y = 3.0!
        let rim_hit = raycast_blocks(
            Vec3::new(3.0, 5.0, 0.0),
            Vec3::new(0.0, -1.0, 0.0),
            20.0,
            &lvl.blocks,
        )
        .expect("Should hit ring rim");
        assert!((rim_hit.point.y - 3.0).abs() < 0.02);

        // Player inside hole should not overlap Ring!
        assert!(!overlaps_world(
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.36, 0.88, 0.36),
            &lvl.blocks
        ));
        // Player hitting Cylinder must be blocked
        assert!(sweep_world(
            Vec3::new(-8.0, 1.0, 4.0),
            Vec3::new(0.0, 0.0, -4.0),
            Vec3::new(0.36, 0.88, 0.36),
            &lvl.blocks
        )
        .is_some());
    }

    #[test]
    fn rotated_wall_obb_raycast_and_collision_work() {
        let mut lvl = Level::empty("rot_phys");
        // Long thin wall originally along X [-3..3, 0..3, -0.4..0.4], rotated 90° around Y -> now along Z!
        let id = lvl.add_block([-3.0, 0.0, -0.4], [3.0, 3.0, 0.4], 0, 0, 0);
        lvl.get_block_mut(id).unwrap().rotation_deg = [0.0, 90.0, 0.0];

        // Space at x = 2.0, z = 0.0 should now be OPEN (wall rotated away from X)
        let miss = raycast_blocks(
            Vec3::new(2.0, 1.5, 3.0),
            Vec3::new(0.0, 0.0, -1.0),
            10.0,
            &lvl.blocks,
        );
        assert!(miss.is_none());

        // Shooting along +X into z = 2.0 should hit the rotated wall around x = -0.4
        let hit = raycast_blocks(
            Vec3::new(-4.0, 1.5, 2.0),
            Vec3::new(1.0, 0.0, 0.0),
            10.0,
            &lvl.blocks,
        )
        .expect("Should hit 90-degree rotated wall");
        assert!((hit.point.x - -0.4).abs() < 0.05 && hit.normal.x < -0.9);

        // Sweeping player along +X at z = 2.0 must be stopped by the rotated wall
        assert!(sweep_world(
            Vec3::new(-2.0, 1.0, 2.0),
            Vec3::new(4.0, 0.0, 0.0),
            Vec3::new(0.36, 0.88, 0.36),
            &lvl.blocks
        )
        .is_some());
    }
}
