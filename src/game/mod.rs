use glam::{Quat, Vec3};

use crate::level::textures::TextureKind;
use crate::level::{
    push_quad, Block, DestructibleKind, DestructibleSpawn, EnemyKind, KeyColor, Level, Mover,
    MoverKind, PickupKind, PointLight, TriggerButton, TriggerKind, Vertex, UV_TILE_SIZE,
};
use crate::physics::{
    ray_aabb, raycast_solid_blocks, resolve_overlaps, step_slide_move, sweep_world, Player,
    PlayerInput,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Difficulty {
    Easy,
    #[default]
    Normal,
    Nightmare,
}

impl Difficulty {
    pub const ALL: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Nightmare];

    pub fn label(self) -> &'static str {
        match self {
            Difficulty::Easy => "Łatwy (0.8× HP wrogów)",
            Difficulty::Normal => "Normalny (1.0×)",
            Difficulty::Nightmare => "Koszmar (1.35× HP & Obrażenia)",
        }
    }

    pub fn enemy_hp_scale(self) -> f32 {
        match self {
            Difficulty::Easy => 0.80,
            Difficulty::Normal => 1.0,
            Difficulty::Nightmare => 1.35,
        }
    }

    pub fn enemy_dmg_scale(self) -> f32 {
        match self {
            Difficulty::Easy => 0.70,
            Difficulty::Normal => 1.0,
            Difficulty::Nightmare => 1.35,
        }
    }

    pub fn enemy_fire_rate_scale(self) -> f32 {
        match self {
            Difficulty::Easy => 1.15,
            Difficulty::Normal => 1.0,
            Difficulty::Nightmare => 0.78,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponKind {
    Shotgun,
    Nailgun,
    RocketLauncher,
    Railgun,
}

impl WeaponKind {
    pub const ALL: [WeaponKind; 4] = [
        WeaponKind::Shotgun,
        WeaponKind::Nailgun,
        WeaponKind::RocketLauncher,
        WeaponKind::Railgun,
    ];

    pub fn index(self) -> usize {
        match self {
            WeaponKind::Shotgun => 0,
            WeaponKind::Nailgun => 1,
            WeaponKind::RocketLauncher => 2,
            WeaponKind::Railgun => 3,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WeaponKind::Shotgun => "Shotgun",
            WeaponKind::Nailgun => "Nailgun",
            WeaponKind::RocketLauncher => "Rocket Launcher",
            WeaponKind::Railgun => "Railgun",
        }
    }

    pub fn next(self) -> Self {
        match self {
            WeaponKind::Shotgun => WeaponKind::Nailgun,
            WeaponKind::Nailgun => WeaponKind::RocketLauncher,
            WeaponKind::RocketLauncher => WeaponKind::Railgun,
            WeaponKind::Railgun => WeaponKind::Shotgun,
        }
    }

    pub fn next_unlocked(self, unlocked: &[bool; 4]) -> Self {
        let mut cur = self.next();
        for _ in 0..4 {
            if unlocked[cur.index()] {
                return cur;
            }
            cur = cur.next();
        }
        self
    }

    pub fn clip_size(self) -> i32 {
        match self {
            WeaponKind::Shotgun => 6,
            WeaponKind::Nailgun => 30,
            WeaponKind::RocketLauncher => 4,
            WeaponKind::Railgun => 5,
        }
    }

    pub fn reload_time(self) -> f32 {
        match self {
            WeaponKind::Shotgun => 1.05,
            WeaponKind::Nailgun => 1.25,
            WeaponKind::RocketLauncher => 1.40,
            WeaponKind::Railgun => 1.55,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoverPhase {
    Closed,
    Opening,
    OpenWait,
    Closing,
}

#[derive(Debug, Clone)]
pub struct MoverRuntime {
    pub def: Mover,
    pub progress: f32,
    pub phase: MoverPhase,
    pub wait_timer: f32,
    pub angle: f32,
    pub lock_msg_cooldown: f32,
}

impl MoverRuntime {
    pub fn from_def(def: Mover) -> Self {
        Self {
            def,
            progress: 0.0,
            phase: MoverPhase::Closed,
            wait_timer: 0.0,
            angle: 0.0,
            lock_msg_cooldown: 0.0,
        }
    }

    pub fn trigger(&mut self) -> bool {
        if matches!(self.def.kind, MoverKind::LoopPlatform | MoverKind::SpinningTrap) {
            return false;
        }
        match self.phase {
            MoverPhase::Closed | MoverPhase::Closing => {
                self.phase = MoverPhase::Opening;
                true
            }
            MoverPhase::OpenWait => {
                self.wait_timer = self.def.wait_time;
                false
            }
            MoverPhase::Opening => false,
        }
    }

    pub fn current_bounds(&self) -> ([f32; 3], [f32; 3]) {
        let off = Vec3::from_array(self.def.open_offset) * self.progress;
        let bmin = Vec3::from_array(self.def.min) + off;
        let bmax = Vec3::from_array(self.def.max) + off;
        (bmin.to_array(), bmax.to_array())
    }

    pub fn as_block(&self) -> Block {
        if self.def.kind == MoverKind::SpinningTrap {
            // Central hub pillar only; spinning blades deal contact damage without wedging player
            let bmin = Vec3::from_array(self.def.min);
            let bmax = Vec3::from_array(self.def.max);
            let cx = (bmin.x + bmax.x) * 0.5;
            let cz = (bmin.z + bmax.z) * 0.5;
            return Block::new(
                self.def.id,
                [cx - 0.28, bmin.y, cz - 0.28],
                [cx + 0.28, bmax.y, cz + 0.28],
                self.def.tex_sides,
                self.def.tex_top,
                self.def.tex_bottom,
            );
        }
        let (min, max) = self.current_bounds();
        Block::new(
            self.def.id,
            min,
            max,
            self.def.tex_sides,
            self.def.tex_top,
            self.def.tex_bottom,
        )
    }
}

#[derive(Debug, Clone)]
pub struct DestructibleRuntime {
    pub def: DestructibleSpawn,
    pub hp: i32,
    pub alive: bool,
    pub hit_flash: f32,
}

impl DestructibleRuntime {
    pub fn half_extents(&self) -> Vec3 {
        match self.def.kind {
            DestructibleKind::Crate => Vec3::new(0.45, 0.45, 0.45),
            DestructibleKind::Barrel => Vec3::new(0.36, 0.52, 0.36),
        }
    }

    pub fn bounds(&self) -> ([f32; 3], [f32; 3]) {
        let p = Vec3::from_array(self.def.position);
        let h = self.half_extents();
        (
            [p.x - h.x, p.y, p.z - h.z],
            [p.x + h.x, p.y + h.y * 2.0, p.z + h.z],
        )
    }

    pub fn center(&self) -> Vec3 {
        let p = Vec3::from_array(self.def.position);
        p + Vec3::new(0.0, self.half_extents().y, 0.0)
    }

    pub fn as_block(&self) -> Block {
        let (bmin, bmax) = self.bounds();
        let tex = match self.def.kind {
            DestructibleKind::Crate => TextureKind::WoodPlanks as u32,
            DestructibleKind::Barrel => TextureKind::CrimsonPortal as u32,
        };
        Block::new(self.def.id, bmin, bmax, tex, tex, tex)
    }
}

#[derive(Debug, Clone)]
pub struct BeamEffect {
    pub start: Vec3,
    pub end: Vec3,
    pub ttl: f32,
    pub max_ttl: f32,
    pub quad: bool,
}

#[derive(Debug, Clone)]
pub struct TriggerRuntime {
    pub def: TriggerButton,
    pub used: bool,
    pub cooldown: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnemyAiState {
    Patrol,
    Chase,
}

#[derive(Debug, Clone)]
pub struct EnemyRuntime {
    #[allow(dead_code)]
    pub id: u64,
    pub kind: EnemyKind,
    pub position: Vec3, // feet center
    pub velocity: Vec3,
    pub knockback: Vec3,
    pub yaw: f32,
    pub hp: i32,
    pub ai_state: EnemyAiState,
    pub patrol_origin: Vec3,
    pub patrol_dir: f32,
    pub attack_cooldown: f32,
    pub attack_anim_timer: f32,
    pub hit_flash: f32,
    pub walk_phase: f32,
    pub alive: bool,
    pub emerge_progress: f32,
    pub in_liquid_tex: Option<u32>,
    pub liquid_surface_y: f32,
    pub ripple_timer: f32,
}

impl EnemyRuntime {
    pub fn half_extents(&self) -> Vec3 {
        match self.kind {
            EnemyKind::Grunt => Vec3::new(0.38, 0.88, 0.38),
            EnemyKind::Fiend => Vec3::new(0.48, 0.78, 0.48),
            EnemyKind::Ogre => Vec3::new(0.58, 1.12, 0.58),
            EnemyKind::Shambler => Vec3::new(0.74, 1.38, 0.74),
            EnemyKind::Enforcer => Vec3::new(0.42, 0.94, 0.42),
            EnemyKind::Cyborg => Vec3::new(0.52, 1.08, 0.52),
            EnemyKind::Titan => Vec3::new(0.76, 1.44, 0.76),
            EnemyKind::Fish => Vec3::new(0.36, 0.34, 0.36),
        }
    }

    pub fn render_pos(&self) -> Vec3 {
        if self.kind == EnemyKind::Titan && self.in_liquid_tex.is_some() {
            // Chthon has no legs: his waist stays submerged inside water/toxins (-0.22) and rises cleanly from below
            let sink = -2.95 * (1.0 - self.emerge_progress.clamp(0.0, 1.0)) - 0.22;
            Vec3::new(self.position.x, self.liquid_surface_y + sink, self.position.z)
        } else {
            self.position
        }
    }

    pub fn is_targetable(&self) -> bool {
        self.alive
            && (self.kind != EnemyKind::Titan
                || self.in_liquid_tex.is_none()
                || self.emerge_progress >= 0.25)
    }

    pub fn center(&self) -> Vec3 {
        self.render_pos() + Vec3::new(0.0, self.half_extents().y, 0.0)
    }
}

pub fn find_liquid_at(pos: Vec3, blocks: &[Block]) -> Option<(f32, u32)> {
    let mut best: Option<(f32, u32)> = None;
    for b in blocks {
        if !crate::physics::is_water_block(b) {
            continue;
        }
        if pos.x >= b.min[0]
            && pos.x <= b.max[0]
            && pos.z >= b.min[2]
            && pos.z <= b.max[2]
            && pos.y >= b.min[1] - 1.5
            && pos.y <= b.max[1] + 0.65
        {
            if best.is_none_or(|(y, _)| b.max[1] > y) {
                best = Some((b.max[1], b.tex_top));
            }
        }
    }
    best
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectileKind {
    Nail,
    Rocket,
    EnemyBolt,
}

#[derive(Debug, Clone)]
pub struct Projectile {
    pub position: Vec3,
    pub velocity: Vec3,
    pub kind: ProjectileKind,
    pub damage: i32,
    pub ttl: f32,
}

#[derive(Debug, Clone)]
pub struct Particle {
    pub position: Vec3,
    pub velocity: Vec3,
    pub life: f32,
    pub size: f32,
    pub tex: u32,
}

#[derive(Debug, Clone)]
pub struct LavaFireball {
    pub position: Vec3,
    pub velocity: Vec3,
    pub surface_y: f32,
    pub life: f32,
    pub size: f32,
    pub yaw: f32,
    pub trail_timer: f32,
}

#[derive(Debug, Clone)]
pub struct PickupRuntime {
    pub kind: PickupKind,
    pub position: Vec3,
    pub active: bool,
    pub respawn_timer: f32,
}

#[derive(Debug, Clone)]
pub struct FlashLight {
    pub position: Vec3,
    pub color: [f32; 3],
    pub intensity: f32,
    pub radius: f32,
    pub ttl: f32,
    pub max_ttl: f32,
}

#[derive(Debug, Default)]
pub struct GameTickEvents {
    pub jumped: bool,
    pub landed: bool,
    pub impact_speed: f32,
    pub started_slide: bool,
    pub jump_padded: bool,
    pub teleport_yaw: Option<f32>,
    pub fired_shotgun: bool,
    pub fired_nailgun: bool,
    pub fired_rocket: bool,
    pub fired_railgun: bool,
    pub explosion: bool,
    pub hit_enemy: bool,
    pub enemy_alerted: bool,
    pub enemy_killed: bool,
    pub fish_alerted: bool,
    pub fish_bit: bool,
    pub fish_killed: bool,
    pub picked_backpack: bool,
    pub gib_burst: bool,
    pub player_hurt: bool,
    pub door_moved: bool,
    pub picked_up: bool,
    pub picked_powerup: bool,
    pub started_reload: bool,
    pub dry_fire: bool,
    pub entered_water: bool,
    pub found_secret: bool,
    pub next_level_target: Option<String>,
}

pub struct GameWorld {
    pub difficulty: Difficulty,
    pub player: Player,
    pub hp: i32,
    pub max_hp: i32,
    pub armor: i32,
    pub max_armor: i32,
    pub ammo_shells: i32,
    pub ammo_nails: i32,
    pub ammo_rockets: i32,
    pub ammo_cells: i32,
    pub clip_shells: i32,
    pub clip_nails: i32,
    pub clip_rockets: i32,
    pub clip_cells: i32,
    pub reload_timer: f32,
    pub reload_total: f32,
    pub reload_weapon: WeaponKind,
    pub unlocked_weapons: [bool; 4],
    pub weapon: WeaponKind,
    pub fire_cooldown: f32,
    pub weapon_recoil: f32,
    pub muzzle_flash: f32,
    pub damage_flash: f32,
    pub hit_marker_timer: f32,
    pub hit_marker_crit: bool,
    pub screen_shake: f32,
    pub dash_cooldown: f32,
    pub dash_timer: f32,
    pub quad_timer: f32,
    pub haste_timer: f32,
    pub keys: [bool; 3],
    pub lava_cooldown: f32,
    pub exit_lock_cooldown: f32,
    pub jump_pad_cooldown: f32,
    pub teleport_cooldown: f32,
    pub death_timer: f32,
    pub kills: u32,
    pub kill_streak: u32,
    pub kill_streak_timer: f32,
    pub total_enemies: u32,
    pub crates_broken: u32,
    pub total_crates: u32,
    pub secrets_found: u32,
    pub total_secrets: u32,
    pub near_button_prompt: bool,
    pub hud_feed: Vec<(String, f32)>,
    pub medal_banner: Option<(String, f32)>,
    pub flashlight_on: bool,
    pub flashlight_beam_pos: Vec3,

    pub movers: Vec<MoverRuntime>,
    pub triggers: Vec<TriggerRuntime>,
    pub enemies: Vec<EnemyRuntime>,
    pub destructibles: Vec<DestructibleRuntime>,
    pub projectiles: Vec<Projectile>,
    pub particles: Vec<Particle>,
    pub lava_fireballs: Vec<LavaFireball>,
    pub beams: Vec<BeamEffect>,
    pub pickups: Vec<PickupRuntime>,
    pub flash_lights: Vec<FlashLight>,

    lava_fireball_timer: f32,
    rng_state: u32,
    elapsed: f32,
}

impl GameWorld {
    pub fn from_level(level: &Level, spawn_pos: Vec3) -> Self {
        Self::from_level_with_difficulty(level, spawn_pos, Difficulty::Normal)
    }

    pub fn from_level_with_difficulty(
        level: &Level,
        spawn_pos: Vec3,
        difficulty: Difficulty,
    ) -> Self {
        let movers: Vec<MoverRuntime> = level
            .movers
            .iter()
            .cloned()
            .map(MoverRuntime::from_def)
            .collect();
        let total_secrets = movers
            .iter()
            .filter(|m| m.def.kind == MoverKind::SecretWall)
            .count() as u32;

        let triggers = level
            .triggers
            .iter()
            .cloned()
            .map(|def| TriggerRuntime {
                def,
                used: false,
                cooldown: 0.0,
            })
            .collect();

        let hp_scale = difficulty.enemy_hp_scale();
        let enemies: Vec<EnemyRuntime> = level
            .enemies
            .iter()
            .map(|sp| {
                let pos = Vec3::from_array(sp.position);
                let liquid = if matches!(sp.kind, EnemyKind::Titan | EnemyKind::Fish) {
                    find_liquid_at(pos + Vec3::Y * 0.4, &level.blocks)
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
                    hp: ((sp.kind.max_hp() as f32 * hp_scale).round() as i32).max(1),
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

        let pickups = level
            .pickups
            .iter()
            .map(|p| PickupRuntime {
                kind: p.kind,
                position: Vec3::from_array(p.position),
                active: true,
                respawn_timer: 0.0,
            })
            .collect();

        let destructibles: Vec<DestructibleRuntime> = level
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
        let total_crates = destructibles.len() as u32;

        let total_enemies = enemies.len() as u32;
        Self {
            difficulty,
            player: Player::from_spawn(spawn_pos),
            hp: 100,
            max_hp: 100,
            armor: 25,
            max_armor: 100,
            ammo_shells: 30,
            ammo_nails: 120,
            ammo_rockets: 16,
            ammo_cells: 10,
            clip_shells: WeaponKind::Shotgun.clip_size(),
            clip_nails: WeaponKind::Nailgun.clip_size(),
            clip_rockets: WeaponKind::RocketLauncher.clip_size(),
            clip_cells: WeaponKind::Railgun.clip_size(),
            reload_timer: 0.0,
            reload_total: 1.0,
            reload_weapon: WeaponKind::Shotgun,
            unlocked_weapons: [true, false, false, false],
            weapon: WeaponKind::Shotgun,
            fire_cooldown: 0.0,
            weapon_recoil: 0.0,
            muzzle_flash: 0.0,
            damage_flash: 0.0,
            hit_marker_timer: 0.0,
            hit_marker_crit: false,
            screen_shake: 0.0,
            dash_cooldown: 0.0,
            dash_timer: 0.0,
            quad_timer: 0.0,
            haste_timer: 0.0,
            keys: [false; 3],
            lava_cooldown: 0.0,
            exit_lock_cooldown: 0.0,
            jump_pad_cooldown: 0.0,
            teleport_cooldown: 0.0,
            death_timer: 0.0,
            kills: 0,
            kill_streak: 0,
            kill_streak_timer: 0.0,
            total_enemies,
            crates_broken: 0,
            total_crates,
            secrets_found: 0,
            total_secrets,
            near_button_prompt: false,
            hud_feed: Vec::new(),
            medal_banner: None,
            flashlight_on: false,
            flashlight_beam_pos: spawn_pos + Vec3::new(0.0, 1.4, -4.0),
            movers,
            triggers,
            enemies,
            destructibles,
            projectiles: Vec::new(),
            particles: Vec::new(),
            lava_fireballs: Vec::new(),
            beams: Vec::new(),
            pickups,
            flash_lights: Vec::new(),
            lava_fireball_timer: 0.15,
            rng_state: 0xDEAD_C0DE,
            elapsed: 0.0,
        }
    }

    /// Combines static level lights with temporary dynamic explosion/projectile/muzzle lights (up to 16).
    pub fn collect_render_lights(&self, static_lights: &[PointLight], muzzle_flash: f32) -> Vec<PointLight> {
        let mut out = Vec::with_capacity(16);
        let mut dynamic = Vec::new();

        if self.flashlight_on && !self.is_dead() {
            let eye = self.player.eye_position();
            let to_beam = (self.flashlight_beam_pos - eye).normalize_or(Vec3::NEG_Z);
            dynamic.push(PointLight {
                position: (eye + to_beam * 1.4).to_array(),
                color: [1.0, 0.94, 0.80],
                intensity: 1.45,
                radius: 10.5,
            });
            dynamic.push(PointLight {
                position: self.flashlight_beam_pos.to_array(),
                color: [1.0, 0.95, 0.86],
                intensity: 2.25,
                radius: 12.0,
            });
        }
        if muzzle_flash > 0.05 {
            dynamic.push(PointLight {
                position: self.player.eye_position().to_array(),
                color: [1.0, 0.72, 0.35],
                intensity: muzzle_flash * 2.4,
                radius: 8.5,
            });
        }
        for fl in &self.flash_lights {
            let fade = (fl.ttl / fl.max_ttl.max(0.01)).clamp(0.0, 1.0);
            dynamic.push(PointLight {
                position: fl.position.to_array(),
                color: fl.color,
                intensity: fl.intensity * fade,
                radius: fl.radius,
            });
        }
        for proj in &self.projectiles {
            match proj.kind {
                ProjectileKind::Rocket => dynamic.push(PointLight {
                    position: proj.position.to_array(),
                    color: [1.0, 0.55, 0.18],
                    intensity: 2.2,
                    radius: 7.0,
                }),
                ProjectileKind::EnemyBolt => dynamic.push(PointLight {
                    position: proj.position.to_array(),
                    color: [0.85, 0.25, 1.0],
                    intensity: 1.5,
                    radius: 5.5,
                }),
                ProjectileKind::Nail => {}
            }
        }
        // Subtle gentle glow around nearby active pickups
        for (pk_idx, pk) in self
            .pickups
            .iter()
            .enumerate()
            .filter(|(_, pk)| pk.active && pk.position.distance_squared(self.player.center) < 144.0)
            .take(3)
        {
            let eff_kind = pk.kind.resolved_ammo_kind(pk_idx).unwrap_or(pk.kind);
            let color = match eff_kind {
                PickupKind::Health | PickupKind::HealthSmall => [1.0, 0.36, 0.32],
                PickupKind::MegaHealth => [1.0, 0.85, 0.25],
                PickupKind::Armor => [0.32, 0.75, 1.0],
                PickupKind::Ammo | PickupKind::AmmoShells | PickupKind::AmmoShellsSmall => {
                    [1.0, 0.80, 0.30]
                }
                PickupKind::AmmoNails | PickupKind::AmmoNailsSmall => [0.95, 0.68, 0.24],
                PickupKind::AmmoRockets | PickupKind::AmmoRocketsSmall => [1.0, 0.42, 0.18],
                PickupKind::AmmoCells | PickupKind::AmmoCellsSmall => [0.32, 0.88, 1.0],
                PickupKind::Backpack => [1.0, 0.78, 0.22],
                PickupKind::WeaponShotgun => [1.0, 0.72, 0.30],
                PickupKind::WeaponNailgun => [0.95, 0.80, 0.32],
                PickupKind::WeaponRocketLauncher => [1.0, 0.42, 0.20],
                PickupKind::WeaponRailgun => [0.32, 0.90, 1.0],
                PickupKind::KeyRed => [1.0, 0.22, 0.22],
                PickupKind::KeyBlue => [0.25, 0.72, 1.0],
                PickupKind::KeyGold => [1.0, 0.82, 0.25],
                PickupKind::QuadDamage => [0.78, 0.32, 1.0],
                PickupKind::Haste => [0.35, 1.0, 0.92],
            };
            dynamic.push(PointLight {
                position: (pk.position + Vec3::Y * 0.25).to_array(),
                color,
                intensity: 0.48,
                radius: 3.1,
            });
        }
        // Warm glow from popping lava fireballs
        let mut fb_glows: Vec<(f32, &LavaFireball)> = self
            .lava_fireballs
            .iter()
            .map(|fb| (fb.position.distance_squared(self.player.center), fb))
            .filter(|(d2, _)| *d2 < 256.0)
            .collect();
        fb_glows.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, fb) in fb_glows.into_iter().take(2) {
            dynamic.push(PointLight {
                position: fb.position.to_array(),
                color: [1.0, 0.44, 0.10],
                intensity: 0.78,
                radius: 4.2,
            });
        }

        let static_budget = 16usize.saturating_sub(dynamic.len().min(6));
        out.extend(static_lights.iter().take(static_budget).cloned());
        for dl in dynamic {
            if out.len() >= 16 {
                break;
            }
            out.push(dl);
        }
        out
    }

    pub fn is_dead(&self) -> bool {
        self.hp <= 0
    }

    pub fn elapsed_time(&self) -> f32 {
        self.elapsed
    }

    /// Tactical directional dash impulse (`Shift` / `Q`): bursts horizontally along move direction or look direction.
    pub fn trigger_dash(&mut self, forward: f32, right: f32, yaw: f32) -> bool {
        if self.is_dead() || self.dash_cooldown > 0.0 {
            return false;
        }
        let fwd = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
        let right_vec = Vec3::new(yaw.cos(), 0.0, yaw.sin());
        let dir = (fwd * forward + right_vec * right).normalize_or(fwd);

        let dash_speed = 17.5_f32;
        self.player.velocity.x = dir.x * dash_speed;
        self.player.velocity.z = dir.z * dash_speed;
        if !self.player.grounded && self.player.velocity.y < 1.8 {
            self.player.velocity.y = 1.8;
        }
        self.dash_cooldown = 1.5;
        self.dash_timer = 0.22;
        self.screen_shake = (self.screen_shake + 0.14).min(0.65);
        self.spawn_burst(
            self.player.feet_position() + Vec3::Y * 0.4,
            10,
            5.5,
            TextureKind::Slipgate as u32,
        );
        true
    }

    pub fn carry_over_from(&mut self, prev: &GameWorld) {
        self.hp = prev.hp.max(50).min(self.max_hp);
        self.armor = prev.armor;
        self.ammo_shells = prev.ammo_shells.max(12);
        self.ammo_nails = prev.ammo_nails.max(30);
        self.ammo_rockets = prev.ammo_rockets.max(5);
        self.ammo_cells = prev.ammo_cells.max(5);
        self.clip_shells = prev.clip_shells;
        self.clip_nails = prev.clip_nails;
        self.clip_rockets = prev.clip_rockets;
        self.clip_cells = prev.clip_cells;
        self.weapon = prev.weapon;
    }

    pub fn weapon_ammo_counts(&self, wk: WeaponKind) -> (i32, i32, i32) {
        let clip = match wk {
            WeaponKind::Shotgun => self.clip_shells,
            WeaponKind::Nailgun => self.clip_nails,
            WeaponKind::RocketLauncher => self.clip_rockets,
            WeaponKind::Railgun => self.clip_cells,
        };
        let reserve = match wk {
            WeaponKind::Shotgun => self.ammo_shells,
            WeaponKind::Nailgun => self.ammo_nails,
            WeaponKind::RocketLauncher => self.ammo_rockets,
            WeaponKind::Railgun => self.ammo_cells,
        };
        (clip, wk.clip_size(), reserve)
    }

    pub fn start_reload(&mut self) -> bool {
        if self.is_dead() || self.reload_timer > 0.0 {
            return false;
        }
        let (clip, max_clip, reserve) = self.weapon_ammo_counts(self.weapon);
        if clip >= max_clip || reserve <= 0 {
            return false;
        }
        self.reload_weapon = self.weapon;
        self.reload_total = self.weapon.reload_time();
        self.reload_timer = self.reload_total;
        true
    }

    fn complete_reload(&mut self) {
        let wk = self.reload_weapon;
        let max_clip = wk.clip_size();
        match wk {
            WeaponKind::Shotgun => {
                let need = (max_clip - self.clip_shells).max(0).min(self.ammo_shells);
                self.clip_shells += need;
                self.ammo_shells -= need;
            }
            WeaponKind::Nailgun => {
                let need = (max_clip - self.clip_nails).max(0).min(self.ammo_nails);
                self.clip_nails += need;
                self.ammo_nails -= need;
            }
            WeaponKind::RocketLauncher => {
                let need = (max_clip - self.clip_rockets).max(0).min(self.ammo_rockets);
                self.clip_rockets += need;
                self.ammo_rockets -= need;
            }
            WeaponKind::Railgun => {
                let need = (max_clip - self.clip_cells).max(0).min(self.ammo_cells);
                self.clip_cells += need;
                self.ammo_cells -= need;
            }
        }
    }

    fn damage_mult(&self) -> i32 {
        if self.quad_timer > 0.0 {
            4
        } else {
            1
        }
    }

    fn next_rand(&mut self) -> f32 {
        self.rng_state = self
            .rng_state
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        ((self.rng_state >> 16) as f32) / 65536.0 - 0.5
    }

    /// World geometry + active movers (used for raycasts so crates/barrels are hit cleanly before their collider).
    pub fn combined_blocks(&self, level: &Level) -> Vec<Block> {
        let mut blocks = Vec::with_capacity(level.blocks.len() + self.movers.len());
        blocks.extend_from_slice(&level.blocks);
        for m in &self.movers {
            blocks.push(m.as_block());
        }
        blocks
    }

    /// Full solid collision geometry for player/enemy movement (world + movers + live destructibles).
    pub fn combined_solid_blocks(&self, level: &Level) -> Vec<Block> {
        let mut blocks = self.combined_blocks(level);
        for d in &self.destructibles {
            if d.alive {
                blocks.push(d.as_block());
            }
        }
        blocks
    }

    pub fn activate_tag(&mut self, tag: &str) -> bool {
        let mut triggered_any = false;
        let mut locked_key_msg: Option<KeyColor> = None;
        for m in &mut self.movers {
            if m.def.tag == tag {
                if let Some(key) = m.def.required_key {
                    if !self.keys[key.index()] {
                        if m.lock_msg_cooldown <= 0.0 {
                            m.lock_msg_cooldown = 1.4;
                            locked_key_msg = Some(key);
                        }
                        continue;
                    }
                }
                if m.trigger() {
                    triggered_any = true;
                }
            }
        }
        if let Some(key) = locked_key_msg {
            self.push_feed(format!("Zamknięte — wymagany {} klucz!", key.label()));
        }
        triggered_any
    }

    fn apply_player_damage(&mut self, amount: i32, events: &mut GameTickEvents) {
        if self.hp <= 0 || amount <= 0 {
            return;
        }
        let scaled = ((amount as f32) * self.difficulty.enemy_dmg_scale())
            .round()
            .max(1.0) as i32;
        let absorbed = ((scaled as f32) * 0.6).round() as i32;
        let armor_loss = absorbed.min(self.armor);
        self.armor -= armor_loss;
        let hp_loss = (scaled - armor_loss).max(1);
        self.hp = (self.hp - hp_loss).max(0);
        self.damage_flash = 0.45;
        self.screen_shake = (self.screen_shake + (hp_loss as f32 * 0.015)).min(0.65);
        events.player_hurt = true;
    }

    pub fn push_feed(&mut self, msg: impl Into<String>) {
        self.hud_feed.push((msg.into(), 2.4));
        if self.hud_feed.len() > 4 {
            self.hud_feed.remove(0);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        level: &Level,
        player_input: PlayerInput,
        aim_pitch: f32,
        fire_held: bool,
        use_pressed: bool,
        dt: f32,
    ) -> GameTickEvents {
        let mut events = GameTickEvents::default();
        if !self.is_dead() {
            self.elapsed += dt;
        }

        self.fire_cooldown = (self.fire_cooldown - dt).max(0.0);
        if self.quad_timer > 0.0 {
            self.quad_timer = (self.quad_timer - dt).max(0.0);
        }
        if self.haste_timer > 0.0 {
            self.haste_timer = (self.haste_timer - dt).max(0.0);
        }
        let haste_active = self.haste_timer > 0.0;
        let reload_step = if haste_active { dt * 1.45 } else { dt };
        if self.reload_timer > 0.0 {
            self.reload_timer = (self.reload_timer - reload_step).max(0.0);
            if self.reload_timer <= 0.0 {
                self.complete_reload();
                self.push_feed(format!("Przeładowano: {}", self.reload_weapon.label()));
            }
        }
        self.weapon_recoil = (self.weapon_recoil - dt * 6.5).max(0.0);
        self.muzzle_flash = (self.muzzle_flash - dt * 14.0).max(0.0);
        self.damage_flash = (self.damage_flash - dt * 1.8).max(0.0);
        self.hit_marker_timer = (self.hit_marker_timer - dt).max(0.0);
        self.screen_shake = (self.screen_shake - dt * 2.2).max(0.0);
        self.dash_cooldown = (self.dash_cooldown - dt).max(0.0);
        self.dash_timer = (self.dash_timer - dt).max(0.0);
        if self.kill_streak_timer > 0.0 {
            self.kill_streak_timer = (self.kill_streak_timer - dt).max(0.0);
            if self.kill_streak_timer <= 0.0 {
                self.kill_streak = 0;
            }
        }
        self.lava_cooldown = (self.lava_cooldown - dt).max(0.0);
        self.exit_lock_cooldown = (self.exit_lock_cooldown - dt).max(0.0);
        self.jump_pad_cooldown = (self.jump_pad_cooldown - dt).max(0.0);
        self.teleport_cooldown = (self.teleport_cooldown - dt).max(0.0);

        for d in &mut self.destructibles {
            d.hit_flash = (d.hit_flash - dt * 5.0).max(0.0);
        }

        let mut bi = 0;
        while bi < self.beams.len() {
            self.beams[bi].ttl -= dt;
            if self.beams[bi].ttl <= 0.0 {
                self.beams.swap_remove(bi);
            } else {
                bi += 1;
            }
        }

        let mut hi = 0;
        while hi < self.hud_feed.len() {
            self.hud_feed[hi].1 -= dt;
            if self.hud_feed[hi].1 <= 0.0 {
                self.hud_feed.remove(hi);
            } else {
                hi += 1;
            }
        }
        if let Some((_, ttl)) = &mut self.medal_banner {
            *ttl -= dt;
            if *ttl <= 0.0 {
                self.medal_banner = None;
            }
        }

        let mut fi = 0;
        while fi < self.flash_lights.len() {
            self.flash_lights[fi].ttl -= dt;
            if self.flash_lights[fi].ttl <= 0.0 {
                self.flash_lights.swap_remove(fi);
            } else {
                fi += 1;
            }
        }

        // Update particles
        let mut pi = 0;
        while pi < self.particles.len() {
            self.particles[pi].life -= dt;
            if self.particles[pi].life <= 0.0 {
                self.particles.swap_remove(pi);
                continue;
            }
            self.particles[pi].velocity.y -= 14.0 * dt;
            let vel = self.particles[pi].velocity;
            self.particles[pi].position += vel * dt;
            pi += 1;
        }
        self.step_lava_fireballs(level, dt);

        if self.is_dead() {
            self.death_timer += dt;
            return events;
        }

        // Apply Haste speed boost dynamically without affecting gravity
        self.player.config.max_speed = if haste_active { 12.2 } else { 8.5 };
        self.player.config.crouch_speed = if haste_active { 6.5 } else { 4.5 };
        self.player.config.ground_accel = if haste_active { 14.0 } else { 10.0 };

        // 1. Update Movers (Doors, Lifts, Looping Patrol Platforms, and Spinning Traps)
        let player_feet = self.player.feet_position();
        let player_hx = self.player.config.half_extents.x;
        let player_hz = self.player.config.half_extents.z;
        let mut trap_damage = 0_i32;
        let mut trap_knock = Vec3::ZERO;
        let mut trap_spark: Option<Vec3> = None;
        let mut lock_msgs: Vec<KeyColor> = Vec::new();

        for m in &mut self.movers {
            m.lock_msg_cooldown = (m.lock_msg_cooldown - dt).max(0.0);
            let (prev_min, prev_max) = m.current_bounds();

            if m.def.kind == MoverKind::SpinningTrap {
                m.angle = (m.angle + m.def.speed.max(0.5) * dt) % std::f32::consts::TAU;
                m.wait_timer = (m.wait_timer - dt).max(0.0);
                let cx = (prev_min[0] + prev_max[0]) * 0.5;
                let cz = (prev_min[2] + prev_max[2]) * 0.5;
                let cy = (prev_min[1] + prev_max[1]) * 0.5;
                let radius = ((prev_max[0] - prev_min[0]).max(prev_max[2] - prev_min[2]) * 0.5).max(1.1);
                let py_overlap = self.player.center.y + self.player.current_half_extents().y > prev_min[1] - 0.1
                    && self.player.center.y - self.player.current_half_extents().y < prev_max[1] + 0.1;
                if py_overlap && m.wait_timer <= 0.0 {
                    let dx = self.player.center.x - cx;
                    let dz = self.player.center.z - cz;
                    let c = m.angle.cos();
                    let s = m.angle.sin();
                    // Two perpendicular blade axes rotated by `m.angle`
                    let d_along1 = (dx * c + dz * s).abs();
                    let d_perp1 = (-dx * s + dz * c).abs();
                    let d_along2 = (-dx * s + dz * c).abs();
                    let d_perp2 = (dx * c + dz * s).abs();
                    let hit_blade = (d_along1 < radius + 0.30 && d_perp1 < 0.42)
                        || (d_along2 < radius + 0.30 && d_perp2 < 0.42);
                    if hit_blade {
                        m.wait_timer = 0.55;
                        trap_damage += 18;
                        let push = Vec3::new(dx, 0.25, dz).normalize_or(Vec3::Y);
                        trap_knock += push * 9.5;
                        trap_spark = Some(Vec3::new(cx + dx * 0.6, cy, cz + dz * 0.6));
                    }
                }
                continue;
            }

            if m.def.kind == MoverKind::LoopPlatform {
                let travel_len = Vec3::from_array(m.def.open_offset).length().max(0.1);
                let rate = m.def.speed.max(0.1) / travel_len;
                match m.phase {
                    MoverPhase::Closed => {
                        m.wait_timer -= dt;
                        if m.wait_timer <= 0.0 {
                            m.phase = MoverPhase::Opening;
                        }
                    }
                    MoverPhase::Opening => {
                        m.progress = (m.progress + rate * dt).min(1.0);
                        if m.progress >= 1.0 {
                            m.phase = MoverPhase::OpenWait;
                            m.wait_timer = m.def.wait_time;
                        }
                    }
                    MoverPhase::OpenWait => {
                        m.wait_timer -= dt;
                        if m.wait_timer <= 0.0 {
                            m.phase = MoverPhase::Closing;
                        }
                    }
                    MoverPhase::Closing => {
                        m.progress = (m.progress - rate * dt).max(0.0);
                        if m.progress <= 0.0 {
                            m.phase = MoverPhase::Closed;
                            m.wait_timer = m.def.wait_time;
                        }
                    }
                }
                let (new_min, _) = m.current_bounds();
                let delta = Vec3::from_array(new_min) - Vec3::from_array(prev_min);
                if delta.length_squared() > 1e-8 && self.player.grounded {
                    let on_top_y = (player_feet.y - prev_max[1]).abs() < 0.18;
                    let overlap_xz = player_feet.x + player_hx > prev_min[0]
                        && player_feet.x - player_hx < prev_max[0]
                        && player_feet.z + player_hz > prev_min[2]
                        && player_feet.z - player_hz < prev_max[2];
                    if on_top_y && overlap_xz {
                        self.player.center += delta;
                    }
                }
                continue;
            }

            if m.def.auto_open {
                let center = (Vec3::from_array(prev_min) + Vec3::from_array(prev_max)) * 0.5;
                if center.distance(self.player.center) < 3.0 {
                    if let Some(key) = m.def.required_key {
                        if !self.keys[key.index()] {
                            if m.lock_msg_cooldown <= 0.0 {
                                m.lock_msg_cooldown = 1.5;
                                lock_msgs.push(key);
                                events.dry_fire = true;
                            }
                        } else if m.trigger() {
                            events.door_moved = true;
                        }
                    } else if m.trigger() {
                        events.door_moved = true;
                    }
                }
            }

            let travel_len = Vec3::from_array(m.def.open_offset).length().max(0.1);
            let rate = m.def.speed / travel_len;
            match m.phase {
                MoverPhase::Closed => {}
                MoverPhase::Opening => {
                    m.progress = (m.progress + rate * dt).min(1.0);
                    if m.progress >= 1.0 {
                        m.phase = MoverPhase::OpenWait;
                        m.wait_timer = m.def.wait_time;
                    }
                }
                MoverPhase::OpenWait => {
                    if m.def.kind == MoverKind::SecretWall {
                        // Wolf3D pushwalls stay open once discovered
                        continue;
                    }
                    m.wait_timer -= dt;
                    if m.wait_timer <= 0.0 {
                        m.phase = MoverPhase::Closing;
                        events.door_moved = true;
                    }
                }
                MoverPhase::Closing => {
                    m.progress = (m.progress - rate * dt).max(0.0);
                    if m.progress <= 0.0 {
                        m.phase = MoverPhase::Closed;
                    }
                }
            }

            let (new_min, _) = m.current_bounds();
            let delta = Vec3::from_array(new_min) - Vec3::from_array(prev_min);
            if delta.length_squared() > 1e-8 && m.def.kind == MoverKind::Lift && self.player.grounded {
                let on_top_y = (player_feet.y - prev_max[1]).abs() < 0.16;
                let overlap_xz = player_feet.x + player_hx > prev_min[0]
                    && player_feet.x - player_hx < prev_max[0]
                    && player_feet.z + player_hz > prev_min[2]
                    && player_feet.z - player_hz < prev_max[2];
                if on_top_y && overlap_xz {
                    self.player.center += delta;
                }
            }
        }
        for key in lock_msgs {
            self.push_feed(format!("Zamknięte — wymagany {} klucz!", key.label()));
        }
        if trap_damage > 0 {
            self.player.velocity += trap_knock;
            self.apply_player_damage(trap_damage, &mut events);
            if let Some(sp) = trap_spark {
                self.spawn_burst(sp, 8, 5.5, TextureKind::Lava as u32);
            }
        }

        // 2. Update Triggers & Buttons
        self.near_button_prompt = false;
        let mut tags_to_activate: Vec<String> = Vec::new();
        for trig in &mut self.triggers {
            trig.cooldown = (trig.cooldown - dt).max(0.0);
            if trig.def.one_shot && trig.used {
                continue;
            }
            let pos = Vec3::from_array(trig.def.position);
            let dist = pos.distance(self.player.center);
            match trig.def.kind {
                TriggerKind::UseButton => {
                    if dist < 2.6 {
                        self.near_button_prompt = true;
                        if use_pressed && trig.cooldown <= 0.0 {
                            trig.used = true;
                            trig.cooldown = 0.6;
                            tags_to_activate.push(trig.def.target_tag.clone());
                        }
                    }
                }
                TriggerKind::TouchZone => {
                    if dist < 1.6 && trig.cooldown <= 0.0 {
                        trig.used = true;
                        trig.cooldown = 1.0;
                        tags_to_activate.push(trig.def.target_tag.clone());
                    }
                }
            }
        }
        for tag in tags_to_activate {
            if self.activate_tag(&tag) {
                events.door_moved = true;
            }
        }

        // Wolfenstein 3D style secret walls: pressing [E] in front of the wall slides it away!
        if use_pressed {
            let eye = self.player.eye_position();
            let aim_dir = Vec3::new(
                player_input.yaw.sin() * aim_pitch.cos(),
                aim_pitch.sin(),
                -player_input.yaw.cos() * aim_pitch.cos(),
            )
            .normalize_or(Vec3::NEG_Z);
            let mut found_idx = None;
            for (mi, m) in self.movers.iter().enumerate() {
                if m.def.kind != MoverKind::SecretWall || m.phase != MoverPhase::Closed {
                    continue;
                }
                let (bmin, bmax) = m.current_bounds();
                let bmin_v = Vec3::from_array(bmin) - Vec3::splat(0.95);
                let bmax_v = Vec3::from_array(bmax) + Vec3::splat(0.95);
                let inside_or_near = self.player.center.x >= bmin_v.x
                    && self.player.center.x <= bmax_v.x
                    && self.player.center.y >= bmin_v.y
                    && self.player.center.y <= bmax_v.y
                    && self.player.center.z >= bmin_v.z
                    && self.player.center.z <= bmax_v.z;
                let aimed = ray_aabb(
                    eye,
                    aim_dir,
                    Vec3::from_array(bmin),
                    Vec3::from_array(bmax),
                    3.4,
                )
                .is_some();
                if inside_or_near || aimed {
                    found_idx = Some(mi);
                    break;
                }
            }
            if let Some(mi) = found_idx {
                if self.movers[mi].trigger() {
                    self.secrets_found += 1;
                    events.found_secret = true;
                    events.door_moved = true;
                    self.push_feed(format!(
                        "★ ODKRYTO SEKRET! ({}/{})",
                        self.secrets_found, self.total_secrets
                    ));
                }
            }
        }

        // 2b. Jump Pads (launch before player physics step so vertical boost acts cleanly this tick)
        let all_blocks = self.combined_blocks(level);
        let solid_blocks = self.combined_solid_blocks(level);
        if self.flashlight_on {
            let aim_dir = Vec3::new(
                player_input.yaw.sin() * aim_pitch.cos(),
                aim_pitch.sin(),
                -player_input.yaw.cos() * aim_pitch.cos(),
            )
            .normalize();
            let eye = self.player.eye_position();
            if let Some(hit) = raycast_solid_blocks(eye, aim_dir, 16.0, &solid_blocks) {
                self.flashlight_beam_pos = hit.point + hit.normal * 0.45;
            } else {
                self.flashlight_beam_pos = eye + aim_dir * 10.0;
            }
        }
        if self.jump_pad_cooldown <= 0.0 {
            let feet = self.player.feet_position();
            for pad in &level.jump_pads {
                let dx = feet.x - pad.position[0];
                let dz = feet.z - pad.position[2];
                let horiz_dist = (dx * dx + dz * dz).sqrt();
                if horiz_dist <= pad.radius && (feet.y - pad.position[1]).abs() < 1.15 {
                    self.player.velocity = Vec3::from_array(pad.velocity);
                    self.player.grounded = false;
                    self.player.sliding = false;
                    self.jump_pad_cooldown = 0.25;
                    events.jump_padded = true;
                    self.spawn_burst(
                        Vec3::from_array(pad.position) + Vec3::Y * 0.2,
                        10,
                        6.0,
                        TextureKind::HazardFloor as u32,
                    );
                    break;
                }
            }
        }

        // 3. Step Player Physics against world + active movers + live crates/barrels
        let p_ev = self.player.step(player_input, dt, &solid_blocks);
        events.jumped = p_ev.jumped;
        events.landed = p_ev.landed;
        events.impact_speed = p_ev.impact_speed;
        events.started_slide = p_ev.started_slide;
        events.entered_water = p_ev.entered_water;
        if p_ev.entered_water {
            let tex = if self.player.in_swamp {
                TextureKind::SwampMurk as u32
            } else if self.player.in_toxic {
                TextureKind::ToxicSlime as u32
            } else {
                TextureKind::WaterSurface as u32
            };
            self.spawn_burst(self.player.center, 12, 5.2, tex);
        }

        // 3b. In-map Teleporters
        if self.teleport_cooldown <= 0.0 {
            let feet = self.player.feet_position();
            for tp in &level.teleporters {
                let src = Vec3::from_array(tp.source);
                let dx = feet.x - src.x;
                let dz = feet.z - src.z;
                let hdist = (dx * dx + dz * dz).sqrt();
                if hdist <= tp.radius && (feet.y - src.y).abs() < 1.35 {
                    let dest = Vec3::from_array(tp.target);
                    let he = self.player.current_half_extents();
                    self.player.center =
                        resolve_overlaps(dest + Vec3::new(0.0, he.y + 0.05, 0.0), he, &solid_blocks);
                    let fwd = Vec3::new(tp.target_yaw.sin(), 0.0, -tp.target_yaw.cos());
                    self.player.velocity = fwd * 5.0;
                    self.player.grounded = false;
                    self.player.sliding = false;
                    self.teleport_cooldown = 0.65;
                    events.teleport_yaw = Some(tp.target_yaw);
                    self.spawn_burst(src + Vec3::Y * 0.8, 10, 5.5, TextureKind::Slipgate as u32);
                    self.spawn_burst(dest + Vec3::Y * 0.8, 12, 6.0, TextureKind::Slipgate as u32);
                    break;
                }
            }
        }

        // 4. Weapon Firing (with Quad Damage, Haste fire rate, Railgun piercing & reload)
        if fire_held && self.fire_cooldown <= 0.0 && self.reload_timer <= 0.0 {
            let aim_dir = Vec3::new(
                player_input.yaw.sin() * aim_pitch.cos(),
                aim_pitch.sin(),
                -player_input.yaw.cos() * aim_pitch.cos(),
            )
            .normalize();
            let eye = self.player.eye_position();
            let cd_mul = if haste_active { 0.68 } else { 1.0 };
            let dmg_mul = self.damage_mult();

            match self.weapon {
                WeaponKind::Shotgun if self.clip_shells > 0 => {
                    self.clip_shells -= 1;
                    self.fire_cooldown = 0.58 * cd_mul;
                    self.weapon_recoil = 1.0;
                    self.muzzle_flash = 1.0;
                    self.screen_shake = (self.screen_shake + 0.14).min(0.65);
                    events.fired_shotgun = true;

                    let right = Vec3::new(player_input.yaw.cos(), 0.0, player_input.yaw.sin());
                    let up = right.cross(aim_dir).normalize();
                    for _ in 0..6 {
                        let rx = self.next_rand() * 0.085;
                        let ry = self.next_rand() * 0.065;
                        let dir = (aim_dir + right * rx + up * ry).normalize();
                        if self.fire_hitscan_ray(eye, dir, 13 * dmg_mul, &all_blocks, &mut events) {
                            events.hit_enemy = true;
                        }
                    }
                    if self.clip_shells == 0 && self.ammo_shells > 0 && self.start_reload() {
                        events.started_reload = true;
                    }
                }
                WeaponKind::Nailgun if self.clip_nails > 0 => {
                    self.clip_nails -= 1;
                    self.fire_cooldown = 0.11 * cd_mul;
                    self.weapon_recoil = 0.45;
                    self.muzzle_flash = 0.6;
                    events.fired_nailgun = true;

                    let right = Vec3::new(player_input.yaw.cos(), 0.0, player_input.yaw.sin());
                    let spawn = eye + aim_dir * 0.45 + right * 0.12 - Vec3::Y * 0.08;
                    self.projectiles.push(Projectile {
                        position: spawn,
                        velocity: aim_dir * 38.0,
                        kind: ProjectileKind::Nail,
                        damage: 16 * dmg_mul,
                        ttl: 3.0,
                    });
                    if self.clip_nails == 0 && self.ammo_nails > 0 && self.start_reload() {
                        events.started_reload = true;
                    }
                }
                WeaponKind::RocketLauncher if self.clip_rockets > 0 => {
                    self.clip_rockets -= 1;
                    self.fire_cooldown = 0.78 * cd_mul;
                    self.weapon_recoil = 1.25;
                    self.muzzle_flash = 1.2;
                    self.screen_shake = (self.screen_shake + 0.22).min(0.65);
                    events.fired_rocket = true;

                    let right = Vec3::new(player_input.yaw.cos(), 0.0, player_input.yaw.sin());
                    let spawn = eye + aim_dir * 0.48 + right * 0.14 - Vec3::Y * 0.08;
                    self.projectiles.push(Projectile {
                        position: spawn,
                        velocity: aim_dir * 24.0,
                        kind: ProjectileKind::Rocket,
                        damage: 105 * dmg_mul,
                        ttl: 4.5,
                    });
                    if self.clip_rockets == 0 && self.ammo_rockets > 0 && self.start_reload() {
                        events.started_reload = true;
                    }
                }
                WeaponKind::Railgun if self.clip_cells > 0 => {
                    self.clip_cells -= 1;
                    self.fire_cooldown = 0.95 * cd_mul;
                    self.weapon_recoil = 1.35;
                    self.muzzle_flash = 1.3;
                    self.screen_shake = (self.screen_shake + 0.20).min(0.65);
                    events.fired_railgun = true;

                    let right = Vec3::new(player_input.yaw.cos(), 0.0, player_input.yaw.sin());
                    let muzzle = eye + aim_dir * 0.55 + right * 0.16 - Vec3::Y * 0.10;
                    if self.fire_rail_piercing(eye, muzzle, aim_dir, 110 * dmg_mul, &all_blocks, &mut events) {
                        events.hit_enemy = true;
                    }
                    if self.clip_cells == 0 && self.ammo_cells > 0 && self.start_reload() {
                        events.started_reload = true;
                    }
                }
                _ => {
                    if self.start_reload() {
                        events.started_reload = true;
                    } else {
                        self.fire_cooldown = 0.25;
                        events.dry_fire = true;
                    }
                }
            }
        }

        // 5. Update Projectiles
        let mut i = 0;
        while i < self.projectiles.len() {
            self.projectiles[i].ttl -= dt;
            if self.projectiles[i].ttl <= 0.0 {
                self.projectiles.swap_remove(i);
                continue;
            }
            let pos = self.projectiles[i].position;
            let step_vec = self.projectiles[i].velocity * dt;
            let dist = step_vec.length();
            let dir = step_vec.normalize_or(Vec3::Z);
            let kind = self.projectiles[i].kind;
            let dmg = self.projectiles[i].damage;

            let wall_hit = raycast_solid_blocks(pos, dir, dist + 0.05, &all_blocks);
            let max_d = wall_hit.map(|h| h.distance).unwrap_or(dist + 0.05);

            let mut impact_pos: Option<Vec3> = None;
            let mut hit_enemy_idx: Option<usize> = None;
            let mut hit_dest_idx: Option<usize> = None;

            match kind {
                ProjectileKind::Nail | ProjectileKind::Rocket => {
                    let mut best_t = max_d;
                    for (ei, enemy) in self.enemies.iter().enumerate() {
                        if !enemy.is_targetable() {
                            continue;
                        }
                        let c = enemy.center();
                        let h = enemy.half_extents();
                        if let Some((t, _)) = ray_aabb(pos, dir, c - h, c + h, best_t) {
                            best_t = t;
                            hit_enemy_idx = Some(ei);
                            hit_dest_idx = None;
                        }
                    }
                    for (di, d) in self.destructibles.iter().enumerate() {
                        if !d.alive {
                            continue;
                        }
                        let (bmin, bmax) = d.bounds();
                        if let Some((t, _)) = ray_aabb(pos, dir, Vec3::from_array(bmin), Vec3::from_array(bmax), best_t) {
                            best_t = t;
                            hit_dest_idx = Some(di);
                            hit_enemy_idx = None;
                        }
                    }
                    if hit_enemy_idx.is_some() || hit_dest_idx.is_some() {
                        impact_pos = Some(pos + dir * best_t);
                    } else if let Some(wh) = wall_hit {
                        impact_pos = Some(wh.point + wh.normal * 0.05);
                    }
                }
                ProjectileKind::EnemyBolt => {
                    let pc = self.player.center;
                    let ph = self.player.current_half_extents();
                    if let Some((t, _)) = ray_aabb(pos, dir, pc - ph, pc + ph, max_d) {
                        self.apply_player_damage(dmg, &mut events);
                        impact_pos = Some(pos + dir * t);
                    } else if let Some(wh) = wall_hit {
                        impact_pos = Some(wh.point + wh.normal * 0.05);
                    }
                }
            }

            if let Some(hit_pt) = impact_pos {
                match kind {
                    ProjectileKind::Rocket => {
                        let killed_before = self.kills;
                        self.explode_at(hit_pt, dmg as f32, &mut events);
                        if self.kills > killed_before {
                            events.enemy_killed = true;
                            events.gib_burst = true;
                        }
                    }
                    ProjectileKind::Nail => {
                        if let Some(ei) = hit_enemy_idx {
                            let is_fish = self.enemies[ei].kind == EnemyKind::Fish;
                            if self.damage_enemy(ei, dmg, dir) {
                                if is_fish {
                                    events.fish_killed = true;
                                } else {
                                    events.enemy_killed = true;
                                }
                            }
                            events.hit_enemy = true;
                            self.hit_marker_timer = 0.15;
                            self.hit_marker_crit = false;
                            self.spawn_burst(hit_pt, 6, 4.5, TextureKind::Lava as u32);
                        } else if let Some(di) = hit_dest_idx {
                            self.damage_destructible(di, dmg, &mut events);
                        } else {
                            self.spawn_burst(hit_pt, 4, 3.2, TextureKind::HazardFloor as u32);
                        }
                    }
                    ProjectileKind::EnemyBolt => {
                        self.spawn_burst(hit_pt, 4, 3.0, TextureKind::Lava as u32);
                    }
                }
                self.projectiles.swap_remove(i);
            } else {
                self.projectiles[i].position += step_vec;
                i += 1;
            }
        }

        // 6. Update Enemies (Patrol -> Chase -> Predictive Ranged / Melee Attack + Aquatic Chthon Emergence)
        let player_center = self.player.center;
        let player_vel = self.player.velocity;
        let mut spawned_bolts: Vec<Projectile> = Vec::new();
        let mut liquid_bursts: Vec<(Vec3, usize, f32, u32)> = Vec::new();
        let mut melee_damage = 0_i32;

        let lead_dir = |origin: Vec3, proj_speed: f32, lead_factor: f32, fallback: Vec3| -> Vec3 {
            let dist = origin.distance(player_center);
            let t_flight = (dist / proj_speed.max(1.0)).min(0.70);
            let target = player_center + player_vel * (t_flight * lead_factor);
            (target - origin).normalize_or(fallback)
        };

        for enemy in &mut self.enemies {
            if !enemy.alive {
                continue;
            }
            enemy.hit_flash = (enemy.hit_flash - dt * 4.5).max(0.0);
            enemy.attack_cooldown = (enemy.attack_cooldown - dt).max(0.0);
            enemy.attack_anim_timer = (enemy.attack_anim_timer - dt).max(0.0);
            enemy.ripple_timer = (enemy.ripple_timer - dt).max(0.0);

            if matches!(enemy.kind, EnemyKind::Titan | EnemyKind::Fish) {
                let probe_pos = enemy.position + Vec3::Y * if enemy.kind == EnemyKind::Fish { 0.3 } else { 0.4 };
                if let Some((surf_y, ltex)) = find_liquid_at(probe_pos, &all_blocks) {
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
            let to_player_sight = player_center - sight_origin;
            let dist_sight = to_player_sight.length();
            let to_player = player_center - enemy.center();
            let dist_to_player = to_player.length();
            let has_los = dist_sight < 26.0
                && raycast_solid_blocks(
                    sight_origin,
                    to_player_sight.normalize_or(Vec3::Z),
                    dist_sight,
                    &all_blocks,
                )
                .is_none();

            if enemy.kind == EnemyKind::Titan && enemy.in_liquid_tex.is_some() {
                if (has_los && dist_sight < 20.0) || dist_sight < 11.5 || enemy.hit_flash > 0.05 {
                    if enemy.ai_state == EnemyAiState::Patrol {
                        events.enemy_alerted = true;
                    }
                    enemy.ai_state = EnemyAiState::Chase;
                }
            } else if has_los {
                if enemy.ai_state == EnemyAiState::Patrol {
                    if enemy.kind == EnemyKind::Fish {
                        events.fish_alerted = true;
                    } else {
                        events.enemy_alerted = true;
                    }
                }
                enemy.ai_state = EnemyAiState::Chase;
            }

            if enemy.kind == EnemyKind::Titan {
                if let Some(ltex) = enemy.in_liquid_tex {
                    let surf_pt = Vec3::new(
                        enemy.position.x,
                        enemy.liquid_surface_y + 0.06,
                        enemy.position.z,
                    );
                    if enemy.ai_state == EnemyAiState::Chase {
                        let prev_e = enemy.emerge_progress;
                        enemy.emerge_progress = (enemy.emerge_progress + dt * 0.95).min(1.0);
                        if prev_e < 0.92 && enemy.ripple_timer <= 0.0 {
                            enemy.ripple_timer = 0.14;
                            liquid_bursts.push((surf_pt, 10, 6.2, ltex));
                        } else if enemy.emerge_progress >= 0.92 && enemy.ripple_timer <= 0.0 {
                            enemy.ripple_timer = 0.45;
                            liquid_bursts.push((surf_pt, 3, 2.4, ltex));
                        }
                    } else if enemy.ripple_timer <= 0.0 {
                        enemy.ripple_timer = 0.60;
                        liquid_bursts.push((surf_pt, 2, 1.6, ltex));
                    }
                } else {
                    enemy.emerge_progress = 1.0;
                }
            }

            let prev_atk_cd = enemy.attack_cooldown;
            let (mut move_dir, mut speed) = match enemy.ai_state {
                EnemyAiState::Patrol => {
                    if enemy.kind == EnemyKind::Titan && enemy.in_liquid_tex.is_some() {
                        (Vec3::ZERO, 0.0)
                    } else {
                        let offset_x = enemy.position.x - enemy.patrol_origin.x;
                        if offset_x.abs() > 2.5 {
                            enemy.patrol_dir = -offset_x.signum();
                        }
                        let d = Vec3::new(enemy.patrol_dir, 0.0, 0.0);
                        enemy.yaw = d.x.atan2(-d.z);
                        (d, 1.8)
                    }
                }
                EnemyAiState::Chase => {
                    let flat = Vec3::new(to_player.x, 0.0, to_player.z).normalize_or(Vec3::Z);
                    enemy.yaw = flat.x.atan2(-flat.z);

                    match enemy.kind {
                        EnemyKind::Grunt => {
                            if has_los && dist_to_player < 24.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.92;
                                let muzzle = enemy.center() + Vec3::Y * 0.25 + flat * 0.55;
                                let dir = lead_dir(muzzle, 25.5, 0.82, flat);
                                spawned_bolts.push(Projectile {
                                    position: muzzle,
                                    velocity: dir * 25.5,
                                    kind: ProjectileKind::EnemyBolt,
                                    damage: 11,
                                    ttl: 2.8,
                                });
                            }
                            if dist_to_player > 6.5 || !has_los {
                                (flat, 3.6)
                            } else {
                                (Vec3::ZERO, 0.0)
                            }
                        }
                        EnemyKind::Fiend => {
                            if dist_to_player < 1.65 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.85;
                                melee_damage += 16;
                            }
                            (flat, 5.4)
                        }
                        EnemyKind::Ogre => {
                            if dist_to_player < 1.9 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.95;
                                melee_damage += 22;
                            } else if has_los && dist_to_player < 25.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 1.18;
                                let muzzle = enemy.center() + Vec3::Y * 0.35 + flat * 0.75;
                                let dir = lead_dir(muzzle, 23.0, 0.88, flat);
                                spawned_bolts.push(Projectile {
                                    position: muzzle,
                                    velocity: dir * 23.0,
                                    kind: ProjectileKind::EnemyBolt,
                                    damage: 18,
                                    ttl: 3.0,
                                });
                            }
                            if dist_to_player > 5.5 || !has_los {
                                (flat, 2.85)
                            } else {
                                (Vec3::ZERO, 0.0)
                            }
                        }
                        EnemyKind::Shambler => {
                            if dist_to_player < 2.25 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 1.05;
                                melee_damage += 28;
                            } else if has_los && dist_to_player < 28.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 1.25;
                                let muzzle = enemy.center() + Vec3::Y * 0.55 + flat * 0.85;
                                let dir = lead_dir(muzzle, 30.0, 0.93, flat);
                                spawned_bolts.push(Projectile {
                                    position: muzzle,
                                    velocity: dir * 30.0,
                                    kind: ProjectileKind::EnemyBolt,
                                    damage: 24,
                                    ttl: 3.0,
                                });
                                if dist_to_player < 18.0 {
                                    let right = Vec3::new(-dir.z, 0.0, dir.x).normalize_or(Vec3::X);
                                    for side in [-0.055_f32, 0.055] {
                                        let s_dir = (dir + right * side).normalize();
                                        spawned_bolts.push(Projectile {
                                            position: muzzle + right * (side * 4.0),
                                            velocity: s_dir * 27.0,
                                            kind: ProjectileKind::EnemyBolt,
                                            damage: 14,
                                            ttl: 2.5,
                                        });
                                    }
                                }
                            }
                            if dist_to_player > 3.5 || !has_los {
                                (flat, 2.45)
                            } else {
                                (Vec3::ZERO, 0.0)
                            }
                        }
                        EnemyKind::Enforcer => {
                            if has_los && dist_to_player < 28.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.78;
                                let right = Vec3::new(-flat.z, 0.0, flat.x).normalize_or(Vec3::X);
                                let muzzle = enemy.center() + Vec3::Y * 0.28 + flat * 0.65 + right * 0.18;
                                let dir = lead_dir(muzzle, 31.0, 0.95, flat);
                                for off in [-0.08_f32, 0.08] {
                                    spawned_bolts.push(Projectile {
                                        position: muzzle + right * off,
                                        velocity: dir * 31.0,
                                        kind: ProjectileKind::EnemyBolt,
                                        damage: 11,
                                        ttl: 3.0,
                                    });
                                }
                            }
                            if dist_to_player > 7.5 || !has_los {
                                (flat, 3.85)
                            } else {
                                let strafe_sign = if (self.elapsed * 0.8 + enemy.id as f32).sin() >= 0.0 { 1.0 } else { -1.0 };
                                let right = Vec3::new(-flat.z, 0.0, flat.x).normalize_or(Vec3::X);
                                (right * strafe_sign, 2.6)
                            }
                        }
                        EnemyKind::Cyborg => {
                            if dist_to_player < 2.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.85;
                                melee_damage += 24;
                            } else if has_los && dist_to_player < 30.0 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.88;
                                let right = Vec3::new(-flat.z, 0.0, flat.x).normalize_or(Vec3::X);
                                for shoulder in [-0.42_f32, 0.42] {
                                    let muzzle = enemy.center() + Vec3::Y * 0.48 + flat * 0.65 + right * shoulder;
                                    let dir = lead_dir(muzzle, 34.0, 0.96, flat);
                                    spawned_bolts.push(Projectile {
                                        position: muzzle,
                                        velocity: dir * 34.0,
                                        kind: ProjectileKind::EnemyBolt,
                                        damage: 14,
                                        ttl: 3.2,
                                    });
                                }
                            }
                            if dist_to_player > 6.0 || !has_los {
                                (flat, 3.45)
                            } else {
                                let strafe_sign = if (self.elapsed * 1.1 + enemy.id as f32).cos() >= 0.0 { 1.0 } else { -1.0 };
                                let right = Vec3::new(-flat.z, 0.0, flat.x).normalize_or(Vec3::X);
                                (right * strafe_sign, 2.2)
                            }
                        }
                        EnemyKind::Titan => {
                            if enemy.emerge_progress < 0.72 {
                                // Still surfacing from water/toxins before attacking
                                (Vec3::ZERO, 0.0)
                            } else {
                                if dist_to_player < 2.45 && enemy.attack_cooldown <= 0.0 {
                                    enemy.attack_cooldown = 1.0;
                                    melee_damage += 32;
                                } else if has_los
                                    && dist_to_player < 32.0
                                    && enemy.attack_cooldown <= 0.0
                                {
                                    enemy.attack_cooldown = 0.96;
                                    let muzzle = enemy.center() + Vec3::Y * 0.45 + flat * 0.92;
                                    let dir = lead_dir(muzzle, 31.5, 0.97, flat);
                                    let right = Vec3::new(-dir.z, 0.0, dir.x).normalize_or(Vec3::X);
                                    for side in [-0.045_f32, 0.0, 0.045] {
                                        let s_dir = (dir + right * side).normalize();
                                        spawned_bolts.push(Projectile {
                                            position: muzzle + right * (side * 4.5),
                                            velocity: s_dir * 31.5,
                                            kind: ProjectileKind::EnemyBolt,
                                            damage: if side == 0.0 { 20 } else { 12 },
                                            ttl: 3.2,
                                        });
                                    }
                                }
                                if dist_to_player > 4.5 || !has_los {
                                    (flat, if enemy.in_liquid_tex.is_some() { 2.25 } else { 2.65 })
                                } else {
                                    (Vec3::ZERO, 0.0)
                                }
                            }
                        }
                        EnemyKind::Fish => {
                            if dist_to_player < 1.85 && enemy.attack_cooldown <= 0.0 {
                                enemy.attack_cooldown = 0.78;
                                melee_damage += 14;
                                events.fish_bit = true;
                                if let Some(ltex) = enemy.in_liquid_tex {
                                    let surf_pt = Vec3::new(
                                        enemy.position.x,
                                        enemy.liquid_surface_y + 0.05,
                                        enemy.position.z,
                                    );
                                    liquid_bursts.push((surf_pt, 5, 3.8, ltex));
                                }
                            }
                            if let Some(ltex) = enemy.in_liquid_tex {
                                if enemy.ripple_timer <= 0.0 {
                                    enemy.ripple_timer = 0.42;
                                    let surf_pt = Vec3::new(
                                        enemy.position.x,
                                        enemy.liquid_surface_y + 0.04,
                                        enemy.position.z,
                                    );
                                    liquid_bursts.push((surf_pt, 2, 1.8, ltex));
                                }
                            }
                            (
                                flat,
                                if enemy.in_liquid_tex.is_some() { 4.85 } else { 3.55 },
                            )
                        }
                    }
                }
            };
            if matches!(enemy.kind, EnemyKind::Titan | EnemyKind::Fish)
                && enemy.in_liquid_tex.is_some()
                && move_dir.length_squared() > 0.01
            {
                let ahead = enemy.position + move_dir * 0.85 + Vec3::Y * 0.4;
                if find_liquid_at(ahead, &all_blocks).is_none() {
                    if enemy.kind == EnemyKind::Fish && enemy.ai_state == EnemyAiState::Patrol {
                        enemy.patrol_dir = -enemy.patrol_dir;
                    }
                    move_dir = Vec3::ZERO;
                    speed = 0.0;
                }
            }
            if prev_atk_cd <= 0.0 && enemy.attack_cooldown > 0.05 {
                enemy.attack_cooldown *= self.difficulty.enemy_fire_rate_scale();
                enemy.attack_anim_timer = 0.35;
            }

            let fish_swim_target_y = if enemy.kind == EnemyKind::Fish && enemy.in_liquid_tex.is_some() {
                let surface_cap = enemy.liquid_surface_y - 0.56;
                let desired = match enemy.ai_state {
                    EnemyAiState::Chase => (player_center.y - 0.38).min(surface_cap),
                    EnemyAiState::Patrol => {
                        (enemy.patrol_origin.y + (self.elapsed * 1.8 + enemy.id as f32).sin() * 0.24)
                            .min(surface_cap)
                    }
                };
                Some(desired)
            } else {
                None
            };

            enemy.velocity.x = move_dir.x * speed + enemy.knockback.x;
            enemy.velocity.z = move_dir.z * speed + enemy.knockback.z;
            let kb_decay = (-10.0 * dt).exp();
            enemy.knockback *= kb_decay;
            if enemy.knockback.length_squared() < 0.01 {
                enemy.knockback = Vec3::ZERO;
            }

            let he = enemy.half_extents();
            let mut center = resolve_overlaps(enemy.center(), he, &solid_blocks);
            let prev_center = center;

            let enemy_grounded = if let Some(desired_y) = fish_swim_target_y {
                enemy.velocity.y = ((desired_y - enemy.position.y) * 4.5).clamp(-3.5, 3.5);
                false
            } else {
                // Ground check so enemies climb ramps and step up low ledges without falling or clipping.
                let ground_hit = sweep_world(center, Vec3::new(0.0, -0.14, 0.0), he, &solid_blocks)
                    .filter(|h| h.normal.y > 0.55);
                let g = ground_hit.is_some() && enemy.velocity.y <= 0.5;
                if let Some(gh) = ground_hit {
                    if g {
                        let horiz = Vec3::new(enemy.velocity.x, 0.0, enemy.velocity.z);
                        let h_speed = horiz.length();
                        if gh.normal.y < 0.999 && h_speed > 1e-4 {
                            let along = Vec3::new(
                                horiz.x,
                                -(horiz.x * gh.normal.x + horiz.z * gh.normal.z) / gh.normal.y,
                                horiz.z,
                            );
                            let move_v = along.normalize_or_zero() * h_speed;
                            enemy.velocity = move_v;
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

            let (moved_center, mut moved_vel) = step_slide_move(
                center,
                enemy.velocity,
                he,
                0.55,
                enemy_grounded,
                dt,
                &solid_blocks,
            );
            center = moved_center;

            if fish_swim_target_y.is_none() {
                // Keep grounded enemy glued to downward ramps/surfaces.
                let probe = if enemy_grounded { 0.24 } else { 0.05 };
                if enemy_grounded || moved_vel.y <= 0.15 {
                    if let Some(hit) = sweep_world(center, Vec3::new(0.0, -probe, 0.0), he, &solid_blocks)
                    {
                        if hit.normal.y > 0.55 {
                            center.y += -probe * hit.fraction;
                            moved_vel.y = 0.0;
                        }
                    }
                }
            }

            center = resolve_overlaps(center, he, &solid_blocks);
            enemy.velocity = moved_vel;
            enemy.position = center - Vec3::new(0.0, he.y, 0.0);

            if enemy.ai_state == EnemyAiState::Patrol && speed > 0.1 {
                let horiz_moved = Vec3::new(
                    center.x - prev_center.x,
                    0.0,
                    center.z - prev_center.z,
                )
                .length();
                if horiz_moved < speed * dt * 0.25 {
                    enemy.patrol_dir = -enemy.patrol_dir;
                }
            }
            if speed > 0.1 {
                enemy.walk_phase += dt * speed * 1.8;
            } else if enemy.kind == EnemyKind::Fish {
                enemy.walk_phase += dt * 2.6;
            }
        }

        self.projectiles.extend(spawned_bolts);
        for (bpos, bcnt, bspd, btex) in liquid_bursts {
            self.spawn_burst(bpos, bcnt, bspd, btex);
        }
        if melee_damage > 0 {
            self.apply_player_damage(melee_damage, &mut events);
        }

        // 7. Pickups (Weapons, Health, Armor, Ammo, Keycards, Quad Damage, Haste) + Respawn timers
        for p in &mut self.pickups {
            if !p.active && p.respawn_timer > 0.0 {
                p.respawn_timer -= dt;
                if p.respawn_timer <= 0.0 {
                    p.respawn_timer = 0.0;
                    p.active = true;
                }
            }
        }
        let mut pickup_msgs: Vec<&'static str> = Vec::new();
        for (pick_idx, p) in self.pickups.iter_mut().enumerate() {
            if !p.active {
                continue;
            }
            if p.position.distance(self.player.center) < 1.35 {
                let eff_kind = p.kind.resolved_ammo_kind(pick_idx).unwrap_or(p.kind);
                let (consumed, is_powerup, is_key) = match eff_kind {
                    PickupKind::Health if self.hp < self.max_hp => {
                        self.hp = (self.hp + 25).min(self.max_hp);
                        pickup_msgs.push("Apteczka (+25 HP)");
                        (true, false, false)
                    }
                    PickupKind::HealthSmall if self.hp < self.max_hp => {
                        self.hp = (self.hp + 10).min(self.max_hp);
                        pickup_msgs.push("Mała apteczka (+10 HP)");
                        (true, false, false)
                    }
                    PickupKind::MegaHealth if self.hp < 200 => {
                        self.hp = (self.hp + 100).min(200);
                        pickup_msgs.push("Mega Apteczka (+100 HP!)");
                        (true, true, false)
                    }
                    PickupKind::Armor if self.armor < self.max_armor => {
                        self.armor = (self.armor + 25).min(self.max_armor);
                        pickup_msgs.push("Pancerz (+25 AP)");
                        (true, false, false)
                    }
                    PickupKind::AmmoShellsSmall => {
                        self.ammo_shells += 8;
                        pickup_msgs.push("Amunicja Shotgun (+8)");
                        (true, false, false)
                    }
                    PickupKind::AmmoShells => {
                        self.ammo_shells += 16;
                        pickup_msgs.push("Amunicja Shotgun (+16)");
                        (true, false, false)
                    }
                    PickupKind::AmmoNailsSmall => {
                        self.ammo_nails += 20;
                        pickup_msgs.push("Amunicja Nailgun (+20)");
                        (true, false, false)
                    }
                    PickupKind::AmmoNails => {
                        self.ammo_nails += 40;
                        pickup_msgs.push("Amunicja Nailgun (+40)");
                        (true, false, false)
                    }
                    PickupKind::AmmoRocketsSmall => {
                        self.ammo_rockets += 3;
                        pickup_msgs.push("Amunicja Rocket (+3)");
                        (true, false, false)
                    }
                    PickupKind::AmmoRockets => {
                        self.ammo_rockets += 6;
                        pickup_msgs.push("Amunicja Rocket (+6)");
                        (true, false, false)
                    }
                    PickupKind::AmmoCellsSmall => {
                        self.ammo_cells += 4;
                        pickup_msgs.push("Amunicja Railgun (+4)");
                        (true, false, false)
                    }
                    PickupKind::AmmoCells => {
                        self.ammo_cells += 8;
                        pickup_msgs.push("Amunicja Railgun (+8)");
                        (true, false, false)
                    }
                    PickupKind::Backpack => {
                        self.ammo_shells += 8;
                        self.ammo_nails += 25;
                        self.ammo_rockets += 4;
                        self.ammo_cells += 4;
                        pickup_msgs.push("Plecak z amunicją! (+8/+25/+4/+4)");
                        events.picked_backpack = true;
                        (true, false, false)
                    }
                    PickupKind::WeaponShotgun => {
                        let first = !self.unlocked_weapons[0];
                        self.unlocked_weapons[0] = true;
                        self.ammo_shells += 10;
                        if first {
                            self.clip_shells = WeaponKind::Shotgun.clip_size();
                            self.weapon = WeaponKind::Shotgun;
                        }
                        pickup_msgs.push("Podniesiono: Shotgun (+10 naboi)");
                        (true, true, false)
                    }
                    PickupKind::WeaponNailgun => {
                        let first = !self.unlocked_weapons[1];
                        self.unlocked_weapons[1] = true;
                        self.ammo_nails += 40;
                        if first {
                            self.clip_nails = WeaponKind::Nailgun.clip_size();
                            self.weapon = WeaponKind::Nailgun;
                        }
                        pickup_msgs.push("Podniesiono: Nailgun (+40 gwoździ)");
                        (true, true, false)
                    }
                    PickupKind::WeaponRocketLauncher => {
                        let first = !self.unlocked_weapons[2];
                        self.unlocked_weapons[2] = true;
                        self.ammo_rockets += 6;
                        if first {
                            self.clip_rockets = WeaponKind::RocketLauncher.clip_size();
                            self.weapon = WeaponKind::RocketLauncher;
                        }
                        pickup_msgs.push("Podniesiono: Rocket Launcher (+6 rakiet)");
                        (true, true, false)
                    }
                    PickupKind::WeaponRailgun => {
                        let first = !self.unlocked_weapons[3];
                        self.unlocked_weapons[3] = true;
                        self.ammo_cells += 6;
                        if first {
                            self.clip_cells = WeaponKind::Railgun.clip_size();
                            self.weapon = WeaponKind::Railgun;
                        }
                        pickup_msgs.push("Podniesiono: Railgun (+6 ogniw)");
                        (true, true, false)
                    }
                    PickupKind::KeyRed => {
                        self.keys[KeyColor::Red.index()] = true;
                        pickup_msgs.push("Zebrano Czerwoną Kartę Dostępu!");
                        (true, true, true)
                    }
                    PickupKind::KeyBlue => {
                        self.keys[KeyColor::Blue.index()] = true;
                        pickup_msgs.push("Zebrano Niebieską Kartę Dostępu!");
                        (true, true, true)
                    }
                    PickupKind::KeyGold => {
                        self.keys[KeyColor::Gold.index()] = true;
                        pickup_msgs.push("Zebrano Złotą Kartę Dostępu!");
                        (true, true, true)
                    }
                    PickupKind::QuadDamage => {
                        self.quad_timer = 18.0;
                        pickup_msgs.push("QUAD DAMAGE (4× Obrażenia) — 18s!");
                        (true, true, false)
                    }
                    PickupKind::Haste => {
                        self.haste_timer = 18.0;
                        self.player.config.max_speed = 12.2;
                        self.player.config.crouch_speed = 6.5;
                        self.player.config.ground_accel = 14.0;
                        pickup_msgs.push("HASTE (Przyspieszenie) — 18s!");
                        (true, true, false)
                    }
                    _ => (false, false, false),
                };
                if consumed {
                    p.active = false;
                    p.respawn_timer = if is_key { 0.0 } else { 14.0 };
                    if p.kind == PickupKind::Backpack {
                        events.picked_backpack = true;
                    } else {
                        events.picked_up = true;
                    }
                    if is_powerup {
                        events.picked_powerup = true;
                    }
                }
            }
        }
        for msg in pickup_msgs {
            self.push_feed(msg);
        }

        // 8. Lava / Toxic Slime hazard damage check
        if self.lava_cooldown <= 0.0 {
            let feet = self.player.feet_position();
            let hx = self.player.config.half_extents.x;
            let hz = self.player.config.half_extents.z;
            let mut leaf_blocks = Vec::with_capacity(level.blocks.len());
            for b in &level.blocks {
                b.collect_leaves(&mut leaf_blocks);
            }
            let on_lava = leaf_blocks.iter().any(|b| {
                b.tex_top == TextureKind::Lava as u32
                    && feet.x + hx > b.min[0]
                    && feet.x - hx < b.max[0]
                    && feet.z + hz > b.min[2]
                    && feet.z - hz < b.max[2]
                    && feet.y >= b.min[1]
                    && feet.y <= b.max[1] + 0.14
            });
            if self.player.in_toxic || on_lava {
                self.lava_cooldown = 0.45;
                let dmg = if self.player.in_toxic && !on_lava { 10 } else { 12 };
                let burst_tex = if self.player.in_toxic && !on_lava {
                    TextureKind::ToxicSlime as u32
                } else {
                    TextureKind::Lava as u32
                };
                self.apply_player_damage(dmg, &mut events);
                self.spawn_burst(feet + Vec3::Y * 0.25, 6, 4.0, burst_tex);
            }
        }

        // 9. Level Exit Portals (Slipgates, optional required_key lock)
        let pc = self.player.center;
        let ph = self.player.current_half_extents();
        let mut locked_exit_key: Option<KeyColor> = None;
        for exit in &level.exits {
            if pc.x + ph.x > exit.min[0]
                && pc.x - ph.x < exit.max[0]
                && pc.y + ph.y > exit.min[1]
                && pc.y - ph.y < exit.max[1]
                && pc.z + ph.z > exit.min[2]
                && pc.z - ph.z < exit.max[2]
            {
                if let Some(key) = exit.required_key {
                    if !self.keys[key.index()] {
                        if self.exit_lock_cooldown <= 0.0 {
                            self.exit_lock_cooldown = 1.6;
                            locked_exit_key = Some(key);
                            events.dry_fire = true;
                        }
                        continue;
                    }
                }
                events.next_level_target = Some(exit.next_map.clone());
                break;
            }
        }
        if let Some(key) = locked_exit_key {
            self.push_feed(format!("Portal zamknięty — znajdź {} klucz!", key.label()));
        }

        events
    }

    fn spawn_burst(&mut self, origin: Vec3, count: usize, speed: f32, tex: u32) {
        if self.particles.len() > 220 {
            return;
        }
        for _ in 0..count {
            let rx = self.next_rand() * 2.0;
            let ry = (self.next_rand() + 0.65).max(0.1) * 1.8;
            let rz = self.next_rand() * 2.0;
            let dir = Vec3::new(rx, ry, rz).normalize_or(Vec3::Y);
            let spd_mul = 0.6 + self.next_rand().abs();
            let life = 0.28 + self.next_rand().abs() * 0.25;
            let size = 0.055 + self.next_rand().abs() * 0.04;
            self.particles.push(Particle {
                position: origin,
                velocity: dir * speed * spd_mul,
                life,
                size,
                tex,
            });
        }
    }

    fn step_lava_fireballs(&mut self, level: &Level, dt: f32) {
        let mut fi = 0;
        let mut splash_spots: Vec<Vec3> = Vec::new();
        while fi < self.lava_fireballs.len() {
            let fb = &mut self.lava_fireballs[fi];
            fb.life -= dt;
            fb.velocity.y -= 13.5 * dt;
            let vel = fb.velocity;
            fb.position += vel * dt;
            fb.yaw += dt * 5.2;
            fb.trail_timer -= dt;

            let hit_surface = fb.velocity.y < 0.0 && fb.position.y <= fb.surface_y;
            if fb.life <= 0.0 || hit_surface {
                let splash_p = Vec3::new(fb.position.x, fb.surface_y + 0.08, fb.position.z);
                splash_spots.push(splash_p);
                self.lava_fireballs.swap_remove(fi);
                continue;
            }
            if fb.trail_timer <= 0.0 {
                fb.trail_timer = 0.09;
                if self.particles.len() < 180 {
                    let tail_pos = fb.position;
                    let spark_vel = Vec3::new(-vel.x * 0.15, 0.35, -vel.z * 0.15);
                    self.particles.push(Particle {
                        position: tail_pos,
                        velocity: spark_vel,
                        life: 0.24,
                        size: 0.042,
                        tex: TextureKind::GoldRune as u32,
                    });
                }
            }
            fi += 1;
        }
        for sp in splash_spots {
            self.spawn_burst(sp, 3, 2.8, TextureKind::Lava as u32);
        }

        self.lava_fireball_timer -= dt;
        if self.lava_fireball_timer > 0.0 {
            return;
        }

        let mut lava_blocks = Vec::new();
        for b in &level.blocks {
            b.collect_leaves(&mut lava_blocks);
        }
        lava_blocks.retain(|b| {
            b.face_tex(4) == TextureKind::Lava as u32
                && (b.max[0] - b.min[0]) >= 0.35
                && (b.max[2] - b.min[2]) >= 0.35
        });

        if lava_blocks.is_empty() {
            self.lava_fireball_timer = 1.0;
            return;
        }

        let rate_scale = (lava_blocks.len() as f32).sqrt().clamp(1.0, 3.0);
        self.lava_fireball_timer =
            ((0.28 + (self.next_rand() + 0.5) * 0.42) / rate_scale).clamp(0.08, 0.72);

        if self.lava_fireballs.len() >= 28 {
            return;
        }

        let idx = (((self.next_rand() + 0.5) * lava_blocks.len() as f32) as usize)
            .min(lava_blocks.len() - 1);
        let blk = lava_blocks[idx];
        let span_x = (blk.max[0] - blk.min[0]).max(0.4);
        let span_z = (blk.max[2] - blk.min[2]).max(0.4);
        let pad_x = (span_x * 0.18).min(0.35);
        let pad_z = (span_z * 0.18).min(0.35);
        let px = blk.min[0] + pad_x + (self.next_rand() + 0.5) * (span_x - pad_x * 2.0).max(0.05);
        let pz = blk.min[2] + pad_z + (self.next_rand() + 0.5) * (span_z - pad_z * 2.0).max(0.05);
        let py = blk.max[1] + 0.05;

        let vy = 4.6 + (self.next_rand() + 0.5) * 3.4;
        let vx = self.next_rand() * 2.1;
        let vz = self.next_rand() * 2.1;
        let size = 0.105 + (self.next_rand() + 0.5) * 0.055;
        let yaw = self.next_rand() * std::f32::consts::TAU;

        self.lava_fireballs.push(LavaFireball {
            position: Vec3::new(px, py, pz),
            velocity: Vec3::new(vx, vy, vz),
            surface_y: blk.max[1],
            life: 1.65,
            size,
            yaw,
            trail_timer: 0.05,
        });
    }

    fn explode_at(&mut self, pos: Vec3, max_dmg: f32, events: &mut GameTickEvents) {
        let radius = 4.4_f32;
        events.explosion = true;
        self.screen_shake = (self.screen_shake + 0.42).min(0.70);
        self.flash_lights.push(FlashLight {
            position: pos,
            color: [1.0, 0.52, 0.14],
            intensity: 3.6,
            radius: 11.0,
            ttl: 0.35,
            max_ttl: 0.35,
        });
        self.spawn_burst(pos, 18, 8.5, TextureKind::Lava as u32);
        self.spawn_burst(pos, 8, 5.5, TextureKind::HazardFloor as u32);

        for ei in 0..self.enemies.len() {
            if !self.enemies[ei].alive {
                continue;
            }
            let c = self.enemies[ei].center();
            let d = c.distance(pos);
            if d < radius {
                if self.enemies[ei].kind == EnemyKind::Titan
                    && self.enemies[ei].in_liquid_tex.is_some()
                {
                    self.enemies[ei].ai_state = EnemyAiState::Chase;
                }
                if !self.enemies[ei].is_targetable() {
                    continue;
                }
                let falloff = 1.0 - (d / radius);
                let dmg = (max_dmg * falloff).round().max(1.0) as i32;
                let dir = (c - pos).normalize_or(Vec3::Y);
                if self.damage_enemy(ei, dmg, dir) && self.enemies[ei].kind == EnemyKind::Fish {
                    events.fish_killed = true;
                }
                events.hit_enemy = true;
                self.hit_marker_timer = 0.18;
                self.hit_marker_crit = false;
            }
        }

        // Rocket Jump / player splash knockback!
        let p_dist = self.player.center.distance(pos);
        if p_dist < radius {
            let falloff = 1.0 - (p_dist / radius);
            let push_dir = (self.player.center - pos).normalize_or(Vec3::Y);
            let impulse = push_dir * (15.5 * falloff);
            self.player.velocity += impulse;
            if self.player.velocity.y > 1.5 {
                self.player.grounded = false;
            }
            let self_dmg = ((max_dmg * 0.45 * falloff).round() as i32).max(1);
            self.apply_player_damage(self_dmg, events);
        }

        // Splash damage detonates nearby crates & chains explosive barrels
        for di in 0..self.destructibles.len() {
            if !self.destructibles[di].alive {
                continue;
            }
            let dcenter = self.destructibles[di].center();
            let d = dcenter.distance(pos);
            if d < radius {
                let falloff = 1.0 - (d / radius);
                let ddmg = (max_dmg * falloff).round().max(1.0) as i32;
                self.damage_destructible(di, ddmg, events);
            }
        }
    }

    fn damage_destructible(&mut self, idx: usize, damage: i32, events: &mut GameTickEvents) {
        if !self.destructibles[idx].alive {
            return;
        }
        self.destructibles[idx].hp -= damage;
        self.destructibles[idx].hit_flash = 1.0;
        let center = self.destructibles[idx].center();
        let kind = self.destructibles[idx].def.kind;
        if self.destructibles[idx].hp <= 0 {
            self.destructibles[idx].alive = false;
            self.crates_broken += 1;
            match kind {
                DestructibleKind::Barrel => {
                    self.push_feed("Wybuch beczki!");
                    self.explode_at(center, 95.0 * self.damage_mult() as f32, events);
                }
                DestructibleKind::Crate => {
                    self.spawn_burst(center, 12, 5.2, TextureKind::WoodPlanks as u32);
                    let drop_kind = if self.crates_broken % 2 == 1 {
                        [
                            PickupKind::AmmoShellsSmall,
                            PickupKind::AmmoNailsSmall,
                            PickupKind::AmmoRocketsSmall,
                            PickupKind::AmmoCellsSmall,
                        ][(self.crates_broken as usize / 2) % 4]
                    } else {
                        PickupKind::Health
                    };
                    self.pickups.push(PickupRuntime {
                        kind: drop_kind,
                        position: center,
                        active: true,
                        respawn_timer: 0.0,
                    });
                }
            }
        } else {
            let tex = if kind == DestructibleKind::Barrel {
                TextureKind::Lava as u32
            } else {
                TextureKind::WoodPlanks as u32
            };
            self.spawn_burst(center, 4, 3.2, tex);
        }
    }

    fn fire_hitscan_ray(
        &mut self,
        origin: Vec3,
        dir: Vec3,
        damage: i32,
        blocks: &[Block],
        events: &mut GameTickEvents,
    ) -> bool {
        let wall_hit = raycast_solid_blocks(origin, dir, 120.0, blocks);
        let wall_dist = wall_hit.map(|h| h.distance).unwrap_or(120.0);

        // Shooting a UseButton activates it (Quake 1 style!).
        let mut shot_tags = Vec::new();
        for trig in &mut self.triggers {
            if trig.def.kind == TriggerKind::UseButton && !(trig.def.one_shot && trig.used) {
                let p = Vec3::from_array(trig.def.position);
                if ray_aabb(origin, dir, p - Vec3::splat(0.35), p + Vec3::splat(0.35), wall_dist)
                    .is_some()
                    && trig.cooldown <= 0.0
                {
                    trig.used = true;
                    trig.cooldown = 0.6;
                    shot_tags.push(trig.def.target_tag.clone());
                }
            }
        }
        for tag in shot_tags {
            self.activate_tag(&tag);
        }

        let mut hit_idx = None;
        let mut hit_dest_idx = None;
        let mut best_t = wall_dist;
        for (i, enemy) in self.enemies.iter().enumerate() {
            if !enemy.is_targetable() {
                continue;
            }
            let c = enemy.center();
            let h = enemy.half_extents();
            if let Some((t, _)) = ray_aabb(origin, dir, c - h, c + h, best_t) {
                best_t = t;
                hit_idx = Some(i);
            }
        }
        for (di, d) in self.destructibles.iter().enumerate() {
            if !d.alive {
                continue;
            }
            let (bmin, bmax) = d.bounds();
            if let Some((t, _)) = ray_aabb(origin, dir, Vec3::from_array(bmin), Vec3::from_array(bmax), best_t) {
                best_t = t;
                hit_dest_idx = Some(di);
                hit_idx = None;
            }
        }

        if let Some(di) = hit_dest_idx {
            self.damage_destructible(di, damage, events);
            false
        } else if let Some(idx) = hit_idx {
            let hit_pt = origin + dir * best_t;
            let is_crit = hit_pt.y >= self.enemies[idx].render_pos().y + self.enemies[idx].half_extents().y * 1.35;
            let final_dmg = if is_crit { (damage as f32 * 1.35).round() as i32 } else { damage };
            let is_fish = self.enemies[idx].kind == EnemyKind::Fish;
            if self.damage_enemy(idx, final_dmg, dir) {
                if is_fish {
                    events.fish_killed = true;
                } else {
                    events.enemy_killed = true;
                }
                if self.enemies[idx].hp <= -20 {
                    events.gib_burst = true;
                }
            }
            self.hit_marker_timer = 0.17;
            self.hit_marker_crit = is_crit;
            self.spawn_burst(
                hit_pt,
                if is_crit { 6 } else { 3 },
                if is_crit { 5.2 } else { 3.8 },
                if is_crit { TextureKind::GoldRune as u32 } else { TextureKind::Lava as u32 },
            );
            true
        } else {
            if let Some(wh) = wall_hit {
                self.spawn_burst(wh.point + wh.normal * 0.04, 2, 2.8, TextureKind::HazardFloor as u32);
            }
            false
        }
    }

    fn fire_rail_piercing(
        &mut self,
        origin: Vec3,
        muzzle: Vec3,
        dir: Vec3,
        damage: i32,
        blocks: &[Block],
        events: &mut GameTickEvents,
    ) -> bool {
        let wall_hit = raycast_solid_blocks(origin, dir, 140.0, blocks);
        let wall_dist = wall_hit.map(|h| h.distance).unwrap_or(140.0);
        let end_pt = origin + dir * wall_dist;

        let mut shot_tags = Vec::new();
        for trig in &mut self.triggers {
            if trig.def.kind == TriggerKind::UseButton && !(trig.def.one_shot && trig.used) {
                let p = Vec3::from_array(trig.def.position);
                if ray_aabb(origin, dir, p - Vec3::splat(0.35), p + Vec3::splat(0.35), wall_dist).is_some()
                    && trig.cooldown <= 0.0
                {
                    trig.used = true;
                    trig.cooldown = 0.6;
                    shot_tags.push(trig.def.target_tag.clone());
                }
            }
        }
        for tag in shot_tags {
            self.activate_tag(&tag);
        }

        // Pierce EVERY enemy and destructible along the beam up to wall_dist!
        let mut pierced_enemies = 0_u32;
        let mut any_crit = false;
        let mut enemy_hits: Vec<(usize, Vec3, bool)> = Vec::new();
        for (ei, enemy) in self.enemies.iter().enumerate() {
            if !enemy.is_targetable() {
                continue;
            }
            let c = enemy.center();
            let h = enemy.half_extents();
            if let Some((t, _)) = ray_aabb(origin, dir, c - h, c + h, wall_dist) {
                let hit_pt = origin + dir * t;
                let is_crit = hit_pt.y >= enemy.render_pos().y + h.y * 1.35;
                enemy_hits.push((ei, hit_pt, is_crit));
            }
        }
        for (ei, hit_pt, is_crit) in enemy_hits {
            let final_dmg = if is_crit { (damage as f32 * 1.35).round() as i32 } else { damage };
            let is_fish = self.enemies[ei].kind == EnemyKind::Fish;
            if self.damage_enemy(ei, final_dmg, dir) {
                if is_fish {
                    events.fish_killed = true;
                } else {
                    events.enemy_killed = true;
                }
                events.gib_burst = true;
            }
            pierced_enemies += 1;
            any_crit |= is_crit;
            self.spawn_burst(hit_pt, 8, 5.5, TextureKind::PlasmaCore as u32);
        }
        if pierced_enemies >= 2 {
            self.push_feed(format!("⚡ PRZEBICIE RAILGUNEM x{pierced_enemies}!"));
        }
        for di in 0..self.destructibles.len() {
            if !self.destructibles[di].alive {
                continue;
            }
            let (bmin, bmax) = self.destructibles[di].bounds();
            if ray_aabb(origin, dir, Vec3::from_array(bmin), Vec3::from_array(bmax), wall_dist).is_some() {
                self.damage_destructible(di, damage, events);
            }
        }

        let quad = self.quad_timer > 0.0;
        self.beams.push(BeamEffect {
            start: muzzle,
            end: end_pt,
            ttl: 0.45,
            max_ttl: 0.45,
            quad,
        });
        if let Some(wh) = wall_hit {
            self.spawn_burst(wh.point + wh.normal * 0.05, 6, 4.5, TextureKind::PlasmaCore as u32);
        }
        if pierced_enemies > 0 {
            self.hit_marker_timer = 0.22;
            self.hit_marker_crit = any_crit;
            true
        } else {
            false
        }
    }

    fn damage_enemy(&mut self, idx: usize, damage: i32, dir: Vec3) -> bool {
        let enemy = &mut self.enemies[idx];
        enemy.hp -= damage;
        enemy.hit_flash = 1.0;
        enemy.ai_state = EnemyAiState::Chase;
        enemy.knockback += Vec3::new(dir.x, 0.0, dir.z).normalize_or_zero() * 3.8;
        if enemy.hp <= 0 {
            let klabel = enemy.kind.label();
            let ekind = enemy.kind;
            let overkill = enemy.hp <= -20;
            enemy.alive = false;
            self.kills += 1;
            self.kill_streak += 1;
            self.kill_streak_timer = 4.5;
            let streak = self.kill_streak;
            let burst_pos = enemy.center();
            self.push_feed(format!("Pokonano: {klabel}"));
            match streak {
                2 => {
                    self.push_feed("★ PODWÓJNE ZABÓJSTWO!");
                    self.medal_banner = Some(("★ PODWÓJNE ZABÓJSTWO!".to_string(), 2.6));
                }
                3 => {
                    self.push_feed("⚡ POTRÓJNE ZABÓJSTWO!");
                    self.medal_banner = Some(("⚡ POTRÓJNE ZABÓJSTWO!".to_string(), 2.8));
                }
                n if n >= 4 => {
                    let msg = format!("★ SZAŁ ZABIJANIA x{n}!");
                    self.push_feed(msg.clone());
                    self.medal_banner = Some((msg, 3.0));
                }
                _ => {}
            }
            if overkill {
                self.spawn_burst(burst_pos, 16, 7.5, TextureKind::BloodBrick as u32);
                self.spawn_burst(burst_pos + Vec3::Y * 0.2, 8, 6.2, TextureKind::BoneWall as u32);
            } else {
                self.spawn_burst(burst_pos, 14, 5.5, TextureKind::BloodBrick as u32);
            }
            if matches!(
                ekind,
                EnemyKind::Ogre | EnemyKind::Shambler | EnemyKind::Enforcer | EnemyKind::Cyborg | EnemyKind::Titan
            ) {
                self.pickups.push(PickupRuntime {
                    kind: PickupKind::Backpack,
                    position: Vec3::new(burst_pos.x, burst_pos.y - 0.15, burst_pos.z),
                    active: true,
                    respawn_timer: 0.0,
                });
            }
            true
        } else {
            false
        }
    }

    /// Builds triangle mesh for movers, triggers, portals, enemies, pickups, projectiles, and particles.
    pub fn build_dynamic_mesh(&self, level: &Level) -> (Vec<Vertex>, Vec<u32>) {
        let mut verts = Vec::with_capacity(1536);
        let mut idx = Vec::with_capacity(2304);

        // Level Exit Portals (Ornate 3D Stargate Archway + Centered UV Slipgate Vortex + Orbiting Runes)
        for exit in &level.exits {
            let [x0, y0, z0] = exit.min;
            let [x1, y1, z1] = exit.max;
            let cx = (x0 + x1) * 0.5;
            let cy = (y0 + y1) * 0.5;
            let cz = (z0 + z1) * 0.5;
            let w = (x1 - x0).max(0.8);
            let h = (y1 - y0).max(1.2);
            let d = (z1 - z0).max(0.4);

            let frame = exit.tex_frame;
            let base = exit.tex_base;
            let trim = exit.tex_trim;
            let core_tex = exit.tex_core;
            let accent = exit.tex_accent;
            let gold = TextureKind::GoldRune as u32;
            let pw = (w * 0.13).clamp(0.16, 0.30);

            if !exit.frame_detached {
                // Stepped base plinth
                push_textured_box(&mut verts, &mut idx, [x0 - 0.16, y0, z0 - 0.12], [x1 + 0.16, y0 + 0.14, z1 + 0.12], base, trim, base);
                // Side monolith pillars
                push_textured_box(&mut verts, &mut idx, [x0 - 0.08, y0 + 0.14, z0 - 0.08], [x0 - 0.08 + pw, y1 + 0.08, z1 + 0.08], frame, trim, base);
                push_textured_box(&mut verts, &mut idx, [x1 + 0.08 - pw, y0 + 0.14, z0 - 0.08], [x1 + 0.08, y1 + 0.08, z1 + 0.08], frame, trim, base);
                // Glowing cap beacons atop pillars
                push_textured_box(&mut verts, &mut idx, [x0 - 0.05, y1 + 0.08, cz - 0.10], [x0 - 0.05 + pw * 0.7, y1 + 0.28, cz + 0.10], accent, accent, accent);
                push_textured_box(&mut verts, &mut idx, [x1 + 0.05 - pw * 0.7, y1 + 0.08, cz - 0.10], [x1 + 0.05, y1 + 0.28, cz + 0.10], accent, accent, accent);
                // Top carved arch lintel + central keystone
                push_textured_box(&mut verts, &mut idx, [x0 - 0.12, y1 - 0.10, z0 - 0.10], [x1 + 0.12, y1 + 0.12, z1 + 0.10], trim, base, frame);
                push_textured_box(&mut verts, &mut idx, [cx - 0.22, y1 - 0.16, z0 - 0.14], [cx + 0.22, y1 + 0.22, z1 + 0.14], gold, gold, trim);
            }

            // Centered [0..1] UV Slipgate energy sheet inside the archway
            let pulse = 0.025 * (self.elapsed * 4.0).sin();
            push_unit_uv_box(
                &mut verts,
                &mut idx,
                [x0 + pw * 0.55 - pulse, y0 + 0.14, z0 + d * 0.18],
                [x1 - pw * 0.55 + pulse, y1 - 0.10, z1 - d * 0.18],
                core_tex,
                core_tex,
                core_tex,
            );

            // Orbiting glowing rune shards circling inside the portal opening
            let rad_x = (w * 0.34).max(0.35);
            let rad_y = (h * 0.34).max(0.45);
            for k in 0..4 {
                let a = self.elapsed * 2.1 + (k as f32) * std::f32::consts::FRAC_PI_2;
                let sx = cx + a.cos() * rad_x;
                let sy = cy + a.sin() * rad_y;
                push_rotated_box(
                    &mut verts,
                    &mut idx,
                    Vec3::new(sx, sy, cz),
                    self.elapsed * 3.0,
                    [-0.08, -0.08, -0.18],
                    [0.08, 0.08, 0.18],
                    gold,
                    accent,
                    gold,
                );
            }
        }

        // Jump Pads (customizable rim + glowing core)
        for pad in &level.jump_pads {
            let p = Vec3::from_array(pad.position);
            let r = pad.radius.max(0.5);
            if !pad.base_detached {
                push_textured_box(
                    &mut verts,
                    &mut idx,
                    [p.x - r, p.y, p.z - r],
                    [p.x + r, p.y + 0.14, p.z + r],
                    pad.tex_sides,
                    pad.tex_top,
                    TextureKind::DarkStone as u32,
                );
            }
            let pulse = 0.06 * (self.elapsed * 5.0).sin();
            push_unit_uv_box(
                &mut verts,
                &mut idx,
                [p.x - r * 0.68, p.y + 0.14, p.z - r * 0.68],
                [p.x + r * 0.68, p.y + 0.24 + pulse.max(0.0), p.z + r * 0.68],
                pad.tex_core,
                pad.tex_core,
                pad.tex_core,
            );
        }

        // In-map Teleporters (Source centered Slipgate pad + dual rune pillars + centered spinning mirror, Target receiver pad)
        for tp in &level.teleporters {
            let s = Vec3::from_array(tp.source);
            let r = tp.radius.max(0.5);
            if !tp.frame_detached {
                push_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    [s.x - r, s.y, s.z - r],
                    [s.x + r, s.y + 0.14, s.z + r],
                    tp.tex_base,
                    tp.tex_core,
                    tp.tex_base,
                );
                // Dual side rune spires
                push_textured_box(&mut verts, &mut idx, [s.x - r, s.y, s.z - 0.14], [s.x - r + 0.2, s.y + 1.45, s.z + 0.14], tp.tex_pillars, TextureKind::PlasmaCore as u32, tp.tex_base);
                push_textured_box(&mut verts, &mut idx, [s.x + r - 0.2, s.y, s.z - 0.14], [s.x + r, s.y + 1.45, s.z + 0.14], tp.tex_pillars, TextureKind::PlasmaCore as u32, tp.tex_base);
            }
            let spin = self.elapsed * 1.8;
            let bob = (self.elapsed * 3.0).sin() * 0.12;
            push_rotated_unit_uv_box(
                &mut verts,
                &mut idx,
                s + Vec3::new(0.0, 1.05 + bob, 0.0),
                spin,
                [-r * 0.58, -0.68, -0.09],
                [r * 0.58, 0.68, 0.09],
                tp.tex_core,
                TextureKind::PlasmaCore as u32,
                TextureKind::PlasmaCore as u32,
            );
            let d = Vec3::from_array(tp.target);
            push_unit_uv_box(
                &mut verts,
                &mut idx,
                [d.x - 0.85, d.y, d.z - 0.85],
                [d.x + 0.85, d.y + 0.08, d.z + 0.85],
                TextureKind::TechTrim as u32,
                tp.tex_core,
                tp.tex_base,
            );
        }

        // Movers (Doors, Lifts, Looping Platforms & Spinning Traps)
        for m in &self.movers {
            let (bmin, bmax) = m.current_bounds();
            if m.def.kind == MoverKind::SpinningTrap {
                let cx = (bmin[0] + bmax[0]) * 0.5;
                let cy = (bmin[1] + bmax[1]) * 0.5;
                let cz = (bmin[2] + bmax[2]) * 0.5;
                let radius = ((bmax[0] - bmin[0]).max(bmax[2] - bmin[2]) * 0.5).max(1.1);
                let h = ((bmax[1] - bmin[1]) * 0.5).max(0.28);
                let hub = Vec3::new(cx, cy, cz);
                let iron = TextureKind::RivetedIron as u32;
                let blade = TextureKind::GunBarrelHeat as u32;
                let edge = TextureKind::Lava as u32;
                // Central rotor hub
                push_rotated_box(
                    &mut verts,
                    &mut idx,
                    hub,
                    m.angle,
                    [-0.30, -h, -0.30],
                    [0.30, h, 0.30],
                    iron,
                    TextureKind::HazardFloor as u32,
                    iron,
                );
                // Dual perpendicular spinning blades + glowing laser/lava tips
                push_rotated_box(&mut verts, &mut idx, hub, m.angle, [-radius, -0.10, -0.12], [radius, 0.10, 0.12], blade, iron, blade);
                push_rotated_box(&mut verts, &mut idx, hub, m.angle, [-0.12, -0.10, -radius], [0.12, 0.10, radius], blade, iron, blade);
                for ang_off in [0.0_f32, std::f32::consts::FRAC_PI_2, std::f32::consts::PI, -std::f32::consts::FRAC_PI_2] {
                    push_rotated_box(
                        &mut verts,
                        &mut idx,
                        hub,
                        m.angle + ang_off,
                        [radius - 0.24, -0.13, -0.15],
                        [radius + 0.06, 0.13, 0.15],
                        edge,
                        edge,
                        edge,
                    );
                }
                continue;
            }

            push_textured_box_anchored(
                &mut verts,
                &mut idx,
                bmin,
                bmax,
                m.def.min,
                m.def.max,
                m.def.tex_sides,
                m.def.tex_top,
                m.def.tex_bottom,
            );

            if m.def.kind == MoverKind::LoopPlatform {
                let trim_tex = TextureKind::PlasmaCore as u32;
                push_textured_box_anchored(
                    &mut verts,
                    &mut idx,
                    [bmin[0] - 0.04, bmin[1] + 0.06, bmin[2] - 0.04],
                    [bmax[0] + 0.04, bmax[1] - 0.04, bmax[2] + 0.04],
                    [m.def.min[0] - 0.04, m.def.min[1] + 0.06, m.def.min[2] - 0.04],
                    [m.def.max[0] + 0.04, m.def.max[1] - 0.04, m.def.max[2] + 0.04],
                    trim_tex,
                    m.def.tex_top,
                    m.def.tex_bottom,
                );
            }

            if let Some(key) = m.def.required_key {
                let ktex = key.tex_index();
                let cx = (bmin[0] + bmax[0]) * 0.5;
                let cy = (bmin[1] + bmax[1]) * 0.5;
                let cz = (bmin[2] + bmax[2]) * 0.5;
                let dx = (bmax[0] - bmin[0]).abs();
                let dz = (bmax[2] - bmin[2]).abs();
                let lock_min = if dx < dz {
                    [bmin[0] - 0.08, cy - 0.26, cz - 0.26]
                } else {
                    [cx - 0.26, cy - 0.26, bmin[2] - 0.08]
                };
                let lock_max = if dx < dz {
                    [bmax[0] + 0.08, cy + 0.26, cz + 0.26]
                } else {
                    [cx + 0.26, cy + 0.26, bmax[2] + 0.08]
                };
                push_unit_uv_box(&mut verts, &mut idx, lock_min, lock_max, ktex, ktex, ktex);
            }
        }

        // Portal key lock emblems above locked level exits
        for exit in &level.exits {
            if let Some(key) = exit.required_key {
                let ktex = key.tex_index();
                let cx = (exit.min[0] + exit.max[0]) * 0.5;
                let cz = (exit.min[2] + exit.max[2]) * 0.5;
                let y = exit.max[1] + 0.18;
                push_rotated_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    Vec3::new(cx, y, cz),
                    self.elapsed * 2.0,
                    [-0.22, -0.22, -0.22],
                    [0.22, 0.22, 0.22],
                    ktex,
                    ktex,
                    ktex,
                );
            }
        }

        // Destructible Crates & Explosive Barrels
        for d in &self.destructibles {
            if !d.alive {
                continue;
            }
            let flash = d.hit_flash > 0.2;
            let (bmin, bmax) = d.bounds();
            match d.def.kind {
                DestructibleKind::Crate => {
                    let wood = if flash { TextureKind::Lava as u32 } else { TextureKind::CarvedMahogany as u32 };
                    let frame = if flash { TextureKind::Lava as u32 } else { TextureKind::RivetedIron as u32 };
                    let top = if flash { TextureKind::Lava as u32 } else { TextureKind::WoodPlanks as u32 };
                    push_unit_uv_box(&mut verts, &mut idx, bmin, bmax, wood, top, wood);
                    // Non-overlapping horizontal steel bands + vertical corner braces (no Z-fighting on top/bottom!)
                    push_textured_box(
                        &mut verts,
                        &mut idx,
                        [bmin[0] - 0.02, bmin[1] + 0.02, bmin[2] - 0.02],
                        [bmax[0] + 0.02, bmin[1] + 0.11, bmax[2] + 0.02],
                        frame,
                        frame,
                        frame,
                    );
                    push_textured_box(
                        &mut verts,
                        &mut idx,
                        [bmin[0] - 0.02, bmax[1] - 0.11, bmin[2] - 0.02],
                        [bmax[0] + 0.02, bmax[1] - 0.02, bmax[2] + 0.02],
                        frame,
                        frame,
                        frame,
                    );
                    for (cx0, cx1) in [(bmin[0] - 0.02, bmin[0] + 0.08), (bmax[0] - 0.08, bmax[0] + 0.02)] {
                        for (cz0, cz1) in [(bmin[2] - 0.02, bmin[2] + 0.08), (bmax[2] - 0.08, bmax[2] + 0.02)] {
                            push_textured_box(
                                &mut verts,
                                &mut idx,
                                [cx0, bmin[1] + 0.11, cz0],
                                [cx1, bmax[1] - 0.11, cz1],
                                frame,
                                frame,
                                frame,
                            );
                        }
                    }
                }
                DestructibleKind::Barrel => {
                    let body = if flash { TextureKind::Lava as u32 } else { TextureKind::CrimsonPortal as u32 };
                    let stripe = if flash { TextureKind::Lava as u32 } else { TextureKind::CautionStripe as u32 };
                    let lid = if flash { TextureKind::Lava as u32 } else { TextureKind::GunmetalBrushed as u32 };
                    push_unit_uv_box(&mut verts, &mut idx, bmin, bmax, body, lid, lid);
                    // Twin hazard warning bands + pressure cap
                    push_textured_box(&mut verts, &mut idx, [bmin[0] - 0.025, bmin[1] + 0.16, bmin[2] - 0.025], [bmax[0] + 0.025, bmin[1] + 0.30, bmax[2] + 0.025], stripe, stripe, stripe);
                    push_textured_box(&mut verts, &mut idx, [bmin[0] - 0.025, bmax[1] - 0.28, bmin[2] - 0.025], [bmax[0] + 0.025, bmax[1] - 0.14, bmax[2] + 0.025], stripe, stripe, stripe);
                    let cx = (bmin[0] + bmax[0]) * 0.5;
                    let cz = (bmin[2] + bmax[2]) * 0.5;
                    push_unit_uv_box(&mut verts, &mut idx, [cx - 0.10, bmax[1], cz - 0.10], [cx + 0.10, bmax[1] + 0.06, cz + 0.10], lid, TextureKind::HazardFloor as u32, lid);
                }
            }
        }

        // Custom 3D Platform Buttons & Trigger Consoles with matching industrial/glowing textures
        for trig in &self.triggers {
            let p = Vec3::from_array(trig.def.position);
            let is_pressed = trig.cooldown > 0.0 || (trig.used && trig.def.one_shot);
            let console = TextureKind::ButtonConsole as u32;
            let steel = TextureKind::SteelPlates as u32;
            let trim = TextureKind::TechTrim as u32;
            let pad_tex = if is_pressed {
                TextureKind::ButtonPadAmber as u32
            } else {
                TextureKind::ButtonPadGreen as u32
            };

            match trig.def.kind {
                TriggerKind::UseButton => {
                    let yaw = trig.def.yaw;
                    let press_recess = if is_pressed { 0.055 } else { 0.0 };
                    // Solid industrial console housing with sealed steel top (no top cube)
                    push_rotated_box(
                        &mut verts,
                        &mut idx,
                        p,
                        yaw,
                        [-0.28, -0.32, -0.22],
                        [0.28, 0.30, 0.20],
                        console,
                        steel,
                        trim,
                    );
                    push_rotated_box(
                        &mut verts,
                        &mut idx,
                        p,
                        yaw,
                        [-0.30, 0.26, -0.24],
                        [0.30, 0.33, 0.22],
                        trim,
                        steel,
                        steel,
                    );
                    // Front-facing bezel collar around the glowing actuator cube
                    push_rotated_box(
                        &mut verts,
                        &mut idx,
                        p,
                        yaw,
                        [-0.21, -0.17, 0.19],
                        [0.21, 0.19, 0.24],
                        trim,
                        steel,
                        steel,
                    );
                    // Glowing tactile actuator cube mounted cleanly on the FRONT side (+Z)
                    push_rotated_unit_uv_box(
                        &mut verts,
                        &mut idx,
                        p,
                        yaw,
                        [-0.14, -0.11, 0.22 - press_recess],
                        [0.14, 0.13, 0.33 - press_recess],
                        pad_tex,
                        pad_tex,
                        pad_tex,
                    );
                    // Lower status strip on front panel
                    push_rotated_unit_uv_box(
                        &mut verts,
                        &mut idx,
                        p,
                        yaw,
                        [-0.17, -0.27, 0.19],
                        [0.17, -0.22, 0.225],
                        pad_tex,
                        trim,
                        trim,
                    );
                }
                TriggerKind::TouchZone => {
                    // Stepped hazard pressure plate on floor
                    push_textured_box(
                        &mut verts,
                        &mut idx,
                        [p.x - 0.56, p.y - 0.06, p.z - 0.56],
                        [p.x + 0.56, p.y + 0.02, p.z + 0.56],
                        console,
                        console,
                        steel,
                    );
                    push_unit_uv_box(
                        &mut verts,
                        &mut idx,
                        [p.x - 0.42, p.y + 0.01, p.z - 0.42],
                        [p.x + 0.42, p.y + 0.07, p.z + 0.42],
                        pad_tex,
                        pad_tex,
                        trim,
                    );
                }
            }
        }

        // Enemies (animated GLB opponent models with procedural fallback)
        for e in &self.enemies {
            if !e.alive {
                continue;
            }
            let p = e.render_pos();
            let flash = e.hit_flash > 0.2;

            #[cfg(feature = "client")]
            {
                let moving = e.velocity.x.abs() + e.velocity.z.abs() > 0.25;
                let attack_pulse = (e.attack_anim_timer / 0.35).clamp(0.0, 1.0);
                if crate::level::glb::push_glb_enemy_mesh(
                    &mut verts,
                    &mut idx,
                    e.kind.index(),
                    p,
                    e.yaw,
                    e.walk_phase,
                    moving,
                    attack_pulse,
                    flash,
                ) {
                    continue;
                }
            }

            let leg_swing = e.walk_phase.sin() * 0.15;
            let arm_swing = e.walk_phase.cos() * 0.08;

            match e.kind {
                EnemyKind::Grunt => {
                    let armor = if flash { TextureKind::Lava as u32 } else { TextureKind::GruntArmor as u32 };
                    let metal = if flash { TextureKind::Lava as u32 } else { TextureKind::DarkStone as u32 };
                    let trim = if flash { TextureKind::Lava as u32 } else { TextureKind::TechTrim as u32 };
                    let steel = if flash { TextureKind::Lava as u32 } else { TextureKind::SteelPlates as u32 };
                    let wood = if flash { TextureKind::Lava as u32 } else { TextureKind::WoodPlanks as u32 };
                    let grate = if flash { TextureKind::Lava as u32 } else { TextureKind::MetalGrate as u32 };
                    let visor = if flash { TextureKind::Lava as u32 } else { TextureKind::NeonTech as u32 };

                    // Armored boots + knee pads
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.28, 0.0, -0.19 + leg_swing], [-0.06, 0.22, 0.15 + leg_swing], metal, metal, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.06, 0.0, -0.19 - leg_swing], [0.28, 0.22, 0.15 - leg_swing], metal, metal, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.26, 0.22, -0.14 + leg_swing], [-0.07, 0.68, 0.13 + leg_swing], armor, armor, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.07, 0.22, -0.14 - leg_swing], [0.26, 0.68, 0.13 - leg_swing], armor, armor, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.25, 0.36, -0.17 + leg_swing], [-0.08, 0.50, -0.12 + leg_swing], steel, steel, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.08, 0.36, -0.17 - leg_swing], [0.25, 0.50, -0.12 - leg_swing], steel, steel, steel);
                    // Belt + tactical chestplate + ammo backpack
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.30, 0.68, -0.20], [0.30, 0.82, 0.20], trim, metal, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.34, 0.82, -0.24], [0.34, 1.36, 0.22], armor, trim, armor);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.22, 0.86, 0.20], [0.22, 1.30, 0.34], steel, trim, metal);
                    // Pauldrons + arms + forearm cuffs
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.46, 1.16, -0.20], [-0.30, 1.38, 0.20], steel, trim, armor);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.30, 1.16, -0.20], [0.46, 1.38, 0.20], steel, trim, armor);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.42, 0.84, -0.22 - arm_swing], [-0.30, 1.18, 0.12 - arm_swing], armor, armor, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.30, 0.88, -0.36], [0.42, 1.18, 0.08], armor, armor, metal);
                    // Helmet + angled crest + glowing visor strip
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.21, 1.36, -0.21], [0.21, 1.75, 0.21], grate, steel, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.07, 1.72, -0.18], [0.07, 1.82, 0.18], trim, trim, trim);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.16, 1.48, -0.24], [0.16, 1.60, -0.19], visor, visor, visor);
                    // Rifle (wooden stock + steel receiver + muzzle barrel)
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.18, 0.94, -0.15], [0.30, 1.08, 0.14], wood, wood, wood);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.17, 0.96, -0.46], [0.31, 1.12, -0.12], steel, trim, metal);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.21, 1.01, -0.82], [0.27, 1.09, -0.43], grate, grate, grate);
                }
                EnemyKind::Fiend => {
                    let hide = if flash { TextureKind::Lava as u32 } else { TextureKind::FiendHide as u32 };
                    let flesh = if flash { TextureKind::Lava as u32 } else { TextureKind::FleshWall as u32 };
                    let spike = if flash { TextureKind::Lava as u32 } else { TextureKind::BloodBrick as u32 };
                    let bone = if flash { TextureKind::Lava as u32 } else { TextureKind::BoneWall as u32 };

                    // Digitigrade beast legs + triple-clawed feet
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.38, 0.0, -0.26 + leg_swing], [-0.12, 0.16, 0.14 + leg_swing], bone, bone, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.12, 0.0, -0.26 - leg_swing], [0.38, 0.16, 0.14 - leg_swing], bone, bone, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.36, 0.16, -0.16 + leg_swing], [-0.12, 0.62, 0.20 + leg_swing], hide, hide, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.12, 0.16, -0.16 - leg_swing], [0.36, 0.62, 0.20 - leg_swing], hide, hide, hide);
                    // Hunched torso + rib/flesh belly + tail + dorsal spine spikes
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.44, 0.58, -0.32], [0.44, 1.24, 0.28], hide, spike, flesh);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.30, 0.66, -0.36], [0.30, 1.12, -0.28], flesh, flesh, flesh);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.10, 0.52, 0.26], [0.10, 0.72, 0.62], hide, spike, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.08, 1.22, -0.10], [0.08, 1.46, 0.18], spike, bone, spike);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.07, 1.00, 0.22], [0.07, 1.24, 0.42], spike, bone, spike);
                    // Horned skull + jaw fangs + glowing eyes
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.25, 1.14, -0.48], [0.25, 1.56, -0.02], hide, spike, flesh);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.18, 1.02, -0.52], [0.18, 1.14, -0.14], flesh, bone, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.29, 1.48, -0.28], [-0.16, 1.78, -0.14], bone, bone, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.16, 1.48, -0.28], [0.29, 1.78, -0.14], bone, bone, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.17, 1.32, -0.51], [-0.05, 1.42, -0.46], TextureKind::Lava as u32, TextureKind::Lava as u32, TextureKind::Lava as u32);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.05, 1.32, -0.51], [0.17, 1.42, -0.46], TextureKind::Lava as u32, TextureKind::Lava as u32, TextureKind::Lava as u32);
                    // Muscular arms + curved razor claws
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.60, 0.80, -0.45 + arm_swing], [-0.36, 1.18, 0.05 + arm_swing], hide, spike, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.36, 0.80, -0.45 - arm_swing], [0.60, 1.18, 0.05 - arm_swing], hide, spike, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.56, 0.78, -0.82 + arm_swing], [-0.41, 0.98, -0.44 + arm_swing], bone, bone, spike);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.41, 0.78, -0.82 - arm_swing], [0.56, 0.98, -0.44 - arm_swing], bone, bone, spike);
                }
                EnemyKind::Ogre => {
                    let hide = if flash { TextureKind::Lava as u32 } else { TextureKind::OgreHide as u32 };
                    let brass = if flash { TextureKind::Lava as u32 } else { TextureKind::BrassTrim as u32 };
                    let iron = if flash { TextureKind::Lava as u32 } else { TextureKind::RivetedIron as u32 };
                    let steel = if flash { TextureKind::Lava as u32 } else { TextureKind::SteelPlates as u32 };
                    let copper = if flash { TextureKind::Lava as u32 } else { TextureKind::CopperPipe as u32 };
                    let bone = if flash { TextureKind::Lava as u32 } else { TextureKind::BoneWall as u32 };

                    // Heavy armored greaves
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.42, 0.0, -0.24 + leg_swing], [-0.10, 0.28, 0.22 + leg_swing], iron, iron, iron);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.10, 0.0, -0.24 - leg_swing], [0.42, 0.28, 0.22 - leg_swing], iron, iron, iron);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.39, 0.28, -0.18 + leg_swing], [-0.11, 0.86, 0.19 + leg_swing], hide, brass, iron);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.11, 0.28, -0.18 - leg_swing], [0.39, 0.86, 0.19 - leg_swing], hide, brass, iron);
                    // Hulking brute torso + spiked leather/brass belt
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.48, 0.84, -0.30], [0.48, 1.04, 0.28], brass, iron, iron);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.52, 1.04, -0.34], [0.52, 1.78, 0.30], hide, iron, hide);
                    // Massive riveted pauldrons
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.70, 1.48, -0.28], [-0.46, 1.84, 0.26], iron, brass, iron);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.46, 1.48, -0.28], [0.70, 1.84, 0.26], iron, brass, iron);
                    // Brute head + iron helmet + tusks
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.26, 1.78, -0.26], [0.26, 2.22, 0.24], hide, steel, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.20, 1.94, -0.30], [-0.06, 2.04, -0.24], TextureKind::Lava as u32, TextureKind::Lava as u32, TextureKind::Lava as u32);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.06, 1.94, -0.30], [0.20, 2.04, -0.24], TextureKind::Lava as u32, TextureKind::Lava as u32, TextureKind::Lava as u32);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.18, 1.76, -0.34], [-0.12, 1.90, -0.25], bone, bone, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.12, 1.76, -0.34], [0.18, 1.90, -0.25], bone, bone, bone);
                    // Left arm + Chainsaw blade
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.66, 1.06, -0.28 - arm_swing], [-0.46, 1.50, 0.16 - arm_swing], hide, iron, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.64, 1.04, -0.92 - arm_swing], [-0.50, 1.24, -0.24 - arm_swing], steel, copper, brass);
                    // Right arm + Heavy Rocket/Grenade Cannon
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.46, 1.12, -0.36], [0.66, 1.52, 0.14], hide, iron, hide);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.36, 1.14, -0.96], [0.62, 1.40, -0.08], copper, brass, iron);
                }
                EnemyKind::Shambler => {
                    let fur = if flash { TextureKind::Lava as u32 } else { TextureKind::ShamblerFur as u32 };
                    let flesh = if flash { TextureKind::Lava as u32 } else { TextureKind::FleshWall as u32 };
                    let bone = if flash { TextureKind::Lava as u32 } else { TextureKind::BoneWall as u32 };
                    let core = if flash { TextureKind::Lava as u32 } else { TextureKind::PlasmaCore as u32 };
                    let rune = if flash { TextureKind::Lava as u32 } else { TextureKind::GoldRune as u32 };

                    // Pillar-like yeti/colossus legs
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.54, 0.0, -0.30 + leg_swing], [-0.16, 0.32, 0.28 + leg_swing], bone, flesh, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.16, 0.0, -0.30 - leg_swing], [0.54, 0.32, 0.28 - leg_swing], bone, flesh, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.50, 0.32, -0.24 + leg_swing], [-0.16, 1.02, 0.26 + leg_swing], fur, fur, flesh);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.16, 0.32, -0.24 - leg_swing], [0.50, 1.02, 0.26 - leg_swing], fur, fur, flesh);
                    // Towering scarred chest + glowing Gold Rune heart sigil + dorsal spines
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.66, 1.00, -0.40], [0.66, 2.16, 0.38], fur, flesh, fur);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.26, 1.38, -0.44], [0.26, 1.88, -0.36], rune, rune, rune);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.12, 1.66, 0.34], [0.12, 2.08, 0.56], bone, bone, flesh);
                    // Horned beast head + triple glowing plasma eyes + maw
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.36, 2.10, -0.42], [0.36, 2.66, 0.24], fur, flesh, fur);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.46, 2.48, -0.24], [-0.26, 2.94, -0.02], bone, bone, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.26, 2.48, -0.24], [0.46, 2.94, -0.02], bone, bone, bone);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.24, 2.34, -0.46], [-0.08, 2.48, -0.40], core, core, core);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.08, 2.34, -0.46], [0.24, 2.48, -0.40], core, core, core);
                    // Giant clawed arms + energy fists
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.90, 1.32, -0.44 + arm_swing], [-0.60, 2.08, 0.24 + arm_swing], fur, flesh, fur);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.60, 1.32, -0.44 - arm_swing], [0.90, 2.08, 0.24 - arm_swing], fur, flesh, fur);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.88, 1.18, -0.90 + arm_swing], [-0.62, 1.52, -0.40 + arm_swing], core, bone, flesh);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.62, 1.18, -0.90 - arm_swing], [0.88, 1.52, -0.40 - arm_swing], core, bone, flesh);
                }
                EnemyKind::Enforcer => {
                    let steel = if flash { TextureKind::Lava as u32 } else { TextureKind::GunmetalBrushed as u32 };
                    let ribs = if flash { TextureKind::Lava as u32 } else { TextureKind::TitaniumRibs as u32 };
                    let trim = if flash { TextureKind::Lava as u32 } else { TextureKind::HazardFloor as u32 };
                    let dark = if flash { TextureKind::Lava as u32 } else { TextureKind::Obsidian as u32 };
                    let heat = if flash { TextureKind::Lava as u32 } else { TextureKind::GunBarrelHeat as u32 };
                    let visor = if flash { TextureKind::Lava as u32 } else { TextureKind::ButtonPadGreen as u32 };
                    let core = if flash { TextureKind::Lava as u32 } else { TextureKind::PlasmaCore as u32 };

                    // Tactical shock-absorber boots & greaves
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.30, 0.0, -0.22 + leg_swing], [-0.07, 0.24, 0.18 + leg_swing], dark, steel, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.07, 0.0, -0.22 - leg_swing], [0.30, 0.24, 0.18 - leg_swing], dark, steel, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.28, 0.24, -0.17 + leg_swing], [-0.08, 0.78, 0.15 + leg_swing], ribs, steel, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.08, 0.24, -0.17 - leg_swing], [0.28, 0.78, 0.15 - leg_swing], ribs, steel, dark);
                    // Waist rig + heavy reinforced chestplate + rear power pack
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.32, 0.78, -0.22], [0.32, 0.92, 0.22], trim, dark, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.38, 0.92, -0.26], [0.38, 1.48, 0.24], steel, ribs, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.14, 1.08, -0.29], [0.14, 1.34, -0.24], core, core, core);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.26, 0.94, 0.22], [0.26, 1.48, 0.42], ribs, trim, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.10, 1.12, 0.40], [0.10, 1.36, 0.45], visor, visor, visor);
                    // Layered shoulder pauldrons & comm helmet + glowing visor + antenna
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.52, 1.24, -0.22], [-0.34, 1.52, 0.22], ribs, trim, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.34, 1.24, -0.22], [0.52, 1.52, 0.22], ribs, trim, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.22, 1.48, -0.22], [0.22, 1.88, 0.22], steel, ribs, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.19, 1.62, -0.25], [0.19, 1.75, -0.20], visor, visor, visor);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.25, 1.74, 0.08], [-0.21, 2.04, 0.12], trim, trim, trim);
                    // Arms bracing heavy hyper-blaster rifle
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.46, 0.96, -0.44 - arm_swing * 0.5], [-0.32, 1.26, 0.08], steel, steel, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.32, 0.98, -0.44], [0.46, 1.26, 0.12], steel, steel, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.12, 0.96, -0.48], [0.32, 1.18, 0.04], ribs, trim, dark);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.16, 1.01, -0.96], [0.28, 1.14, -0.46], heat, steel, heat);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.19, 1.04, -1.04], [0.25, 1.11, -0.94], core, core, core);
                }
                EnemyKind::Cyborg => {
                    let plating = if flash { TextureKind::Lava as u32 } else { TextureKind::CyborgPlating as u32 };
                    let pipe = if flash { TextureKind::Lava as u32 } else { TextureKind::PipeConduit as u32 };
                    let steel = if flash { TextureKind::Lava as u32 } else { TextureKind::RivetedIron as u32 };
                    let gun = if flash { TextureKind::Lava as u32 } else { TextureKind::GunBarrelHeat as u32 };
                    let visor = if flash { TextureKind::Lava as u32 } else { TextureKind::CrimsonPortal as u32 };
                    let violet = if flash { TextureKind::Lava as u32 } else { TextureKind::PlasmaViolet as u32 };

                    // Piston cyber-legs
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.42, 0.0, -0.26 + leg_swing], [-0.10, 0.28, 0.24 + leg_swing], steel, plating, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.10, 0.0, -0.26 - leg_swing], [0.42, 0.28, 0.24 - leg_swing], steel, plating, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.36, 0.28, -0.20 + leg_swing], [-0.12, 0.88, 0.20 + leg_swing], plating, steel, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.12, 0.28, -0.20 - leg_swing], [0.36, 0.88, 0.20 - leg_swing], plating, steel, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.30, 0.36, 0.16 + leg_swing], [-0.18, 0.82, 0.27 + leg_swing], pipe, pipe, pipe);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.18, 0.36, 0.16 - leg_swing], [0.30, 0.82, 0.27 - leg_swing], pipe, pipe, pipe);
                    // Hulking cybernetic torso + reactor core + dorsal exhaust conduits
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.48, 0.88, -0.32], [0.48, 1.66, 0.30], plating, steel, plating);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.18, 1.12, -0.36], [0.18, 1.46, -0.29], violet, violet, violet);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.30, 1.16, 0.28], [-0.12, 1.78, 0.44], pipe, steel, pipe);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.12, 1.16, 0.28], [0.30, 1.78, 0.44], pipe, steel, pipe);
                    // Skull-implant head + crimson optic scanner
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.26, 1.66, -0.26], [0.26, 2.14, 0.24], steel, plating, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.20, 1.84, -0.30], [0.20, 1.98, -0.24], visor, visor, visor);
                    // Left cyber-claw + Right twin-barrel rotary cannon arm
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.66, 1.06, -0.36 + arm_swing], [-0.44, 1.64, 0.22 + arm_swing], plating, steel, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.62, 0.92, -0.68 + arm_swing], [-0.48, 1.18, -0.32 + arm_swing], violet, steel, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.44, 1.24, -0.32], [0.72, 1.68, 0.26], plating, steel, steel);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.42, 1.12, -0.96], [0.68, 1.44, -0.24], gun, pipe, gun);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.48, 1.20, -1.16], [0.62, 1.36, -0.92], visor, steel, steel);
                }
                EnemyKind::Titan => {
                    let chitin = if flash { TextureKind::Lava as u32 } else { TextureKind::DemonChitin as u32 };
                    let obsidian = if flash { TextureKind::Lava as u32 } else { TextureKind::RunedObsidian as u32 };
                    let brass = if flash { TextureKind::Lava as u32 } else { TextureKind::BrassTrim as u32 };
                    let steel = if flash { TextureKind::Lava as u32 } else { TextureKind::DiamondPlate as u32 };
                    let lava = TextureKind::Lava as u32;
                    let violet = if flash { TextureKind::Lava as u32 } else { TextureKind::PlasmaViolet as u32 };
                    let gold = if flash { TextureKind::Lava as u32 } else { TextureKind::GoldRune as u32 };

                    // Massive siege legs & spiked knee plates
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.64, 0.0, -0.36 + leg_swing], [-0.18, 0.36, 0.34 + leg_swing], obsidian, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.18, 0.0, -0.36 - leg_swing], [0.64, 0.36, 0.34 - leg_swing], obsidian, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.58, 0.36, -0.30 + leg_swing], [-0.20, 1.12, 0.28 + leg_swing], chitin, obsidian, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.20, 0.36, -0.30 - leg_swing], [0.58, 1.12, 0.28 - leg_swing], chitin, obsidian, obsidian);
                    // Dreadnought armored torso + furnace core + brass rib plating
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.74, 1.10, -0.44], [0.74, 2.26, 0.42], obsidian, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.62, 1.32, -0.49], [0.62, 2.08, -0.40], chitin, brass, chitin);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.24, 1.48, -0.54], [0.24, 1.94, -0.46], violet, gold, violet);
                    // Dual shoulder siege missile/plasma pods
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.94, 2.00, -0.32], [-0.52, 2.52, 0.26], steel, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.52, 2.00, -0.32], [0.94, 2.52, 0.26], steel, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.84, 2.12, -0.38], [-0.62, 2.38, -0.28], lava, lava, lava);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.62, 2.12, -0.38], [0.84, 2.38, -0.28], lava, lava, lava);
                    // Crowned horned dreadnought helm
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.36, 2.24, -0.36], [0.36, 2.78, 0.30], obsidian, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.50, 2.58, -0.18], [-0.32, 3.06, 0.04], gold, gold, gold);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.32, 2.58, -0.18], [0.50, 3.06, 0.04], gold, gold, gold);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.26, 2.44, -0.40], [0.26, 2.58, -0.33], lava, lava, lava);
                    // Left crushing gauntlet + Right siege plasma cannon
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-1.02, 1.24, -0.48 + arm_swing], [-0.70, 2.04, 0.22 + arm_swing], chitin, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.98, 1.08, -0.82 + arm_swing], [-0.72, 1.46, -0.42 + arm_swing], brass, gold, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.70, 1.38, -0.42], [1.02, 2.04, 0.24], chitin, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.68, 1.28, -1.24], [0.98, 1.66, -0.34], steel, brass, obsidian);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.74, 1.36, -1.36], [0.92, 1.58, -1.20], violet, violet, violet);
                }
                EnemyKind::Fish => {
                    let skin = if flash { TextureKind::Lava as u32 } else { TextureKind::SwampMurk as u32 };
                    let fin = if flash { TextureKind::Lava as u32 } else { TextureKind::FleshWall as u32 };
                    let eye = TextureKind::GoldRune as u32;
                    let wag = e.walk_phase.sin() * 0.10;
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.18, 0.14, -0.46], [0.18, 0.56, 0.14], skin, fin, skin);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.06 + wag, 0.18, 0.14], [0.06 + wag, 0.52, 0.44], fin, fin, skin);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.04, 0.54, -0.18], [0.04, 0.72, 0.18], fin, fin, fin);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [-0.20, 0.36, -0.44], [-0.12, 0.46, -0.34], eye, eye, eye);
                    push_rotated_box(&mut verts, &mut idx, p, e.yaw, [0.12, 0.36, -0.44], [0.20, 0.46, -0.34], eye, eye, eye);
                }
            }
        }

        // Custom rotating 3D models for Pickups (OBJ item boxes, weapons, armor, keys) + subtle glow aura
        for (pick_idx, pick) in self.pickups.iter().enumerate() {
            let _ = pick_idx;
            if !pick.active {
                continue;
            }
            let bob = (self.elapsed * 3.0 + pick.position.x + pick.position.z).sin() * 0.1;
            let p = pick.position + Vec3::new(0.0, bob - 0.18, 0.0);
            let spin = self.elapsed * 2.1 + pick.position.x * 0.5;
            let pulse = 0.88 + 0.12 * (self.elapsed * 4.2 + pick.position.z).sin();
            let eff_kind = pick.kind.resolved_ammo_kind(pick_idx).unwrap_or(pick.kind);
            let aura_tex = match eff_kind {
                PickupKind::Health | PickupKind::HealthSmall => TextureKind::CrimsonPortal as u32,
                PickupKind::MegaHealth => TextureKind::GoldRune as u32,
                PickupKind::Armor => TextureKind::PlasmaCore as u32,
                PickupKind::Ammo
                | PickupKind::AmmoShells
                | PickupKind::AmmoShellsSmall
                | PickupKind::AmmoNails
                | PickupKind::AmmoNailsSmall => TextureKind::ButtonPadAmber as u32,
                PickupKind::AmmoRockets | PickupKind::AmmoRocketsSmall => TextureKind::Lava as u32,
                PickupKind::AmmoCells | PickupKind::AmmoCellsSmall => TextureKind::PlasmaCore as u32,
                PickupKind::Backpack => TextureKind::GoldRune as u32,
                PickupKind::WeaponShotgun => TextureKind::BrassTrim as u32,
                PickupKind::WeaponNailgun => TextureKind::ButtonPadAmber as u32,
                PickupKind::WeaponRocketLauncher => TextureKind::Lava as u32,
                PickupKind::WeaponRailgun => TextureKind::PlasmaCore as u32,
                PickupKind::KeyRed => TextureKind::CrimsonPortal as u32,
                PickupKind::KeyBlue => TextureKind::PlasmaCore as u32,
                PickupKind::KeyGold => TextureKind::GoldRune as u32,
                PickupKind::QuadDamage => TextureKind::PlasmaViolet as u32,
                PickupKind::Haste => TextureKind::ButtonPadGreen as u32,
            };
            // Subtle pulsing under-halo & two delicate orbiting motes (keeps visibility crisp without glare)
            let halo_base = Vec3::new(pick.position.x, pick.position.y - 0.24, pick.position.z);
            let hr = 0.36 * pulse;
            push_rotated_box(
                &mut verts,
                &mut idx,
                halo_base,
                -spin * 0.45,
                [-hr, -0.015, -0.055],
                [hr, 0.015, 0.055],
                aura_tex,
                aura_tex,
                aura_tex,
            );
            push_rotated_box(
                &mut verts,
                &mut idx,
                halo_base,
                -spin * 0.45 + std::f32::consts::FRAC_PI_2,
                [-hr, -0.015, -0.055],
                [hr, 0.015, 0.055],
                aura_tex,
                aura_tex,
                aura_tex,
            );
            for mote_idx in 0..2 {
                let ang = self.elapsed * 2.6 + (mote_idx as f32) * std::f32::consts::PI + pick.position.x;
                let mote_pos = Vec3::new(
                    p.x + ang.cos() * 0.40,
                    p.y + 0.18 + (ang * 1.5).sin() * 0.09,
                    p.z + ang.sin() * 0.40,
                );
                push_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    [mote_pos.x - 0.026, mote_pos.y - 0.026, mote_pos.z - 0.026],
                    [mote_pos.x + 0.026, mote_pos.y + 0.026, mote_pos.z + 0.026],
                    aura_tex,
                    aura_tex,
                    aura_tex,
                );
            }
            match pick.kind {
                PickupKind::Health | PickupKind::HealthSmall | PickupKind::MegaHealth => {
                    #[cfg(feature = "client")]
                    let rendered = {
                        let im_kind = match pick.kind {
                            PickupKind::HealthSmall => crate::level::quake_assets::ItemModelKind::Health10,
                            PickupKind::MegaHealth => crate::level::quake_assets::ItemModelKind::Health100,
                            _ => crate::level::quake_assets::ItemModelKind::Health25,
                        };
                        crate::level::quake_assets::push_item_model_mesh(&mut verts, &mut idx, im_kind, p, spin)
                    };
                    #[cfg(not(feature = "client"))]
                    let rendered = false;
                    if !rendered {
                        let case_tex = TextureKind::MedkitCross as u32;
                        let red = TextureKind::CrimsonPortal as u32;
                        let trim = TextureKind::SteelPlates as u32;
                        push_rotated_box(&mut verts, &mut idx, p, spin, [-0.28, 0.0, -0.22], [0.28, 0.36, 0.22], case_tex, case_tex, trim);
                        push_rotated_box(&mut verts, &mut idx, p, spin, [-0.14, 0.36, -0.05], [0.14, 0.44, 0.05], trim, trim, trim);
                        push_rotated_box(&mut verts, &mut idx, p, spin, [-0.045, 0.35, -0.13], [0.045, 0.39, 0.13], red, red, red);
                        push_rotated_box(&mut verts, &mut idx, p, spin, [-0.13, 0.35, -0.045], [0.13, 0.39, 0.045], red, red, red);
                    }
                }
                PickupKind::Armor => {
                    let arm = TextureKind::ArmorShard as u32;
                    let steel = TextureKind::SteelPlates as u32;
                    let core = TextureKind::PlasmaCore as u32;
                    // Sculpted breastplate torso + waist guard
                    push_rotated_box(&mut verts, &mut idx, p, spin, [-0.24, 0.02, -0.14], [0.24, 0.46, 0.14], arm, steel, steel);
                    // Raised shoulder pauldrons
                    push_rotated_box(&mut verts, &mut idx, p, spin, [-0.36, 0.32, -0.15], [-0.20, 0.50, 0.15], steel, arm, steel);
                    push_rotated_box(&mut verts, &mut idx, p, spin, [0.20, 0.32, -0.15], [0.36, 0.50, 0.15], steel, arm, steel);
                    // Glowing core chest sigil
                    push_rotated_box(&mut verts, &mut idx, p, spin, [-0.09, 0.20, -0.18], [0.09, 0.36, -0.13], core, core, core);
                    push_rotated_box(&mut verts, &mut idx, p, spin, [-0.09, 0.20, 0.13], [0.09, 0.36, 0.18], core, core, core);
                }
                PickupKind::Backpack => {
                    #[cfg(feature = "client")]
                    let rendered = crate::level::quake_assets::push_item_model_mesh(
                        &mut verts,
                        &mut idx,
                        crate::level::quake_assets::ItemModelKind::Backpack,
                        p,
                        spin,
                    );
                    #[cfg(not(feature = "client"))]
                    let rendered = false;
                    if !rendered {
                        let leather = TextureKind::WoodPlanks as u32;
                        let strap = TextureKind::BrassTrim as u32;
                        push_rotated_box(&mut verts, &mut idx, p, spin, [-0.24, 0.0, -0.18], [0.24, 0.48, 0.18], leather, leather, strap);
                    }
                }
                PickupKind::Ammo
                | PickupKind::AmmoShellsSmall
                | PickupKind::AmmoShells
                | PickupKind::AmmoNailsSmall
                | PickupKind::AmmoNails
                | PickupKind::AmmoRocketsSmall
                | PickupKind::AmmoRockets
                | PickupKind::AmmoCellsSmall
                | PickupKind::AmmoCells => {
                    #[cfg(feature = "client")]
                    let rendered = {
                        use crate::level::quake_assets::ItemModelKind;
                        let eff_kind = pick.kind.resolved_ammo_kind(pick_idx).unwrap_or(PickupKind::AmmoShellsSmall);
                        let im_kind = match eff_kind {
                            PickupKind::AmmoShellsSmall => ItemModelKind::SmallShell,
                            PickupKind::AmmoShells => ItemModelKind::LargeShell,
                            PickupKind::AmmoNailsSmall => ItemModelKind::SmallNail,
                            PickupKind::AmmoNails => ItemModelKind::LargeNail,
                            PickupKind::AmmoRocketsSmall => ItemModelKind::SmallRocket,
                            PickupKind::AmmoRockets => ItemModelKind::LargeRocket,
                            PickupKind::AmmoCellsSmall => ItemModelKind::SmallCell,
                            PickupKind::AmmoCells => ItemModelKind::LargeCell,
                            _ => ItemModelKind::SmallShell,
                        };
                        crate::level::quake_assets::push_item_model_mesh(&mut verts, &mut idx, im_kind, p, spin)
                    };
                    #[cfg(not(feature = "client"))]
                    let rendered = false;
                    if !rendered {
                        let crate_tex = TextureKind::GruntArmor as u32;
                        let brass = TextureKind::BrassTrim as u32;
                        let tip = TextureKind::GoldRune as u32;
                        push_rotated_box(&mut verts, &mut idx, p, spin, [-0.28, 0.0, -0.20], [0.28, 0.30, 0.20], crate_tex, crate_tex, brass);
                        push_rotated_box(&mut verts, &mut idx, p, spin, [-0.22, -0.01, -0.22], [-0.14, 0.32, 0.22], brass, brass, brass);
                        push_rotated_box(&mut verts, &mut idx, p, spin, [0.14, -0.01, -0.22], [0.22, 0.32, 0.22], brass, brass, brass);
                        for sx in [-0.10_f32, 0.0, 0.10] {
                            push_rotated_box(&mut verts, &mut idx, p, spin, [sx - 0.035, 0.30, -0.06], [sx + 0.035, 0.44, 0.06], brass, tip, brass);
                        }
                    }
                }
                PickupKind::KeyRed | PickupKind::KeyBlue | PickupKind::KeyGold => {
                    let kcolor = match pick.kind {
                        PickupKind::KeyRed => KeyColor::Red,
                        PickupKind::KeyBlue => KeyColor::Blue,
                        _ => KeyColor::Gold,
                    };
                    let ktex = kcolor.tex_index();
                    let steel = TextureKind::GunmetalBrushed as u32;
                    let brass = TextureKind::BrassTrim as u32;
                    // Sleek angled floating keycard + glowing magnetic strip + chip
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin, [-0.26, 0.06, -0.04], [0.26, 0.38, 0.04], steel, steel, steel);
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin, [-0.24, 0.23, -0.055], [0.24, 0.33, 0.055], ktex, ktex, ktex);
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin, [-0.18, 0.10, -0.05], [-0.04, 0.20, 0.05], brass, brass, brass);
                }
                PickupKind::QuadDamage => {
                    let violet = TextureKind::PlasmaViolet as u32;
                    let core = TextureKind::PlasmaCore as u32;
                    let brass = TextureKind::BrassTrim as u32;
                    // Iconic winged Quake-style Quad crystal + floating orbit bars
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin, [-0.10, 0.04, -0.10], [0.10, 0.60, 0.10], violet, core, violet);
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin, [-0.30, 0.22, -0.06], [-0.10, 0.46, 0.06], core, violet, brass);
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin, [0.10, 0.22, -0.06], [0.30, 0.46, 0.06], core, violet, brass);
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin, [-0.22, 0.48, -0.05], [0.22, 0.56, 0.05], brass, core, brass);
                }
                PickupKind::WeaponShotgun
                | PickupKind::WeaponNailgun
                | PickupKind::WeaponRocketLauncher
                | PickupKind::WeaponRailgun => {
                    let wkind = match pick.kind {
                        PickupKind::WeaponShotgun => WeaponKind::Shotgun,
                        PickupKind::WeaponNailgun => WeaponKind::Nailgun,
                        PickupKind::WeaponRocketLauncher => WeaponKind::RocketLauncher,
                        _ => WeaponKind::Railgun,
                    };
                    let trim = TextureKind::SteelPlates as u32;
                    push_rotated_box(
                        &mut verts,
                        &mut idx,
                        halo_base,
                        spin * 0.5,
                        [-0.36, -0.02, -0.36],
                        [0.36, 0.03, 0.36],
                        trim,
                        aura_tex,
                        trim,
                    );
                    push_weapon_model_parts(
                        &mut verts,
                        &mut idx,
                        wkind,
                        p + Vec3::Y * 0.30,
                        Quat::from_rotation_y(spin),
                        1.35,
                        0.0,
                        0.0,
                        false,
                    );
                }
                PickupKind::Haste => {
                    let gold = TextureKind::GoldRune as u32;
                    let green = TextureKind::ButtonPadGreen as u32;
                    let cyan = TextureKind::PlasmaCore as u32;
                    // High-energy dual coil haste core
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, spin * 1.4, [-0.14, 0.06, -0.14], [0.14, 0.54, 0.14], cyan, gold, cyan);
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, -spin * 1.8, [-0.28, 0.18, -0.07], [0.28, 0.36, 0.07], green, gold, green);
                    push_rotated_unit_uv_box(&mut verts, &mut idx, p, -spin * 1.8, [-0.07, 0.18, -0.28], [0.07, 0.36, 0.28], green, gold, green);
                }
            }
        }

        // Projectiles
        for proj in &self.projectiles {
            let p = proj.position;
            let (r, tex) = match proj.kind {
                ProjectileKind::Nail => (0.07, TextureKind::HazardFloor as u32),
                ProjectileKind::Rocket => (0.14, TextureKind::Lava as u32),
                ProjectileKind::EnemyBolt => (0.12, TextureKind::Lava as u32),
            };
            push_textured_box(
                &mut verts,
                &mut idx,
                [p.x - r, p.y - r, p.z - r],
                [p.x + r, p.y + r, p.z + r],
                tex,
                tex,
                tex,
            );
        }

        // Particles (sparks, blood chunks, explosion embers)
        for pt in &self.particles {
            let p = pt.position;
            let r = pt.size;
            push_textured_box(
                &mut verts,
                &mut idx,
                [p.x - r, p.y - r, p.z - r],
                [p.x + r, p.y + r, p.z + r],
                pt.tex,
                pt.tex,
                pt.tex,
            );
        }

        // Minecraft-style popping lava fireballs (spinning magma outer shell + glowing core)
        for fb in &self.lava_fireballs {
            let p = fb.position;
            let r = fb.size;
            let c = r * 0.62;
            let lava_tex = TextureKind::Lava as u32;
            let core_tex = TextureKind::GoldRune as u32;
            push_rotated_unit_uv_box(
                &mut verts,
                &mut idx,
                p,
                fb.yaw,
                [-r, -r, -r],
                [r, r, r],
                lava_tex,
                lava_tex,
                lava_tex,
            );
            push_rotated_unit_uv_box(
                &mut verts,
                &mut idx,
                p + Vec3::Y * (r * 0.25),
                fb.yaw + 0.785,
                [-c, -c * 1.15, -c],
                [c, c * 1.15, c],
                core_tex,
                core_tex,
                core_tex,
            );
        }

        // Railgun laser beam trails
        for beam in &self.beams {
            let frac = (beam.ttl / beam.max_ttl.max(0.01)).clamp(0.0, 1.0);
            let beam_tex = if beam.quad {
                TextureKind::PlasmaViolet as u32
            } else {
                TextureKind::PlasmaCore as u32
            };
            let span = beam.end - beam.start;
            let len = span.length();
            if len < 0.05 {
                continue;
            }
            let step_len = 0.75_f32;
            let segs = ((len / step_len).ceil() as usize).clamp(2, 64);
            let r = (0.030 + 0.035 * frac) * if beam.quad { 1.35 } else { 1.0 };
            for si in 0..segs {
                let t = (si as f32 + 0.5) / segs as f32;
                let bp = beam.start + span * t;
                push_unit_uv_box(
                    &mut verts,
                    &mut idx,
                    [bp.x - r, bp.y - r, bp.z - r],
                    [bp.x + r, bp.y + r, bp.z + r],
                    beam_tex,
                    beam_tex,
                    beam_tex,
                );
            }
        }

        (verts, idx)
    }

    /// Builds a high-detail multi-part camera-space FPP viewmodel mesh with reload motion.
    pub fn build_weapon_viewmodel(&self, move_bob: f32) -> (Vec<Vertex>, Vec<u32>) {
        let mut verts = Vec::with_capacity(420);
        let mut idx = Vec::with_capacity(640);

        let reload_prog = if self.reload_timer > 0.0 && self.reload_total > 0.001 {
            1.0 - (self.reload_timer / self.reload_total).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let reload_arch = if self.reload_timer > 0.0 {
            (reload_prog * std::f32::consts::PI).sin()
        } else {
            0.0
        };
        let mag_drop = if self.reload_timer > 0.0 {
            reload_arch.powf(1.2)
        } else {
            0.0
        };

        let kick_z = self.weapon_recoil * 0.11 + reload_arch * 0.065;
        let kick_y = self.weapon_recoil * 0.035 - reload_arch * 0.135;
        let bob_x = (self.player.bob_phase * 0.5).cos() * 0.018 * move_bob + reload_arch * 0.055;
        let bob_y = (self.player.bob_phase).sin().abs() * -0.02 * move_bob;

        let pivot = Vec3::new(0.20 + bob_x, -0.20 + bob_y + kick_y, -0.45 + kick_z);
        let view_rot = Quat::from_rotation_x(self.weapon_recoil * 0.10 - reload_arch * 0.40)
            * Quat::from_rotation_z(reload_arch * 0.34);
        push_weapon_model_parts(
            &mut verts,
            &mut idx,
            self.weapon,
            pivot,
            view_rot,
            1.0,
            mag_drop,
            self.muzzle_flash,
            self.quad_timer > 0.0,
        );

        (verts, idx)
    }
}

/// Pushes a full multi-part 3D weapon model oriented around `pivot` by `rot` (shared by FPP viewmodel & 3rd-person gladiators).
#[allow(clippy::too_many_arguments)]
pub fn push_weapon_model_parts(
    verts: &mut Vec<Vertex>,
    idx: &mut Vec<u32>,
    weapon: WeaponKind,
    pivot: Vec3,
    rot: Quat,
    scale: f32,
    mag_drop: f32,
    muzzle_flash: f32,
    quad_active: bool,
) {
    let green = TextureKind::ButtonPadGreen as u32;
    let amber = TextureKind::ButtonPadAmber as u32;
    let plasma = TextureKind::PlasmaCore as u32;

    let push_box =
        |verts: &mut Vec<Vertex>, idx: &mut Vec<u32>, min: [f32; 3], max: [f32; 3], tex: u32| {
            push_quat_unit_uv_box(
                verts,
                idx,
                pivot,
                rot,
                [min[0] * scale, min[1] * scale, min[2] * scale],
                [max[0] * scale, max[1] * scale, max[2] * scale],
                tex,
                tex,
                tex,
            );
        };

    #[cfg(feature = "client")]
    let glb_muzzle =
        crate::level::glb::push_glb_weapon_mesh(verts, idx, weapon.index(), pivot, rot, scale);
    #[cfg(not(feature = "client"))]
    let glb_muzzle: Option<Vec3> = None;

    if let Some(muzzle) = glb_muzzle {
        if quad_active {
            let violet = TextureKind::PlasmaViolet as u32;
            let mz = muzzle.z;
            for dz in [0.16_f32, 0.34] {
                let z0 = mz + dz;
                push_box(
                    verts,
                    idx,
                    [-0.065, muzzle.y - 0.065, z0 - 0.015],
                    [0.065, muzzle.y + 0.065, z0 + 0.015],
                    violet,
                );
            }
        }
        if muzzle_flash > 0.05 {
            let s = 0.062 * muzzle_flash;
            let core_tex = if quad_active {
                TextureKind::PlasmaViolet as u32
            } else {
                TextureKind::Lava as u32
            };
            let flare_tex = if quad_active { plasma } else { amber };
            push_box(
                verts,
                idx,
                [muzzle.x - s, muzzle.y - s, muzzle.z - s],
                [muzzle.x + s, muzzle.y + s, muzzle.z + s],
                core_tex,
            );
            push_box(
                verts,
                idx,
                [muzzle.x - s * 1.55, muzzle.y - 0.010, muzzle.z - 0.010],
                [muzzle.x + s * 1.55, muzzle.y + 0.010, muzzle.z + 0.010],
                flare_tex,
            );
            push_box(
                verts,
                idx,
                [muzzle.x - 0.010, muzzle.y - s * 1.55, muzzle.z - 0.010],
                [muzzle.x + 0.010, muzzle.y + s * 1.55, muzzle.z + 0.010],
                flare_tex,
            );
        }
        return;
    }

    let gunmetal = TextureKind::GunmetalBrushed as u32;
    let barrel = TextureKind::GunBarrelHeat as u32;
    let ribs = TextureKind::TitaniumRibs as u32;
    let pipe = TextureKind::PipeConduit as u32;
    let wood = TextureKind::GunWoodGrip as u32;
    let brass = TextureKind::BrassTrim as u32;
    let dark = TextureKind::Obsidian as u32;
    let trim = TextureKind::TechTrim as u32;
    let hazard = TextureKind::HazardFloor as u32;

    let mut add = |min: [f32; 3], max: [f32; 3], ts: u32, tt: u32, tb: u32| {
        push_quat_unit_uv_box(
            verts,
            idx,
            pivot,
            rot,
            [min[0] * scale, min[1] * scale, min[2] * scale],
            [max[0] * scale, max[1] * scale, max[2] * scale],
            ts,
            tt,
            tb,
        );
    };

    match weapon {
        WeaponKind::Shotgun => {
            add([-0.042, -0.075, 0.05], [0.042, 0.018, 0.27], wood, wood, wood);
            add([-0.032, -0.115, 0.01], [0.032, -0.055, 0.09], wood, dark, dark);
            add([-0.054, -0.045, -0.19], [0.054, 0.038, 0.07], gunmetal, ribs, dark);
            add([-0.057, -0.008, -0.14], [-0.049, 0.028, -0.02], brass, brass, brass);
            add([-0.024, 0.036, -0.16], [0.024, 0.052, 0.04], trim, ribs, dark);
            add([-0.024, 0.050, 0.01], [-0.010, 0.068, 0.035], dark, brass, dark);
            add([0.010, 0.050, 0.01], [0.024, 0.068, 0.035], dark, brass, dark);
            add([-0.007, 0.052, -0.51], [0.007, 0.070, -0.48], green, green, dark);
            add([-0.038, 0.008, -0.53], [-0.005, 0.042, -0.16], barrel, gunmetal, dark);
            add([0.005, 0.008, -0.53], [0.038, 0.042, -0.16], barrel, gunmetal, dark);
            add([-0.042, 0.004, -0.45], [0.042, 0.047, -0.39], trim, ribs, dark);
            add([-0.044, -0.002, -0.54], [0.044, 0.047, -0.50], gunmetal, brass, dark);
            add([-0.020, -0.032, -0.47], [0.020, 0.002, -0.16], pipe, dark, dark);
            let pump_slide = mag_drop * 0.12;
            add([-0.046, -0.052, -0.40 + pump_slide], [0.046, -0.002, -0.22 + pump_slide], wood, dark, brass);
            for s_i in 0..4 {
                let sz = -0.15 + (s_i as f32) * 0.045;
                add([-0.062, -0.030, sz], [-0.053, 0.004, sz + 0.028], brass, amber, brass);
            }
        }
        WeaponKind::Nailgun => {
            add([-0.056, -0.058, -0.18], [0.056, 0.048, 0.22], gunmetal, ribs, dark);
            add([-0.038, -0.042, 0.20], [0.038, 0.028, 0.30], pipe, trim, dark);
            add([-0.046, 0.046, -0.32], [0.046, 0.066, 0.06], ribs, trim, dark);
            add([-0.022, 0.064, -0.05], [0.022, 0.095, 0.04], dark, brass, dark);
            add([-0.012, 0.072, -0.04], [0.012, 0.088, 0.03], plasma, plasma, plasma);
            add([-0.008, 0.052, -0.31], [0.008, 0.068, -0.12], plasma, plasma, plasma);
            let mag_y = -mag_drop * 0.19;
            add([-0.036, -0.155 + mag_y, -0.12], [0.036, -0.055 + mag_y, 0.01], brass, hazard, dark);
            add([-0.040, -0.162 + mag_y, -0.125], [0.040, -0.135 + mag_y, 0.015], gunmetal, dark, dark);
            for bx in [-0.038_f32, 0.038] {
                add([bx - 0.018, -0.014, -0.50], [bx + 0.018, 0.026, -0.16], barrel, gunmetal, barrel);
                add([bx - 0.022, -0.018, -0.52], [bx + 0.022, 0.030, -0.45], brass, brass, dark);
            }
            add([-0.068, -0.022, -0.28], [-0.052, 0.016, 0.02], pipe, pipe, dark);
            add([0.052, -0.022, -0.28], [0.068, 0.016, 0.02], pipe, pipe, dark);
            add([-0.056, -0.028, -0.42], [0.056, 0.034, -0.34], ribs, hazard, dark);
        }
        WeaponKind::RocketLauncher => {
            add([-0.072, -0.068, -0.34], [0.072, 0.068, 0.18], gunmetal, ribs, dark);
            add([-0.060, -0.055, 0.16], [0.060, 0.055, 0.30], ribs, dark, brass);
            add([-0.082, -0.044, -0.26], [-0.068, 0.044, 0.08], hazard, trim, dark);
            add([0.068, -0.044, -0.26], [0.082, 0.044, 0.08], pipe, barrel, dark);
            add([-0.088, -0.012, -0.04], [-0.074, 0.034, 0.04], dark, green, dark);
            add([-0.022, 0.068, -0.20], [0.022, 0.110, -0.14], ribs, trim, dark);
            add([-0.022, 0.068, 0.02], [0.022, 0.110, 0.08], ribs, trim, dark);
            add([-0.024, 0.095, -0.22], [0.024, 0.122, 0.09], gunmetal, brass, dark);
            add([-0.054, 0.042, -0.18], [-0.024, 0.088, -0.02], brass, amber, dark);
            add([-0.064, -0.058, -0.48], [0.064, 0.058, -0.32], barrel, ribs, dark);
            add([-0.086, -0.080, -0.56], [0.086, 0.080, -0.45], brass, hazard, brass);
            add([-0.042, -0.042, -0.565], [0.042, 0.042, -0.49], dark, dark, dark);
            let drum_y = -mag_drop * 0.18;
            add([-0.052, -0.135 + drum_y, -0.28], [0.052, -0.062 + drum_y, -0.06], gunmetal, brass, dark);
            add([-0.026, -0.122 + drum_y, -0.30], [0.026, -0.075 + drum_y, -0.26], amber, amber, amber);
        }
        WeaponKind::Railgun => {
            let core_tex = if quad_active {
                TextureKind::PlasmaViolet as u32
            } else {
                plasma
            };
            add([-0.058, -0.055, -0.20], [0.058, 0.048, 0.26], gunmetal, ribs, dark);
            add([-0.040, -0.095, 0.06], [0.040, -0.045, 0.22], dark, ribs, dark);
            add([-0.048, -0.012, -0.62], [-0.014, 0.030, -0.16], ribs, barrel, dark);
            add([0.014, -0.012, -0.62], [0.048, 0.030, -0.16], ribs, barrel, dark);
            add([-0.012, -0.002, -0.59], [0.012, 0.022, -0.10], core_tex, core_tex, core_tex);
            for cz in [-0.52_f32, -0.38, -0.24] {
                add([-0.056, -0.022, cz], [0.056, 0.040, cz + 0.045], brass, trim, dark);
            }
            add([-0.022, 0.048, -0.10], [0.022, 0.088, 0.08], dark, brass, dark);
            add([-0.012, 0.056, -0.09], [0.012, 0.080, 0.07], core_tex, core_tex, core_tex);
            add([-0.072, -0.018, -0.22], [-0.054, 0.018, 0.08], pipe, pipe, dark);
            let cell_y = -mag_drop * 0.18;
            add([-0.036, -0.125 + cell_y, -0.12], [0.036, -0.052 + cell_y, 0.04], gunmetal, core_tex, dark);
            add([-0.022, -0.110 + cell_y, -0.13], [0.022, -0.065 + cell_y, 0.05], core_tex, core_tex, core_tex);
        }
    }

    if muzzle_flash > 0.05 {
        let s = 0.062 * muzzle_flash;
        let lava = TextureKind::Lava as u32;
        add([-s, 0.015 - s, -0.58 - s], [s, 0.015 + s, -0.58 + s], lava, lava, lava);
        add([-s * 1.55, 0.005, -0.59], [s * 1.55, 0.025, -0.57], amber, amber, amber);
        add([-0.010, 0.015 - s * 1.55, -0.59], [0.010, 0.015 + s * 1.55, -0.57], amber, amber, amber);
    }
}

/// Pushes an arbitrary 3D quaternion-oriented box with unit `0..1` UVs around `pivot`.
#[allow(clippy::too_many_arguments)]
pub fn push_quat_unit_uv_box(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    pivot: Vec3,
    rot: Quat,
    local_min: [f32; 3],
    local_max: [f32; 3],
    tex_sides: u32,
    tex_top: u32,
    tex_bottom: u32,
) {
    let xform = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
        (pivot + rot * Vec3::new(lx, ly, lz)).to_array()
    };
    let xform_n = |nx: f32, ny: f32, nz: f32| -> [f32; 3] {
        (rot * Vec3::new(nx, ny, nz)).to_array()
    };

    let [x0, y0, z0] = local_min;
    let [x1, y1, z1] = local_max;
    let u = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

    push_quad(
        vertices,
        indices,
        [xform(x0, y0, z1), xform(x1, y0, z1), xform(x1, y1, z1), xform(x0, y1, z1)],
        xform_n(0.0, 0.0, 1.0),
        u,
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [xform(x1, y0, z0), xform(x0, y0, z0), xform(x0, y1, z0), xform(x1, y1, z0)],
        xform_n(0.0, 0.0, -1.0),
        u,
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [xform(x1, y0, z1), xform(x1, y0, z0), xform(x1, y1, z0), xform(x1, y1, z1)],
        xform_n(1.0, 0.0, 0.0),
        u,
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [xform(x0, y0, z0), xform(x0, y0, z1), xform(x0, y1, z1), xform(x0, y1, z0)],
        xform_n(-1.0, 0.0, 0.0),
        u,
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [xform(x0, y1, z1), xform(x1, y1, z1), xform(x1, y1, z0), xform(x0, y1, z0)],
        xform_n(0.0, 1.0, 0.0),
        u,
        tex_top,
    );
    push_quad(
        vertices,
        indices,
        [xform(x0, y0, z0), xform(x1, y0, z0), xform(x1, y0, z1), xform(x0, y0, z1)],
        xform_n(0.0, -1.0, 0.0),
        u,
        tex_bottom,
    );
}

pub fn push_rotated_box(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    pivot: Vec3,
    yaw: f32,
    local_min: [f32; 3],
    local_max: [f32; 3],
    tex_sides: u32,
    tex_top: u32,
    tex_bottom: u32,
) {
    push_rotated_box_uv(
        vertices,
        indices,
        pivot,
        yaw,
        local_min,
        local_max,
        tex_sides,
        tex_top,
        tex_bottom,
        false,
    );
}

pub fn push_rotated_unit_uv_box(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    pivot: Vec3,
    yaw: f32,
    local_min: [f32; 3],
    local_max: [f32; 3],
    tex_sides: u32,
    tex_top: u32,
    tex_bottom: u32,
) {
    push_rotated_box_uv(
        vertices,
        indices,
        pivot,
        yaw,
        local_min,
        local_max,
        tex_sides,
        tex_top,
        tex_bottom,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_rotated_box_uv(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    pivot: Vec3,
    yaw: f32,
    local_min: [f32; 3],
    local_max: [f32; 3],
    tex_sides: u32,
    tex_top: u32,
    tex_bottom: u32,
    unit_uv: bool,
) {
    let c = yaw.cos();
    let s = yaw.sin();
    let rot = |lx: f32, ly: f32, lz: f32| -> [f32; 3] {
        [
            pivot.x + lx * c - lz * s,
            pivot.y + ly,
            pivot.z + lx * s + lz * c,
        ]
    };
    let rot_n = |nx: f32, ny: f32, nz: f32| -> [f32; 3] {
        [nx * c - nz * s, ny, nx * s + nz * c]
    };

    let [x0, y0, z0] = local_min;
    let [x1, y1, z1] = local_max;
    let uv = 1.0 / UV_TILE_SIZE;
    let unit = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

    push_quad(
        vertices,
        indices,
        [rot(x0, y0, z1), rot(x1, y0, z1), rot(x1, y1, z1), rot(x0, y1, z1)],
        rot_n(0.0, 0.0, 1.0),
        if unit_uv { unit } else { [[x0 * uv, -y0 * uv], [x1 * uv, -y0 * uv], [x1 * uv, -y1 * uv], [x0 * uv, -y1 * uv]] },
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [rot(x1, y0, z0), rot(x0, y0, z0), rot(x0, y1, z0), rot(x1, y1, z0)],
        rot_n(0.0, 0.0, -1.0),
        if unit_uv { unit } else { [[-x1 * uv, -y0 * uv], [-x0 * uv, -y0 * uv], [-x0 * uv, -y1 * uv], [-x1 * uv, -y1 * uv]] },
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [rot(x1, y0, z1), rot(x1, y0, z0), rot(x1, y1, z0), rot(x1, y1, z1)],
        rot_n(1.0, 0.0, 0.0),
        if unit_uv { unit } else { [[-z1 * uv, -y0 * uv], [-z0 * uv, -y0 * uv], [-z0 * uv, -y1 * uv], [-z1 * uv, -y1 * uv]] },
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [rot(x0, y0, z0), rot(x0, y0, z1), rot(x0, y1, z1), rot(x0, y1, z0)],
        rot_n(-1.0, 0.0, 0.0),
        if unit_uv { unit } else { [[z0 * uv, -y0 * uv], [z1 * uv, -y0 * uv], [z1 * uv, -y1 * uv], [z0 * uv, -y1 * uv]] },
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [rot(x0, y1, z1), rot(x1, y1, z1), rot(x1, y1, z0), rot(x0, y1, z0)],
        [0.0, 1.0, 0.0],
        if unit_uv { unit } else { [[x0 * uv, z1 * uv], [x1 * uv, z1 * uv], [x1 * uv, z0 * uv], [x0 * uv, z0 * uv]] },
        tex_top,
    );
    push_quad(
        vertices,
        indices,
        [rot(x0, y0, z0), rot(x1, y0, z0), rot(x1, y0, z1), rot(x0, y0, z1)],
        [0.0, -1.0, 0.0],
        if unit_uv { unit } else { [[x0 * uv, -z0 * uv], [x1 * uv, -z0 * uv], [x1 * uv, -z1 * uv], [x0 * uv, -z1 * uv]] },
        tex_bottom,
    );
}

pub fn push_textured_box(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    min: [f32; 3],
    max: [f32; 3],
    tex_sides: u32,
    tex_top: u32,
    tex_bottom: u32,
) {
    push_textured_box_anchored(
        vertices,
        indices,
        min,
        max,
        min,
        max,
        tex_sides,
        tex_top,
        tex_bottom,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn push_textured_box_anchored(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    min: [f32; 3],
    max: [f32; 3],
    uv_min: [f32; 3],
    uv_max: [f32; 3],
    tex_sides: u32,
    tex_top: u32,
    tex_bottom: u32,
) {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    let [ux0, uy0, uz0] = uv_min;
    let [ux1, uy1, uz1] = uv_max;
    let s = 1.0 / UV_TILE_SIZE;

    push_quad(
        vertices,
        indices,
        [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]],
        [0.0, 0.0, 1.0],
        [[ux0 * s, -uy0 * s], [ux1 * s, -uy0 * s], [ux1 * s, -uy1 * s], [ux0 * s, -uy1 * s]],
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]],
        [0.0, 0.0, -1.0],
        [[-ux1 * s, -uy0 * s], [-ux0 * s, -uy0 * s], [-ux0 * s, -uy1 * s], [-ux1 * s, -uy1 * s]],
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]],
        [1.0, 0.0, 0.0],
        [[-uz1 * s, -uy0 * s], [-uz0 * s, -uy0 * s], [-uz0 * s, -uy1 * s], [-uz1 * s, -uy1 * s]],
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]],
        [-1.0, 0.0, 0.0],
        [[uz0 * s, -uy0 * s], [uz1 * s, -uy0 * s], [uz1 * s, -uy1 * s], [uz0 * s, -uy1 * s]],
        tex_sides,
    );
    push_quad(
        vertices,
        indices,
        [[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]],
        [0.0, 1.0, 0.0],
        [[ux0 * s, uz1 * s], [ux1 * s, uz1 * s], [ux1 * s, uz0 * s], [ux0 * s, uz0 * s]],
        tex_top,
    );
    push_quad(
        vertices,
        indices,
        [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]],
        [0.0, -1.0, 0.0],
        [[ux0 * s, -uz0 * s], [ux1 * s, -uz0 * s], [ux1 * s, -uz1 * s], [ux0 * s, -uz1 * s]],
        tex_bottom,
    );
}

/// Pushes an axis-aligned box whose faces each map UVs `0.0..=1.0` centered across the face.
pub fn push_unit_uv_box(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    min: [f32; 3],
    max: [f32; 3],
    tex_sides: u32,
    tex_top: u32,
    tex_bottom: u32,
) {
    let [x0, y0, z0] = min;
    let [x1, y1, z1] = max;
    let u = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

    push_quad(vertices, indices, [[x0, y0, z1], [x1, y0, z1], [x1, y1, z1], [x0, y1, z1]], [0.0, 0.0, 1.0], u, tex_sides);
    push_quad(vertices, indices, [[x1, y0, z0], [x0, y0, z0], [x0, y1, z0], [x1, y1, z0]], [0.0, 0.0, -1.0], u, tex_sides);
    push_quad(vertices, indices, [[x1, y0, z1], [x1, y0, z0], [x1, y1, z0], [x1, y1, z1]], [1.0, 0.0, 0.0], u, tex_sides);
    push_quad(vertices, indices, [[x0, y0, z0], [x0, y0, z1], [x0, y1, z1], [x0, y1, z0]], [-1.0, 0.0, 0.0], u, tex_sides);
    push_quad(vertices, indices, [[x0, y1, z1], [x1, y1, z1], [x1, y1, z0], [x0, y1, z0]], [0.0, 1.0, 0.0], u, tex_top);
    push_quad(vertices, indices, [[x0, y0, z0], [x1, y0, z0], [x1, y0, z1], [x0, y0, z1]], [0.0, -1.0, 0.0], u, tex_bottom);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::level::{EnemySpawn, LevelExit, PickupSpawn};

    #[test]
    fn door_opens_when_triggered_and_closes() {
        let mut lvl = Level::empty("door_test");
        lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 0, 0, 0);
        let mid = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: mid,
            tag: "gate".to_string(),
            kind: MoverKind::Door,
            min: [-1.0, 0.0, -5.0],
            max: [1.0, 2.0, -4.5],
            open_offset: [0.0, 2.0, 0.0],
            speed: 4.0,
            wait_time: 0.2,
            auto_open: false,
            tex_sides: 0,
            tex_top: 0,
            tex_bottom: 0,
            required_key: None,
        });
        let tid = lvl.alloc_id();
        lvl.triggers.push(TriggerButton {
            id: tid,
            position: [0.0, 1.0, 1.0],
            target_tag: "gate".to_string(),
            kind: TriggerKind::UseButton,
            one_shot: false,
            yaw: 0.0,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        // Press E near button
        world.step(&lvl, PlayerInput::default(), 0.0, false, true, 0.05);
        assert_eq!(world.movers[0].phase, MoverPhase::Opening);

        // Advance until open (travel 2.0 at speed 4.0 = 0.5s = 10 steps)
        for _ in 0..10 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        }
        assert!(world.movers[0].progress > 0.99);

        // Wait until closed again
        for _ in 0..25 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        }
        assert_eq!(world.movers[0].phase, MoverPhase::Closed);
    }

    #[test]
    fn shotgun_hitscan_damages_and_kills_enemy() {
        let mut lvl = Level::empty("combat_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        let eid = lvl.alloc_id();
        lvl.enemies.push(EnemySpawn {
            id: eid,
            position: [0.0, 0.0, -4.0],
            yaw: 0.0,
            kind: EnemyKind::Grunt,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        let ev = world.step(&lvl, PlayerInput::default(), -0.1, true, false, 1.0 / 120.0);
        assert!(ev.fired_shotgun);
        assert!(ev.hit_enemy);
        assert!(!world.enemies[0].alive);
        assert_eq!(world.kills, 1);
    }

    #[test]
    fn pickup_restores_health_and_armor() {
        let mut lvl = Level::empty("pickup_test");
        lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 0, 0, 0);
        let pid = lvl.alloc_id();
        lvl.pickups.push(PickupSpawn {
            id: pid,
            position: [0.0, 0.5, 0.0],
            kind: PickupKind::Health,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        world.hp = 60;
        let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 120.0);
        assert!(ev.picked_up);
        assert_eq!(world.hp, 85);
        assert!(!world.pickups[0].active);
    }

    #[test]
    fn rocket_splash_and_rocket_jump() {
        let mut lvl = Level::empty("rocket_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        let eid = lvl.alloc_id();
        lvl.enemies.push(EnemySpawn {
            id: eid,
            position: [0.0, 0.0, -1.8],
            yaw: 0.0,
            kind: EnemyKind::Grunt,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        world.weapon = WeaponKind::RocketLauncher;

        // Shoot straight down at feet to rocket-jump and splash nearby enemy
        let ev = world.step(&lvl, PlayerInput::default(), -1.45, true, false, 1.0 / 120.0);
        assert!(ev.fired_rocket);

        for _ in 0..20 {
            world.step(&lvl, PlayerInput::default(), -1.45, false, false, 1.0 / 120.0);
        }

        assert!(
            world.player.velocity.y > 4.0 && !world.player.grounded,
            "Rocket jump should launch player upward, vy={}",
            world.player.velocity.y
        );
        assert_eq!(world.kills, 1, "Rocket splash should kill nearby Grunt");
    }

    #[test]
    fn lava_damages_player() {
        let mut lvl = Level::empty("lava_test");
        lvl.add_block(
            [-5.0, -1.0, -5.0],
            [5.0, 0.0, 5.0],
            0,
            TextureKind::Lava as u32,
            0,
        );
        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        // Settle to ground and trigger lava tick
        let mut hurt = false;
        for _ in 0..10 {
            let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
            if ev.player_hurt {
                hurt = true;
            }
        }
        assert!(hurt);
        assert!(world.hp < 100);
    }

    #[test]
    fn level_exit_triggers_map_transition() {
        let mut lvl = Level::empty("exit_test");
        lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 0, 0, 0);
        let xid = lvl.alloc_id();
        lvl.exits.push(LevelExit::simple(
            xid,
            [-1.0, 0.0, -1.0],
            [1.0, 2.5, 1.0],
            "citadel.json".to_string(),
        ));
        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert_eq!(ev.next_level_target.as_deref(), Some("citadel.json"));
    }

    #[test]
    fn enemies_respect_walls_and_climb_ramps() {
        let mut lvl = Level::empty("enemy_col_test");
        lvl.add_block([-15.0, -1.0, -15.0], [15.0, 0.0, 15.0], 0, 0, 0);
        // Solid wall between enemy (z = -6) and player (z = 2) at z = -2..-1
        lvl.add_block([-15.0, 0.0, -2.0], [15.0, 4.0, -1.0], 0, 0, 0);
        // Enemy Fiend placed right behind wall and already chasing after shot
        let eid = lvl.alloc_id();
        lvl.enemies.push(crate::level::EnemySpawn {
            id: eid,
            position: [0.0, 0.0, -3.2],
            yaw: 0.0,
            kind: EnemyKind::Fiend,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 2.0));
        world.enemies[0].ai_state = EnemyAiState::Chase;
        // Apply repeated knockback toward wall and simulate 120 frames of chasing
        for step_i in 0..120 {
            if step_i % 20 == 0 {
                world.enemies[0].knockback += Vec3::new(0.0, 0.0, 4.0);
            }
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        }
        assert!(
            world.enemies[0].position.z <= -2.0 - 0.45,
            "Enemy should never pass through wall, z={}",
            world.enemies[0].position.z
        );

        // Ramp climb check for enemy onto an upper platform
        let mut ramp_lvl = Level::empty("enemy_ramp");
        ramp_lvl.add_block([-10.0, -1.0, -15.0], [10.0, 0.0, 10.0], 0, 0, 0);
        ramp_lvl.add_shaped_block(
            [-3.0, 0.0, -4.0],
            [3.0, 2.0, 0.0],
            0,
            0,
            0,
            crate::level::BlockShape::RampNegZ,
        );
        ramp_lvl.add_block([-3.0, 0.0, -10.0], [3.0, 2.0, -4.0], 0, 0, 0);
        let eid2 = ramp_lvl.alloc_id();
        ramp_lvl.enemies.push(crate::level::EnemySpawn {
            id: eid2,
            position: [0.0, 0.0, 2.0],
            yaw: 0.0,
            kind: EnemyKind::Fiend,
        });
        let mut ramp_world = GameWorld::from_level(&ramp_lvl, Vec3::new(0.0, 2.0, -5.0));
        ramp_world.enemies[0].ai_state = EnemyAiState::Chase;
        for _ in 0..120 {
            ramp_world.step(&ramp_lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        }
        assert!(
            ramp_world.enemies[0].position.z < -0.5 && ramp_world.enemies[0].position.y > 0.35,
            "Enemy should climb onto ramp rather than clipping under it, pos={:?}",
            ramp_world.enemies[0].position
        );
    }

    #[test]
    fn jump_pad_teleporter_and_dynamic_lights_work() {
        let mut lvl = Level::empty("pad_tp_test");
        lvl.add_block([-15.0, -1.0, -15.0], [15.0, 0.0, 15.0], 0, 0, 0);
        let jpid = lvl.alloc_id();
        lvl.jump_pads.push(crate::level::JumpPad::simple(
            jpid,
            [0.0, 0.0, 0.0],
            [0.0, 14.0, -4.0],
            1.2,
        ));
        let tpid = lvl.alloc_id();
        lvl.teleporters.push(crate::level::Teleporter::simple(
            tpid,
            [6.0, 0.0, 6.0],
            [-8.0, 0.0, -8.0],
            1.5,
            1.1,
        ));

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        let ev_jp = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert!(ev_jp.jump_padded);
        assert!(!world.player.grounded);
        assert!(world.player.velocity.y > 12.0);

        // Move player over teleporter source
        world.player.center = Vec3::new(6.0, 0.92, 6.0);
        let ev_tp = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert_eq!(ev_tp.teleport_yaw, Some(1.5));
        assert!((world.player.center.x + 8.0).abs() < 0.3);
        assert!((world.player.center.z + 8.0).abs() < 0.3);

        // Rocket explosion creates dynamic flash light
        let mut ev_exp = GameTickEvents::default();
        world.explode_at(Vec3::new(0.0, 1.0, 0.0), 50.0, &mut ev_exp);
        let lights = world.collect_render_lights(&lvl.lights, 0.8);
        assert!(lights.len() >= 2, "Muzzle + explosion lights should be emitted");
    }

    #[test]
    fn heavy_enemies_and_pickup_models_build_cleanly() {
        let mut lvl = Level::empty("heavy_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        let oid = lvl.alloc_id();
        lvl.enemies.push(crate::level::EnemySpawn {
            id: oid,
            position: [0.0, 0.0, -4.0],
            yaw: 0.0,
            kind: EnemyKind::Ogre,
        });
        let sid = lvl.alloc_id();
        lvl.enemies.push(crate::level::EnemySpawn {
            id: sid,
            position: [4.0, 0.0, -4.0],
            yaw: 0.0,
            kind: EnemyKind::Shambler,
        });
        for (x, k) in [
            (-2.0_f32, PickupKind::Health),
            (0.0, PickupKind::Armor),
            (2.0, PickupKind::Ammo),
        ] {
            let pid = lvl.alloc_id();
            lvl.pickups.push(PickupSpawn {
                id: pid,
                position: [x, 0.5, -2.0],
                kind: k,
            });
        }

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 2.0));
        assert_eq!(world.enemies[0].hp, 220);
        assert_eq!(world.enemies[1].hp, 360);

        let _ = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);

        let (verts, idx) = world.build_dynamic_mesh(&lvl);
        assert!(verts.len() > 200 && idx.len() > 300);

        // Verify ranged Grunt predicts player strafe velocity (leading ahead in +X)
        let mut strafe_lvl = Level::empty("lead_test");
        strafe_lvl.add_block([-30.0, -1.0, -30.0], [30.0, 0.0, 30.0], 0, 0, 0);
        let gid = strafe_lvl.alloc_id();
        strafe_lvl.enemies.push(crate::level::EnemySpawn {
            id: gid,
            position: [0.0, 0.0, -10.0],
            yaw: 0.0,
            kind: EnemyKind::Grunt,
        });
        let mut sw = GameWorld::from_level(&strafe_lvl, Vec3::new(0.0, 0.0, 4.0));
        sw.player.velocity = Vec3::new(10.0, 0.0, 0.0);
        sw.enemies[0].ai_state = EnemyAiState::Chase;
        sw.enemies[0].attack_cooldown = 0.0;
        let _ = sw.step(
            &strafe_lvl,
            PlayerInput {
                right: 1.0,
                ..Default::default()
            },
            0.0,
            false,
            false,
            1.0 / 60.0,
        );
        assert!(!sw.projectiles.is_empty());
        assert!(
            sw.projectiles[0].velocity.x > 3.5,
            "Ranged enemy should lead moving player in +X, vel={:?}",
            sw.projectiles[0].velocity
        );

        // Verify portal Slipgate mesh has centered unit UVs [0.0..1.0]
        let mut plvl = Level::empty("portal_uv");
        let xid = plvl.alloc_id();
        plvl.exits.push(LevelExit::simple(
            xid,
            [-1.2, 2.5, -13.4],
            [1.2, 5.1, -12.7],
            "citadel.json".to_string(),
        ));
        let pworld = GameWorld::from_level(&plvl, Vec3::ZERO);
        let (pverts, _) = pworld.build_dynamic_mesh(&plvl);
        let slipgate_uvs: Vec<[f32; 2]> = pverts
            .iter()
            .filter(|v| v.tex_index == TextureKind::Slipgate as u32)
            .map(|v| v.uv)
            .collect();
        assert!(!slipgate_uvs.is_empty());
        assert!(slipgate_uvs.iter().all(|uv| uv[0] >= 0.0 && uv[0] <= 1.0 && uv[1] >= 0.0 && uv[1] <= 1.0));
    }

    #[test]
    fn tactical_dash_and_compound_wall_collision_work() {
        let mut lvl = Level::empty("dash_compound");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);

        // Merged L-shaped compound wall around [0..4, 0..3, 0..4]: open interior at (2.5, 2.5)
        let mut lwall = crate::level::Block::new(0, [0.0, 0.0, 0.0], [4.0, 3.0, 4.0], 1, 1, 1);
        lwall.parts = vec![
            crate::level::Block::new(0, [0.0, 0.0, 0.0], [4.0, 3.0, 1.0], 1, 1, 1),
            crate::level::Block::new(0, [0.0, 0.0, 1.0], [1.0, 3.0, 4.0], 1, 1, 1),
        ];
        lwall.recompute_bounds_from_parts();
        lvl.insert_block(lwall);

        let mut world = GameWorld::from_level(&lvl, Vec3::new(2.5, 0.0, 2.5));
        assert!(world.trigger_dash(1.0, 0.0, 0.0));
        assert!(world.player.velocity.z < -12.0, "Dash should propel forward along -Z");
        assert!(!world.trigger_dash(1.0, 0.0, 0.0), "Dash must respect cooldown");

        // Stepping inside the open pocket of the L-wall should NOT clip out
        let before = world.player.center;
        let _ = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert!(
            (world.player.center.x - before.x).abs() < 0.05,
            "Open pocket of compound L-wall should remain walkable"
        );
        // Ray straight through +X at y=1.5 into the open pocket misses; into Z arm hits
        let miss = raycast_solid_blocks(Vec3::new(2.5, 1.5, 2.5), Vec3::X, 10.0, &lvl.blocks);
        assert!(miss.is_none());
        let hit = raycast_solid_blocks(Vec3::new(2.5, 1.5, 2.5), Vec3::NEG_X, 10.0, &lvl.blocks);
        assert!(hit.is_some());

        // Flashlight [L] projects dynamic fill & beam lights + timer advances while alive
        world.flashlight_on = true;
        let t0 = world.elapsed_time();
        let _ = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert!(world.elapsed_time() > t0);
        let lights = world.collect_render_lights(&lvl.lights, 0.0);
        assert_eq!(lights.len(), 2, "Flashlight should emit fill + aim beam point lights");
    }

    #[test]
    fn weapon_reload_drains_clip_and_refills_from_reserve() {
        let mut lvl = Level::empty("reload_test");
        lvl.add_block([-15.0, -1.0, -15.0], [15.0, 0.0, 15.0], 0, 0, 0);
        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        assert_eq!(world.weapon_ammo_counts(WeaponKind::Shotgun), (6, 6, 30));

        // Fire all 6 shells in the magazine
        for _ in 0..6 {
            world.fire_cooldown = 0.0;
            let ev = world.step(&lvl, PlayerInput::default(), 0.0, true, false, 1.0 / 120.0);
            assert!(ev.fired_shotgun);
        }
        assert_eq!(world.weapon_ammo_counts(WeaponKind::Shotgun), (0, 6, 30));

        // Attempting to fire with an empty clip triggers automatic reload
        world.fire_cooldown = 0.0;
        let ev_empty = world.step(&lvl, PlayerInput::default(), 0.0, true, false, 1.0 / 120.0);
        assert!(!ev_empty.fired_shotgun);
        assert!(world.reload_timer > 0.0);

        // Advance until reload completes
        for _ in 0..40 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        }
        assert_eq!(world.reload_timer, 0.0);
        assert_eq!(world.weapon_ammo_counts(WeaponKind::Shotgun), (6, 6, 24));

        // Detailed FPP weapon viewmodels + reload animation build cleanly for all weapons
        for wk in [WeaponKind::Shotgun, WeaponKind::Nailgun, WeaponKind::RocketLauncher] {
            world.weapon = wk;
            world.reload_timer = 0.5;
            world.reload_total = 1.0;
            let (v, idx) = world.build_weapon_viewmodel(0.5);
            assert!(v.len() >= 180 && idx.len() >= 270);
        }
    }

    #[test]
    fn elite_enemies_custom_button_and_pickup_glow() {
        let mut lvl = Level::empty("elite_glow_test");
        lvl.add_block([-25.0, -1.0, -25.0], [25.0, 0.0, 25.0], 0, 0, 0);
        for (x, kind) in [
            (-4.0_f32, EnemyKind::Enforcer),
            (0.0, EnemyKind::Cyborg),
            (4.0, EnemyKind::Titan),
        ] {
            let eid = lvl.alloc_id();
            lvl.enemies.push(crate::level::EnemySpawn {
                id: eid,
                position: [x, 0.0, -10.0],
                yaw: 0.0,
                kind,
            });
        }
        let tid = lvl.alloc_id();
        lvl.triggers.push(crate::level::TriggerButton {
            id: tid,
            position: [0.0, 0.5, 2.0],
            target_tag: "door1".to_string(),
            kind: crate::level::TriggerKind::UseButton,
            one_shot: false,
            yaw: 0.0,
        });
        let pid = lvl.alloc_id();
        lvl.pickups.push(PickupSpawn {
            id: pid,
            position: [2.0, 0.5, 2.0],
            kind: PickupKind::Health,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 5.0));
        assert_eq!(world.enemies[0].hp, 520);
        assert_eq!(world.enemies[1].hp, 780);
        assert_eq!(world.enemies[2].hp, 1150);

        // Pickup emits subtle ambient light fill even with no level lights
        let glow_lights = world.collect_render_lights(&lvl.lights, 0.0);
        assert!(!glow_lights.is_empty(), "Active pickup should project subtle ambient glow");

        // Dynamic mesh includes elite enemy geometry + custom button console + pickup aura
        let (verts, idx) = world.build_dynamic_mesh(&lvl);
        assert!(verts.len() > 800 && idx.len() > 1200);
        assert!(
            verts.iter().any(|v| v.tex_index == TextureKind::ButtonConsole as u32),
            "Trigger button should use custom ButtonConsole texture"
        );
        #[cfg(feature = "client")]
        assert!(
            verts.len() > 1800 && idx.len() > 4000,
            "Elite GLB bosses (Enforcer/Cyborg/Chthon) should emit high-detail GLB geometry, got {} verts",
            verts.len()
        );
        #[cfg(not(feature = "client"))]
        assert!(
            verts.iter().any(|v| v.tex_index == TextureKind::DemonChitin as u32),
            "Titan boss should render with DemonChitin plating"
        );

        // Trigger pad cube sits on the front face (+Z at yaw=0) rather than on top
        assert!(
            verts.iter().any(|v| {
                v.tex_index == TextureKind::ButtonPadGreen as u32
                    && v.position[2] > 2.25
                    && v.position[1] < 0.70
            }),
            "UseButton pad should protrude from the front side of the console"
        );
        // Shooting an enemy activates the hitmarker feedback timer
        let _ev_shot = world.step(&lvl, PlayerInput::default(), 0.0, true, false, 1.0 / 60.0);
        world.fire_cooldown = 0.0;
        let ev_hit = world.step(&lvl, PlayerInput::default(), 0.0, true, false, 1.0 / 60.0);
        if ev_hit.hit_enemy {
            assert!(world.hit_marker_timer > 0.0);
        }
        // Elite enemies fire predictive bolts accurately toward strafing player
        for e in &mut world.enemies {
            e.ai_state = EnemyAiState::Chase;
            e.attack_cooldown = 0.0;
        }
        world.player.velocity = Vec3::new(8.0, 0.0, 0.0);
        let _ = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert!(
            world.projectiles.len() >= 3,
            "Enforcer/Cyborg/Titan should fire volleys"
        );
    }

    #[test]
    fn destructible_crate_and_chain_barrel_explosion() {
        let mut lvl = Level::empty("destr_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        let b1 = lvl.alloc_id();
        let b2 = lvl.alloc_id();
        let c1 = lvl.alloc_id();
        lvl.destructibles.push(DestructibleSpawn {
            id: b1,
            position: [0.0, 0.0, -5.0],
            kind: DestructibleKind::Barrel,
        });
        lvl.destructibles.push(DestructibleSpawn {
            id: b2,
            position: [2.2, 0.0, -5.0],
            kind: DestructibleKind::Barrel,
        });
        lvl.destructibles.push(DestructibleSpawn {
            id: c1,
            position: [-3.5, 0.0, -5.0],
            kind: DestructibleKind::Crate,
        });
        let eid = lvl.alloc_id();
        lvl.enemies.push(EnemySpawn {
            id: eid,
            position: [1.0, 0.0, -5.0],
            yaw: 0.0,
            kind: EnemyKind::Grunt,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        // Railgun destroys barrel #1, chain-detonating barrel #2 and killing nearby Grunt
        world.weapon = WeaponKind::Railgun;
        let ev = world.step(&lvl, PlayerInput::default(), -0.22, true, false, 1.0 / 60.0);
        assert!(ev.fired_railgun);
        assert!(ev.explosion);
        assert!(!world.destructibles[0].alive);
        assert!(!world.destructibles[1].alive);
        assert!(!world.enemies[0].alive);
        assert_eq!(world.crates_broken, 2);

        // Destroying crate drops a pickup and increments crates_broken
        let mut ev2 = GameTickEvents::default();
        let before_pickups = world.pickups.len();
        world.damage_destructible(2, 50, &mut ev2);
        assert!(!world.destructibles[2].alive);
        assert_eq!(world.crates_broken, 3);
        assert_eq!(world.pickups.len(), before_pickups + 1);
    }

    #[test]
    fn keycards_unlock_locked_doors_and_loop_trap_movers() {
        let mut lvl = Level::empty("key_loop_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        let door_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: door_id,
            tag: "vault".to_string(),
            kind: MoverKind::Door,
            min: [-1.0, 0.0, -2.0],
            max: [1.0, 2.5, -1.5],
            open_offset: [0.0, 2.5, 0.0],
            speed: 4.0,
            wait_time: 1.0,
            auto_open: true,
            tex_sides: 0,
            tex_top: 0,
            tex_bottom: 0,
            required_key: Some(KeyColor::Red),
        });
        let loop_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: loop_id,
            tag: "patrol".to_string(),
            kind: MoverKind::LoopPlatform,
            min: [5.0, 0.5, 0.0],
            max: [7.0, 1.0, 2.0],
            open_offset: [0.0, 0.0, -4.0],
            speed: 4.0,
            wait_time: 0.1,
            auto_open: false,
            tex_sides: 0,
            tex_top: 0,
            tex_bottom: 0,
            required_key: None,
        });
        let trap_id = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: trap_id,
            tag: "blades".to_string(),
            kind: MoverKind::SpinningTrap,
            min: [9.0, 0.2, -1.0],
            max: [11.0, 1.2, 1.0],
            open_offset: [0.0, 0.0, 0.0],
            speed: 3.0,
            wait_time: 0.0,
            auto_open: false,
            tex_sides: 0,
            tex_top: 0,
            tex_bottom: 0,
            required_key: None,
        });
        let kid = lvl.alloc_id();
        lvl.pickups.push(PickupSpawn {
            id: kid,
            position: [0.0, 0.5, 0.0],
            kind: PickupKind::KeyRed,
        });

        // Without key: door at z=-1.75 won't open when player approaches
        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        world.pickups[0].active = false;
        let _ = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        assert_eq!(world.movers[0].phase, MoverPhase::Closed);

        // Pick up Red keycard and approach door -> unlocks and opens
        world.pickups[0].active = true;
        let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        assert!(ev.picked_up && ev.picked_powerup);
        assert!(world.keys[KeyColor::Red.index()]);
        for _ in 0..10 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        }
        assert!(world.movers[0].progress > 0.1);
        // Looping platform moved continuously on its own
        assert!(world.movers[1].progress > 0.1);
        // Spinning trap rotated around Y
        assert!(world.movers[2].angle > 0.5);
    }

    #[test]
    fn railgun_piercing_and_quad_haste_powerups() {
        let mut lvl = Level::empty("rail_power_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        for z in [-5.0_f32, -8.0] {
            let eid = lvl.alloc_id();
            lvl.enemies.push(EnemySpawn {
                id: eid,
                position: [0.0, 0.0, z],
                yaw: 0.0,
                kind: EnemyKind::Ogre,
            });
        }
        let qid = lvl.alloc_id();
        lvl.pickups.push(PickupSpawn {
            id: qid,
            position: [0.0, 0.5, 0.0],
            kind: PickupKind::QuadDamage,
        });
        let hid = lvl.alloc_id();
        lvl.pickups.push(PickupSpawn {
            id: hid,
            position: [0.0, 0.5, 0.0],
            kind: PickupKind::Haste,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert!(ev.picked_powerup);
        assert!(world.quad_timer > 10.0);
        assert!(world.haste_timer > 10.0);
        assert!(world.player.config.max_speed > 11.0);

        // Single Quad Railgun shot pierces and obliterates BOTH 220 HP Ogres at once (440 dmg)!
        world.weapon = WeaponKind::Railgun;
        let ev_rail = world.step(&lvl, PlayerInput::default(), 0.0, true, false, 1.0 / 60.0);
        assert!(ev_rail.fired_railgun);
        assert!(ev_rail.hit_enemy);
        assert_eq!(world.kills, 2);
        assert_eq!(world.beams.len(), 1);
        let (verts, _) = world.build_dynamic_mesh(&lvl);
        assert!(verts.iter().any(|v| v.tex_index == TextureKind::PlasmaViolet as u32));
        let (wv, _) = world.build_weapon_viewmodel(0.0);
        assert!(wv.len() >= 150);
    }

    #[test]
    fn crate_top_has_no_zfighting_and_mover_uvs_stay_anchored() {
        let mut lvl = Level::empty("uv_zfight_test");
        let mid = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: mid,
            tag: "lift".to_string(),
            kind: MoverKind::LoopPlatform,
            min: [0.0, 1.0, 0.0],
            max: [2.0, 1.5, 2.0],
            open_offset: [6.0, 0.0, -6.0],
            speed: 2.0,
            wait_time: 0.5,
            auto_open: false,
            tex_sides: TextureKind::TechTrim as u32,
            tex_top: TextureKind::HazardFloor as u32,
            tex_bottom: TextureKind::DarkStone as u32,
            required_key: None,
        });
        let cid = lvl.alloc_id();
        lvl.destructibles.push(DestructibleSpawn {
            id: cid,
            position: [-5.0, 0.0, -5.0],
            kind: DestructibleKind::Crate,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::ZERO);
        let (v0, _) = world.build_dynamic_mesh(&lvl);
        // Crate top faces (normal +Y at y == 0.90) should only belong to WoodPlanks (no overlapping RivetedIron cap)
        let crate_top_faces: Vec<u32> = v0
            .iter()
            .filter(|v| {
                (v.position[0] + 5.0).abs() < 0.6
                    && (v.position[1] - 0.90).abs() < 0.005
                    && v.normal[1] > 0.9
            })
            .map(|v| v.tex_index)
            .collect();
        assert_eq!(crate_top_faces.len(), 4);
        assert!(crate_top_faces.iter().all(|&t| t == TextureKind::WoodPlanks as u32));

        // Moving platform UVs stay identical between progress=0.0 and progress=0.6
        let uvs_start: Vec<[f32; 2]> = v0
            .iter()
            .filter(|v| v.tex_index == TextureKind::HazardFloor as u32)
            .map(|v| v.uv)
            .collect();
        world.movers[0].progress = 0.6;
        let (v1, _) = world.build_dynamic_mesh(&lvl);
        let uvs_moved: Vec<[f32; 2]> = v1
            .iter()
            .filter(|v| v.tex_index == TextureKind::HazardFloor as u32)
            .map(|v| v.uv)
            .collect();
        assert_eq!(uvs_start, uvs_moved);
    }

    #[test]
    fn water_swimming_and_splash_physics() {
        let mut lvl = Level::empty("water_test");
        lvl.add_block([-10.0, -4.0, -10.0], [10.0, -3.0, 10.0], 0, 0, 0);
        let water_tex = TextureKind::WaterSurface as u32;
        lvl.add_block([-5.0, -3.0, -5.0], [5.0, 1.5, 5.0], water_tex, water_tex, water_tex);

        // Editor raycast hits water block, combat/solid raycast passes straight through
        assert!(crate::physics::raycast_blocks(
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::NEG_Y,
            10.0,
            &lvl.blocks,
        )
        .is_some());
        let solid_hit = crate::physics::raycast_solid_blocks(
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::NEG_Y,
            10.0,
            &lvl.blocks,
        )
        .expect("solid ray should pass through water and hit basin floor at y=-3");
        assert!((solid_hit.point.y + 3.0).abs() < 0.02);

        // Player drops into water volume -> splash event + submerged flag, not blocked at top y=1.5
        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 2.0, 0.0));
        let mut saw_splash = false;
        for _ in 0..35 {
            let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
            if ev.entered_water {
                saw_splash = true;
            }
        }
        assert!(saw_splash);
        assert!(world.player.in_water);
        assert!(world.player.center.y < 2.45);

        // Holding crouch dives below surface so eyes submerge
        let dive_input = PlayerInput {
            crouch_held: true,
            ..Default::default()
        };
        for _ in 0..45 {
            world.step(&lvl, dive_input, 0.0, false, false, 1.0 / 60.0);
        }
        assert!(world.player.submerged);
        let deep_y = world.player.center.y;
        // Holding jump swims upward
        let swim_up = PlayerInput {
            jump_held: true,
            ..Default::default()
        };
        for _ in 0..30 {
            world.step(&lvl, swim_up, 0.0, false, false, 1.0 / 60.0);
        }
        assert!(world.player.center.y > deep_y + 0.5);
    }

    #[test]
    fn wolf3d_secret_pushwall_opens_permanently_on_use() {
        let mut lvl = Level::empty("secret_wall_test");
        lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 0, 0, 0);
        let sid = lvl.alloc_id();
        lvl.movers.push(Mover {
            id: sid,
            tag: "secret_1".to_string(),
            kind: MoverKind::SecretWall,
            min: [-1.5, 0.0, -2.5],
            max: [1.5, 3.0, -1.5],
            open_offset: [0.0, 0.0, -3.5],
            speed: 4.5,
            wait_time: 1.0,
            auto_open: false,
            tex_sides: 0,
            tex_top: 0,
            tex_bottom: 0,
            required_key: None,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, -0.2));
        assert_eq!(world.total_secrets, 1);
        assert_eq!(world.secrets_found, 0);

        // Approaching without pressing E keeps secret wall sealed
        let ev_idle = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        assert!(!ev_idle.found_secret);
        assert_eq!(world.secrets_found, 0);
        assert_eq!(world.movers[0].phase, MoverPhase::Closed);

        // Pressing E activates Wolf3D pushwall and keeps it open permanently
        let ev_use = world.step(&lvl, PlayerInput::default(), 0.0, false, true, 0.05);
        assert!(ev_use.found_secret);
        assert_eq!(world.secrets_found, 1);
        assert_eq!(world.movers[0].phase, MoverPhase::Opening);

        for _ in 0..80 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        }
        assert_eq!(world.movers[0].phase, MoverPhase::OpenWait);
        assert!(world.movers[0].progress > 0.99);
    }

    #[test]
    fn difficulty_scales_enemy_hp_and_damage() {
        let mut lvl = Level::empty("difficulty_test");
        lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 0, 0, 0);
        let eid = lvl.alloc_id();
        lvl.enemies.push(EnemySpawn {
            id: eid,
            position: [0.0, 0.0, -6.0],
            yaw: 0.0,
            kind: EnemyKind::Ogre,
        });

        let mut easy = GameWorld::from_level_with_difficulty(&lvl, Vec3::ZERO, Difficulty::Easy);
        let mut norm = GameWorld::from_level_with_difficulty(&lvl, Vec3::ZERO, Difficulty::Normal);
        let mut hard =
            GameWorld::from_level_with_difficulty(&lvl, Vec3::ZERO, Difficulty::Nightmare);

        assert!(easy.enemies[0].hp < norm.enemies[0].hp);
        assert!(norm.enemies[0].hp < hard.enemies[0].hp);

        let mut ev = GameTickEvents::default();
        easy.apply_player_damage(40, &mut ev);
        norm.apply_player_damage(40, &mut ev);
        hard.apply_player_damage(40, &mut ev);
        assert!(easy.hp > norm.hp);
        assert!(norm.hp > hard.hp);
    }

    #[test]
    fn lava_spawns_and_animates_popping_fireballs() {
        let mut lvl = Level::empty("lava_fireballs_test");
        lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 0, 0, 0);
        let lava = TextureKind::Lava as u32;
        lvl.add_block([-3.0, 0.0, -6.0], [3.0, 0.4, -2.0], lava, lava, lava);

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 4.0));
        let mut saw_airborne_fireball = false;
        let mut max_height = 0.0_f32;
        for _ in 0..75 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
            for fb in &world.lava_fireballs {
                saw_airborne_fireball = true;
                max_height = max_height.max(fb.position.y);
            }
        }
        assert!(saw_airborne_fireball);
        assert!(max_height > 0.7);

        let (verts, _) = world.build_dynamic_mesh(&lvl);
        assert!(verts.iter().any(|v| v.tex_index == TextureKind::Lava as u32));
        assert!(verts.iter().any(|v| v.tex_index == TextureKind::GoldRune as u32));
    }

    #[test]
    fn weapon_spawners_unlock_respawn_and_toxic_slime_liquid() {
        let mut lvl = Level::empty("spawner_toxic_test");
        lvl.add_block([-10.0, -3.0, -10.0], [10.0, -2.0, 10.0], 0, 0, 0);
        let toxic = TextureKind::ToxicSlime as u32;
        lvl.add_block([-4.0, -2.0, -4.0], [4.0, 0.5, 4.0], toxic, toxic, toxic);
        let pid = lvl.alloc_id();
        lvl.pickups.push(PickupSpawn {
            id: pid,
            position: [0.0, 1.5, 0.0],
            kind: PickupKind::WeaponNailgun,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.5, 0.0));
        // Starts with Shotgun only
        assert_eq!(world.unlocked_weapons, [true, false, false, false]);
        assert_eq!(world.weapon, WeaponKind::Shotgun);

        // Step inside green toxic slime + touch Nailgun spawner
        let mut entered = false;
        let mut picked = false;
        for _ in 0..40 {
            let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 30.0);
            entered |= ev.entered_water;
            picked |= ev.picked_up;
        }
        assert!(entered);
        assert!(picked);
        assert!(world.player.in_water && world.player.in_toxic);
        assert!(world.hp < 100, "toxic slime should damage player");
        assert!(world.unlocked_weapons[1], "Nailgun should be unlocked");
        assert_eq!(world.weapon, WeaponKind::Nailgun);
        assert!(!world.pickups[0].active);

        // Step away out of toxic slime & pickup radius, then wait 14.5s for weapon spawner to respawn
        world.player.center = Vec3::new(8.0, -1.0, 8.0);
        for _ in 0..290 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
        }
        assert!(world.pickups[0].active);
    }

    #[test]
    fn chthon_submerges_in_water_and_toxins_then_emerges_with_splashes() {
        let mut lvl = Level::empty("chthon_water_test");
        lvl.add_block([-25.0, -1.0, -25.0], [25.0, 0.0, 25.0], 0, 0, 0);
        let water = TextureKind::WaterSurface as u32;
        let toxic = TextureKind::ToxicSlime as u32;
        lvl.add_block([-8.0, 0.0, -8.0], [-2.0, 1.35, -2.0], water, water, water);
        lvl.add_block([2.0, 0.0, -8.0], [8.0, 1.35, -2.0], toxic, toxic, toxic);

        let e_w = lvl.alloc_id();
        lvl.enemies.push(crate::level::EnemySpawn {
            id: e_w,
            position: [-5.0, 0.0, -5.0],
            yaw: 0.0,
            kind: EnemyKind::Titan,
        });
        let e_t = lvl.alloc_id();
        lvl.enemies.push(crate::level::EnemySpawn {
            id: e_t,
            position: [5.0, 0.0, -5.0],
            yaw: 0.0,
            kind: EnemyKind::Titan,
        });

        // Start far away so both Chthons lurk submerged beneath water/toxins
        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.5, 22.0));
        assert_eq!(world.enemies[0].emerge_progress, 0.0);
        assert_eq!(world.enemies[1].emerge_progress, 0.0);
        assert_eq!(world.enemies[0].in_liquid_tex, Some(water));
        assert_eq!(world.enemies[1].in_liquid_tex, Some(toxic));
        assert!(!world.enemies[0].is_targetable());
        assert!(world.enemies[0].render_pos().y < 0.0);

        // Approach near the pools to trigger aquatic/toxic emergence
        world.player.center = Vec3::new(0.0, 1.2, 6.0);
        let mut saw_water_splash = false;
        let mut saw_toxic_splash = false;
        for _ in 0..40 {
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
            saw_water_splash |= world.particles.iter().any(|p| p.tex == water);
            saw_toxic_splash |= world.particles.iter().any(|p| p.tex == toxic);
        }
        assert!(
            world.enemies[0].emerge_progress > 0.9 && world.enemies[1].emerge_progress > 0.9,
            "both Chthons should fully emerge (got {:.2}, {:.2})",
            world.enemies[0].emerge_progress,
            world.enemies[1].emerge_progress
        );
        assert!(saw_water_splash, "water Chthon should splash water particles on emergence");
        assert!(saw_toxic_splash, "toxic Chthon should splash toxic slime particles on emergence");
        assert!(world.enemies[0].is_targetable());
        // Legless waist remains seated cleanly inside liquid surface (1.35 - 0.22 = 1.13)
        assert!((world.enemies[0].render_pos().y - 1.13).abs() < 0.05);
    }

    #[test]
    fn rotfish_swims_bites_and_new_quake_pickups_work() {
        let mut lvl = Level::empty("fish_and_items_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        let water = TextureKind::WaterSurface as u32;
        lvl.add_block([-8.0, 0.0, -8.0], [8.0, 2.2, 8.0], water, water, water);

        let fid = lvl.alloc_id();
        lvl.enemies.push(crate::level::EnemySpawn {
            id: fid,
            position: [0.0, 0.8, -4.5],
            yaw: 0.0,
            kind: EnemyKind::Fish,
        });
        for (i, kind) in [
            PickupKind::HealthSmall,
            PickupKind::MegaHealth,
            PickupKind::AmmoShells,
            PickupKind::AmmoNails,
            PickupKind::AmmoRockets,
            PickupKind::AmmoCells,
        ]
        .into_iter()
        .enumerate()
        {
            let pid = lvl.alloc_id();
            lvl.pickups.push(crate::level::PickupSpawn {
                id: pid,
                position: [12.0 + i as f32 * 2.5, 0.5, 12.0],
                kind,
            });
        }

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 1.0, 0.0));
        assert_eq!(world.enemies[0].hp, 65);
        assert_eq!(world.enemies[0].in_liquid_tex, Some(water));
        assert!(world.enemies[0].is_targetable());

        // Step while player floats near water center -> Rotfish swims closer beneath surface & bites
        let mut took_bite = false;
        for _ in 0..45 {
            let ev = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 0.05);
            took_bite |= ev.player_hurt;
        }
        assert!(took_bite || world.hp < 100, "Rotfish should swim in water and bite nearby player");
        assert!(
            world.enemies[0].position.y <= 2.2,
            "Rotfish must stay submerged below water surface, got y={:.2}",
            world.enemies[0].position.y
        );

        let (v, i) = world.build_dynamic_mesh(&lvl);
        assert!(!v.is_empty() && !i.is_empty());

        // Verify new ammo and megahealth pickups grant only their weapon's ammo
        world.hp = 80;
        let shells0 = world.ammo_shells;
        let nails0 = world.ammo_nails;
        let rockets0 = world.ammo_rockets;
        let cells0 = world.ammo_cells;
        for k in 0..6 {
            world.player.center = Vec3::new(12.0 + k as f32 * 2.5, 0.9, 12.0);
            world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        }
        assert_eq!(world.hp, 190, "HealthSmall (+10) + MegaHealth (+100) from 80 -> 190");
        assert_eq!(world.ammo_shells, shells0 + 16);
        assert_eq!(world.ammo_nails, nails0 + 40);
        assert_eq!(world.ammo_rockets, rockets0 + 6);
        assert_eq!(world.ammo_cells, cells0 + 8);

        // Verify small per-weapon ammo crates and isolated single-weapon ammo grant
        let mut ammo_lvl = Level::empty("per_weapon_ammo");
        ammo_lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        for (i, k) in [
            PickupKind::AmmoShellsSmall,
            PickupKind::AmmoNailsSmall,
            PickupKind::AmmoRocketsSmall,
            PickupKind::AmmoCellsSmall,
        ]
        .into_iter()
        .enumerate()
        {
            let pid = ammo_lvl.alloc_id();
            ammo_lvl.pickups.push(PickupSpawn {
                id: pid,
                position: [i as f32 * 3.0, 0.5, 0.0],
                kind: k,
            });
        }
        let mut aw = GameWorld::from_level(&ammo_lvl, Vec3::new(-6.0, 0.5, 0.0));
        let (s0, n0, r0, c0) = (aw.ammo_shells, aw.ammo_nails, aw.ammo_rockets, aw.ammo_cells);
        aw.player.center = Vec3::new(0.0, 0.9, 0.0);
        aw.step(&ammo_lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert_eq!((aw.ammo_shells, aw.ammo_nails, aw.ammo_rockets, aw.ammo_cells), (s0 + 8, n0, r0, c0));
        aw.player.center = Vec3::new(3.0, 0.9, 0.0);
        aw.step(&ammo_lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert_eq!((aw.ammo_shells, aw.ammo_nails, aw.ammo_rockets, aw.ammo_cells), (s0 + 8, n0 + 20, r0, c0));
        aw.player.center = Vec3::new(6.0, 0.9, 0.0);
        aw.step(&ammo_lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert_eq!((aw.ammo_shells, aw.ammo_nails, aw.ammo_rockets, aw.ammo_cells), (s0 + 8, n0 + 20, r0 + 3, c0));
        aw.player.center = Vec3::new(9.0, 0.9, 0.0);
        aw.step(&ammo_lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert_eq!((aw.ammo_shells, aw.ammo_nails, aw.ammo_rockets, aw.ammo_cells), (s0 + 8, n0 + 20, r0 + 3, c0 + 4));
    }

    #[test]
    fn backpack_pickup_and_overkill_gibs_work() {
        let mut lvl = Level::empty("backpack_gibs_test");
        lvl.add_block([-20.0, -1.0, -20.0], [20.0, 0.0, 20.0], 0, 0, 0);
        let pid = lvl.alloc_id();
        lvl.pickups.push(PickupSpawn {
            id: pid,
            position: [0.0, 0.5, 0.0],
            kind: PickupKind::Backpack,
        });
        let eid = lvl.alloc_id();
        lvl.enemies.push(EnemySpawn {
            id: eid,
            position: [0.0, 0.0, -4.0],
            yaw: 0.0,
            kind: EnemyKind::Grunt,
        });

        let mut world = GameWorld::from_level(&lvl, Vec3::new(0.0, 0.0, 0.0));
        let (s0, n0, r0, c0) = (world.ammo_shells, world.ammo_nails, world.ammo_rockets, world.ammo_cells);
        let ev_bp = world.step(&lvl, PlayerInput::default(), 0.0, false, false, 1.0 / 60.0);
        assert!(ev_bp.picked_backpack);
        assert_eq!(world.ammo_shells, s0 + 8);
        assert_eq!(world.ammo_nails, n0 + 25);
        assert_eq!(world.ammo_rockets, r0 + 4);
        assert_eq!(world.ammo_cells, c0 + 4);

        // Switch to Railgun and overkill Grunt -> emits gibs
        world.weapon = WeaponKind::Railgun;
        let ev_kill = world.step(&lvl, PlayerInput::default(), -0.1, true, false, 1.0 / 60.0);
        assert!(ev_kill.enemy_killed);
        assert!(ev_kill.gib_burst);
        assert!(!world.enemies[0].alive);
    }
}
