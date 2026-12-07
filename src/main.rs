mod audio;
mod editor;
mod model_converter;
mod renderer;
mod updater;

use giertka::{game, level, net, physics};

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use glam::Vec3;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{DeviceEvent, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Window, WindowId};

use audio::AudioEngine;
use editor::{EditorCommand, EditorState, EditorTool, EditorViewMode};
use game::{Difficulty, GameWorld, WeaponKind};
use level::{build_level_mesh, Level, MoverKind};
use model_converter::{ConverterAction, ModelConverterState};
use physics::PlayerInput;
use renderer::{Camera, Renderer};

const FIXED_DT: f32 = 1.0 / 120.0;
const SETTINGS_PATH: &str = "assets/settings.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AppMode {
    MainMenu,
    Settings,
    Editor,
    ModelConverter,
    Play,
    Pause,
    LevelComplete,
    MultiplayerPlay,
    MultiplayerPause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MainMenuPage {
    Home,
    MapSelect,
    ServerBrowser,
    HostMatch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsReturn {
    MainMenu,
    Pause,
    MultiplayerPause,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct GameSettings {
    mouse_sensitivity: f32,
    fov_deg: f32,
    master_volume: f32,
    muted: bool,
    dither: bool,
    difficulty: Difficulty,
    player_name: String,
    player_color: u8,
    use_glb_model: bool,
    selected_player_model: String,
    saved_servers: Vec<String>,
}

impl Default for GameSettings {
    fn default() -> Self {
        Self {
            mouse_sensitivity: 0.0024,
            fov_deg: 82.0,
            master_volume: 1.0,
            muted: false,
            dither: true,
            difficulty: Difficulty::Normal,
            player_name: "Gladiator".to_string(),
            player_color: 1,
            use_glb_model: true,
            selected_player_model: "player.glb".to_string(),
            saved_servers: vec![format!("127.0.0.1:{}", net::DEFAULT_GAME_PORT)],
        }
    }
}

impl GameSettings {
    fn load() -> Self {
        let Ok(raw) = std::fs::read_to_string(SETTINGS_PATH) else {
            return Self::default();
        };
        serde_json::from_str::<Self>(&raw).unwrap_or_default()
    }

    fn save(&self) {
        if let Some(parent) = std::path::Path::new(SETTINGS_PATH).parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(SETTINGS_PATH, json);
        }
    }
}

#[derive(Debug, Clone)]
struct LevelSummary {
    level_name: String,
    next_map: String,
    elapsed: f32,
    kills: u32,
    total_enemies: u32,
    crates_broken: u32,
    total_crates: u32,
    secrets_found: u32,
    total_secrets: u32,
    grade: char,
}

enum MenuAction {
    None,
    OpenMapSelect,
    OpenServerBrowser,
    RefreshServers,
    AddServer(String),
    RemoveServer(usize),
    JoinServer(String),
    OpenHostMatch,
    StartHostedMatch,
    CopyHostAddress(String),
    DisconnectMultiplayer,
    BackToHome,
    OpenSettings,
    CloseSettings,
    PlaySelected,
    OpenEditor,
    OpenModelConverter,
    SelectPlayerModel(String),
    SelectMap(PathBuf),
    ToggleMute,
    CheckUpdates,
    DownloadUpdate(updater::ReleaseMeta),
    RelaunchUpdated(PathBuf),
    OpenGitHubReleases,
    Quit,
    Resume,
    RestartPlay,
    ProceedNextLevel,
    ReturnToEditor,
    ReturnToMenu,
}

struct EngineApp {
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    egui_ctx: egui::Context,
    egui_state: Option<egui_winit::State>,

    mode: AppMode,
    menu_page: MainMenuPage,
    settings_return: SettingsReturn,
    settings: GameSettings,
    level: Level,
    editor: EditorState,
    model_converter: ModelConverterState,
    editor_camera: Camera,
    game: GameWorld,
    play_yaw: f32,
    play_pitch: f32,

    server_browser: net::ServerBrowser,
    browser_entries: Vec<net::ServerBrowserEntry>,
    new_server_addr: String,
    mp_client: Option<net::MpClient>,
    hosted_server: Option<net::HostedServerHandle>,
    host_cfg: net::HostMatchConfig,
    host_port_text: String,
    updater: updater::AppUpdater,
    mp_error: Option<String>,
    mp_reload_queued: bool,
    mp_dash_queued: bool,
    mp_chat_open: bool,
    mp_chat_input: String,

    dither: bool,
    audio: AudioEngine,
    last_step_count: i32,
    transition_banner: Option<(String, f32)>,
    summary: Option<LevelSummary>,
    keys: HashSet<KeyCode>,
    left_mouse_held: bool,
    right_mouse_held: bool,
    use_queued: bool,
    cursor_pos: Option<PhysicalPosition<f64>>,

    start_time: Instant,
    last_frame: Instant,
    accumulator: f32,
    fps_smooth: f32,
}

impl EngineApp {
    fn new() -> Self {
        let settings = GameSettings::load();
        let _ = level::glb::set_active_player_model(&settings.selected_player_model);
        let default_path = std::path::Path::new("assets/levels/arena.json");
        let citadel_path = std::path::Path::new("assets/levels/citadel.json");
        if !citadel_path.exists() {
            let _ = Level::citadel_demo().save_to_file(citadel_path);
        } else if let Ok(c) = Level::load_from_file(citadel_path) {
            if c.exits.is_empty()
                || ((c.destructibles.is_empty()
                    || c.movers.iter().all(|m| m.kind != MoverKind::SecretWall)
                    || c.pickups
                        .iter()
                        .all(|p| !matches!(p.kind, level::PickupKind::WeaponNailgun))
                    || c.pickups
                        .iter()
                        .any(|p| p.kind == level::PickupKind::Ammo)
                    || c.player_spawns.is_empty()
                    || c.enemies.iter().all(|e| e.kind != level::EnemyKind::Titan))
                    && (c.name == "Crimson Citadel" || c.name == "Cytadela Rozpaczy"))
            {
                let _ = Level::citadel_demo().save_to_file(citadel_path);
            }
        }

        let level = if default_path.exists() {
            let loaded =
                Level::load_from_file(default_path).unwrap_or_else(|_| Level::default_arena());
            if loaded.exits.is_empty()
                || ((loaded.destructibles.is_empty()
                    || loaded.movers.iter().all(|m| m.kind != MoverKind::SecretWall)
                    || loaded
                        .pickups
                        .iter()
                        .all(|p| !matches!(p.kind, level::PickupKind::WeaponNailgun))
                    || loaded
                        .pickups
                        .iter()
                        .any(|p| p.kind == level::PickupKind::Ammo)
                    || loaded.player_spawns.is_empty()
                    || loaded
                        .enemies
                        .iter()
                        .all(|e| e.kind != level::EnemyKind::Titan))
                    && loaded.name == "Quake Test Arena")
            {
                let upgraded = Level::default_arena();
                let _ = upgraded.save_to_file(default_path);
                upgraded
            } else {
                loaded
            }
        } else {
            let lvl = Level::default_arena();
            let _ = lvl.save_to_file(default_path);
            lvl
        };

        let game = GameWorld::from_level_with_difficulty(
            &level,
            Vec3::from_array(level.player_spawn),
            settings.difficulty,
        );
        let editor_camera = Camera {
            position: Vec3::new(0.0, 6.5, 13.0),
            yaw: 0.0,
            pitch: -0.35,
            roll: 0.0,
            fov_y_deg: 75.0,
        };

        let mut audio = AudioEngine::new();
        audio.muted = settings.muted;
        audio.master_volume = settings.master_volume;

        let browser_entries = settings
            .saved_servers
            .iter()
            .map(net::ServerBrowserEntry::new)
            .collect();

        let updater = updater::AppUpdater::new();
        updater.check_for_updates(true);

        let now = Instant::now();
        Self {
            window: None,
            renderer: None,
            egui_ctx: egui::Context::default(),
            egui_state: None,
            mode: AppMode::MainMenu,
            menu_page: MainMenuPage::Home,
            settings_return: SettingsReturn::MainMenu,
            dither: settings.dither,
            settings,
            play_yaw: level.player_yaw,
            play_pitch: 0.0,
            server_browser: net::ServerBrowser::new(),
            browser_entries,
            new_server_addr: format!("127.0.0.1:{}", net::DEFAULT_GAME_PORT),
            mp_client: None,
            hosted_server: None,
            host_cfg: net::HostMatchConfig::default(),
            host_port_text: net::DEFAULT_GAME_PORT.to_string(),
            updater,
            mp_error: None,
            mp_reload_queued: false,
            mp_dash_queued: false,
            mp_chat_open: false,
            mp_chat_input: String::new(),
            level,
            editor: EditorState::default(),
            model_converter: ModelConverterState::default(),
            editor_camera,
            game,
            audio,
            last_step_count: 0,
            transition_banner: None,
            summary: None,
            keys: HashSet::new(),
            left_mouse_held: false,
            right_mouse_held: false,
            use_queued: false,
            cursor_pos: None,
            start_time: now,
            last_frame: now,
            accumulator: 0.0,
            fps_smooth: 60.0,
        }
    }

    fn set_cursor_captured(&self, captured: bool) {
        if let Some(window) = &self.window {
            if captured {
                let _ = window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| window.set_cursor_grab(CursorGrabMode::Confined));
                window.set_cursor_visible(false);
            } else {
                let _ = window.set_cursor_grab(CursorGrabMode::None);
                window.set_cursor_visible(true);
            }
        }
    }

    fn enter_play_mode(&mut self, from_camera: bool) {
        self.mode = AppMode::Play;
        self.keys.clear();
        self.left_mouse_held = false;
        self.right_mouse_held = false;
        self.use_queued = false;
        self.accumulator = 0.0;

        if from_camera {
            let spawn = self.editor_camera.position - Vec3::new(0.0, 1.6, 0.0);
            self.game = GameWorld::from_level_with_difficulty(
                &self.level,
                spawn,
                self.settings.difficulty,
            );
            self.play_yaw = self.editor_camera.yaw;
            self.play_pitch = self.editor_camera.pitch;
        } else {
            self.game = GameWorld::from_level_with_difficulty(
                &self.level,
                Vec3::from_array(self.level.player_spawn),
                self.settings.difficulty,
            );
            self.play_yaw = self.level.player_yaw;
            self.play_pitch = 0.0;
        }
        self.last_step_count = 0;
        self.set_cursor_captured(true);
    }

    fn resume_play_mode(&mut self) {
        self.mode = AppMode::Play;
        self.keys.clear();
        self.left_mouse_held = false;
        self.set_cursor_captured(true);
    }

    fn enter_editor_mode(&mut self) {
        self.mode = AppMode::Editor;
        self.keys.clear();
        self.left_mouse_held = false;
        self.right_mouse_held = false;
        self.editor.mesh_dirty = true;
        self.editor.refresh_map_list();
        self.set_cursor_captured(false);
    }

    fn enter_model_converter(&mut self) {
        self.mode = AppMode::ModelConverter;
        self.keys.clear();
        self.left_mouse_held = false;
        self.right_mouse_held = false;
        self.model_converter.open(&self.settings.selected_player_model);
        self.set_cursor_captured(false);
    }

    fn enter_pause_mode(&mut self) {
        self.mode = AppMode::Pause;
        self.keys.clear();
        self.left_mouse_held = false;
        self.set_cursor_captured(false);
    }

    fn enter_main_menu(&mut self) {
        self.mode = AppMode::MainMenu;
        self.menu_page = MainMenuPage::Home;
        self.keys.clear();
        self.left_mouse_held = false;
        self.right_mouse_held = false;
        self.editor.mesh_dirty = true;
        self.editor.refresh_map_list();
        self.set_cursor_captured(false);
    }

    fn enter_multiplayer_connect(&mut self, addr: &str) {
        let _ = level::glb::set_active_player_model(&self.settings.selected_player_model);
        match net::MpClient::connect(
            addr,
            self.settings.player_name.clone(),
            self.settings.player_color,
            self.settings.use_glb_model,
        ) {
            Ok(client) => {
                self.mp_client = Some(client);
                self.mp_error = None;
                self.mode = AppMode::MultiplayerPlay;
                self.keys.clear();
                self.left_mouse_held = false;
                self.right_mouse_held = false;
                self.use_queued = false;
                self.mp_reload_queued = false;
                self.mp_dash_queued = false;
                self.mp_chat_open = false;
                self.mp_chat_input.clear();
                self.accumulator = 0.0;
                self.last_step_count = 0;
                self.set_cursor_captured(true);
            }
            Err(err) => {
                self.mp_error = Some(err);
            }
        }
    }

    fn enter_mp_pause_mode(&mut self) {
        self.mode = AppMode::MultiplayerPause;
        self.mp_chat_open = false;
        self.mp_chat_input.clear();
        self.keys.clear();
        self.left_mouse_held = false;
        self.set_cursor_captured(false);
    }

    fn resume_mp_play_mode(&mut self) {
        self.mode = AppMode::MultiplayerPlay;
        self.mp_chat_open = false;
        self.mp_chat_input.clear();
        self.keys.clear();
        self.left_mouse_held = false;
        self.set_cursor_captured(true);
    }

    fn disconnect_multiplayer(&mut self) {
        if let Some(c) = self.mp_client.take() {
            c.disconnect();
        }
        if let Some(mut host) = self.hosted_server.take() {
            host.stop_now();
        }
        self.mode = AppMode::MainMenu;
        self.menu_page = MainMenuPage::ServerBrowser;
        self.mp_chat_open = false;
        self.mp_chat_input.clear();
        self.keys.clear();
        self.left_mouse_held = false;
        self.right_mouse_held = false;
        self.editor.mesh_dirty = true;
        self.server_browser.ping_all(&mut self.browser_entries);
        self.set_cursor_captured(false);
    }

    fn build_play_input(&self) -> PlayerInput {
        let mut forward = 0.0_f32;
        let mut right = 0.0_f32;
        if self.keys.contains(&KeyCode::KeyW) {
            forward += 1.0;
        }
        if self.keys.contains(&KeyCode::KeyS) {
            forward -= 1.0;
        }
        if self.keys.contains(&KeyCode::KeyD) {
            right += 1.0;
        }
        if self.keys.contains(&KeyCode::KeyA) {
            right -= 1.0;
        }
        let crouch_held = self.keys.contains(&KeyCode::ControlLeft)
            || self.keys.contains(&KeyCode::ControlRight)
            || self.keys.contains(&KeyCode::KeyC);
        PlayerInput {
            forward,
            right,
            jump_held: self.keys.contains(&KeyCode::Space),
            crouch_held,
            yaw: self.play_yaw,
        }
    }

    fn step_mp_physics(&mut self, frame_dt: f32, accept_input: bool) {
        self.accumulator = (self.accumulator + frame_dt).min(0.1);
        let input = if accept_input {
            self.build_play_input()
        } else {
            PlayerInput {
                yaw: self.play_yaw,
                ..Default::default()
            }
        };
        let mut disconnected_msg: Option<String> = None;
        let mut map_mesh_to_upload: Option<(Vec<level::Vertex>, Vec<u32>)> = None;

        while self.accumulator >= FIXED_DT {
            let reload = accept_input && self.mp_reload_queued;
            let dash = accept_input && self.mp_dash_queued;
            let use_p = accept_input && self.use_queued;
            let firing = accept_input && self.left_mouse_held;
            self.mp_reload_queued = false;
            self.mp_dash_queued = false;
            self.use_queued = false;

            if let Some(mp) = &mut self.mp_client {
                let ev = mp.step(
                    input,
                    self.play_pitch,
                    firing,
                    reload,
                    dash,
                    use_p,
                    FIXED_DT,
                );
                if let Some(w) = ev.fired_weapon {
                    match w {
                        0 => self.audio.play_shotgun(),
                        1 => self.audio.play_nailgun(),
                        2 => self.audio.play_rocket(),
                        _ => self.audio.play_railgun(),
                    }
                }
                if ev.explosion {
                    self.audio.play_explosion();
                }
                if ev.jumped {
                    self.audio.play_jump();
                }
                if ev.landed {
                    self.audio.play_land(ev.impact_speed);
                }
                if ev.started_slide {
                    self.audio.play_slide();
                }
                if ev.entered_water {
                    self.audio.play_splash();
                }
                if ev.player_hurt {
                    self.audio.play_hurt();
                }
                if ev.picked_up {
                    self.audio.play_pickup();
                }
                if ev.picked_backpack {
                    self.audio.play_backpack();
                }
                if ev.hit_enemy || ev.kill_scored {
                    self.audio.play_hit();
                }
                if ev.frag_scored {
                    self.audio.play_frag();
                }
                if ev.gib_burst {
                    self.audio.play_gib();
                }
                if ev.fish_alerted {
                    self.audio.play_fish_alert();
                }
                if ev.fish_bit {
                    self.audio.play_fish_bite();
                }
                if ev.fish_killed {
                    self.audio.play_fish_death();
                }
                let step_count = (mp.world.player.bob_phase / std::f32::consts::PI).floor() as i32;
                if step_count < self.last_step_count {
                    self.last_step_count = step_count;
                } else if step_count > self.last_step_count {
                    self.last_step_count = step_count;
                    if mp.alive {
                        self.audio.play_step();
                    }
                }
                if mp.level_mesh_dirty {
                    mp.level_mesh_dirty = false;
                    map_mesh_to_upload = Some(build_level_mesh(&mp.level));
                    if self.play_yaw == self.level.player_yaw {
                        self.play_yaw = mp.level.player_yaw;
                        self.play_pitch = 0.0;
                    }
                }
                if let net::MpConnStatus::Disconnected(reason) = &mp.status {
                    disconnected_msg = Some(reason.clone());
                }
            }
            self.accumulator -= FIXED_DT;
        }

        if let Some((verts, idx)) = map_mesh_to_upload {
            if let Some(renderer) = &mut self.renderer {
                renderer.upload_level_mesh(&verts, &idx);
            }
        }
        if let Some(msg) = disconnected_msg {
            self.mp_error = Some(msg);
            self.disconnect_multiplayer();
        }
    }

    fn cursor_ndc_in_3d_viewport(&self) -> Option<(f32, f32, f32)> {
        let renderer = self.renderer.as_ref()?;
        let pos = self.cursor_pos?;
        let vp = renderer.viewport_rect_px();
        let vw = vp[2].max(1.0);
        let vh = vp[3].max(1.0);
        let ndc_x = ((pos.x as f32 - vp[0]) / vw) * 2.0 - 1.0;
        let ndc_y = 1.0 - ((pos.y as f32 - vp[1]) / vh) * 2.0;
        Some((ndc_x, ndc_y, vw / vh))
    }

    fn update_editor_camera(&mut self, dt: f32) {
        if !self.right_mouse_held {
            return;
        }
        let speed = if self.keys.contains(&KeyCode::ShiftLeft)
            || self.keys.contains(&KeyCode::ShiftRight)
        {
            18.0
        } else {
            8.5
        };

        let fwd = self.editor_camera.forward();
        let right = self.editor_camera.right_flat();
        let mut move_dir = Vec3::ZERO;

        if self.keys.contains(&KeyCode::KeyW) {
            move_dir += fwd;
        }
        if self.keys.contains(&KeyCode::KeyS) {
            move_dir -= fwd;
        }
        if self.keys.contains(&KeyCode::KeyD) {
            move_dir += right;
        }
        if self.keys.contains(&KeyCode::KeyA) {
            move_dir -= right;
        }
        if self.keys.contains(&KeyCode::KeyE) || self.keys.contains(&KeyCode::Space) {
            move_dir += Vec3::Y;
        }
        if self.keys.contains(&KeyCode::KeyQ) || self.keys.contains(&KeyCode::ControlLeft) {
            move_dir -= Vec3::Y;
        }

        if move_dir.length_squared() > 1e-6 {
            self.editor_camera.position += move_dir.normalize() * speed * dt;
        }
    }

    fn step_game_physics(&mut self, frame_dt: f32) {
        self.accumulator = (self.accumulator + frame_dt).min(0.1);
        while self.accumulator >= FIXED_DT {
            let mut forward = 0.0_f32;
            let mut right = 0.0_f32;
            if self.keys.contains(&KeyCode::KeyW) {
                forward += 1.0;
            }
            if self.keys.contains(&KeyCode::KeyS) {
                forward -= 1.0;
            }
            if self.keys.contains(&KeyCode::KeyD) {
                right += 1.0;
            }
            if self.keys.contains(&KeyCode::KeyA) {
                right -= 1.0;
            }

            let crouch_held = self.keys.contains(&KeyCode::ControlLeft)
                || self.keys.contains(&KeyCode::ControlRight)
                || self.keys.contains(&KeyCode::KeyC);

            let input = PlayerInput {
                forward,
                right,
                jump_held: self.keys.contains(&KeyCode::Space),
                crouch_held,
                yaw: self.play_yaw,
            };

            let use_pressed = self.use_queued;
            self.use_queued = false;

            let ev = self.game.step(
                &self.level,
                input,
                self.play_pitch,
                self.left_mouse_held,
                use_pressed,
                FIXED_DT,
            );

            if ev.jumped {
                self.audio.play_jump();
            }
            if ev.landed {
                self.audio.play_land(ev.impact_speed);
            }
            if ev.started_slide {
                self.audio.play_slide();
            }
            if ev.fired_shotgun {
                self.audio.play_shotgun();
            }
            if ev.fired_nailgun {
                self.audio.play_nailgun();
            }
            if ev.fired_rocket {
                self.audio.play_rocket();
            }
            if ev.fired_railgun {
                self.audio.play_railgun();
            }
            if ev.explosion {
                self.audio.play_explosion();
            }
            if ev.hit_enemy {
                self.audio.play_hit();
            }
            if ev.enemy_alerted {
                self.audio.play_enemy_alert();
            }
            if ev.enemy_killed {
                self.audio.play_enemy_death();
            }
            if ev.fish_alerted {
                self.audio.play_fish_alert();
            }
            if ev.fish_bit {
                self.audio.play_fish_bite();
            }
            if ev.fish_killed {
                self.audio.play_fish_death();
            }
            if ev.picked_backpack {
                self.audio.play_backpack();
            }
            if ev.gib_burst {
                self.audio.play_gib();
            }
            if ev.player_hurt {
                self.audio.play_hurt();
            }
            if ev.door_moved {
                self.audio.play_door();
            }
            if ev.picked_up {
                self.audio.play_pickup();
            }
            if ev.picked_powerup {
                self.audio.play_powerup();
            }
            if ev.jump_padded {
                self.audio.play_jump_pad();
            }
            if ev.started_reload {
                self.audio.play_reload();
            }
            if ev.dry_fire {
                self.audio.play_dry_fire();
            }
            if ev.entered_water {
                self.audio.play_splash();
            }
            if ev.found_secret {
                self.audio.play_secret();
            }
            if let Some(new_yaw) = ev.teleport_yaw {
                self.audio.play_portal();
                self.play_yaw = new_yaw;
            }
            if let Some(next_map) = ev.next_level_target {
                self.audio.play_portal();
                self.enter_level_complete(next_map);
                break;
            }

            let step_count = (self.game.player.bob_phase / std::f32::consts::PI).floor() as i32;
            if step_count > self.last_step_count {
                self.last_step_count = step_count;
                self.audio.play_step();
            }

            self.accumulator -= FIXED_DT;
        }
    }

    fn enter_level_complete(&mut self, next_map: String) {
        let elapsed = self.game.elapsed_time();
        let kills = self.game.kills;
        let total_enemies = self.game.total_enemies;
        let crates_broken = self.game.crates_broken;
        let total_crates = self.game.total_crates;
        let secrets_found = self.game.secrets_found;
        let total_secrets = self.game.total_secrets;
        let kill_ratio = if total_enemies == 0 {
            1.0
        } else {
            kills as f32 / total_enemies as f32
        };
        let crate_ratio = if total_crates == 0 {
            1.0
        } else {
            crates_broken as f32 / total_crates as f32
        };
        let secret_ratio = if total_secrets == 0 {
            1.0
        } else {
            secrets_found as f32 / total_secrets as f32
        };
        let speed_bonus = if elapsed <= 65.0 { 1.0 } else if elapsed <= 120.0 { 0.85 } else { 0.65 };
        let score = kill_ratio * 0.55 + crate_ratio * 0.15 + secret_ratio * 0.15 + speed_bonus * 0.15;
        let grade = if score >= 0.90 && kill_ratio >= 0.99 {
            'S'
        } else if score >= 0.78 {
            'A'
        } else if score >= 0.58 {
            'B'
        } else {
            'C'
        };
        self.summary = Some(LevelSummary {
            level_name: self.level.name.clone(),
            next_map,
            elapsed,
            kills,
            total_enemies,
            crates_broken,
            total_crates,
            secrets_found,
            total_secrets,
            grade,
        });
        self.mode = AppMode::LevelComplete;
        self.left_mouse_held = false;
        self.right_mouse_held = false;
        self.keys.clear();
        self.set_cursor_captured(false);
    }

    fn transition_to_map(&mut self, map_name: &str) {
        let target_path = if map_name.contains('/') || map_name.contains('\\') {
            PathBuf::from(map_name)
        } else {
            PathBuf::from("assets/levels").join(map_name)
        };
        if let Ok(next_lvl) = Level::load_from_file(&target_path) {
            let mut next_game = GameWorld::from_level_with_difficulty(
                &next_lvl,
                Vec3::from_array(next_lvl.player_spawn),
                self.settings.difficulty,
            );
            next_game.carry_over_from(&self.game);
            let title = next_lvl.name.clone();
            self.level = next_lvl;
            self.game = next_game;
            self.play_yaw = self.level.player_yaw;
            self.play_pitch = 0.0;
            self.last_step_count = 0;
            self.editor.level_path = target_path;
            self.editor.mesh_dirty = true;
            self.summary = None;
            self.mode = AppMode::Play;
            self.set_cursor_captured(true);
            self.transition_banner = Some((format!("POZIOM: {title}"), 3.0));
        }
    }

    fn load_map_file(&mut self, path: &PathBuf) {
        match Level::load_from_file(path) {
            Ok(lvl) => {
                self.editor.push_undo(&self.level);
                self.level = lvl;
                self.editor.level_path = path.clone();
                if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                    self.editor.level_name_input = stem.to_string();
                }
                self.editor.clear_block_selection();
                self.editor.mesh_dirty = true;
                self.editor.status_msg = format!("Wczytano {}", path.display());
                self.game = GameWorld::from_level(&self.level, Vec3::from_array(self.level.player_spawn));
            }
            Err(e) => {
                self.editor.status_msg = format!("Błąd odczytu: {e}");
            }
        }
    }

    fn execute_editor_command(&mut self, cmd: EditorCommand) {
        match cmd {
            EditorCommand::None => {}
            EditorCommand::StartPlay { from_camera } => self.enter_play_mode(from_camera),
            EditorCommand::SaveLevel => match self.level.save_to_file(&self.editor.level_path) {
                Ok(()) => {
                    self.editor.refresh_map_list();
                    self.editor.status_msg =
                        format!("Zapisano poziom do {}", self.editor.level_path.display());
                }
                Err(e) => {
                    self.editor.status_msg = format!("Błąd zapisu: {e}");
                }
            },
            EditorCommand::LoadLevel(path) => self.load_map_file(&path),
            EditorCommand::NewEmptyLevel => {
                self.editor.push_undo(&self.level);
                let mut lvl = Level::empty("Nowy Poziom");
                lvl.add_block([-10.0, -1.0, -10.0], [10.0, 0.0, 10.0], 1, 1, 1);
                lvl.player_spawn = [0.0, 0.2, 4.0];
                self.level = lvl;
                self.editor.clear_block_selection();
                self.editor.mesh_dirty = true;
                self.editor.status_msg = "Utworzono nowy pusty poziom".to_string();
            }
            EditorCommand::ResetArena => {
                self.editor.push_undo(&self.level);
                self.level = Level::default_arena();
                self.editor.clear_block_selection();
                self.editor.mesh_dirty = true;
                self.editor.status_msg = "Przywrócono startową arenę".to_string();
            }
            EditorCommand::BackToMenu => self.enter_main_menu(),
        }
    }

    fn execute_menu_action(&mut self, action: MenuAction, event_loop_exit: &mut bool) {
        match action {
            MenuAction::None => {}
            MenuAction::OpenMapSelect => {
                self.editor.refresh_map_list();
                self.menu_page = MainMenuPage::MapSelect;
            }
            MenuAction::OpenServerBrowser => {
                self.menu_page = MainMenuPage::ServerBrowser;
                self.server_browser.ping_all(&mut self.browser_entries);
            }
            MenuAction::RefreshServers => {
                self.mp_error = None;
                self.server_browser.ping_all(&mut self.browser_entries);
            }
            MenuAction::AddServer(raw) => {
                let trimmed = raw.trim().to_string();
                if !trimmed.is_empty() {
                    let addr = if trimmed.contains(':') {
                        trimmed
                    } else {
                        format!("{trimmed}:{}", net::DEFAULT_GAME_PORT)
                    };
                    if !self.settings.saved_servers.iter().any(|s| s == &addr) {
                        self.settings.saved_servers.push(addr.clone());
                        self.settings.save();
                        self.browser_entries.push(net::ServerBrowserEntry::new(addr));
                    }
                    self.server_browser.ping_all(&mut self.browser_entries);
                }
            }
            MenuAction::RemoveServer(idx) => {
                if idx < self.browser_entries.len() {
                    let removed = self.browser_entries.remove(idx);
                    self.settings.saved_servers.retain(|s| s != &removed.address);
                    self.settings.save();
                }
            }
            MenuAction::JoinServer(addr) => {
                self.settings.save();
                self.enter_multiplayer_connect(&addr);
            }
            MenuAction::OpenHostMatch => {
                self.mp_error = None;
                self.editor.refresh_map_list();
                if self.host_cfg.server_name.trim().is_empty()
                    || self.host_cfg.server_name == "Moja Arena"
                {
                    let nick = self.settings.player_name.trim();
                    if !nick.is_empty() {
                        self.host_cfg.server_name = format!("Arena: {nick}");
                    }
                }
                if let Some(cur_name) = self
                    .editor
                    .level_path
                    .file_name()
                    .and_then(|s| s.to_str())
                {
                    if self
                        .editor
                        .available_maps
                        .iter()
                        .any(|p| p.file_name().and_then(|s| s.to_str()) == Some(cur_name))
                    {
                        self.host_cfg.active_map = cur_name.to_string();
                    }
                }
                self.menu_page = MainMenuPage::HostMatch;
            }
            MenuAction::StartHostedMatch => {
                self.mp_error = None;
                self.settings.save();
                if let Some(c) = self.mp_client.take() {
                    c.disconnect();
                }
                if let Some(mut host) = self.hosted_server.take() {
                    host.stop_now();
                }
                match self.host_port_text.trim().parse::<u16>() {
                    Ok(p) if p > 0 => self.host_cfg.port = p,
                    _ => {
                        self.mp_error = Some("Nieprawidłowy port UDP (podaj 1–65535)".into());
                        return;
                    }
                }
                if self.host_cfg.server_name.trim().is_empty() {
                    self.host_cfg.server_name = "Moja Arena".to_string();
                }
                let data_dir = net::default_host_data_dir();
                match net::HostedServerHandle::start(
                    self.host_cfg.clone(),
                    &data_dir,
                    Some(std::path::Path::new("assets/levels")),
                ) {
                    Ok(handle) => {
                        let port = handle.port;
                        self.hosted_server = Some(handle);
                        let local_addr = format!("127.0.0.1:{port}");
                        self.enter_multiplayer_connect(&local_addr);
                        if self.mp_client.is_none() {
                            if let Some(mut host) = self.hosted_server.take() {
                                host.stop_now();
                            }
                        }
                    }
                    Err(err) => {
                        self.mp_error = Some(err);
                    }
                }
            }
            MenuAction::CopyHostAddress(addr) => {
                self.egui_ctx.copy_text(addr);
            }
            MenuAction::DisconnectMultiplayer => {
                self.disconnect_multiplayer();
            }
            MenuAction::BackToHome => {
                self.menu_page = MainMenuPage::Home;
            }
            MenuAction::OpenSettings => {
                self.settings_return = match self.mode {
                    AppMode::Pause => SettingsReturn::Pause,
                    AppMode::MultiplayerPause => SettingsReturn::MultiplayerPause,
                    _ => SettingsReturn::MainMenu,
                };
                self.mode = AppMode::Settings;
            }
            MenuAction::CloseSettings => {
                self.dither = self.settings.dither;
                self.audio.muted = self.settings.muted;
                self.audio.master_volume = self.settings.master_volume;
                self.settings.save();
                self.mode = match self.settings_return {
                    SettingsReturn::Pause => AppMode::Pause,
                    SettingsReturn::MultiplayerPause => AppMode::MultiplayerPause,
                    SettingsReturn::MainMenu => AppMode::MainMenu,
                };
            }
            MenuAction::PlaySelected | MenuAction::RestartPlay => self.enter_play_mode(false),
            MenuAction::OpenEditor => self.enter_editor_mode(),
            MenuAction::OpenModelConverter => self.enter_model_converter(),
            MenuAction::SelectPlayerModel(model_name) => {
                self.settings.selected_player_model = model_name.clone();
                if level::glb::set_active_player_model(&model_name).is_ok() {
                    if let Some(renderer) = &mut self.renderer {
                        renderer.reload_textures();
                    }
                }
                self.settings.save();
            }
            MenuAction::SelectMap(path) => self.load_map_file(&path),
            MenuAction::ToggleMute => {
                self.audio.muted = !self.audio.muted;
                self.settings.muted = self.audio.muted;
                self.settings.save();
            }
            MenuAction::CheckUpdates => {
                self.updater.check_for_updates(false);
            }
            MenuAction::DownloadUpdate(meta) => {
                self.updater.download_and_apply(&meta);
            }
            MenuAction::RelaunchUpdated(path) => {
                self.disconnect_multiplayer();
                if updater::AppUpdater::relaunch_appimage(&path) {
                    *event_loop_exit = true;
                }
            }
            MenuAction::OpenGitHubReleases => {
                updater::AppUpdater::open_releases_page();
            }
            MenuAction::Quit => *event_loop_exit = true,
            MenuAction::Resume => {
                if self.mode == AppMode::MultiplayerPause {
                    self.resume_mp_play_mode();
                } else {
                    self.resume_play_mode();
                }
            }
            MenuAction::ProceedNextLevel => {
                if let Some(sum) = self.summary.take() {
                    self.transition_to_map(&sum.next_map);
                } else {
                    self.resume_play_mode();
                }
            }
            MenuAction::ReturnToEditor => {
                if !matches!(self.mode, AppMode::MultiplayerPlay | AppMode::MultiplayerPause) {
                    self.enter_editor_mode();
                }
            }
            MenuAction::ReturnToMenu => self.enter_main_menu(),
        }
    }

    fn render_frame(&mut self) -> bool {
        let now = Instant::now();
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.0001, 0.1);
        self.last_frame = now;
        let inst_fps = 1.0 / dt;
        self.fps_smooth = self.fps_smooth * 0.92 + inst_fps * 0.08;
        let elapsed = (now - self.start_time).as_secs_f32();

        match self.mode {
            AppMode::Editor => self.update_editor_camera(dt),
            AppMode::Play => {
                if let Some((_, t)) = &mut self.transition_banner {
                    *t -= dt;
                    if *t <= 0.0 {
                        self.transition_banner = None;
                    }
                }
                self.step_game_physics(dt);
            }
            AppMode::MultiplayerPlay => {
                self.step_mp_physics(dt, !self.mp_chat_open);
            }
            AppMode::MultiplayerPause => {
                self.step_mp_physics(dt, false);
            }
            AppMode::MainMenu => {
                if self.menu_page == MainMenuPage::ServerBrowser {
                    self.server_browser.poll(&mut self.browser_entries);
                }
            }
            AppMode::Settings if self.settings_return == SettingsReturn::MultiplayerPause => {
                self.step_mp_physics(dt, false);
            }
            AppMode::ModelConverter
            | AppMode::Settings
            | AppMode::Pause
            | AppMode::LevelComplete => {}
        }

        let mp_reload_tex = self
            .mp_client
            .as_mut()
            .is_some_and(|c| std::mem::take(&mut c.textures_need_reload));
        if self.model_converter.textures_need_reload || mp_reload_tex {
            self.model_converter.textures_need_reload = false;
            if let Some(renderer) = &mut self.renderer {
                renderer.reload_textures();
            }
        }

        let in_mp_scene = matches!(
            self.mode,
            AppMode::MultiplayerPlay | AppMode::MultiplayerPause
        ) || (self.mode == AppMode::Settings
            && self.settings_return == SettingsReturn::MultiplayerPause);
        let settings_from_pause =
            self.mode == AppMode::Settings && self.settings_return == SettingsReturn::Pause;
        let settings_from_mp_pause = self.mode == AppMode::Settings
            && self.settings_return == SettingsReturn::MultiplayerPause;

        if self.editor.mesh_dirty && !in_mp_scene && self.mode != AppMode::ModelConverter {
            let (verts, idx) = build_level_mesh(&self.level);
            if let Some(renderer) = &mut self.renderer {
                renderer.upload_level_mesh(&verts, &idx);
            }
            self.editor.mesh_dirty = false;
        }

        let active_camera = match (self.mode, settings_from_pause, settings_from_mp_pause) {
            (AppMode::ModelConverter, _, _) => self.model_converter.orbit_camera(),
            (AppMode::MainMenu, _, _) | (AppMode::Settings, false, false) => {
                let angle = elapsed * 0.18;
                let radius = 12.5;
                Camera {
                    position: Vec3::new(angle.sin() * radius, 5.2, angle.cos() * radius),
                    yaw: -angle,
                    pitch: -0.25,
                    roll: 0.0,
                    fov_y_deg: 75.0,
                }
            }
            (AppMode::Editor, _, _) => {
                if self.editor.view_mode.has_3d() {
                    if let Some((ndc_x, ndc_y, aspect)) = self.cursor_ndc_in_3d_viewport() {
                        if self.editor.face_drag.is_some() {
                            self.editor.update_face_drag(
                                &self.editor_camera,
                                ndc_x,
                                ndc_y,
                                aspect,
                                &mut self.level,
                            );
                        } else if self.editor.entity_drag.is_some() {
                            self.editor.update_entity_drag(
                                &self.editor_camera,
                                ndc_x,
                                ndc_y,
                                aspect,
                                &mut self.level,
                            );
                        } else if self.editor.wall_drag.is_some() {
                            self.editor.update_wall_drag(
                                &self.editor_camera,
                                ndc_x,
                                ndc_y,
                                aspect,
                            );
                        } else {
                            self.editor.update_hover(
                                &self.editor_camera,
                                ndc_x,
                                ndc_y,
                                aspect,
                                &self.level,
                            );
                        }
                    } else if self.editor.face_drag.is_none()
                        && self.editor.entity_drag.is_none()
                        && self.editor.wall_drag.is_none()
                    {
                        self.editor.hover_hit = None;
                        self.editor.hover_plane_point = None;
                    }
                } else {
                    self.editor.hover_hit = None;
                    self.editor.hover_plane_point = None;
                }
                self.editor_camera.clone()
            }
            (AppMode::MultiplayerPlay | AppMode::MultiplayerPause, _, _)
            | (AppMode::Settings, _, true) => {
                if let Some(mp) = &self.mp_client {
                    let w = &mp.world;
                    let right_dir = Vec3::new(self.play_yaw.cos(), 0.0, self.play_yaw.sin());
                    let strafe_vel = w.player.velocity.dot(right_dir);
                    let slide_tilt = if w.player.sliding { -0.025 } else { 0.0 };
                    let death_drop = if !mp.alive { 0.72 } else { 0.0 };
                    let death_roll = if !mp.alive { 0.28 } else { 0.0 };
                    let shake = w.screen_shake;
                    let shake_roll = if shake > 0.01 && mp.alive {
                        (elapsed * 47.0).sin() * shake * 0.035
                    } else {
                        0.0
                    };
                    let shake_pitch = if shake > 0.01 && mp.alive {
                        (elapsed * 59.0).cos() * shake * 0.025
                    } else {
                        0.0
                    };
                    let roll = -(strafe_vel / 12.0).clamp(-1.0, 1.0) * 0.032
                        + slide_tilt
                        + death_roll
                        + shake_roll;
                    let base_fov = self.settings.fov_deg.clamp(65.0, 105.0);
                    let fov = if w.dash_timer > 0.0 {
                        (base_fov + 9.0).min(115.0)
                    } else if w.haste_timer > 0.0 || w.player.sliding {
                        (base_fov + 6.0).min(112.0)
                    } else {
                        base_fov
                    };
                    let cam_pos = w.player.eye_position() - Vec3::new(0.0, death_drop, 0.0);
                    let (mut cam_yaw, mut cam_pitch) = (
                        self.play_yaw,
                        (self.play_pitch + shake_pitch).clamp(-1.54, 1.54),
                    );
                    if !mp.alive {
                        if let Some(kid) = mp.killed_by_id {
                            if let Some(kp) = mp.remote_players.iter().find(|p| p.id == kid) {
                                let target = Vec3::from_array(kp.center) + Vec3::Y * 0.45;
                                let to_k = target - cam_pos;
                                if to_k.length_squared() > 0.05 {
                                    cam_yaw = to_k.x.atan2(-to_k.z);
                                    cam_pitch = (to_k.y / to_k.length()).asin().clamp(-1.45, 1.45);
                                }
                            }
                        }
                    }
                    Camera {
                        position: cam_pos,
                        yaw: cam_yaw,
                        pitch: cam_pitch,
                        roll,
                        fov_y_deg: fov,
                    }
                } else {
                    self.editor_camera.clone()
                }
            }
            (AppMode::Play | AppMode::Pause | AppMode::LevelComplete | AppMode::Settings, _, _) => {
                let right_dir = Vec3::new(self.play_yaw.cos(), 0.0, self.play_yaw.sin());
                let strafe_vel = self.game.player.velocity.dot(right_dir);
                let slide_tilt = if self.game.player.sliding { -0.025 } else { 0.0 };
                let death_drop = if self.game.is_dead() {
                    (self.game.death_timer * 1.4).min(0.85)
                } else {
                    0.0
                };
                let death_roll = if self.game.is_dead() {
                    (self.game.death_timer * 0.9).min(0.32)
                } else {
                    0.0
                };
                let shake = self.game.screen_shake;
                let shake_roll = if shake > 0.01 && !self.game.is_dead() {
                    (elapsed * 47.0).sin() * shake * 0.035
                } else {
                    0.0
                };
                let shake_pitch = if shake > 0.01 && !self.game.is_dead() {
                    (elapsed * 59.0).cos() * shake * 0.025
                } else {
                    0.0
                };
                let roll = -(strafe_vel / 12.0).clamp(-1.0, 1.0) * 0.032 + slide_tilt + death_roll + shake_roll;
                let base_fov = self.settings.fov_deg.clamp(65.0, 105.0);
                let fov = if self.game.dash_timer > 0.0 {
                    (base_fov + 9.0).min(115.0)
                } else if self.game.haste_timer > 0.0 || self.game.player.sliding {
                    (base_fov + 6.0).min(112.0)
                } else {
                    base_fov
                };
                Camera {
                    position: self.game.player.eye_position() - Vec3::new(0.0, death_drop, 0.0),
                    yaw: self.play_yaw,
                    pitch: (self.play_pitch + shake_pitch).clamp(-1.54, 1.54),
                    roll,
                    fov_y_deg: fov,
                }
            }
        };

        if let Some(renderer) = &mut self.renderer {
            match (self.mode, settings_from_pause, settings_from_mp_pause) {
                (AppMode::MultiplayerPlay | AppMode::MultiplayerPause, _, _)
                | (AppMode::Settings, _, true) => {
                    if let Some(mp) = &self.mp_client {
                        let (dv, di) = mp.build_dynamic_mesh();
                        renderer.upload_dynamic_mesh(&dv, &di);
                        let move_bob = if mp.world.player.grounded && !mp.world.player.sliding {
                            (mp.world.player.horizontal_speed()
                                / mp.world.player.config.max_speed)
                                .min(1.0)
                        } else {
                            0.0
                        };
                        if !mp.alive {
                            renderer.upload_weapon_mesh(&[], &[]);
                        } else {
                            let (wv, wi) = mp.world.build_weapon_viewmodel(move_bob);
                            renderer.upload_weapon_mesh(&wv, &wi);
                        }
                    }
                    renderer.upload_lines(&[]);
                }
                (AppMode::Play | AppMode::Pause | AppMode::LevelComplete, _, _)
                | (AppMode::Settings, true, _) => {
                    let (dv, di) = self.game.build_dynamic_mesh(&self.level);
                    renderer.upload_dynamic_mesh(&dv, &di);

                    let move_bob = if self.game.player.grounded && !self.game.player.sliding {
                        (self.game.player.horizontal_speed() / self.game.player.config.max_speed)
                            .min(1.0)
                    } else {
                        0.0
                    };
                    if self.game.is_dead() {
                        renderer.upload_weapon_mesh(&[], &[]);
                    } else {
                        let (wv, wi) = self.game.build_weapon_viewmodel(move_bob);
                        renderer.upload_weapon_mesh(&wv, &wi);
                    }
                    renderer.upload_lines(&[]);
                }
                (AppMode::Editor, _, _) => {
                    let preview = GameWorld::from_level(
                        &self.level,
                        Vec3::from_array(self.level.player_spawn),
                    );
                    let (dv, di) = preview.build_dynamic_mesh(&self.level);
                    renderer.upload_dynamic_mesh(&dv, &di);
                    renderer.upload_weapon_mesh(&[], &[]);
                    let lines = self.editor.build_gizmo_lines(&self.level);
                    renderer.upload_lines(&lines);
                }
                (AppMode::ModelConverter, _, _) => {
                    if let Some((sv, si)) = self.model_converter.take_stage_mesh_if_dirty() {
                        renderer.upload_level_mesh(&sv, &si);
                    }
                    let (dv, di, lines) = self.model_converter.build_preview_meshes(elapsed);
                    renderer.upload_dynamic_mesh(&dv, &di);
                    renderer.upload_weapon_mesh(&[], &[]);
                    renderer.upload_lines(&lines);
                }
                (AppMode::MainMenu, _, _) | (AppMode::Settings, false, false) => {
                    let preview = GameWorld::from_level(
                        &self.level,
                        Vec3::from_array(self.level.player_spawn),
                    );
                    let (dv, di) = preview.build_dynamic_mesh(&self.level);
                    renderer.upload_dynamic_mesh(&dv, &di);
                    renderer.upload_weapon_mesh(&[], &[]);
                    renderer.upload_lines(&[]);
                }
            }
        }

        let Some(window) = self.window.as_ref().cloned() else {
            return false;
        };
        let Some(renderer) = self.renderer.as_mut() else {
            return false;
        };
        let Some(egui_state) = self.egui_state.as_mut() else {
            return false;
        };

        let mut retro_res = renderer.retro_resolution();
        let offscreen_dims = renderer.offscreen_size();
        let mode = self.mode;
        let fps = self.fps_smooth;
        let editor_cam_snapshot = self.editor_camera.clone();
        let muted = self.audio.muted;
        let muzzle_flash = if mode == AppMode::Play {
            self.game.muzzle_flash
        } else if mode == AppMode::MultiplayerPlay {
            self.mp_client
                .as_ref()
                .map(|c| c.world.muzzle_flash)
                .unwrap_or(0.0)
        } else {
            0.0
        };

        let mut pending_cmd = EditorCommand::None;
        let mut pending_menu = MenuAction::None;
        let mut converter_back = false;
        let mut chat_submit: Option<String> = None;
        let mut chat_close = false;
        let chat_open = self.mp_chat_open;

        let lights_snapshot = if in_mp_scene {
            self.mp_client
                .as_ref()
                .map(|c| c.collect_render_lights(muzzle_flash))
                .unwrap_or_else(|| self.level.lights.clone())
        } else if mode == AppMode::ModelConverter {
            self.model_converter.stage_lights().to_vec()
        } else if mode == AppMode::Play || mode == AppMode::Pause || settings_from_pause {
            self.game.collect_render_lights(&self.level.lights, muzzle_flash)
        } else {
            self.level.lights.clone()
        };
        let menu_page = self.menu_page;
        let time_hour = if in_mp_scene {
            self.mp_client
                .as_ref()
                .map(|c| c.level.time_hour)
                .unwrap_or(self.level.time_hour)
        } else if mode == AppMode::ModelConverter {
            13.0
        } else {
            self.level.time_hour
        };
        let show_scores = self.keys.contains(&KeyCode::Tab) && !self.mp_chat_open;
        let update_status = if mode == AppMode::MainMenu {
            self.updater.status()
        } else {
            updater::UpdateStatus::Idle
        };
        let host_net_info = if mode == AppMode::MultiplayerPause {
            self.hosted_server
                .as_ref()
                .map(|h| (h.port, h.server_name.clone(), h.net_status()))
        } else {
            None
        };
        let render_result = renderer.render(
            &window,
            &active_camera,
            &lights_snapshot,
            elapsed,
            time_hour,
            self.dither,
            muzzle_flash,
            &self.egui_ctx,
            egui_state,
            |ctx| match mode {
                AppMode::MainMenu => {
                    pending_menu = draw_main_menu(
                        ctx,
                        menu_page,
                        &self.editor.available_maps,
                        &self.editor.level_path,
                        &self.level,
                        &mut self.settings,
                        &mut self.browser_entries,
                        &mut self.new_server_addr,
                        &mut self.host_cfg,
                        &mut self.host_port_text,
                        &update_status,
                        self.mp_error.as_deref(),
                        muted,
                    );
                    None
                }
                AppMode::Settings => {
                    if settings_from_pause {
                        draw_play_hud(
                            ctx,
                            &self.game,
                            &self.level,
                            self.play_yaw,
                            fps,
                            offscreen_dims,
                            None,
                        );
                    } else if settings_from_mp_pause {
                        if let Some(mp) = &self.mp_client {
                            let mut dummy = String::new();
                            let mut s = None;
                            let mut c = false;
                            draw_mp_hud(ctx, mp, self.play_yaw, fps, false, false, &mut dummy, &mut s, &mut c);
                        }
                    }
                    pending_menu = draw_settings_menu(ctx, &mut self.settings);
                    None
                }
                AppMode::Editor => {
                    let (cmd, vp_rect) = self.editor.draw_ui(
                        ctx,
                        &mut self.level,
                        &editor_cam_snapshot,
                        &mut retro_res,
                        &mut self.dither,
                        fps,
                        offscreen_dims,
                    );
                    pending_cmd = cmd;
                    vp_rect
                }
                AppMode::ModelConverter => {
                    let (conv_act, vp_rect) = self
                        .model_converter
                        .draw_ui(ctx, &mut self.settings.selected_player_model);
                    if conv_act == ConverterAction::BackToMenu {
                        converter_back = true;
                    }
                    vp_rect
                }
                AppMode::Play => {
                    let banner = self.transition_banner.as_ref().map(|(s, _)| s.as_str());
                    draw_play_hud(
                        ctx,
                        &self.game,
                        &self.level,
                        self.play_yaw,
                        fps,
                        offscreen_dims,
                        banner,
                    );
                    None
                }
                AppMode::Pause => {
                    draw_play_hud(
                        ctx,
                        &self.game,
                        &self.level,
                        self.play_yaw,
                        fps,
                        offscreen_dims,
                        None,
                    );
                    pending_menu = draw_pause_menu(ctx, muted);
                    None
                }
                AppMode::LevelComplete => {
                    if let Some(sum) = &self.summary {
                        pending_menu = draw_level_complete_menu(ctx, sum);
                    }
                    None
                }
                AppMode::MultiplayerPlay => {
                    if let Some(mp) = &self.mp_client {
                        draw_mp_hud(
                            ctx,
                            mp,
                            self.play_yaw,
                            fps,
                            show_scores,
                            chat_open,
                            &mut self.mp_chat_input,
                            &mut chat_submit,
                            &mut chat_close,
                        );
                    }
                    None
                }
                AppMode::MultiplayerPause => {
                    if let Some(mp) = &self.mp_client {
                        let mut dummy = String::new();
                        let mut s = None;
                        let mut c = false;
                        draw_mp_hud(ctx, mp, self.play_yaw, fps, show_scores, false, &mut dummy, &mut s, &mut c);
                    }
                    pending_menu = draw_mp_pause_menu(ctx, muted, host_net_info.as_ref());
                    None
                }
            },
        );

        match render_result {
            Ok(()) => {}
            Err(wgpu::SurfaceError::Lost) => renderer.resize(window.inner_size()),
            Err(wgpu::SurfaceError::OutOfMemory) => log::error!("Out of GPU memory"),
            Err(e) => log::warn!("Surface error: {e:?}"),
        }

        if mode == AppMode::Settings {
            self.dither = self.settings.dither;
            self.audio.muted = self.settings.muted;
            self.audio.master_volume = self.settings.master_volume;
        }
        renderer.set_retro_resolution(retro_res);
        self.execute_editor_command(pending_cmd);
        if let Some(msg) = chat_submit {
            if let Some(mp) = &mut self.mp_client {
                mp.send_chat(&msg);
            }
        }
        if chat_close {
            self.mp_chat_open = false;
            self.mp_chat_input.clear();
            if self.mode == AppMode::MultiplayerPlay {
                self.set_cursor_captured(true);
            }
        }
        if self.editor.pending_focus {
            self.editor.pending_focus = false;
            self.editor
                .focus_camera_on_selected(&self.level, &mut self.editor_camera);
        }

        if converter_back {
            self.settings.save();
            self.enter_main_menu();
        }

        let mut should_exit = false;
        self.execute_menu_action(pending_menu, &mut should_exit);
        should_exit
    }
}

fn setup_egui_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let candidates = [
        ("sys_dejavu", "/usr/share/fonts/TTF/DejaVuSans.ttf"),
        ("sys_symbols2", "/usr/share/fonts/noto/NotoSansSymbols2-Regular.ttf"),
        ("sys_symbols", "/usr/share/fonts/noto/NotoSansSymbols-Bold.ttf"),
        ("sys_dejavu_alt", "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf"),
    ];
    for (name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            fonts
                .font_data
                .insert(name.to_owned(), egui::FontData::from_owned(bytes).into());
            if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                fam.push(name.to_owned());
            }
            if let Some(fam) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                fam.push(name.to_owned());
            }
        }
    }
    ctx.set_fonts(fonts);
}

fn centered_row(
    ui: &mut egui::Ui,
    id_salt: impl std::hash::Hash,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    let id = ui.make_persistent_id(id_salt);
    let prev_w = ui.data(|d| d.get_temp::<f32>(id));
    let avail = ui.available_width().max(1.0);
    let target_w = prev_w.map(|w| w.min(avail)).unwrap_or(avail);
    let resp = ui.allocate_ui_with_layout(
        egui::vec2(target_w, 0.0),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            add_contents(ui);
            ui.min_rect().width()
        },
    );
    let measured = resp.inner;
    if measured > 1.0 && prev_w.is_none_or(|w| (measured - w).abs() > 0.5) {
        ui.data_mut(|d| d.insert_temp(id, measured));
        ui.ctx().request_repaint();
    }
}

fn draw_main_menu(
    ctx: &egui::Context,
    page: MainMenuPage,
    maps: &[PathBuf],
    selected_path: &PathBuf,
    level: &Level,
    settings: &mut GameSettings,
    servers: &mut [net::ServerBrowserEntry],
    new_server_addr: &mut String,
    host_cfg: &mut net::HostMatchConfig,
    host_port_text: &mut String,
    update_status: &updater::UpdateStatus,
    mp_error: Option<&str>,
    muted: bool,
) -> MenuAction {
    let mut action = MenuAction::None;
    let difficulty = settings.difficulty;

    egui::Area::new(egui::Id::new("main_menu"))
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_rgba_unmultiplied(16, 14, 18, 228))
                .stroke(egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(165, 105, 55)))
                .inner_margin(24.0)
                .rounding(6.0)
                .show(ui, |ui| {
                    let min_w = if matches!(
                        page,
                        MainMenuPage::ServerBrowser | MainMenuPage::HostMatch
                    ) {
                        540.0
                    } else {
                        360.0
                    };
                    ui.set_min_width(min_w);
                    ui.vertical_centered(|ui| {
                        ui.heading(
                            egui::RichText::new("GIERTKA")
                                .size(34.0)
                                .color(egui::Color32::from_rgb(245, 185, 90)),
                        );
                        ui.label(format!(
                            "Retro 3D Quake-Style Engine & Level Editor  •  v{}",
                            env!("CARGO_PKG_VERSION")
                        ));
                        ui.add_space(12.0);

                        match page {
                            MainMenuPage::Home => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(185, 200, 220),
                                    format!("Poziom trudności: {}", difficulty.label()),
                                );
                                ui.add_space(12.0);

                                if ui
                                    .add_sized([260.0, 38.0], egui::Button::new("▶  GRAJ SOLO"))
                                    .clicked()
                                {
                                    action = MenuAction::OpenMapSelect;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add_sized(
                                        [260.0, 38.0],
                                        egui::Button::new("⚡  MULTIPLAYER (ARENA)"),
                                    )
                                    .clicked()
                                {
                                    action = MenuAction::OpenServerBrowser;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add_sized([260.0, 34.0], egui::Button::new("❖  EDYTOR POZIOMÓW"))
                                    .clicked()
                                {
                                    action = MenuAction::OpenEditor;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add_sized(
                                        [260.0, 34.0],
                                        egui::Button::new("🧬  KONWERTER MODELI"),
                                    )
                                    .clicked()
                                {
                                    action = MenuAction::OpenModelConverter;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add_sized([260.0, 34.0], egui::Button::new("⚙  USTAWIENIA"))
                                    .clicked()
                                {
                                    action = MenuAction::OpenSettings;
                                }
                                ui.add_space(6.0);
                                let mute_txt = if muted {
                                    "♫  Dźwięk: WYCISZONY"
                                } else {
                                    "♫  Dźwięk: WŁĄCZONY"
                                };
                                if ui
                                    .add_sized([260.0, 28.0], egui::Button::new(mute_txt))
                                    .clicked()
                                {
                                    action = MenuAction::ToggleMute;
                                }
                                ui.add_space(8.0);
                                match update_status {
                                    updater::UpdateStatus::Idle => {
                                        if ui
                                            .small_button("↻ Sprawdź aktualizacje (GitHub)")
                                            .clicked()
                                        {
                                            action = MenuAction::CheckUpdates;
                                        }
                                    }
                                    updater::UpdateStatus::Checking => {
                                        ui.small("⏳ Sprawdzanie aktualizacji na GitHub...");
                                    }
                                    updater::UpdateStatus::UpToDate(msg) => {
                                        centered_row(ui, "upd_uptodate", |ui| {
                                            ui.colored_label(
                                                egui::Color32::from_rgb(130, 210, 150),
                                                format!("✓ {msg}"),
                                            );
                                            if ui.small_button("↻ Sprawdź").clicked() {
                                                action = MenuAction::CheckUpdates;
                                            }
                                        });
                                    }
                                    updater::UpdateStatus::UpdateAvailable(meta) => {
                                        egui::Frame::none()
                                            .fill(egui::Color32::from_rgba_unmultiplied(
                                                30, 58, 36, 200,
                                            ))
                                            .stroke(egui::Stroke::new(
                                                1.0_f32,
                                                egui::Color32::from_rgb(100, 225, 130),
                                            ))
                                            .inner_margin(8.0)
                                            .rounding(4.0)
                                            .show(ui, |ui| {
                                                ui.set_max_width(300.0);
                                                ui.vertical_centered(|ui| {
                                                    ui.colored_label(
                                                        egui::Color32::from_rgb(145, 250, 165),
                                                        format!(
                                                            "★ Dostępna nowa wersja: {}",
                                                            meta.tag_name
                                                        ),
                                                    );
                                                    ui.add_space(4.0);
                                                    centered_row(ui, "upd_avail_btns", |ui| {
                                                        if updater::AppUpdater::current_appimage_path()
                                                            .is_some()
                                                            && meta.download_url.is_some()
                                                        {
                                                            if ui
                                                                .button(format!(
                                                                    "⬇ Pobierz i zainstaluj ({})",
                                                                    meta.tag_name
                                                                ))
                                                                .clicked()
                                                            {
                                                                action = MenuAction::DownloadUpdate(
                                                                    meta.clone(),
                                                                );
                                                            }
                                                        }
                                                        if ui.button("🌐 Wydanie na GitHub").clicked() {
                                                            action = MenuAction::OpenGitHubReleases;
                                                        }
                                                    });
                                                });
                                            });
                                    }
                                    updater::UpdateStatus::Downloading { tag, name } => {
                                        ui.colored_label(
                                            egui::Color32::from_rgb(245, 210, 110),
                                            format!("⏳ Pobieranie {name} ({tag})..."),
                                        );
                                    }
                                    updater::UpdateStatus::ReadyToRestart { tag, appimage_path } => {
                                        ui.colored_label(
                                            egui::Color32::from_rgb(120, 245, 145),
                                            format!("✓ Zaktualizowano do {tag}!"),
                                        );
                                        if ui
                                            .add_sized(
                                                [260.0, 30.0],
                                                egui::Button::new("↻ Uruchom ponownie z nową wersją"),
                                            )
                                            .clicked()
                                        {
                                            action =
                                                MenuAction::RelaunchUpdated(appimage_path.clone());
                                        }
                                    }
                                    updater::UpdateStatus::Error(err) => {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!("⚠ {err}"))
                                                    .color(egui::Color32::from_rgb(255, 130, 105)),
                                            )
                                            .wrap(),
                                        );
                                        centered_row(ui, "upd_err_btns", |ui| {
                                            if ui.small_button("↻ Ponów").clicked() {
                                                action = MenuAction::CheckUpdates;
                                            }
                                            if ui.small_button("🌐 GitHub Releases").clicked() {
                                                action = MenuAction::OpenGitHubReleases;
                                            }
                                        });
                                    }
                                }
                                ui.add_space(10.0);
                                if ui
                                    .add_sized([260.0, 30.0], egui::Button::new("✕  WYJŚCIE"))
                                    .clicked()
                                {
                                    action = MenuAction::Quit;
                                }
                            }
                            MainMenuPage::ServerBrowser => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(120, 225, 255),
                                    egui::RichText::new("LISTA SERWERÓW (OPENARENA)").size(17.0).strong(),
                                );
                                ui.add_space(8.0);

                                // Player identity & armor color
                                ui.allocate_ui_with_layout(
                                    egui::vec2(500.0, 0.0),
                                    egui::Layout::left_to_right(egui::Align::Center),
                                    |ui| {
                                        ui.label("Nick:");
                                        ui.add(
                                            egui::TextEdit::singleline(&mut settings.player_name)
                                                .desired_width(135.0),
                                        );
                                        ui.add_space(8.0);
                                        ui.label("Kolor:");
                                        let cur_lbl = net::PLAYER_COLORS
                                            .get(settings.player_color as usize)
                                            .map(|c| c.0)
                                            .unwrap_or("Niebieski");
                                        egui::ComboBox::from_id_salt("mp_color_combo")
                                            .selected_text(cur_lbl)
                                            .width(120.0)
                                            .show_ui(ui, |ui| {
                                                for (ci, (cname, _, rgb)) in
                                                    net::PLAYER_COLORS.iter().enumerate()
                                                {
                                                    let txt = egui::RichText::new(*cname).color(
                                                        egui::Color32::from_rgb(
                                                            rgb[0], rgb[1], rgb[2],
                                                        ),
                                                    );
                                                    ui.selectable_value(
                                                        &mut settings.player_color,
                                                        ci as u8,
                                                        txt,
                                                    );
                                                }
                                            });
                                        ui.add_space(8.0);
                                        if ui.button("↺ Odśwież").clicked() {
                                            action = MenuAction::RefreshServers;
                                        }
                                        if ui.button("🖥 Hostuj u siebie").clicked() {
                                            action = MenuAction::OpenHostMatch;
                                        }
                                    },
                                );
                                let models = level::glb::list_player_models();
                                let has_glb = !models.is_empty();
                                ui.horizontal(|ui| {
                                    ui.add_enabled(
                                        has_glb,
                                        egui::Checkbox::new(
                                            &mut settings.use_glb_model,
                                            if has_glb {
                                                "Model 3D:"
                                            } else {
                                                "Brak modeli w assets/models — Gladiator"
                                            },
                                        ),
                                    );
                                    if has_glb {
                                        egui::ComboBox::from_id_salt("mp_glb_model_combo")
                                            .selected_text(&settings.selected_player_model)
                                            .width(150.0)
                                            .show_ui(ui, |ui| {
                                                for m in &models {
                                                    let sel = *m == settings.selected_player_model;
                                                    if ui.selectable_label(sel, m).clicked() && !sel {
                                                        action = MenuAction::SelectPlayerModel(
                                                            m.clone(),
                                                        );
                                                    }
                                                }
                                            });
                                    }
                                    if ui.button("🧬 Konwerter / Kości").clicked() {
                                        action = MenuAction::OpenModelConverter;
                                    }
                                });
                                ui.add_space(6.0);

                                // Server list table
                                egui::Frame::none()
                                    .fill(egui::Color32::from_rgba_unmultiplied(10, 11, 16, 205))
                                    .stroke(egui::Stroke::new(
                                        1.0_f32,
                                        egui::Color32::from_rgb(70, 82, 105),
                                    ))
                                    .inner_margin(10.0)
                                    .rounding(4.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(490.0);
                                        egui::ScrollArea::vertical()
                                            .max_height(185.0)
                                            .show(ui, |ui| {
                                                for (idx, srv) in servers.iter().enumerate() {
                                                    ui.horizontal(|ui| {
                                                        ui.set_min_height(28.0);
                                                        if let Some(info) = &srv.info {
                                                            let ping = srv
                                                                .latency_ms
                                                                .map(|p| format!("{p}ms"))
                                                                .unwrap_or_else(|| "?".into());
                                                            ui.colored_label(
                                                                egui::Color32::from_rgb(100, 240, 145),
                                                                "●",
                                                            );
                                                            ui.vertical(|ui| {
                                                                let tag = if srv.is_discovered {
                                                                    " [LAN]"
                                                                } else {
                                                                    ""
                                                                };
                                                                ui.strong(format!(
                                                                    "{}  [{}]{}",
                                                                    info.server_name, srv.address, tag
                                                                ));
                                                                ui.small(format!(
                                                                    "Mapa: {} | {} | Gracze: {}/{} | Limit: {} | Custom: {} | Ping: {}",
                                                                    info.map_name,
                                                                    info.mode.label(),
                                                                    info.players,
                                                                    info.max_players,
                                                                    info.frag_limit,
                                                                    if info.allow_custom_models { "TAK" } else { "NIE" },
                                                                    ping
                                                                ));
                                                            });
                                                        } else {
                                                            ui.colored_label(
                                                                egui::Color32::from_rgb(220, 80, 75),
                                                                "●",
                                                            );
                                                            ui.vertical(|ui| {
                                                                ui.label(&srv.address);
                                                                ui.small("Offline / brak odpowiedzi UDP (sprawdź port 27960)");
                                                            });
                                                        }
                                                        ui.with_layout(
                                                            egui::Layout::right_to_left(
                                                                egui::Align::Center,
                                                            ),
                                                            |ui| {
                                                                if !srv.is_discovered
                                                                    && ui.small_button("✕").clicked()
                                                                {
                                                                    action =
                                                                        MenuAction::RemoveServer(idx);
                                                                }
                                                                if ui
                                                                    .button("▶ DOŁĄCZ")
                                                                    .clicked()
                                                                {
                                                                    action = MenuAction::JoinServer(
                                                                        srv.address.clone(),
                                                                    );
                                                                }
                                                            },
                                                        );
                                                    });
                                                    ui.separator();
                                                }
                                            });
                                    });

                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    ui.label("Adres (IP:port):");
                                    ui.add(
                                        egui::TextEdit::singleline(new_server_addr)
                                            .desired_width(185.0),
                                    );
                                    if ui.button("+ Dodaj serwer").clicked() {
                                        action = MenuAction::AddServer(new_server_addr.clone());
                                    }
                                    if ui.button("▶ Połącz bezpośrednio").clicked() {
                                        action = MenuAction::JoinServer(new_server_addr.clone());
                                    }
                                });

                                if let Some(err) = mp_error {
                                    ui.add_space(6.0);
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 105, 95),
                                        format!("Błąd połączenia: {err}"),
                                    );
                                }

                                ui.add_space(10.0);
                                ui.small("W trybie Multiplayer edytor map jest zablokowany.");
                                ui.add_space(8.0);
                                if ui
                                    .add_sized([240.0, 28.0], egui::Button::new("←  POWRÓT"))
                                    .clicked()
                                {
                                    action = MenuAction::BackToHome;
                                }
                            }
                            MainMenuPage::HostMatch => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(130, 235, 165),
                                    egui::RichText::new("HOSTUJ GRĘ (LOKALNIE U SIEBIE)")
                                        .size(17.0)
                                        .strong(),
                                );
                                ui.small("Serwer działa na Twoim komputerze dopóki grasz i zamyka się po wyjściu.");
                                ui.add_space(10.0);

                                egui::Frame::none()
                                    .fill(egui::Color32::from_rgba_unmultiplied(10, 11, 16, 205))
                                    .stroke(egui::Stroke::new(
                                        1.0_f32,
                                        egui::Color32::from_rgb(70, 90, 85),
                                    ))
                                    .inner_margin(12.0)
                                    .rounding(4.0)
                                    .show(ui, |ui| {
                                        ui.set_min_width(490.0);
                                        egui::Grid::new("host_match_grid")
                                            .num_columns(2)
                                            .spacing([14.0, 8.0])
                                            .show(ui, |ui| {
                                                ui.label("Nazwa pokoju:");
                                                ui.add(
                                                    egui::TextEdit::singleline(
                                                        &mut host_cfg.server_name,
                                                    )
                                                    .desired_width(240.0),
                                                );
                                                ui.end_row();

                                                ui.label("Mapa:");
                                                egui::ComboBox::from_id_salt("host_map_combo")
                                                    .selected_text(&host_cfg.active_map)
                                                    .width(240.0)
                                                    .show_ui(ui, |ui| {
                                                        for p in maps {
                                                            if let Some(fname) = p
                                                                .file_name()
                                                                .and_then(|s| s.to_str())
                                                            {
                                                                ui.selectable_value(
                                                                    &mut host_cfg.active_map,
                                                                    fname.to_string(),
                                                                    fname,
                                                                );
                                                            }
                                                        }
                                                    });
                                                ui.end_row();

                                                ui.label("Tryb gry:");
                                                ui.horizontal_wrapped(|ui| {
                                                    for mode in net::MatchMode::ALL {
                                                        ui.selectable_value(
                                                            &mut host_cfg.mode,
                                                            mode,
                                                            mode.label(),
                                                        );
                                                    }
                                                });
                                                ui.end_row();

                                                ui.label("Limit fragów:");
                                                ui.add(
                                                    egui::DragValue::new(&mut host_cfg.frag_limit)
                                                        .range(5..=100),
                                                );
                                                ui.end_row();

                                                ui.label("Maks. graczy:");
                                                ui.add(
                                                    egui::DragValue::new(&mut host_cfg.max_players)
                                                        .range(2..=16),
                                                );
                                                ui.end_row();

                                                ui.label("Boty na arenie:");
                                                ui.add(
                                                    egui::DragValue::new(&mut host_cfg.bot_count)
                                                        .range(0..=11),
                                                );
                                                ui.end_row();

                                                ui.label("Port UDP:");
                                                ui.add(
                                                    egui::TextEdit::singleline(host_port_text)
                                                        .desired_width(90.0),
                                                );
                                                ui.end_row();
                                            });
                                        ui.add_space(6.0);
                                        ui.checkbox(
                                            &mut host_cfg.allow_custom_models,
                                            "Zezwól na własne modele 3D graczy",
                                        );
                                        ui.checkbox(
                                            &mut host_cfg.enable_upnp,
                                            "Automatyczne przekierowanie portu UPnP (dla gry przez internet)",
                                        );
                                    });

                                ui.add_space(8.0);
                                ui.small(
                                    "W sieci LAN / ZeroTier / Tailscale serwer pojawi się automatycznie na liście.\nZnajomym z internetu podaj swój adres IP:port (widoczny też po naciśnięciu Esc).",
                                );

                                if let Some(err) = mp_error {
                                    ui.add_space(6.0);
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 105, 95),
                                        format!("Błąd hosta: {err}"),
                                    );
                                }

                                ui.add_space(10.0);
                                if ui
                                    .add_sized([280.0, 36.0], egui::Button::new("▶  URUCHOM SERWER I DOŁĄCZ"))
                                    .clicked()
                                {
                                    action = MenuAction::StartHostedMatch;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add_sized([240.0, 28.0], egui::Button::new("←  POWRÓT DO LISTY"))
                                    .clicked()
                                {
                                    action = MenuAction::OpenServerBrowser;
                                }
                            }
                            MainMenuPage::MapSelect => {
                                ui.colored_label(
                                    egui::Color32::from_rgb(245, 205, 120),
                                    egui::RichText::new("WYBÓR MAPY (assets/levels)")
                                        .size(16.0)
                                        .strong(),
                                );
                                ui.colored_label(
                                    egui::Color32::from_rgb(175, 195, 215),
                                    format!("Poziom trudności: {}", difficulty.label()),
                                );
                                ui.add_space(8.0);

                                ui.allocate_ui_with_layout(
                                    egui::vec2(300.0, 0.0),
                                    egui::Layout::top_down(egui::Align::Min),
                                    |ui| {
                                    egui::Frame::none()
                                        .fill(egui::Color32::from_rgba_unmultiplied(10, 10, 14, 190))
                                        .stroke(egui::Stroke::new(
                                            1.0_f32,
                                            egui::Color32::from_rgb(75, 65, 55),
                                        ))
                                        .inner_margin(8.0)
                                        .rounding(4.0)
                                        .show(ui, |ui| {
                                            ui.set_width(284.0);
                                            egui::ScrollArea::vertical()
                                                .max_height(165.0)
                                                .auto_shrink([false, true])
                                                .show(ui, |ui| {
                                                    ui.with_layout(
                                                        egui::Layout::top_down_justified(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            for map_path in maps {
                                                                let label = map_path
                                                                    .file_stem()
                                                                    .and_then(|s| s.to_str())
                                                                    .unwrap_or("mapa");
                                                                let is_sel =
                                                                    map_path == selected_path;
                                                                if ui
                                                                    .add_sized(
                                                                        [ui.available_width(), 24.0],
                                                                        egui::SelectableLabel::new(
                                                                            is_sel, label,
                                                                        ),
                                                                    )
                                                                    .clicked()
                                                                {
                                                                    action = MenuAction::SelectMap(
                                                                        map_path.clone(),
                                                                    );
                                                                }
                                                            }
                                                        },
                                                    );
                                                });
                                        });
                                });

                                ui.add_space(8.0);
                                let secret_cnt = level
                                    .movers
                                    .iter()
                                    .filter(|m| m.kind == MoverKind::SecretWall)
                                    .count();
                                ui.colored_label(
                                    egui::Color32::from_rgb(220, 225, 235),
                                    egui::RichText::new(&level.name).strong(),
                                );
                                ui.small(format!(
                                    "Bloki: {}  |  Wrogowie: {}  |  Sekrety: {}",
                                    level.blocks.len(),
                                    level.enemies.len(),
                                    secret_cnt
                                ));

                                ui.add_space(12.0);
                                if ui
                                    .add_sized([260.0, 36.0], egui::Button::new("▶  URUCHOM MAPĘ"))
                                    .clicked()
                                {
                                    action = MenuAction::PlaySelected;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add_sized([260.0, 28.0], egui::Button::new("❖  EDYTUJ MAPĘ"))
                                    .clicked()
                                {
                                    action = MenuAction::OpenEditor;
                                }
                                ui.add_space(6.0);
                                if ui
                                    .add_sized([260.0, 28.0], egui::Button::new("←  POWRÓT"))
                                    .clicked()
                                {
                                    action = MenuAction::BackToHome;
                                }
                            }
                        }
                    });
                });
        });

    action
}

fn draw_pause_menu(ctx: &egui::Context, muted: bool) -> MenuAction {
    let mut action = MenuAction::None;
    egui::Area::new(egui::Id::new("pause_menu"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_rgba_unmultiplied(15, 14, 18, 225))
                .stroke(egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(165, 105, 55)))
                .inner_margin(20.0)
                .rounding(6.0)
                .show(ui, |ui| {
                    ui.set_min_width(240.0);
                    ui.vertical_centered(|ui| {
                        ui.heading("PAUZA");
                        ui.add_space(10.0);
                        if ui.add_sized([200.0, 30.0], egui::Button::new("▶ Wznów (Esc)")).clicked() {
                            action = MenuAction::Resume;
                        }
                        if ui.add_sized([200.0, 30.0], egui::Button::new("↺ Restartuj poziom")).clicked() {
                            action = MenuAction::RestartPlay;
                        }
                        if ui.add_sized([200.0, 30.0], egui::Button::new("⚙ Ustawienia")).clicked() {
                            action = MenuAction::OpenSettings;
                        }
                        if ui.add_sized([200.0, 30.0], egui::Button::new("❖ Edytor poziomów (F5)")).clicked() {
                            action = MenuAction::ReturnToEditor;
                        }
                        let mute_txt = if muted { "♫ Włącz dźwięk" } else { "♫ Wycisz dźwięk" };
                        if ui.add_sized([200.0, 28.0], egui::Button::new(mute_txt)).clicked() {
                            action = MenuAction::ToggleMute;
                        }
                        if ui.add_sized([200.0, 28.0], egui::Button::new("☰ Menu główne")).clicked() {
                            action = MenuAction::ReturnToMenu;
                        }
                    });
                });
        });
    action
}

fn draw_mp_pause_menu(
    ctx: &egui::Context,
    muted: bool,
    host_info: Option<&(u16, String, net::HostNetStatus)>,
) -> MenuAction {
    let mut action = MenuAction::None;
    egui::Area::new(egui::Id::new("mp_pause_menu"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_rgba_unmultiplied(15, 14, 18, 228))
                .stroke(egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(95, 185, 245)))
                .inner_margin(20.0)
                .rounding(6.0)
                .show(ui, |ui| {
                    let box_w = if host_info.is_some() { 340.0 } else { 250.0 };
                    ui.set_min_width(box_w);
                    ui.set_max_width(box_w);
                    ui.vertical_centered(|ui| {
                        ui.heading("MULTIPLAYER — PAUZA");
                        ui.small("Edytor poziomów jest zablokowany w trybie sieciowym");
                        if let Some((port, srv_name, net_st)) = host_info {
                            ui.add_space(8.0);
                            egui::Frame::none()
                                .fill(egui::Color32::from_rgba_unmultiplied(24, 34, 42, 210))
                                .stroke(egui::Stroke::new(
                                    1.0_f32,
                                    egui::Color32::from_rgb(80, 175, 225),
                                ))
                                .inner_margin(10.0)
                                .rounding(4.0)
                                .show(ui, |ui| {
                                    ui.set_width(310.0);
                                    ui.vertical_centered(|ui| {
                                        ui.colored_label(
                                            egui::Color32::from_rgb(130, 235, 165),
                                            format!("🖥 Hostujesz lokalnie: {srv_name}"),
                                        );
                                        ui.add_space(3.0);
                                        if let Some(lan) = &net_st.lan_ip {
                                            let addr = format!("{lan}:{port}");
                                            centered_row(ui, "mp_host_lan", |ui| {
                                                ui.small(format!("LAN: {addr}"));
                                                if ui.small_button("📋 Kopiuj").clicked() {
                                                    action = MenuAction::CopyHostAddress(addr);
                                                }
                                            });
                                        }
                                        if let Some(pub_ip) = &net_st.public_ip {
                                            let addr = format!("{pub_ip}:{port}");
                                            centered_row(ui, "mp_host_pub", |ui| {
                                                ui.small(format!("Internet: {addr}"));
                                                if ui.small_button("📋 Kopiuj").clicked() {
                                                    action = MenuAction::CopyHostAddress(addr);
                                                }
                                            });
                                        }
                                        ui.add_space(2.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(format!(
                                                    "UPnP: {}",
                                                    net_st.upnp_status
                                                ))
                                                .small(),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                        }
                        ui.add_space(10.0);
                        if ui.add_sized([230.0, 30.0], egui::Button::new("▶ Wznów (Esc)")).clicked() {
                            action = MenuAction::Resume;
                        }
                        if ui.add_sized([230.0, 30.0], egui::Button::new("⚙ Ustawienia")).clicked() {
                            action = MenuAction::OpenSettings;
                        }
                        let mute_txt = if muted { "♫ Włącz dźwięk" } else { "♫ Wycisz dźwięk" };
                        if ui.add_sized([230.0, 28.0], egui::Button::new(mute_txt)).clicked() {
                            action = MenuAction::ToggleMute;
                        }
                        ui.add_space(6.0);
                        let disc_label = if host_info.is_some() {
                            "✕ Zakończ hostowanie i rozłącz"
                        } else {
                            "✕ Rozłącz (Lista serwerów)"
                        };
                        if ui.add_sized([230.0, 30.0], egui::Button::new(disc_label)).clicked() {
                            action = MenuAction::DisconnectMultiplayer;
                        }
                    });
                });
        });
    action
}

fn draw_mp_hud(
    ctx: &egui::Context,
    mp: &net::MpClient,
    _yaw: f32,
    fps: f32,
    show_scores: bool,
    chat_open: bool,
    chat_input: &mut String,
    chat_submit: &mut Option<String>,
    chat_close: &mut bool,
) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("mp_hud_fx"),
    ));
    let game = &mp.world;

    if game.player.submerged && mp.alive {
        let tint = if game.player.in_swamp {
            egui::Color32::from_rgba_unmultiplied(24, 92, 38, 100)
        } else if game.player.in_toxic {
            egui::Color32::from_rgba_unmultiplied(35, 200, 45, 95)
        } else {
            egui::Color32::from_rgba_unmultiplied(18, 92, 175, 88)
        };
        painter.rect_filled(screen, 0.0, tint);
    }
    if game.quad_timer > 0.0 && mp.alive {
        let pulse = ((ctx.input(|i| i.time) as f32 * 6.0).sin() * 0.5 + 0.5) * 40.0 + 90.0;
        painter.rect_filled(screen, 0.0, egui::Color32::from_rgba_unmultiplied(150, 35, 220, 20));
        painter.rect_stroke(
            screen.shrink(3.0),
            0.0,
            egui::Stroke::new(5.0_f32, egui::Color32::from_rgba_unmultiplied(190, 75, 255, pulse as u8)),
        );
    }
    if game.haste_timer > 0.0 && mp.alive {
        let pulse = ((ctx.input(|i| i.time) as f32 * 8.5).sin() * 0.5 + 0.5) * 35.0 + 75.0;
        painter.rect_stroke(
            screen.shrink(7.0),
            0.0,
            egui::Stroke::new(3.5_f32, egui::Color32::from_rgba_unmultiplied(70, 240, 220, pulse as u8)),
        );
    }
    if game.damage_flash > 0.01 && mp.alive {
        let strength = (game.damage_flash / 0.45).clamp(0.0, 1.0);
        painter.rect_filled(
            screen,
            0.0,
            egui::Color32::from_rgba_unmultiplied(190, 20, 20, (strength * 70.0) as u8),
        );
    }

    match &mp.status {
        net::MpConnStatus::Connecting => {
            egui::Area::new(egui::Id::new("mp_connecting"))
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgba_unmultiplied(14, 16, 24, 235))
                        .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(95, 195, 255)))
                        .inner_margin(20.0)
                        .rounding(6.0)
                        .show(ui, |ui| {
                            ui.heading("Łączenie z serwerem areny...");
                            ui.label(format!("Adres: {}", mp.server_addr));
                            ui.small("Naciśnij Esc aby anulować");
                        });
                });
            return;
        }
        net::MpConnStatus::DownloadingMap { received, total } => {
            let pct = if *total > 0 {
                (*received as f32 / *total as f32 * 100.0).min(100.0)
            } else {
                0.0
            };
            egui::Area::new(egui::Id::new("mp_downloading"))
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .show(ctx, |ui| {
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgba_unmultiplied(14, 16, 24, 235))
                        .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(245, 185, 90)))
                        .inner_margin(20.0)
                        .rounding(6.0)
                        .show(ui, |ui| {
                            ui.heading(format!("Pobieranie mapy: {}", mp.map_name));
                            ui.add(
                                egui::ProgressBar::new((pct / 100.0).clamp(0.0, 1.0))
                                    .text(format!("{received} / {total} B ({pct:.0}%)")),
                            );
                        });
                });
            return;
        }
        net::MpConnStatus::Disconnected(_) | net::MpConnStatus::Ready => {}
    }

    let center = screen.center();
    if mp.alive {
        let len = 8.0_f32;
        let gap = 3.5_f32;
        let col = if game.quad_timer > 0.0 {
            egui::Color32::from_rgb(215, 115, 255)
        } else {
            egui::Color32::from_rgba_unmultiplied(240, 255, 220, 220)
        };
        let stroke = egui::Stroke::new(1.8_f32, col);
        painter.line_segment([egui::pos2(center.x - len, center.y), egui::pos2(center.x - gap, center.y)], stroke);
        painter.line_segment([egui::pos2(center.x + gap, center.y), egui::pos2(center.x + len, center.y)], stroke);
        painter.line_segment([egui::pos2(center.x, center.y - len), egui::pos2(center.x, center.y - gap)], stroke);
        painter.line_segment([egui::pos2(center.x, center.y + gap), egui::pos2(center.x, center.y + len)], stroke);
        if game.hit_marker_timer > 0.0 {
            let alpha = ((game.hit_marker_timer / 0.22).clamp(0.0, 1.0) * 255.0) as u8;
            let hm_col = if game.hit_marker_crit {
                egui::Color32::from_rgba_unmultiplied(255, 70, 55, alpha)
            } else {
                egui::Color32::from_rgba_unmultiplied(255, 240, 120, alpha)
            };
            let hs = egui::Stroke::new(2.2_f32, hm_col);
            let inner = 6.0_f32;
            let outer = 14.0_f32;
            for (dx, dy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                painter.line_segment(
                    [center + egui::vec2(dx * inner, dy * inner), center + egui::vec2(dx * outer, dy * outer)],
                    hs,
                );
            }
        }
    } else {
        painter.rect_filled(screen, 0.0, egui::Color32::from_rgba_unmultiplied(120, 12, 12, 115));
        egui::Area::new(egui::Id::new("mp_death_banner"))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, -40.0))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.colored_label(
                        egui::Color32::from_rgb(255, 110, 95),
                        egui::RichText::new(format!("WYELIMINOWANY PRZEZ: {}", mp.killed_by))
                            .size(22.0)
                            .strong(),
                    );
                    if mp.killed_by_id.is_some() {
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 205, 120),
                            egui::RichText::new("● KILLCAM AKTYWNA").size(13.0).strong(),
                        );
                    }
                    ui.label(
                        egui::RichText::new(format!("Odrodzenie za {:.1}s...", mp.respawn_timer.max(0.0)))
                            .size(16.0),
                    );
                });
            });
    }

    if game.reload_timer > 0.0 && game.reload_total > 0.01 && mp.alive {
        let prog = (1.0 - game.reload_timer / game.reload_total).clamp(0.0, 1.0);
        let bar_w = 180.0_f32;
        let bar_rect = egui::Rect::from_center_size(
            egui::pos2(center.x, screen.max.y - 68.0),
            egui::vec2(bar_w, 8.0),
        );
        painter.rect_filled(bar_rect, 4.0, egui::Color32::from_rgba_unmultiplied(10, 14, 20, 130));
        painter.rect_filled(
            egui::Rect::from_min_size(bar_rect.min, egui::vec2(bar_w * prog, 8.0)),
            4.0,
            egui::Color32::from_rgba_unmultiplied(110, 225, 250, 165),
        );
    }

    // Top-left Arena match bar
    let rem = mp.time_remaining.max(0.0);
    let mins = (rem / 60.0).floor() as u32;
    let secs = rem as u32 % 60;
    egui::Area::new(egui::Id::new("mp_hud_top"))
        .fixed_pos(egui::pos2(12.0, 12.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_black_alpha(160))
                .inner_margin(8.0)
                .rounding(4.0)
                .show(ui, |ui| {
                    let ping_txt = mp
                        .ping_ms
                        .map(|ms| format!("{ms}ms"))
                        .unwrap_or_else(|| "-".to_string());
                    ui.colored_label(
                        egui::Color32::from_rgb(130, 220, 255),
                        format!(
                            "{} | Mapa: {} | Runda {}/{} | {} | CZAS: {:02}:{:02} | FRAGI: {}/{} | PING: {} | {:.0} FPS",
                            mp.match_info.server_name,
                            mp.map_name,
                            mp.current_round,
                            mp.rounds_per_map,
                            mp.match_info.mode.label(),
                            mins,
                            secs,
                            mp.local_frags,
                            mp.frag_limit,
                            ping_txt,
                            fps,
                        ),
                    );
                    ui.small("LPM: Strzał | T: Czat | Tab: Tabela wyników | 1-4: Broń | R: Przeładuj | Shift/Q: Dash | Esc: Pauza");
                    if mp.match_info.mode.is_team_based() {
                        ui.horizontal(|ui| {
                            let my_team_txt = if mp.local_team == 1 {
                                "DRUŻYNA: CZERWONI"
                            } else if mp.local_team == 2 {
                                "DRUŻYNA: NIEBIESCY"
                            } else {
                                "OBSERWATOR"
                            };
                            let my_team_col = if mp.local_team == 1 {
                                egui::Color32::from_rgb(255, 95, 95)
                            } else {
                                egui::Color32::from_rgb(95, 175, 255)
                            };
                            ui.colored_label(my_team_col, egui::RichText::new(my_team_txt).strong());
                            ui.separator();
                            ui.colored_label(
                                egui::Color32::from_rgb(255, 105, 105),
                                egui::RichText::new(format!("CZERWONI: {}", mp.team_scores[0])).strong(),
                            );
                            ui.label("vs");
                            ui.colored_label(
                                egui::Color32::from_rgb(105, 180, 255),
                                egui::RichText::new(format!("NIEBIESCY: {}", mp.team_scores[1])).strong(),
                            );
                            for flag in &mp.flags {
                                if let Some(cid) = flag.carrier_id {
                                    let carrier_name = mp
                                        .remote_players
                                        .iter()
                                        .find(|p| p.id == cid)
                                        .map(|p| p.name.as_str())
                                        .unwrap_or("Gracz");
                                    let ft = if flag.team == 1 { "Czerwona" } else { "Niebieska" };
                                    ui.separator();
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 225, 110),
                                        format!("⚑ Flaga {ft}: {carrier_name}"),
                                    );
                                }
                            }
                        });
                    }
                });
        });

    if let Some((medal, ttl)) = &mp.medal_banner {
        let a = ((*ttl / 0.8).clamp(0.0, 1.0) * 255.0) as u8;
        painter.text(
            egui::pos2(center.x, 96.0),
            egui::Align2::CENTER_CENTER,
            format!("★ {medal} ★"),
            egui::FontId::proportional(24.0),
            egui::Color32::from_rgba_unmultiplied(255, 220, 85, a),
        );
    }

    // Top-right Kill Feed + Announcements
    if !mp.kill_feed.is_empty() || !game.hud_feed.is_empty() {
        egui::Area::new(egui::Id::new("mp_kill_feed"))
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-14.0, 14.0))
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    for (line, ttl) in mp.kill_feed.iter().rev() {
                        let a = ((ttl / 0.8).clamp(0.0, 1.0) * 245.0) as u8;
                        ui.label(
                            egui::RichText::new(line)
                                .size(14.5)
                                .strong()
                                .color(egui::Color32::from_rgba_unmultiplied(255, 165, 95, a)),
                        );
                    }
                    for (msg, ttl) in game.hud_feed.iter().rev() {
                        let a = ((ttl / 0.6).clamp(0.0, 1.0) * 235.0) as u8;
                        ui.label(
                            egui::RichText::new(msg)
                                .size(13.5)
                                .color(egui::Color32::from_rgba_unmultiplied(210, 235, 255, a)),
                        );
                    }
                });
            });
    }

    // Bottom-left MP Chat feed & input (T to open)
    let visible_chat: Vec<&net::ChatLine> = if chat_open {
        mp.chat_history.iter().rev().take(10).collect::<Vec<_>>().into_iter().rev().collect()
    } else {
        mp.chat_history
            .iter()
            .filter(|c| c.ttl > 0.0)
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect()
    };
    if chat_open || !visible_chat.is_empty() {
        egui::Area::new(egui::Id::new("mp_chat_area"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(14.0, -72.0))
            .show(ctx, |ui| {
                let bg_alpha = if chat_open { 205 } else { 125 };
                let stroke = if chat_open {
                    egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(95, 195, 255))
                } else {
                    egui::Stroke::NONE
                };
                egui::Frame::none()
                    .fill(egui::Color32::from_black_alpha(bg_alpha))
                    .stroke(stroke)
                    .inner_margin(8.0)
                    .rounding(5.0)
                    .show(ui, |ui| {
                        ui.set_min_width(360.0);
                        ui.set_max_width(480.0);
                        if visible_chat.is_empty() && chat_open {
                            ui.colored_label(
                                egui::Color32::from_rgb(145, 160, 180),
                                "Brak wiadomości — wpisz tekst i naciśnij Enter",
                            );
                        } else {
                            for line in visible_chat {
                                let alpha = if chat_open {
                                    255
                                } else {
                                    ((line.ttl / 1.2).clamp(0.0, 1.0) * 245.0) as u8
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 4.0;
                                    if line.is_server {
                                        ui.label(
                                            egui::RichText::new(format!("[{}]:", line.sender))
                                                .size(13.5)
                                                .strong()
                                                .color(egui::Color32::from_rgba_unmultiplied(255, 210, 90, alpha)),
                                        );
                                    } else {
                                        let rgb = net::player_color_rgb(line.color_idx.unwrap_or(1));
                                        ui.label(
                                            egui::RichText::new(format!("{}:", line.sender))
                                                .size(13.5)
                                                .strong()
                                                .color(egui::Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], alpha)),
                                        );
                                    }
                                    ui.label(
                                        egui::RichText::new(&line.text)
                                            .size(13.5)
                                            .color(egui::Color32::from_rgba_unmultiplied(235, 240, 248, alpha)),
                                    );
                                });
                            }
                        }
                        if chat_open {
                            ui.add_space(4.0);
                            let resp = ui.add(
                                egui::TextEdit::singleline(chat_input)
                                    .char_limit(180)
                                    .desired_width(450.0)
                                    .hint_text("Napisz wiadomość... (Enter = wyślij, Esc = anuluj)"),
                            );
                            if !resp.has_focus() {
                                resp.request_focus();
                            }
                            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                let trimmed = chat_input.trim().to_string();
                                if !trimmed.is_empty() {
                                    *chat_submit = Some(trimmed);
                                }
                                *chat_close = true;
                            }
                        }
                    });
            });
    }

    // Bottom status bar (HP / AP / Ammo / Dash)
    egui::Area::new(egui::Id::new("mp_hud_bottom"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(14.0, -14.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_black_alpha(170))
                .inner_margin(10.0)
                .rounding(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(235, 75, 65),
                            egui::RichText::new(format!("HP: {}", game.hp)).size(22.0).strong(),
                        );
                        ui.separator();
                        ui.colored_label(
                            egui::Color32::from_rgb(80, 185, 245),
                            egui::RichText::new(format!("AP: {}", game.armor)).size(22.0).strong(),
                        );
                        ui.separator();
                        let (clip, max_clip, reserve) = game.weapon_ammo_counts(game.weapon);
                        let ammo_txt = if mp.match_info.mode == net::MatchMode::Instagib {
                            "INSTAGIB RAIL: INF".to_string()
                        } else {
                            format!("{}: {clip}/{max_clip} | {reserve}", game.weapon.label())
                        };
                        ui.colored_label(
                            egui::Color32::from_rgb(245, 210, 80),
                            egui::RichText::new(ammo_txt).size(19.0).strong(),
                        );
                    });
                });
        });

    if mp.match_info.mode != net::MatchMode::Instagib {
        egui::Area::new(egui::Id::new("mp_hud_weapons"))
            .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-14.0, -14.0))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(egui::Color32::from_black_alpha(175))
                    .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(90, 145, 195)))
                    .inner_margin(8.0)
                    .rounding(4.0)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for (slot, wk) in [
                                ("1", WeaponKind::Shotgun),
                                ("2", WeaponKind::Nailgun),
                                ("3", WeaponKind::RocketLauncher),
                                ("4", WeaponKind::Railgun),
                            ] {
                                let unlocked = game.unlocked_weapons[wk.index()];
                                let (c, _mc, res) = game.weapon_ammo_counts(wk);
                                let active = game.weapon == wk;
                                let txt_col = if active {
                                    egui::Color32::from_rgb(255, 220, 95)
                                } else if unlocked {
                                    egui::Color32::from_rgb(155, 165, 180)
                                } else {
                                    egui::Color32::from_rgb(80, 84, 94)
                                };
                                let bg = if active {
                                    egui::Color32::from_rgba_unmultiplied(150, 95, 35, 110)
                                } else {
                                    egui::Color32::TRANSPARENT
                                };
                                let lbl = if unlocked {
                                    format!("[{slot}] {} ({c}/{res})", wk.label())
                                } else {
                                    format!("[{slot}] {} (BRAK)", wk.label())
                                };
                                egui::Frame::none()
                                    .fill(bg)
                                    .inner_margin(5.0)
                                    .rounding(3.0)
                                    .show(ui, |ui| {
                                        ui.colored_label(
                                            txt_col,
                                            egui::RichText::new(lbl).size(13.0),
                                        );
                                    });
                            }
                        });
                    });
            });
    }

    // Scoreboard on [Tab] or Match Intermission
    if show_scores || mp.match_state == net::MatchState::Intermission {
        let mut sorted = mp.remote_players.clone();
        sorted.sort_by(|a, b| b.frags.cmp(&a.frags).then(a.deaths.cmp(&b.deaths)));
        egui::Area::new(egui::Id::new("mp_scoreboard"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(egui::Color32::from_rgba_unmultiplied(12, 14, 22, 236))
                    .stroke(egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(245, 185, 90)))
                    .inner_margin(20.0)
                    .rounding(8.0)
                    .show(ui, |ui| {
                        ui.set_min_width(540.0);
                        ui.vertical_centered(|ui| {
                            let hdr = if mp.match_state == net::MatchState::Intermission {
                                format!("KONIEC RUNDY — NASTĘPNA ZA {:.0}s", mp.time_remaining.max(0.0))
                            } else {
                                mp.match_info.server_name.clone()
                            };
                            ui.colored_label(
                                egui::Color32::from_rgb(245, 200, 100),
                                egui::RichText::new(hdr).size(19.0).strong(),
                            );
                            if !mp.match_info.motd.trim().is_empty() {
                                ui.colored_label(
                                    egui::Color32::from_rgb(175, 190, 215),
                                    egui::RichText::new(&mp.match_info.motd).size(12.5),
                                );
                            }
                            ui.add_space(4.0);
                            let ping_str = mp
                                .ping_ms
                                .map(|ms| format!("{ms} ms"))
                                .unwrap_or_else(|| "...".to_string());
                            ui.small(format!(
                                "Serwer: {}  |  Mapa: {} ({})  |  Runda: {}/{}  |  Tryb: {}",
                                mp.server_addr,
                                mp.map_name,
                                mp.map_file,
                                mp.current_round,
                                mp.rounds_per_map,
                                mp.match_info.mode.label()
                            ));
                            ui.small(format!(
                                "Gracze: {}/{}  |  Limit fragów: {}  |  Custom modele: {}  |  Twój ping: {}",
                                sorted.len(),
                                mp.match_info.max_players,
                                mp.frag_limit,
                                if mp.match_info.allow_custom_models { "TAK" } else { "NIE" },
                                ping_str
                            ));
                            if mp.match_info.mode.is_team_based() {
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 95, 95),
                                        egui::RichText::new(format!("CZERWONI: {}", mp.team_scores[0]))
                                            .size(16.0)
                                            .strong(),
                                    );
                                    ui.label("  —  ");
                                    ui.colored_label(
                                        egui::Color32::from_rgb(95, 175, 255),
                                        egui::RichText::new(format!("NIEBIESCY: {}", mp.team_scores[1]))
                                            .size(16.0)
                                            .strong(),
                                    );
                                });
                            }
                        });
                        ui.add_space(10.0);
                        ui.separator();
                        ui.add_space(6.0);
                        egui::Grid::new("mp_score_grid")
                            .num_columns(5)
                            .spacing([26.0, 7.0])
                            .show(ui, |ui| {
                                ui.strong("Gracz");
                                ui.strong("Fragi");
                                ui.strong("Zgony");
                                ui.strong("Ping");
                                ui.strong("Status");
                                ui.end_row();
                                for rp in &sorted {
                                    let col = if mp.match_info.mode.is_team_based() {
                                        if rp.team == 1 {
                                            egui::Color32::from_rgb(255, 100, 100)
                                        } else {
                                            egui::Color32::from_rgb(100, 180, 255)
                                        }
                                    } else {
                                        let rgb = net::player_color_rgb(rp.color_idx);
                                        egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2])
                                    };
                                    let self_tag = if rp.id == mp.player_id { " (Ty)" } else { "" };
                                    let bot_tag = if rp.is_bot { " [BOT]" } else { "" };
                                    ui.colored_label(
                                        col,
                                        format!("● {}{}{}", rp.name, bot_tag, self_tag),
                                    );
                                    ui.strong(format!("{}", rp.frags));
                                    ui.label(format!("{}", rp.deaths));
                                    let p_val = if rp.id == mp.player_id {
                                        mp.ping_ms.unwrap_or(rp.ping_ms)
                                    } else {
                                        rp.ping_ms
                                    };
                                    let p_col = if rp.is_bot || p_val == 0 {
                                        egui::Color32::from_rgb(150, 160, 175)
                                    } else if p_val <= 55 {
                                        egui::Color32::from_rgb(100, 235, 140)
                                    } else if p_val <= 125 {
                                        egui::Color32::from_rgb(245, 200, 85)
                                    } else {
                                        egui::Color32::from_rgb(245, 95, 90)
                                    };
                                    let p_txt = if rp.is_bot {
                                        "BOT".to_string()
                                    } else if p_val > 0 {
                                        format!("{p_val} ms")
                                    } else {
                                        "-".to_string()
                                    };
                                    ui.colored_label(p_col, p_txt);
                                    ui.small(if rp.alive { "Na arenie" } else { "Odrodzenie" });
                                    ui.end_row();
                                }
                            });
                        if mp.match_state == net::MatchState::Intermission && !mp.vote_options.is_empty() {
                            ui.add_space(12.0);
                            ui.separator();
                            ui.add_space(6.0);
                            ui.vertical_centered(|ui| {
                                ui.colored_label(
                                    egui::Color32::from_rgb(245, 205, 105),
                                    egui::RichText::new("GŁOSOWANIE NA NASTĘPNĄ MAPĘ ([1–3] lub kliknij):").strong(),
                                );
                                ui.add_space(6.0);
                                ui.horizontal_wrapped(|ui| {
                                    for (vi, opt) in mp.vote_options.iter().enumerate() {
                                        let picked = mp.my_vote == Some(vi as u8);
                                        let lbl = format!("[{}] {} ({} gł.)", vi + 1, opt.map_name, opt.votes);
                                        let btn = egui::Button::new(
                                            egui::RichText::new(lbl).color(if picked {
                                                egui::Color32::from_rgb(95, 245, 145)
                                            } else {
                                                egui::Color32::from_rgb(235, 240, 250)
                                            }),
                                        );
                                        if ui.add_sized([165.0, 30.0], btn).clicked() {
                                            mp.send_vote_map(vi as u8);
                                        }
                                    }
                                });
                            });
                        }
                    });
            });
    }
}

fn draw_settings_menu(ctx: &egui::Context, settings: &mut GameSettings) -> MenuAction {
    let mut action = MenuAction::None;
    egui::Area::new(egui::Id::new("settings_menu"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_rgba_unmultiplied(15, 15, 22, 240))
                .stroke(egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(130, 185, 235)))
                .inner_margin(24.0)
                .rounding(8.0)
                .show(ui, |ui| {
                    ui.set_min_width(390.0);
                    ui.vertical_centered(|ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(145, 210, 255),
                            egui::RichText::new("⚙  USTAWIENIA").size(22.0).strong(),
                        );
                    });
                    ui.add_space(12.0);

                    egui::Grid::new("settings_grid")
                        .num_columns(2)
                        .spacing([18.0, 12.0])
                        .show(ui, |ui| {
                            ui.label("Czułość myszy:");
                            let mut sens_scale = settings.mouse_sensitivity / 0.0024;
                            if ui
                                .add(
                                    egui::Slider::new(&mut sens_scale, 0.25..=3.2)
                                        .step_by(0.05)
                                        .suffix("x"),
                                )
                                .changed()
                            {
                                settings.mouse_sensitivity = sens_scale * 0.0024;
                            }
                            ui.end_row();

                            ui.label("Pole widzenia (FOV):");
                            ui.add(
                                egui::Slider::new(&mut settings.fov_deg, 65.0..=105.0)
                                    .step_by(1.0)
                                    .suffix("°"),
                            );
                            ui.end_row();

                            ui.label("Głośność dźwięku:");
                            let mut vol_pct = settings.master_volume * 100.0;
                            if ui
                                .add(
                                    egui::Slider::new(&mut vol_pct, 0.0..=100.0)
                                        .step_by(1.0)
                                        .suffix("%"),
                                )
                                .changed()
                            {
                                settings.master_volume = (vol_pct / 100.0).clamp(0.0, 1.0);
                            }
                            ui.end_row();

                            ui.label("Wycisz audio:");
                            ui.checkbox(&mut settings.muted, "Wycisz efekty dźwiękowe");
                            ui.end_row();

                            ui.label("Obraz retro:");
                            ui.checkbox(&mut settings.dither, "Dithering 5-bit (Quake / PS1)");
                            ui.end_row();

                            ui.label("Poziom trudności:");
                            ui.horizontal(|ui| {
                                for diff in Difficulty::ALL {
                                    let sel = settings.difficulty == diff;
                                    if ui.selectable_label(sel, diff.label()).clicked() {
                                        settings.difficulty = diff;
                                    }
                                }
                            });
                            ui.end_row();
                        });

                    let diff_desc = match settings.difficulty {
                        Difficulty::Easy => "Łatwy: słabsi wrogowie (0.75x HP, 0.65x dmg)",
                        Difficulty::Normal => "Normalny: standardowy balans areny (1.0x)",
                        Difficulty::Nightmare => {
                            "Koszmar: twardzi i szybcy wrogowie (1.45x HP, 1.4x dmg)"
                        }
                    };
                    ui.add_space(8.0);
                    ui.small(diff_desc);
                    ui.small("Zmiana poziomu trudności obowiązuje od startu / restartu mapy.");
                    ui.add_space(16.0);

                    ui.vertical_centered(|ui| {
                        if ui
                            .add_sized([240.0, 32.0], egui::Button::new("←  Zapisz i wróć [Esc]"))
                            .clicked()
                        {
                            action = MenuAction::CloseSettings;
                        }
                    });
                });
        });
    action
}

fn draw_level_complete_menu(ctx: &egui::Context, sum: &LevelSummary) -> MenuAction {
    let mut action = MenuAction::None;
    let mins = (sum.elapsed / 60.0).floor() as u32;
    let secs = sum.elapsed - (mins as f32 * 60.0);
    let kill_pct = if sum.total_enemies == 0 {
        100
    } else {
        ((sum.kills as f32 / sum.total_enemies as f32) * 100.0).round() as u32
    };
    let grade_col = match sum.grade {
        'S' => egui::Color32::from_rgb(255, 220, 75),
        'A' => egui::Color32::from_rgb(100, 240, 180),
        'B' => egui::Color32::from_rgb(110, 195, 255),
        _ => egui::Color32::from_rgb(220, 145, 110),
    };

    egui::Area::new(egui::Id::new("level_complete_menu"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_rgba_unmultiplied(12, 13, 20, 238))
                .stroke(egui::Stroke::new(2.2_f32, grade_col))
                .inner_margin(24.0)
                .rounding(8.0)
                .show(ui, |ui| {
                    ui.set_min_width(340.0);
                    ui.vertical_centered(|ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(130, 225, 255),
                            egui::RichText::new("POZIOM UKOŃCZONY!").size(24.0).strong(),
                        );
                        ui.label(egui::RichText::new(&sum.level_name).size(17.0));
                        ui.add_space(10.0);
                        ui.colored_label(
                            grade_col,
                            egui::RichText::new(format!("OCENA: {}", sum.grade))
                                .size(38.0)
                                .strong(),
                        );
                        ui.add_space(10.0);
                        egui::Grid::new("summary_stats_grid")
                            .num_columns(2)
                            .spacing([24.0, 6.0])
                            .show(ui, |ui| {
                                ui.label("Czas przejścia:");
                                ui.strong(format!("{mins:02}:{secs:04.1}"));
                                ui.end_row();
                                ui.label("Wrogowie:");
                                ui.strong(format!("{} / {} ({kill_pct}%)", sum.kills, sum.total_enemies));
                                ui.end_row();
                                if sum.total_crates > 0 {
                                    ui.label("Zniszczone skrzynki/beczki:");
                                    ui.strong(format!("{} / {}", sum.crates_broken, sum.total_crates));
                                    ui.end_row();
                                }
                                if sum.total_secrets > 0 {
                                    ui.label("Odkryte sekrety:");
                                    ui.colored_label(
                                        egui::Color32::from_rgb(255, 220, 100),
                                        egui::RichText::new(format!(
                                            "{} / {}",
                                            sum.secrets_found, sum.total_secrets
                                        ))
                                        .strong(),
                                    );
                                    ui.end_row();
                                }
                            });
                        ui.add_space(16.0);
                        if ui
                            .add_sized(
                                [250.0, 34.0],
                                egui::Button::new(format!("▶ Następny poziom: {} [Enter]", sum.next_map)),
                            )
                            .clicked()
                        {
                            action = MenuAction::ProceedNextLevel;
                        }
                        if ui
                            .add_sized([250.0, 28.0], egui::Button::new("↺ Powtórz ten poziom [R]"))
                            .clicked()
                        {
                            action = MenuAction::RestartPlay;
                        }
                        if ui
                            .add_sized([250.0, 28.0], egui::Button::new("❖ Wróć do Edytora [F5]"))
                            .clicked()
                        {
                            action = MenuAction::ReturnToEditor;
                        }
                        if ui
                            .add_sized([250.0, 28.0], egui::Button::new("☰ Menu główne"))
                            .clicked()
                        {
                            action = MenuAction::ReturnToMenu;
                        }
                    });
                });
        });
    action
}

fn draw_play_hud(
    ctx: &egui::Context,
    game: &GameWorld,
    level: &Level,
    yaw: f32,
    fps: f32,
    _offscreen_dims: (u32, u32),
    transition_banner: Option<&str>,
) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Middle,
        egui::Id::new("crosshair"),
    ));

    // Underwater / swamp / toxic slime submerged screen tint
    if game.player.submerged && !game.is_dead() {
        let tint = if game.player.in_swamp {
            egui::Color32::from_rgba_unmultiplied(24, 92, 38, 100)
        } else if game.player.in_toxic {
            egui::Color32::from_rgba_unmultiplied(35, 200, 45, 95)
        } else {
            egui::Color32::from_rgba_unmultiplied(18, 92, 175, 88)
        };
        painter.rect_filled(screen, 0.0, tint);
    }

    // Powerup screen FX (Quad Damage violet aura / Haste cyan-gold aura)
    if game.quad_timer > 0.0 && !game.is_dead() {
        let pulse = ((ctx.input(|i| i.time) as f32 * 6.0).sin() * 0.5 + 0.5) * 40.0 + 90.0;
        painter.rect_filled(
            screen,
            0.0,
            egui::Color32::from_rgba_unmultiplied(150, 35, 220, 22),
        );
        painter.rect_stroke(
            screen.shrink(3.0),
            0.0,
            egui::Stroke::new(6.0_f32, egui::Color32::from_rgba_unmultiplied(190, 75, 255, pulse as u8)),
        );
    }
    if game.haste_timer > 0.0 && !game.is_dead() {
        let pulse = ((ctx.input(|i| i.time) as f32 * 8.5).sin() * 0.5 + 0.5) * 35.0 + 75.0;
        painter.rect_stroke(
            screen.shrink(8.0),
            0.0,
            egui::Stroke::new(4.0_f32, egui::Color32::from_rgba_unmultiplied(70, 240, 220, pulse as u8)),
        );
    }

    // Red damage vignette flash + low-HP pulsing border
    if game.hp <= 25 && !game.is_dead() {
        let pulse = ((ctx.input(|i| i.time) as f32 * 5.5).sin() * 0.5 + 0.5) * 45.0 + 18.0;
        painter.rect_stroke(
            screen.shrink(3.0),
            0.0,
            egui::Stroke::new(6.0_f32, egui::Color32::from_rgba_unmultiplied(210, 20, 20, pulse as u8)),
        );
    }
    if game.damage_flash > 0.01 && !game.is_dead() {
        let strength = (game.damage_flash / 0.45).clamp(0.0, 1.0);
        let fill_alpha = (strength * 75.0) as u8;
        let edge_alpha = (strength * 195.0) as u8;
        painter.rect_filled(
            screen,
            0.0,
            egui::Color32::from_rgba_unmultiplied(190, 20, 20, fill_alpha),
        );
        painter.rect_stroke(
            screen.shrink(3.0),
            0.0,
            egui::Stroke::new(
                10.0_f32 + strength * 8.0,
                egui::Color32::from_rgba_unmultiplied(235, 32, 32, edge_alpha),
            ),
        );
    }

    if game.is_dead() {
        // Dramatic crimson-to-black overlay fading out the 3D scene so the background is barely visible
        let fade = (game.death_timer * 2.2).clamp(0.15, 1.0);
        let center_col = egui::Color32::from_rgba_unmultiplied(
            125,
            10,
            12,
            (215.0 * fade) as u8,
        );
        let edge_col = egui::Color32::from_rgba_unmultiplied(
            5,
            1,
            2,
            (246.0 * fade) as u8,
        );

        let mut mesh = egui::Mesh::default();
        let c = screen.center();
        let corners = [
            screen.left_top(),
            screen.right_top(),
            screen.right_bottom(),
            screen.left_bottom(),
        ];
        for p in corners {
            mesh.colored_vertex(p, edge_col);
        }
        mesh.colored_vertex(c, center_col);
        for i in 0..4u32 {
            mesh.add_triangle(4, i, (i + 1) % 4);
        }
        painter.add(egui::Shape::mesh(mesh));

        // Subtle dark crimson frame + big bold death title
        let title_font = egui::FontId::proportional(76.0);
        painter.text(
            c + egui::vec2(3.0, -34.0),
            egui::Align2::CENTER_CENTER,
            "POLEGŁEŚ",
            title_font.clone(),
            egui::Color32::from_rgba_unmultiplied(0, 0, 0, (240.0 * fade) as u8),
        );
        painter.text(
            c + egui::vec2(0.0, -37.0),
            egui::Align2::CENTER_CENTER,
            "POLEGŁEŚ",
            title_font,
            egui::Color32::from_rgba_unmultiplied(235, 38, 38, (255.0 * fade) as u8),
        );

        painter.text(
            c + egui::vec2(0.0, 26.0),
            egui::Align2::CENTER_CENTER,
            format!("Zabójstwa: {} / {}", game.kills, game.total_enemies),
            egui::FontId::proportional(22.0),
            egui::Color32::from_rgba_unmultiplied(220, 145, 145, (235.0 * fade) as u8),
        );
        painter.text(
            c + egui::vec2(0.0, 64.0),
            egui::Align2::CENTER_CENTER,
            "[R] Spróbuj ponownie     |     [Esc] Menu / Pauza",
            egui::FontId::proportional(19.0),
            egui::Color32::from_rgba_unmultiplied(200, 170, 170, (220.0 * fade) as u8),
        );
        return;
    }

    // Center crosshair
    let center = screen.center();
    let stroke = egui::Stroke::new(2.0_f32, egui::Color32::from_rgba_unmultiplied(240, 220, 140, 210));
    painter.line_segment(
        [center - egui::vec2(7.0, 0.0), center - egui::vec2(2.0, 0.0)],
        stroke,
    );
    painter.line_segment(
        [center + egui::vec2(2.0, 0.0), center + egui::vec2(7.0, 0.0)],
        stroke,
    );
    painter.line_segment(
        [center - egui::vec2(0.0, 7.0), center - egui::vec2(0.0, 2.0)],
        stroke,
    );
    painter.line_segment(
        [center + egui::vec2(0.0, 2.0), center + egui::vec2(0.0, 7.0)],
        stroke,
    );
    if game.hit_marker_timer > 0.0 {
        let hm_alpha = ((game.hit_marker_timer / 0.16).clamp(0.0, 1.0) * 235.0) as u8;
        let (inner, outer, hm_col, hm_thick) = if game.hit_marker_crit {
            (
                6.0_f32,
                14.0_f32,
                egui::Color32::from_rgba_unmultiplied(255, 195, 65, hm_alpha),
                2.4_f32,
            )
        } else {
            (
                5.0_f32,
                11.0_f32,
                egui::Color32::from_rgba_unmultiplied(245, 245, 250, hm_alpha),
                1.8_f32,
            )
        };
        let hm_stroke = egui::Stroke::new(hm_thick, hm_col);
        for (sx, sy) in [(-1.0_f32, -1.0_f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            painter.line_segment(
                [
                    center + egui::vec2(sx * inner, sy * inner),
                    center + egui::vec2(sx * outer, sy * outer),
                ],
                hm_stroke,
            );
        }
    }
    if game.reload_timer > 0.0 && game.reload_total > 0.001 {
        let prog = (1.0 - game.reload_timer / game.reload_total).clamp(0.0, 1.0);
        let bar_w = 210.0_f32;
        let bar_pos = egui::pos2(center.x, screen.bottom() - 26.0);
        let bar_rect = egui::Rect::from_center_size(bar_pos, egui::vec2(bar_w, 8.0));
        painter.rect_filled(bar_rect, 4.0, egui::Color32::from_black_alpha(95));
        painter.rect_stroke(
            bar_rect,
            4.0,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(150, 215, 245, 110)),
        );
        let fill_rect = egui::Rect::from_min_size(bar_rect.min, egui::vec2(bar_w * prog, 8.0));
        painter.rect_filled(
            fill_rect,
            4.0,
            egui::Color32::from_rgba_unmultiplied(110, 225, 250, 165),
        );
    }

    if let Some(banner_text) = transition_banner {
        painter.text(
            egui::pos2(center.x, 90.0),
            egui::Align2::CENTER_CENTER,
            banner_text,
            egui::FontId::proportional(28.0),
            egui::Color32::from_rgb(125, 225, 255),
        );
    }
    if let Some((medal, ttl)) = &game.medal_banner {
        let a = ((*ttl / 0.8).clamp(0.0, 1.0) * 255.0) as u8;
        painter.text(
            egui::pos2(center.x, 126.0),
            egui::Align2::CENTER_CENTER,
            format!("★ {medal} ★"),
            egui::FontId::proportional(23.0),
            egui::Color32::from_rgba_unmultiplied(255, 220, 85, a),
        );
    }

    let state_tag = if game.player.submerged {
        if game.player.in_swamp {
            "BAGNO"
        } else if game.player.in_toxic {
            "TOKSYNY"
        } else {
            "NURKOWANIE"
        }
    } else if game.player.in_water {
        if game.player.in_swamp {
            "BAGNO"
        } else if game.player.in_toxic {
            "TOKSYNY"
        } else {
            "WODA"
        }
    } else if game.player.sliding {
        "SLIDE"
    } else if game.player.crouching {
        "CROUCH"
    } else if game.player.grounded {
        "GND"
    } else {
        "AIR"
    };

    // Top-left telemetry
    egui::Area::new(egui::Id::new("play_hud_top"))
        .fixed_pos(egui::pos2(12.0, 12.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_black_alpha(150))
                .inner_margin(8.0)
                .rounding(4.0)
                .show(ui, |ui| {
                    let t = game.elapsed_time();
                    let mins = (t / 60.0).floor() as u32;
                    let secs = t - (mins as f32 * 60.0);
                    let flash_txt = if game.flashlight_on { "ON" } else { "OFF" };
                    let secret_seg = if game.total_secrets > 0 {
                        format!("  |  SEKRETY: {}/{}", game.secrets_found, game.total_secrets)
                    } else {
                        String::new()
                    };
                    ui.colored_label(
                        egui::Color32::from_rgb(245, 200, 100),
                        format!(
                            "SPEED: {:.1} ({})  |  KILLS: {}/{}{}  |  CZAS: {:02}:{:04.1}  |  LATARKA [L]: {}  |  {:.0} FPS",
                            game.player.horizontal_speed(),
                            state_tag,
                            game.kills,
                            game.total_enemies,
                            secret_seg,
                            mins,
                            secs,
                            flash_txt,
                            fps,
                        ),
                    );
                    let swim_hint = if game.player.in_water {
                        " | Space/Ctrl: Pływaj"
                    } else {
                        ""
                    };
                    ui.small(format!(
                        "LPM: Strzał | E: Użyj/Sekret | R: Przeładuj | Shift/Q: Dash | L: Latarka | 1-4: Broń{swim_hint} | F5: Edytor"
                    ));
                    if game.quad_timer > 0.0 || game.haste_timer > 0.0 || game.keys.iter().any(|&k| k) {
                        ui.horizontal(|ui| {
                            if game.quad_timer > 0.0 {
                                ui.colored_label(
                                    egui::Color32::from_rgb(215, 115, 255),
                                    egui::RichText::new(format!("❖ QUAD 4× {:.1}s", game.quad_timer)).strong(),
                                );
                            }
                            if game.haste_timer > 0.0 {
                                ui.colored_label(
                                    egui::Color32::from_rgb(80, 245, 225),
                                    egui::RichText::new(format!("⚡ HASTE {:.1}s", game.haste_timer)).strong(),
                                );
                            }
                            for k in crate::level::KeyColor::ALL {
                                if game.keys[k.index()] {
                                    let [r, g, b] = k.rgb();
                                    ui.colored_label(
                                        egui::Color32::from_rgb(r, g, b),
                                        egui::RichText::new(format!("★ Klucz: {}", k.label())).strong(),
                                    );
                                }
                            }
                        });
                    }
                });
        });

    // Top-center compass & portal/enemy radar indicator
    let deg = yaw.to_degrees().rem_euclid(360.0);
    let cardinal = match ((deg + 22.5) / 45.0).floor() as i32 % 8 {
        0 => "N",
        1 => "NE",
        2 => "E",
        3 => "SE",
        4 => "S",
        5 => "SW",
        6 => "W",
        _ => "NW",
    };
    let portal_hint = level
        .exits
        .iter()
        .map(|ex| {
            let ec = Vec3::new(
                (ex.min[0] + ex.max[0]) * 0.5,
                0.0,
                (ex.min[2] + ex.max[2]) * 0.5,
            );
            let p = Vec3::new(game.player.center.x, 0.0, game.player.center.z);
            let to_e = ec - p;
            let dist = to_e.length();
            let fwd = Vec3::new(yaw.sin(), 0.0, -yaw.cos());
            let right = Vec3::new(yaw.cos(), 0.0, yaw.sin());
            let f = fwd.dot(to_e);
            let r = right.dot(to_e);
            let arrow = if f.abs() > r.abs() {
                if f >= 0.0 { "↑" } else { "↓" }
            } else if r >= 0.0 {
                "→"
            } else {
                "←"
            };
            (dist, format!("Portal {arrow} {:.0}m", dist))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, s)| s);

    egui::Area::new(egui::Id::new("play_hud_compass"))
        .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 12.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_black_alpha(150))
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(95, 115, 145)))
                .inner_margin(egui::Margin::symmetric(10.0, 5.0))
                .rounding(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        // Crisp vector compass dial with live rotating North needle
                        let (crect, _) = ui.allocate_exact_size(egui::vec2(18.0, 18.0), egui::Sense::hover());
                        let cp = crect.center();
                        let cpainter = ui.painter();
                        cpainter.circle_stroke(crect.center(), 7.5, egui::Stroke::new(1.4_f32, egui::Color32::from_rgb(160, 210, 255)));
                        let na = -yaw - std::f32::consts::FRAC_PI_2;
                        let ntip = cp + egui::vec2(na.cos(), na.sin()) * 6.0;
                        let stip = cp - egui::vec2(na.cos(), na.sin()) * 4.5;
                        cpainter.line_segment([cp, ntip], egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(245, 85, 75)));
                        cpainter.line_segment([cp, stip], egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(190, 200, 220)));

                        ui.colored_label(
                            egui::Color32::from_rgb(185, 225, 255),
                            egui::RichText::new(cardinal).strong(),
                        );
                        if let Some(ph) = &portal_hint {
                            ui.separator();
                            let (prect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                            let pp = prect.center();
                            ui.painter().circle_stroke(pp, 5.5, egui::Stroke::new(1.6_f32, egui::Color32::from_rgb(90, 235, 255)));
                            ui.painter().circle_filled(pp, 2.2, egui::Color32::from_rgb(190, 120, 255));
                            ui.colored_label(egui::Color32::from_rgb(120, 235, 255), ph);
                        }
                        let alive = game.enemies.iter().filter(|e| e.alive).count();
                        if alive > 0 {
                            ui.separator();
                            let (erect, _) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::hover());
                            let ep = erect.center();
                            let epainter = ui.painter();
                            let ecol = egui::Color32::from_rgb(255, 110, 95);
                            epainter.circle_stroke(ep, 5.0, egui::Stroke::new(1.4_f32, ecol));
                            epainter.line_segment([ep - egui::vec2(6.5, 0.0), ep + egui::vec2(6.5, 0.0)], egui::Stroke::new(1.2_f32, ecol));
                            epainter.line_segment([ep - egui::vec2(0.0, 6.5), ep + egui::vec2(0.0, 6.5)], egui::Stroke::new(1.2_f32, ecol));
                            ui.colored_label(
                                egui::Color32::from_rgb(255, 140, 115),
                                format!("{alive}"),
                            );
                        }
                    });
                });
        });

    // Bottom-left Quake status bar (HP / Armor / Ammo)
    egui::Area::new(egui::Id::new("play_hud_bottom"))
        .anchor(egui::Align2::LEFT_BOTTOM, egui::vec2(12.0, -12.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_black_alpha(175))
                .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(130, 90, 50)))
                .inner_margin(10.0)
                .rounding(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let hp_col = if game.hp > 35 {
                            egui::Color32::from_rgb(235, 75, 65)
                        } else {
                            egui::Color32::from_rgb(255, 35, 35)
                        };
                        ui.colored_label(
                            hp_col,
                            egui::RichText::new(format!("HP: {}", game.hp)).size(22.0).strong(),
                        );
                        ui.separator();
                        ui.colored_label(
                            egui::Color32::from_rgb(80, 185, 245),
                            egui::RichText::new(format!("AP: {}", game.armor)).size(22.0).strong(),
                        );
                        ui.separator();
                        let (clip, max_clip, reserve) = game.weapon_ammo_counts(game.weapon);
                        let ammo_col = if game.reload_timer > 0.0 {
                            egui::Color32::from_rgb(120, 230, 255)
                        } else if clip == 0 {
                            egui::Color32::from_rgb(255, 95, 85)
                        } else {
                            egui::Color32::from_rgb(245, 210, 80)
                        };
                        let ammo_str = format!("{}: {clip}/{max_clip} | {reserve}", game.weapon.label());
                        ui.colored_label(
                            ammo_col,
                            egui::RichText::new(ammo_str)
                                .size(20.0)
                                .strong(),
                        );
                        ui.separator();
        let dash_ready = game.dash_cooldown <= 0.0;
        let dash_col = if dash_ready {
            egui::Color32::from_rgb(115, 245, 210)
        } else {
            egui::Color32::from_rgb(120, 140, 150)
        };
        let (drect, _) = ui.allocate_exact_size(egui::vec2(12.0, 16.0), egui::Sense::hover());
        let dc = drect.center();
        let bolt = [
            dc + egui::vec2(1.5, -6.5),
            dc + egui::vec2(-3.5, 0.5),
            dc + egui::vec2(0.5, 0.5),
            dc + egui::vec2(-1.5, 6.5),
            dc + egui::vec2(3.5, -0.5),
            dc + egui::vec2(-0.5, -0.5),
        ];
        ui.painter().add(egui::Shape::line(
            bolt.to_vec(),
            egui::Stroke::new(1.6_f32, dash_col),
        ));
        let dash_txt = if dash_ready {
            "DASH [Shift]".to_string()
        } else {
            format!("{:.1}s", game.dash_cooldown)
        };
        ui.colored_label(
            dash_col,
            egui::RichText::new(dash_txt).size(15.0).strong(),
        );
                    });
                });
        });

    if game.near_button_prompt {
        egui::Area::new(egui::Id::new("use_prompt"))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 48.0))
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(egui::Color32::from_black_alpha(180))
                    .inner_margin(6.0)
                    .show(ui, |ui| {
                        ui.colored_label(
                            egui::Color32::from_rgb(140, 255, 160),
                            "Naciśnij [E] lub strzel, aby użyć przycisku",
                        );
                    });
            });
    }

    // Event feed (top-right fading announcements: pickups, kills)
    if !game.hud_feed.is_empty() {
        egui::Area::new(egui::Id::new("hud_event_feed"))
            .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-14.0, 14.0))
            .show(ctx, |ui| {
                ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                    for (msg, ttl) in game.hud_feed.iter().rev() {
                        let a = ((ttl / 0.6).clamp(0.0, 1.0) * 235.0) as u8;
                        ui.label(
                            egui::RichText::new(msg)
                                .size(14.0)
                                .color(egui::Color32::from_rgba_unmultiplied(245, 225, 160, a)),
                        );
                    }
                });
            });
    }

    // Bottom-right weapon slots [1] [2] [3]
    egui::Area::new(egui::Id::new("play_hud_weapons"))
        .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-12.0, -12.0))
        .show(ctx, |ui| {
            egui::Frame::none()
                .fill(egui::Color32::from_black_alpha(175))
                .stroke(egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(130, 90, 50)))
                .inner_margin(8.0)
                .rounding(4.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (slot, wk) in [
                            ("1", WeaponKind::Shotgun),
                            ("2", WeaponKind::Nailgun),
                            ("3", WeaponKind::RocketLauncher),
                            ("4", WeaponKind::Railgun),
                        ] {
                            let unlocked = game.unlocked_weapons[wk.index()];
                            let (c, _mc, res) = game.weapon_ammo_counts(wk);
                            let active = game.weapon == wk;
                            let txt_col = if active {
                                egui::Color32::from_rgb(255, 220, 95)
                            } else if unlocked {
                                egui::Color32::from_rgb(145, 145, 155)
                            } else {
                                egui::Color32::from_rgb(78, 78, 88)
                            };
                            let bg = if active {
                                egui::Color32::from_rgba_unmultiplied(150, 95, 35, 110)
                            } else {
                                egui::Color32::TRANSPARENT
                            };
                            let slot_lbl = if unlocked {
                                format!("[{slot}] {} ({c}/{res})", wk.label())
                            } else {
                                format!("[{slot}] {} (BRAK)", wk.label())
                            };
                            egui::Frame::none()
                                .fill(bg)
                                .inner_margin(5.0)
                                .rounding(3.0)
                                .show(ui, |ui| {
                                    ui.colored_label(
                                        txt_col,
                                        egui::RichText::new(slot_lbl)
                                            .size(13.5),
                                    );
                                });
                        }
                    });
                });
        });
}

impl ApplicationHandler for EngineApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Giertka — Retro 3D Quake-Style Engine & Level Editor")
            .with_inner_size(LogicalSize::new(1280.0, 720.0));
        let window = Arc::new(event_loop.create_window(attrs).expect("Create window"));
        setup_egui_fonts(&self.egui_ctx);
        let renderer = Renderer::new(window.clone());
        let egui_state = egui_winit::State::new(
            self.egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        self.window = Some(window);
        self.renderer = Some(renderer);
        self.egui_state = Some(egui_state);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        let mut consumed_by_egui = false;
        if !matches!(self.mode, AppMode::Play | AppMode::MultiplayerPlay)
            || (self.mode == AppMode::MultiplayerPlay && self.mp_chat_open)
        {
            if let (Some(window), Some(egui_state)) = (&self.window, &mut self.egui_state) {
                let resp = egui_state.on_window_event(window, &event);
                consumed_by_egui = resp.consumed;
            }
        }

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(new_size) => {
                if let Some(renderer) = &mut self.renderer {
                    renderer.resize(new_size);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.cursor_pos = Some(position);
            }
            WindowEvent::DroppedFile(path) => {
                if path
                    .extension()
                    .and_then(|s| s.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("glb"))
                    && matches!(self.mode, AppMode::ModelConverter | AppMode::MainMenu)
                {
                    if self.mode != AppMode::ModelConverter {
                        self.enter_model_converter();
                    }
                    self.model_converter.import_glb_file(&path);
                    self.settings.selected_player_model =
                        self.model_converter.selected_model.clone();
                    self.settings.use_glb_model = true;
                    self.settings.save();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let scroll_y = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 * 0.05,
                };
                if scroll_y.abs() > 0.01 {
                    if matches!(self.mode, AppMode::Play | AppMode::MultiplayerPlay)
                        && !(self.mode == AppMode::MultiplayerPlay && self.mp_chat_open)
                    {
                        if self.mode == AppMode::Play {
                            self.game.weapon = self
                                .game
                                .weapon
                                .next_unlocked(&self.game.unlocked_weapons);
                            self.game.reload_timer = 0.0;
                        } else if let Some(mp) = &mut self.mp_client {
                            if mp.match_info.mode != net::MatchMode::Instagib {
                                mp.world.weapon = mp
                                    .world
                                    .weapon
                                    .next_unlocked(&mp.world.unlocked_weapons);
                                mp.world.reload_timer = 0.0;
                            }
                        }
                    } else if self.mode == AppMode::ModelConverter
                        && !consumed_by_egui
                        && !self.egui_ctx.wants_pointer_input()
                    {
                        self.model_converter.orbit_dist =
                            (self.model_converter.orbit_dist - scroll_y * 0.25).clamp(1.2, 7.5);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => match self.mode {
                AppMode::Play | AppMode::MultiplayerPlay => {
                    if self.mode == AppMode::MultiplayerPlay && self.mp_chat_open {
                        self.left_mouse_held = false;
                    } else if button == MouseButton::Left {
                        self.left_mouse_held = state == ElementState::Pressed;
                    }
                }
                AppMode::Editor => {
                    if button == MouseButton::Right {
                        if state == ElementState::Pressed
                            && self.editor.cancel_face_drag(&mut self.level)
                        {
                            self.right_mouse_held = false;
                        } else {
                            self.right_mouse_held =
                                state == ElementState::Pressed && !consumed_by_egui;
                        }
                    } else if button == MouseButton::Left {
                        let shift_held = self.keys.contains(&KeyCode::ShiftLeft)
                            || self.keys.contains(&KeyCode::ShiftRight);
                        if state == ElementState::Pressed
                            && !consumed_by_egui
                            && !self.egui_ctx.wants_pointer_input()
                            && self.editor.view_mode.has_3d()
                            && self
                                .cursor_ndc_in_3d_viewport()
                                .is_some_and(|(x, y, _)| x.abs() <= 1.0 && y.abs() <= 1.0)
                        {
                            self.editor.handle_primary_press(&mut self.level, shift_held);
                        } else if state == ElementState::Released {
                            self.editor.finish_wall_drag(&mut self.level);
                            if self
                                .editor
                                .face_drag
                                .as_ref()
                                .is_some_and(|d| !d.modal)
                            {
                                self.editor.end_face_drag();
                            }
                            if self
                                .editor
                                .entity_drag
                                .as_ref()
                                .is_some_and(|d| !d.modal)
                            {
                                self.editor.end_entity_drag();
                            }
                        }
                    } else if button == MouseButton::Middle
                        && state == ElementState::Pressed
                        && !consumed_by_egui
                        && !self.egui_ctx.wants_pointer_input()
                    {
                        self.editor.delete_hovered_or_selected(&mut self.level);
                    }
                }
                AppMode::ModelConverter => {
                    if button == MouseButton::Right {
                        self.right_mouse_held = state == ElementState::Pressed
                            && !consumed_by_egui
                            && !self.egui_ctx.wants_pointer_input();
                    }
                }
                AppMode::MainMenu
                | AppMode::Settings
                | AppMode::Pause
                | AppMode::LevelComplete
                | AppMode::MultiplayerPause => {}
            },
            WindowEvent::KeyboardInput { event: key_ev, .. } => {
                if let PhysicalKey::Code(code) = key_ev.physical_key {
                    let pressed = key_ev.state == ElementState::Pressed;
                    if pressed {
                        self.keys.insert(code);
                    } else {
                        self.keys.remove(&code);
                    }

                    if pressed && !key_ev.repeat {
                        let ctrl_held = self.keys.contains(&KeyCode::ControlLeft)
                            || self.keys.contains(&KeyCode::ControlRight);
                        let shift_held = self.keys.contains(&KeyCode::ShiftLeft)
                            || self.keys.contains(&KeyCode::ShiftRight);
                        let modal_grab = self
                            .editor
                            .face_drag
                            .as_ref()
                            .is_some_and(|d| d.modal)
                            || self
                                .editor
                                .entity_drag
                                .as_ref()
                                .is_some_and(|d| d.modal);
                        let typing = self.egui_ctx.wants_keyboard_input() || self.mp_chat_open;

                        match code {
                            KeyCode::F5 => match self.mode {
                                AppMode::Editor | AppMode::MainMenu => self.enter_play_mode(false),
                                AppMode::Settings
                                    if self.settings_return == SettingsReturn::MainMenu =>
                                {
                                    self.enter_play_mode(false)
                                }
                                AppMode::Settings
                                    if self.settings_return == SettingsReturn::MultiplayerPause => {}
                                AppMode::MultiplayerPlay | AppMode::MultiplayerPause => {}
                                AppMode::ModelConverter => {}
                                AppMode::Play
                                | AppMode::Pause
                                | AppMode::LevelComplete
                                | AppMode::Settings => self.enter_editor_mode(),
                            },
                            KeyCode::F6 if self.mode == AppMode::Editor => {
                                self.enter_play_mode(true);
                            }
                            KeyCode::Escape => match self.mode {
                                AppMode::Play => self.enter_pause_mode(),
                                AppMode::Pause => self.resume_play_mode(),
                                AppMode::MultiplayerPlay if self.mp_chat_open => {
                                    self.mp_chat_open = false;
                                    self.mp_chat_input.clear();
                                    self.set_cursor_captured(true);
                                }
                                AppMode::MultiplayerPlay => self.enter_mp_pause_mode(),
                                AppMode::MultiplayerPause => self.resume_mp_play_mode(),
                                AppMode::Settings => {
                                    let mut exit = false;
                                    self.execute_menu_action(MenuAction::CloseSettings, &mut exit);
                                }
                                AppMode::MainMenu
                                    if matches!(
                                        self.menu_page,
                                        MainMenuPage::MapSelect | MainMenuPage::ServerBrowser
                                    ) =>
                                {
                                    self.menu_page = MainMenuPage::Home;
                                }
                                AppMode::Editor if modal_grab => {
                                    self.editor.cancel_face_drag(&mut self.level);
                                }
                                AppMode::ModelConverter => {
                                    self.settings.save();
                                    self.enter_main_menu();
                                }
                                _ => {}
                            },
                            KeyCode::KeyT
                                if self.mode == AppMode::MultiplayerPlay && !ctrl_held && !typing =>
                            {
                                self.mp_chat_open = true;
                                self.mp_chat_input.clear();
                                self.keys.clear();
                                self.left_mouse_held = false;
                                self.set_cursor_captured(false);
                            }
                            KeyCode::KeyE
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                self.use_queued = true;
                            }
                            KeyCode::Digit1 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceBlock;
                            }
                            KeyCode::Digit2 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::SelectEdit;
                            }
                            KeyCode::Digit3 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceLight;
                            }
                            KeyCode::Digit4 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::SetSpawn;
                            }
                            KeyCode::Digit5 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceMover;
                            }
                            KeyCode::Digit6 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceTrigger;
                            }
                            KeyCode::Digit7 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceEnemy;
                            }
                            KeyCode::Digit8 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlacePickup;
                            }
                            KeyCode::Digit9 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceExit;
                            }
                            KeyCode::Digit0 if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceJumpPad;
                            }
                            KeyCode::Minus if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceTeleporter;
                            }
                            KeyCode::KeyB if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.tool = EditorTool::PlaceDestructible;
                            }
                            KeyCode::Digit1
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                let w = WeaponKind::Shotgun;
                                if self.mode == AppMode::Play
                                    && self.game.unlocked_weapons[w.index()]
                                    && self.game.weapon != w
                                {
                                    self.game.weapon = w;
                                    self.game.reload_timer = 0.0;
                                } else if let Some(mp) = &mut self.mp_client {
                                    if mp.match_state == net::MatchState::Intermission
                                        && !mp.vote_options.is_empty()
                                    {
                                        mp.send_vote_map(0);
                                    } else if mp.match_info.mode != net::MatchMode::Instagib
                                        && mp.world.unlocked_weapons[w.index()]
                                        && mp.world.weapon != w
                                    {
                                        mp.world.weapon = w;
                                        mp.world.reload_timer = 0.0;
                                    }
                                }
                            }
                            KeyCode::Digit2
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                let w = WeaponKind::Nailgun;
                                if self.mode == AppMode::Play
                                    && self.game.unlocked_weapons[w.index()]
                                    && self.game.weapon != w
                                {
                                    self.game.weapon = w;
                                    self.game.reload_timer = 0.0;
                                } else if let Some(mp) = &mut self.mp_client {
                                    if mp.match_state == net::MatchState::Intermission
                                        && mp.vote_options.len() > 1
                                    {
                                        mp.send_vote_map(1);
                                    } else if mp.match_info.mode != net::MatchMode::Instagib
                                        && mp.world.unlocked_weapons[w.index()]
                                        && mp.world.weapon != w
                                    {
                                        mp.world.weapon = w;
                                        mp.world.reload_timer = 0.0;
                                    }
                                }
                            }
                            KeyCode::Digit3
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                let w = WeaponKind::RocketLauncher;
                                if self.mode == AppMode::Play
                                    && self.game.unlocked_weapons[w.index()]
                                    && self.game.weapon != w
                                {
                                    self.game.weapon = w;
                                    self.game.reload_timer = 0.0;
                                } else if let Some(mp) = &mut self.mp_client {
                                    if mp.match_state == net::MatchState::Intermission
                                        && mp.vote_options.len() > 2
                                    {
                                        mp.send_vote_map(2);
                                    } else if mp.match_info.mode != net::MatchMode::Instagib
                                        && mp.world.unlocked_weapons[w.index()]
                                        && mp.world.weapon != w
                                    {
                                        mp.world.weapon = w;
                                        mp.world.reload_timer = 0.0;
                                    }
                                }
                            }
                            KeyCode::Digit4
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                let w = WeaponKind::Railgun;
                                if self.mode == AppMode::Play
                                    && self.game.unlocked_weapons[w.index()]
                                    && self.game.weapon != w
                                {
                                    self.game.weapon = w;
                                    self.game.reload_timer = 0.0;
                                } else if let Some(mp) = &mut self.mp_client {
                                    if mp.world.unlocked_weapons[w.index()] && mp.world.weapon != w
                                    {
                                        mp.world.weapon = w;
                                        mp.world.reload_timer = 0.0;
                                    }
                                }
                            }
                            KeyCode::Enter | KeyCode::Space if self.mode == AppMode::LevelComplete => {
                                if let Some(sum) = self.summary.take() {
                                    self.transition_to_map(&sum.next_map);
                                }
                            }
                            KeyCode::KeyR if self.mode == AppMode::LevelComplete => {
                                self.enter_play_mode(false);
                            }
                            KeyCode::KeyL
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                if self.mode == AppMode::Play {
                                    self.game.flashlight_on = !self.game.flashlight_on;
                                    self.game.push_feed(if self.game.flashlight_on {
                                        "Latarka: WŁĄCZONA"
                                    } else {
                                        "Latarka: WYŁĄCZONA"
                                    });
                                } else if let Some(mp) = &mut self.mp_client {
                                    mp.world.flashlight_on = !mp.world.flashlight_on;
                                }
                            }
                            KeyCode::KeyR
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                if self.mode == AppMode::Play {
                                    if self.game.is_dead() {
                                        self.enter_play_mode(false);
                                    } else if self.game.start_reload() {
                                        self.audio.play_reload();
                                    }
                                } else if let Some(mp) = &self.mp_client {
                                    if mp.alive && mp.match_info.mode != net::MatchMode::Instagib {
                                        self.mp_reload_queued = true;
                                        self.audio.play_reload();
                                    }
                                }
                            }
                            KeyCode::Enter if self.mode == AppMode::Editor && modal_grab => {
                                self.editor.end_face_drag();
                                self.editor.end_entity_drag();
                            }
                            KeyCode::KeyG
                                if self.mode == AppMode::Editor
                                    && !typing
                                    && self.editor.view_mode.has_3d() =>
                            {
                                if let Some((ndc_x, ndc_y, aspect)) =
                                    self.cursor_ndc_in_3d_viewport()
                                {
                                    self.editor.begin_modal_grab(
                                        &self.level,
                                        &self.editor_camera,
                                        ndc_x,
                                        ndc_y,
                                        aspect,
                                    );
                                }
                            }
                            KeyCode::KeyX if self.mode == AppMode::Editor && modal_grab => {
                                self.editor.switch_grab_axis(&mut self.level, 0);
                            }
                            KeyCode::KeyY
                                if self.mode == AppMode::Editor && !ctrl_held && modal_grab =>
                            {
                                self.editor.switch_grab_axis(&mut self.level, 1);
                            }
                            KeyCode::KeyZ
                                if self.mode == AppMode::Editor && !ctrl_held && modal_grab =>
                            {
                                self.editor.switch_grab_axis(&mut self.level, 2);
                            }
                            KeyCode::KeyV if self.mode == AppMode::Editor && !typing => {
                                self.editor.view_mode = match self.editor.view_mode {
                                    EditorViewMode::View3D => EditorViewMode::TopDown2D,
                                    EditorViewMode::TopDown2D => EditorViewMode::Side2D,
                                    EditorViewMode::Side2D => EditorViewMode::Split,
                                    EditorViewMode::Split => EditorViewMode::HammerQuad,
                                    EditorViewMode::HammerQuad => EditorViewMode::View3D,
                                };
                            }
                            KeyCode::KeyR if self.mode == AppMode::Editor && !typing => {
                                self.editor.rotate_ramp(&mut self.level);
                            }
                            KeyCode::KeyM if self.mode == AppMode::Editor && ctrl_held && !typing => {
                                self.editor.merge_selected_blocks(&mut self.level, !shift_held);
                            }
                            KeyCode::KeyM if !ctrl_held && !typing => {
                                self.audio.muted = !self.audio.muted;
                                self.editor.status_msg = if self.audio.muted {
                                    "Dźwięk wyciszony".to_string()
                                } else {
                                    "Dźwięk włączony".to_string()
                                };
                            }
                            KeyCode::ShiftLeft | KeyCode::KeyQ
                                if matches!(
                                    self.mode,
                                    AppMode::Play | AppMode::MultiplayerPlay
                                ) && !typing =>
                            {
                                if self.mode == AppMode::Play {
                                    let mut fwd = 0.0_f32;
                                    let mut right = 0.0_f32;
                                    if self.keys.contains(&KeyCode::KeyW) { fwd += 1.0; }
                                    if self.keys.contains(&KeyCode::KeyS) { fwd -= 1.0; }
                                    if self.keys.contains(&KeyCode::KeyD) { right += 1.0; }
                                    if self.keys.contains(&KeyCode::KeyA) { right -= 1.0; }
                                    if self.game.trigger_dash(fwd, right, self.play_yaw) {
                                        self.audio.play_jump();
                                    }
                                } else {
                                    self.mp_dash_queued = true;
                                }
                            }
                            KeyCode::Delete | KeyCode::KeyX
                                if self.mode == AppMode::Editor && !typing && !modal_grab =>
                            {
                                self.editor.delete_hovered_or_selected(&mut self.level);
                            }
                            KeyCode::BracketLeft if self.mode == AppMode::Editor => {
                                self.editor.grid_y -= self.editor.grid_step;
                            }
                            KeyCode::BracketRight if self.mode == AppMode::Editor => {
                                self.editor.grid_y += self.editor.grid_step;
                            }
                            KeyCode::KeyZ if self.mode == AppMode::Editor && ctrl_held => {
                                self.editor.undo(&mut self.level);
                            }
                            KeyCode::KeyY if self.mode == AppMode::Editor && ctrl_held => {
                                self.editor.redo(&mut self.level);
                            }
                            KeyCode::KeyD if self.mode == AppMode::Editor && ctrl_held && !typing => {
                                self.editor.duplicate_selected_block(&mut self.level);
                            }
                            KeyCode::KeyU if self.mode == AppMode::Editor && ctrl_held && !typing => {
                                self.editor.ungroup_selected_entity(&mut self.level);
                            }
                            KeyCode::KeyF if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor
                                    .focus_camera_on_selected(&self.level, &mut self.editor_camera);
                            }
                            KeyCode::KeyT if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                if shift_held {
                                    self.editor.paint_hovered_whole_block(&mut self.level);
                                } else {
                                    self.editor.paint_hovered_face(&mut self.level);
                                }
                            }
                            KeyCode::KeyI if self.mode == AppMode::Editor && !ctrl_held && !typing => {
                                self.editor.eyedropper_from_hovered(&self.level);
                            }
                            KeyCode::End if self.mode == AppMode::Editor && !typing => {
                                self.editor.snap_selected_to_floor(&mut self.level);
                            }
                            KeyCode::ArrowLeft if self.mode == AppMode::Editor && !typing => {
                                self.editor.nudge_selected(&mut self.level, [-1, 0, 0]);
                            }
                            KeyCode::ArrowRight if self.mode == AppMode::Editor && !typing => {
                                self.editor.nudge_selected(&mut self.level, [1, 0, 0]);
                            }
                            KeyCode::ArrowUp if self.mode == AppMode::Editor && !typing => {
                                self.editor.nudge_selected(&mut self.level, [0, 0, -1]);
                            }
                            KeyCode::ArrowDown if self.mode == AppMode::Editor && !typing => {
                                self.editor.nudge_selected(&mut self.level, [0, 0, 1]);
                            }
                            KeyCode::PageUp if self.mode == AppMode::Editor && !typing => {
                                self.editor.nudge_selected(&mut self.level, [0, 1, 0]);
                            }
                            KeyCode::PageDown if self.mode == AppMode::Editor && !typing => {
                                self.editor.nudge_selected(&mut self.level, [0, -1, 0]);
                            }
                            _ => {}
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => {
                if self.render_frame() {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn device_event(
        &mut self,
        _event_loop: &ActiveEventLoop,
        _device_id: winit::event::DeviceId,
        event: DeviceEvent,
    ) {
        if let DeviceEvent::MouseMotion { delta: (dx, dy) } = event {
            let sens = self.settings.mouse_sensitivity;
            match self.mode {
                AppMode::Play if !self.game.is_dead() => {
                    self.play_yaw += dx as f32 * sens;
                    self.play_pitch = (self.play_pitch - dy as f32 * sens).clamp(-1.54, 1.54);
                }
                AppMode::MultiplayerPlay
                    if !self.mp_chat_open && self.mp_client.as_ref().is_some_and(|c| c.alive) =>
                {
                    self.play_yaw += dx as f32 * sens;
                    self.play_pitch = (self.play_pitch - dy as f32 * sens).clamp(-1.54, 1.54);
                }
                AppMode::Editor if self.right_mouse_held => {
                    self.editor_camera.yaw += dx as f32 * sens;
                    self.editor_camera.pitch =
                        (self.editor_camera.pitch - dy as f32 * sens).clamp(-1.54, 1.54);
                }
                AppMode::ModelConverter if self.right_mouse_held => {
                    self.model_converter.orbit_yaw += dx as f32 * sens;
                    self.model_converter.orbit_pitch =
                        (self.model_converter.orbit_pitch - dy as f32 * sens).clamp(-1.35, 1.15);
                }
                _ => {}
            }
        }
    }

    fn about_to_wait(&mut self, _event_loop: &ActiveEventLoop) {
        if let Some(window) = &self.window {
            window.request_redraw();
        }
    }
}

fn parse_xdg_documents_dir(content: &str, home: &std::path::Path) -> Option<PathBuf> {
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = line.strip_prefix("XDG_DOCUMENTS_DIR=") else {
            continue;
        };
        let val = rest.trim().trim_matches('"').trim_matches('\'');
        if val.is_empty() {
            continue;
        }
        let home_str = home.to_string_lossy();
        let expanded = val
            .replace("${HOME}", &home_str)
            .replace("$HOME", &home_str);
        return Some(PathBuf::from(expanded));
    }
    None
}

fn resolve_documents_dir() -> Option<PathBuf> {
    if let Some(env_dir) = std::env::var_os("XDG_DOCUMENTS_DIR").filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(env_dir));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    let cfg_dir = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"));
    let user_dirs = cfg_dir.join("user-dirs.dirs");
    if let Ok(text) = std::fs::read_to_string(user_dirs) {
        if let Some(parsed) = parse_xdg_documents_dir(&text, &home) {
            return Some(parsed);
        }
    }
    let pl_docs = home.join("Dokumenty");
    if pl_docs.is_dir() {
        return Some(pl_docs);
    }
    Some(home.join("Documents"))
}

fn locate_bundled_assets_dir() -> Option<PathBuf> {
    if let Some(appdir) = std::env::var_os("APPDIR").filter(|s| !s.is_empty()) {
        let p = PathBuf::from(appdir).join("usr/share/giertka/assets");
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(bin_dir) = exe.parent() {
            for candidate in [
                bin_dir.join("../share/giertka/assets"),
                bin_dir.join("assets"),
            ] {
                if candidate.is_dir() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn sync_missing_dir_recursive(src: &std::path::Path, dst: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            sync_missing_dir_recursive(&src_path, &dst_path)?;
        } else if !dst_path.exists() {
            std::fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}

/// In AppImage / packaged builds, initializes an editable `<Documents>/giertka/assets` folder and sets CWD there.
fn bootstrap_documents_workspace() {
    let custom_root = std::env::var_os("GIERTKA_DATA_DIR")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let in_appimage = std::env::var_os("APPDIR").is_some() || std::env::var_os("APPIMAGE").is_some();
    let in_dev_repo = std::path::Path::new("Cargo.toml").exists() && std::path::Path::new("assets").is_dir();

    if custom_root.is_none() && !in_appimage && in_dev_repo {
        return;
    }

    let Some(bundled_assets) = locate_bundled_assets_dir() else {
        return;
    };
    let Some(workspace_dir) = custom_root.or_else(|| resolve_documents_dir().map(|d| d.join("giertka"))) else {
        return;
    };

    let target_assets = workspace_dir.join("assets");
    if let Err(e) = sync_missing_dir_recursive(&bundled_assets, &target_assets) {
        log::warn!(
            "Nie udało się skopiować domyślnych zasobów do {}: {e}",
            target_assets.display()
        );
        return;
    }
    let _ = std::fs::write(target_assets.join(".asset_version"), env!("CARGO_PKG_VERSION"));
    if let Err(e) = std::env::set_current_dir(&workspace_dir) {
        log::warn!(
            "Nie udało się ustawić katalogu roboczego {}: {e}",
            workspace_dir.display()
        );
    } else {
        log::info!(
            "Katalog danych gry (edytowalne assets): {}",
            target_assets.display()
        );
    }
}

fn main() {
    env_logger::init();
    bootstrap_documents_workspace();
    let event_loop = EventLoop::new().expect("Failed to create EventLoop");
    event_loop.set_control_flow(ControlFlow::Poll);
    let mut app = EngineApp::new();
    event_loop.run_app(&mut app).expect("EventLoop error");
}

#[cfg(test)]
mod appimage_workspace_tests {
    use super::*;

    #[test]
    fn parses_polish_and_english_xdg_documents_dir() {
        let home = std::path::Path::new("/home/kuba");
        let pl = r#"# comment
XDG_DESKTOP_DIR="$HOME/Pulpit"
XDG_DOCUMENTS_DIR="$HOME/Dokumenty"
"#;
        assert_eq!(
            parse_xdg_documents_dir(pl, home),
            Some(PathBuf::from("/home/kuba/Dokumenty"))
        );
        let custom = "XDG_DOCUMENTS_DIR=\"${HOME}/Documents\"\n";
        assert_eq!(
            parse_xdg_documents_dir(custom, home),
            Some(PathBuf::from("/home/kuba/Documents"))
        );
    }

    #[test]
    fn sync_missing_assets_preserves_user_edits() {
        let base = std::env::temp_dir().join("giertka_sync_assets_test");
        let _ = std::fs::remove_dir_all(&base);
        let src = base.join("bundled");
        let dst = base.join("user_docs/assets");
        std::fs::create_dir_all(src.join("levels")).unwrap();
        std::fs::create_dir_all(dst.join("levels")).unwrap();
        std::fs::write(src.join("settings.json"), "default").unwrap();
        std::fs::write(src.join("levels/arena.json"), "stock_arena").unwrap();
        std::fs::write(dst.join("settings.json"), "custom_user_settings").unwrap();

        sync_missing_dir_recursive(&src, &dst).unwrap();

        assert_eq!(
            std::fs::read_to_string(dst.join("settings.json")).unwrap(),
            "custom_user_settings"
        );
        assert_eq!(
            std::fs::read_to_string(dst.join("levels/arena.json")).unwrap(),
            "stock_arena"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
