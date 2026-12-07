use std::path::Path;

use glam::{Quat, Vec3};

use crate::renderer::{Camera, LineVertex};
use giertka::game::{push_weapon_model_parts, WeaponKind};
use giertka::level::glb::{
    active_model_name, auto_detect_rig, auto_detect_rig_with_orientation,
    detect_auto_orientation, glb_player_tex_index, import_glb_into_models, list_player_models,
    load_rig_profile, model_glb_path, save_rig_profile, set_active_model_instance, GlbPlayerModel,
    GlbRawData, LimbZone, PlayerAnimPose, RigProfile, MODELS_DIR,
};
use giertka::level::textures::TextureKind;
use giertka::level::{build_level_mesh, Level, PointLight, Vertex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewAnimMode {
    BindPose,
    IdleArmed,
    Walk,
    Reload,
    Crouch,
}

impl PreviewAnimMode {
    pub const ALL: [PreviewAnimMode; 5] = [
        PreviewAnimMode::Walk,
        PreviewAnimMode::IdleArmed,
        PreviewAnimMode::Reload,
        PreviewAnimMode::Crouch,
        PreviewAnimMode::BindPose,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PreviewAnimMode::BindPose => "Poza bazowa",
            PreviewAnimMode::IdleArmed => "Stoi (z bronią)",
            PreviewAnimMode::Walk => "Bieg (nogi + ręce)",
            PreviewAnimMode::Reload => "Przeładowanie",
            PreviewAnimMode::Crouch => "Kucanie",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConverterAction {
    None,
    BackToMenu,
}

pub struct ModelConverterState {
    pub selected_model: String,
    pub available_models: Vec<String>,
    pub raw_data: Option<GlbRawData>,
    pub rig: RigProfile,
    pub preview_model: Option<GlbPlayerModel>,
    pub selected_limb: LimbZone,
    pub anim_mode: PreviewAnimMode,
    pub show_weapon: bool,
    pub show_gizmos: bool,
    pub highlight_selected_limb: bool,
    pub mirror_edit: bool,
    pub import_path_input: String,
    pub orbit_yaw: f32,
    pub orbit_pitch: f32,
    pub orbit_dist: f32,
    pub preview_yaw: f32,
    pub preview_pitch: f32,
    pub status_msg: String,
    pub textures_need_reload: bool,
    stage_level: Level,
    stage_mesh_dirty: bool,
}

impl Default for ModelConverterState {
    fn default() -> Self {
        let mut stage_level = Level::empty("Studio Modeli");
        stage_level.time_hour = 13.0;
        stage_level.add_block(
            [-3.5, -0.20, -3.5],
            [3.5, 0.0, 3.5],
            TextureKind::SteelPlates as u32,
            TextureKind::HexMesh as u32,
            TextureKind::SteelPlates as u32,
        );
        stage_level.lights.push(PointLight {
            position: [1.8, 3.2, -2.5],
            color: [1.0, 0.96, 0.90],
            intensity: 2.2,
            radius: 14.0,
        });
        stage_level.lights.push(PointLight {
            position: [-2.2, 2.2, 2.2],
            color: [0.65, 0.82, 1.0],
            intensity: 1.4,
            radius: 12.0,
        });

        Self {
            selected_model: active_model_name(),
            available_models: Vec::new(),
            raw_data: None,
            rig: RigProfile::default(),
            preview_model: None,
            selected_limb: LimbZone::RightArm,
            anim_mode: PreviewAnimMode::Walk,
            show_weapon: true,
            show_gizmos: true,
            highlight_selected_limb: true,
            mirror_edit: true,
            import_path_input: String::new(),
            orbit_yaw: std::f32::consts::PI - 0.50,
            orbit_pitch: -0.18,
            orbit_dist: 3.15,
            preview_yaw: 0.0,
            preview_pitch: 0.0,
            status_msg: format!("Folder modeli: {MODELS_DIR}/ — upuść plik .glb lub wskaż ścieżkę"),
            textures_need_reload: false,
            stage_level,
            stage_mesh_dirty: true,
        }
    }
}

impl ModelConverterState {
    pub fn open(&mut self, preferred_name: &str) {
        self.available_models = list_player_models();
        let target = if !preferred_name.is_empty()
            && self.available_models.iter().any(|m| m == preferred_name)
        {
            preferred_name.to_string()
        } else if let Some(first) = self.available_models.first() {
            first.clone()
        } else {
            "player.glb".to_string()
        };
        self.stage_mesh_dirty = true;
        self.load_model(&target);
    }

    pub fn load_model(&mut self, name: &str) {
        self.available_models = list_player_models();
        let path = model_glb_path(name);
        match GlbRawData::from_file(&path) {
            Ok(raw) => {
                let rig = load_rig_profile(name).unwrap_or_else(|| auto_detect_rig(&raw, None));
                let model = GlbPlayerModel::from_raw(&raw, rig.clone());
                self.selected_model = name.to_string();
                self.rig = rig;
                self.raw_data = Some(raw);
                set_active_model_instance(name, model.clone());
                self.preview_model = Some(model);
                self.textures_need_reload = true;
                self.status_msg = format!("Załadowano model '{name}' z {MODELS_DIR}/");
            }
            Err(err) => {
                self.status_msg = format!("Błąd ładowania '{name}': {err}");
            }
        }
    }

    pub fn import_glb_file(&mut self, path: &Path) {
        match import_glb_into_models(path) {
            Ok(imported_name) => {
                self.available_models = list_player_models();
                self.load_model(&imported_name);
                self.status_msg = format!(
                    "Zaimportowano '{imported_name}' do {MODELS_DIR}/ i wykonano auto-rig"
                );
            }
            Err(err) => {
                self.status_msg = format!("Błąd importu GLB: {err}");
            }
        }
    }

    pub fn run_auto_rig(&mut self, keep_orientation: bool) {
        if let Some(raw) = &self.raw_data {
            if keep_orientation {
                let t_ov = Some(self.rig.effective_arm_down_deg() < 68.0);
                self.rig = auto_detect_rig_with_orientation(
                    raw,
                    self.rig.rot_x_deg,
                    self.rig.facing_yaw_deg,
                    self.rig.rot_z_deg,
                    self.rig.mirror_x,
                    self.rig.offset_xyz,
                    self.rig.target_height,
                    t_ov,
                    true,
                );
                self.status_msg = "Przeliczono kości z zachowaniem obecnego obrotu".to_string();
            } else {
                let (rx, ry, rz) = detect_auto_orientation(raw);
                self.rig = auto_detect_rig_with_orientation(
                    raw,
                    rx,
                    ry,
                    rz,
                    false,
                    [0.0, 0.0, 0.0],
                    self.rig.target_height,
                    None,
                    true,
                );
                self.status_msg = format!(
                    "Auto-wyprostowano (X:{rx:.0}° Y:{ry:.0}° Z:{rz:.0}°) i przeliczono kości"
                );
            }
            self.rebuild_preview();
        }
    }

    pub fn rebuild_preview(&mut self) {
        if let Some(raw) = &self.raw_data {
            let model = GlbPlayerModel::from_raw(raw, self.rig.clone());
            self.preview_model = Some(model);
        }
    }

    pub fn save_and_activate(&mut self) {
        if self.selected_model.is_empty() {
            return;
        }
        match save_rig_profile(&self.selected_model, &self.rig) {
            Ok(()) => {
                if let Some(model) = self.preview_model.clone() {
                    set_active_model_instance(&self.selected_model, model);
                    self.textures_need_reload = true;
                }
                self.status_msg =
                    format!("Zapisano kości i aktywowano model '{}'", self.selected_model);
            }
            Err(err) => {
                self.status_msg = format!("Błąd zapisu rig JSON: {err}");
            }
        }
    }

    pub fn take_stage_mesh_if_dirty(&mut self) -> Option<(Vec<Vertex>, Vec<u32>)> {
        if self.stage_mesh_dirty {
            self.stage_mesh_dirty = false;
            Some(build_level_mesh(&self.stage_level))
        } else {
            None
        }
    }

    pub fn stage_lights(&self) -> &[PointLight] {
        &self.stage_level.lights
    }

    pub fn orbit_camera(&self) -> Camera {
        let mut cam = Camera {
            position: Vec3::ZERO,
            yaw: self.orbit_yaw,
            pitch: self.orbit_pitch,
            roll: 0.0,
            fov_y_deg: 62.0,
        };
        let target = Vec3::new(0.0, 0.95, 0.0);
        let fwd = cam.forward();
        cam.position = target - fwd * self.orbit_dist.clamp(0.8, 10.0);
        cam
    }

    pub fn current_pose(&self, elapsed: f32) -> PlayerAnimPose {
        match self.anim_mode {
            PreviewAnimMode::BindPose => PlayerAnimPose {
                bind_pose: true,
                ..Default::default()
            },
            PreviewAnimMode::IdleArmed => PlayerAnimPose {
                pitch: self.preview_pitch,
                scale_y: 1.0,
                reload_frac: 0.0,
                walk_phase: 0.0,
                walk_amp: 0.0,
                grounded: true,
                bind_pose: false,
            },
            PreviewAnimMode::Walk => PlayerAnimPose {
                pitch: self.preview_pitch,
                scale_y: 1.0,
                reload_frac: 0.0,
                walk_phase: (elapsed * 7.2) % std::f32::consts::TAU,
                walk_amp: 1.0,
                grounded: true,
                bind_pose: false,
            },
            PreviewAnimMode::Reload => PlayerAnimPose {
                pitch: self.preview_pitch,
                scale_y: 1.0,
                reload_frac: (elapsed * 0.65) % 1.0,
                walk_phase: 0.0,
                walk_amp: 0.0,
                grounded: true,
                bind_pose: false,
            },
            PreviewAnimMode::Crouch => PlayerAnimPose {
                pitch: self.preview_pitch,
                scale_y: 0.68,
                reload_frac: 0.0,
                walk_phase: (elapsed * 4.5) % std::f32::consts::TAU,
                walk_amp: 0.55,
                grounded: true,
                bind_pose: false,
            },
        }
    }

    pub fn build_preview_meshes(&self, elapsed: f32) -> (Vec<Vertex>, Vec<u32>, Vec<LineVertex>) {
        let mut verts = Vec::new();
        let mut idx = Vec::new();
        let mut lines = Vec::new();

        let pose = self.current_pose(elapsed);
        if let Some(model) = &self.preview_model {
            let hi = if self.highlight_selected_limb && self.selected_limb != LimbZone::Body {
                Some(self.selected_limb)
            } else {
                None
            };
            model.push_animated_player_highlighted(
                &mut verts,
                &mut idx,
                Vec3::ZERO,
                self.preview_yaw,
                pose,
                glb_player_tex_index(),
                hi,
                TextureKind::NeonTech as u32,
            );

            if self.show_weapon && !pose.bind_pose {
                let yaw_q = Quat::from_rotation_y(-self.preview_yaw);
                let reload_arch = if pose.reload_frac > 0.001 {
                    (pose.reload_frac * std::f32::consts::PI).sin()
                } else {
                    0.0
                };
                let mag_drop = if pose.reload_frac > 0.001 {
                    reload_arch.powf(1.2)
                } else {
                    0.0
                };
                let gun_offset = Vec3::new(
                    0.22 - reload_arch * 0.13,
                    1.13 * pose.scale_y - reload_arch * 0.13,
                    -0.43 + reload_arch * 0.12,
                );
                let gun_pivot = yaw_q * gun_offset;
                let reload_tilt = if pose.reload_frac > 0.001 {
                    Quat::from_rotation_x(-reload_arch * 0.52)
                        * Quat::from_rotation_z(reload_arch * 0.48)
                        * Quat::from_rotation_y(reload_arch * 0.28)
                } else {
                    Quat::IDENTITY
                };
                let gun_rot = yaw_q * Quat::from_rotation_x(pose.pitch * 0.72) * reload_tilt;
                push_weapon_model_parts(
                    &mut verts,
                    &mut idx,
                    WeaponKind::Shotgun,
                    gun_pivot,
                    gun_rot,
                    1.28,
                    mag_drop,
                    0.0,
                    false,
                );
            }

            if self.show_gizmos {
                let segs = model.build_rig_gizmo_segments(pose, self.selected_limb);
                let yaw_q = Quat::from_rotation_y(-self.preview_yaw);
                for (a, b, color) in segs {
                    let pa = (yaw_q * Vec3::from_array(a)).to_array();
                    let pb = (yaw_q * Vec3::from_array(b)).to_array();
                    lines.push(LineVertex { position: pa, color });
                    lines.push(LineVertex { position: pb, color });
                }
            }
        }

        (verts, idx, lines)
    }

    pub fn draw_ui(
        &mut self,
        ctx: &egui::Context,
        settings_model_name: &mut String,
    ) -> (ConverterAction, Option<egui::Rect>) {
        let mut action = ConverterAction::None;
        let mut rig_changed = false;

        egui::TopBottomPanel::top("converter_top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(
                    egui::RichText::new("KONWERTER MODELI GRACZA (.glb)")
                        .color(egui::Color32::from_rgb(245, 195, 100)),
                );
                ui.separator();
                ui.label(format!("Folder: {MODELS_DIR}/"));
                ui.separator();
                ui.colored_label(egui::Color32::from_rgb(160, 225, 255), &self.status_msg);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("← Powrót do Menu [Esc]").clicked() {
                        action = ConverterAction::BackToMenu;
                    }
                    if ui
                        .add(
                            egui::Button::new("💾 Zapisz Rig i Ustaw jako aktywny")
                                .fill(egui::Color32::from_rgb(45, 105, 65)),
                        )
                        .clicked()
                    {
                        self.save_and_activate();
                        *settings_model_name = self.selected_model.clone();
                    }
                });
            });
        });

        egui::SidePanel::left("converter_left_panel")
            .exact_width(305.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.strong("1. Import i wybór pliku .glb");
                    ui.small("Upuść plik .glb na okno gry lub wklej ścieżkę poniżej:");
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.import_path_input)
                                .hint_text("/ścieżka/do/model.glb")
                                .desired_width(200.0),
                        );
                        if ui.button("📥 Wgraj").clicked() {
                            let p = Path::new(self.import_path_input.trim()).to_path_buf();
                            if p.exists() {
                                self.import_glb_file(&p);
                                *settings_model_name = self.selected_model.clone();
                            } else {
                                self.status_msg = "Plik nie istnieje pod podaną ścieżką".into();
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label("Modele:");
                        if ui.button("↻ Odśwież listę").clicked() {
                            self.available_models = list_player_models();
                        }
                    });
                    let mut model_to_load: Option<String> = None;
                    for m in &self.available_models {
                        let sel = *m == self.selected_model;
                        let is_active = *m == *settings_model_name;
                        let lbl = if is_active {
                            format!("★ {m} (aktywny)")
                        } else {
                            m.clone()
                        };
                        if ui.selectable_label(sel, lbl).clicked() && !sel {
                            model_to_load = Some(m.clone());
                        }
                    }
                    if let Some(name) = model_to_load {
                        self.load_model(&name);
                        *settings_model_name = self.selected_model.clone();
                    }

                    ui.separator();
                    ui.strong("2. Orientacja 3D i automatyczne kości");
                    if let Some(raw) = &self.raw_data {
                        let span = raw.bounds_max - raw.bounds_min;
                        ui.small(format!(
                            "Siatka: {} wierzch. | Tekstura: {}",
                            raw.vertices.len(),
                            if raw.texture_rgba.is_some() { "TAK" } else { "BRAK" }
                        ));
                        ui.small(format!(
                            "Bazowe wymiary X:{:.2} Y:{:.2} Z:{:.2}",
                            span.x, span.y, span.z
                        ));
                    }
                    ui.horizontal(|ui| {
                        if ui.button("🧭 Auto-Wyprostuj + Rig").clicked() {
                            self.run_auto_rig(false);
                        }
                        if ui.button("🤖 Auto-Rig (ten obrót)").clicked() {
                            self.run_auto_rig(true);
                        }
                    });
                    ui.add_space(4.0);
                    if ui
                        .add(
                            egui::Slider::new(&mut self.rig.rot_x_deg, -180.0..=180.0)
                                .step_by(1.0)
                                .suffix("°")
                                .text("Obrót X (Z-up)"),
                        )
                        .changed()
                    {
                        rig_changed = true;
                    }
                    ui.horizontal(|ui| {
                        for deg in [-90.0_f32, 0.0, 90.0, 180.0] {
                            if ui.small_button(format!("X:{deg:.0}°")).clicked() {
                                self.rig.rot_x_deg = deg;
                                rig_changed = true;
                            }
                        }
                    });
                    if ui
                        .add(
                            egui::Slider::new(&mut self.rig.facing_yaw_deg, 0.0..=360.0)
                                .step_by(1.0)
                                .suffix("°")
                                .text("Obrót Y (Przód -Z)"),
                        )
                        .changed()
                    {
                        rig_changed = true;
                    }
                    ui.horizontal(|ui| {
                        for deg in [0.0_f32, 90.0, 180.0, 270.0] {
                            if ui.small_button(format!("Y:{deg:.0}°")).clicked() {
                                self.rig.facing_yaw_deg = deg;
                                rig_changed = true;
                            }
                        }
                    });
                    if ui
                        .add(
                            egui::Slider::new(&mut self.rig.rot_z_deg, -180.0..=180.0)
                                .step_by(1.0)
                                .suffix("°")
                                .text("Obrót Z (Przechył)"),
                        )
                        .changed()
                    {
                        rig_changed = true;
                    }
                    ui.horizontal(|ui| {
                        for deg in [-90.0_f32, 0.0, 90.0] {
                            if ui.small_button(format!("Z:{deg:.0}°")).clicked() {
                                self.rig.rot_z_deg = deg;
                                rig_changed = true;
                            }
                        }
                        if ui.checkbox(&mut self.rig.mirror_x, "Odbij X").changed() {
                            rig_changed = true;
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Przesuń:");
                        for (ax_i, lbl) in [(0, "X"), (1, "Y"), (2, "Z")] {
                            if ui
                                .add(
                                    egui::DragValue::new(&mut self.rig.offset_xyz[ax_i])
                                        .speed(0.01)
                                        .range(-1.5..=1.5)
                                        .prefix(format!("{lbl}:")),
                                )
                                .changed()
                            {
                                rig_changed = true;
                            }
                        }
                        if ui.small_button("0").clicked() {
                            self.rig.offset_xyz = [0.0, 0.0, 0.0];
                            rig_changed = true;
                        }
                    });
                    if ui
                        .add(
                            egui::Slider::new(&mut self.rig.target_height, 1.0..=3.2)
                                .step_by(0.01)
                                .suffix("m")
                                .text("Wzrost"),
                        )
                        .changed()
                    {
                        rig_changed = true;
                    }
                    let mut arm_deg = self.rig.effective_arm_down_deg();
                    if ui
                        .add(
                            egui::Slider::new(&mut arm_deg, 0.0..=90.0)
                                .step_by(1.0)
                                .suffix("°")
                                .text("Ręce w spoczynku"),
                        )
                        .changed()
                    {
                        self.rig.arm_down_deg = arm_deg;
                        self.rig.t_pose_arms = arm_deg < 68.0;
                        rig_changed = true;
                    }
                    ui.horizontal(|ui| {
                        for (lbl, deg, tp) in [
                            ("T-Pose 0°", 0.0_f32, true),
                            ("A-Pose 35°", 35.0, true),
                            ("W dół 90°", 90.0, false),
                        ] {
                            if ui.small_button(lbl).clicked() {
                                self.rig.arm_down_deg = deg;
                                self.rig.t_pose_arms = tp;
                                rig_changed = true;
                            }
                        }
                    });
                    if ui
                        .add(
                            egui::Slider::new(&mut self.rig.elbow_bend_deg, 0.0..=75.0)
                                .step_by(1.0)
                                .suffix("°")
                                .text("Zgięcie łokci"),
                        )
                        .changed()
                    {
                        rig_changed = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut self.rig.knee_bend_deg, 0.0..=85.0)
                                .step_by(1.0)
                                .suffix("°")
                                .text("Zgięcie kolan"),
                        )
                        .changed()
                    {
                        rig_changed = true;
                    }
                    let has_skin = self.raw_data.as_ref().is_some_and(|r| r.has_gltf_skin);
                    if has_skin
                        && ui
                            .checkbox(&mut self.rig.use_gltf_skin, "Użyj wag kości z pliku GLTF")
                            .changed()
                    {
                        rig_changed = true;
                    }

                    ui.separator();
                    ui.strong("3. Podgląd animacji i kamera");
                    egui::ComboBox::from_id_salt("conv_anim_mode")
                        .selected_text(self.anim_mode.label())
                        .show_ui(ui, |ui| {
                            for am in PreviewAnimMode::ALL {
                                ui.selectable_value(&mut self.anim_mode, am, am.label());
                            }
                        });
                    ui.checkbox(&mut self.show_weapon, "Pokaż broń w dłoni");
                    ui.checkbox(&mut self.show_gizmos, "Pokaż kości, stawy i strefę");
                    ui.add(
                        egui::Slider::new(&mut self.preview_pitch, -0.8..=0.8)
                            .step_by(0.02)
                            .text("Celowanie góra/dół"),
                    );
                    let mut pyaw_deg = self.preview_yaw.to_degrees();
                    if ui
                        .add(
                            egui::Slider::new(&mut pyaw_deg, -180.0..=180.0)
                                .step_by(1.0)
                                .suffix("°")
                                .text("Obrót podglądu"),
                        )
                        .changed()
                    {
                        self.preview_yaw = pyaw_deg.to_radians();
                    }
                    ui.add(
                        egui::Slider::new(&mut self.orbit_dist, 0.8..=8.0)
                            .step_by(0.05)
                            .suffix("m")
                            .text("Zoom kamery"),
                    );
                    ui.small("PPM + przeciągnij w oknie 3D: obrót kamery | Scroll: zoom");
                });
            });

        egui::SidePanel::right("converter_right_panel")
            .exact_width(310.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.strong("4. Edycja kości i zgięć");
                    ui.checkbox(
                        &mut self.highlight_selected_limb,
                        "🎨 Podświetl wybraną strefę na modelu",
                    );
                    ui.checkbox(&mut self.mirror_edit, "🔗 Edycja symetryczna (L ↔ P)");
                    ui.add_space(4.0);
                    let counts = self
                        .preview_model
                        .as_ref()
                        .map(|m| m.limb_vertex_counts())
                        .unwrap_or([0; 10]);
                    for (idx_z, zone) in LimbZone::EDITABLE.iter().enumerate() {
                        let count = counts[idx_z + 1];
                        let sel = self.selected_limb == *zone;
                        if ui
                            .selectable_label(sel, format!("{}  ({count} wierzch.)", zone.label()))
                            .clicked()
                        {
                            self.selected_limb = *zone;
                        }
                    }
                    ui.small(format!("Tułów (Rdzeń): {} wierzch.", counts[0]));

                    if let Some(partner) = self.selected_limb.mirror_partner() {
                        ui.add_space(4.0);
                        if ui
                            .button(format!("↔ Odbij lustrzanie do: {}", partner.label()))
                            .clicked()
                        {
                            self.rig.mirror_limb(self.selected_limb);
                            rig_changed = true;
                        }
                    }

                    ui.separator();
                    let sel_limb = self.selected_limb;
                    let mut limb_edited = false;
                    if let Some(lb) = self.rig.limb_mut(sel_limb) {
                        ui.strong(format!("Staw (Pivot) — {}", sel_limb.label()));
                        for (axis_i, axis_lbl) in ["Pivot X", "Pivot Y", "Pivot Z"].iter().enumerate()
                        {
                            if ui
                                .add(
                                    egui::Slider::new(&mut lb.pivot[axis_i], -1.2..=2.2)
                                        .step_by(0.01)
                                        .suffix("m")
                                        .text(*axis_lbl),
                                )
                                .changed()
                            {
                                limb_edited = true;
                            }
                        }

                        ui.separator();
                        ui.strong("Zakres wierzchołków kości (żółta ramka)");
                        for (axis_i, (min_lbl, max_lbl, range)) in [
                            ("Min X", "Max X", -1.8..=1.8),
                            ("Min Y", "Max Y", -0.4..=2.4),
                            ("Min Z", "Max Z", -1.2..=1.2),
                        ]
                        .iter()
                        .enumerate()
                        {
                            if ui
                                .add(
                                    egui::Slider::new(&mut lb.box_min[axis_i], range.clone())
                                        .step_by(0.01)
                                        .text(*min_lbl),
                                )
                                .changed()
                            {
                                limb_edited = true;
                            }
                            if ui
                                .add(
                                    egui::Slider::new(&mut lb.box_max[axis_i], range.clone())
                                        .step_by(0.01)
                                        .text(*max_lbl),
                                )
                                .changed()
                            {
                                limb_edited = true;
                            }
                        }
                        if lb.box_min[0] > lb.box_max[0] {
                            lb.box_max[0] = lb.box_min[0] + 0.02;
                        }
                        if lb.box_min[1] > lb.box_max[1] {
                            lb.box_max[1] = lb.box_min[1] + 0.02;
                        }
                        if lb.box_min[2] > lb.box_max[2] {
                            lb.box_max[2] = lb.box_min[2] + 0.02;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut lb.feather, 0.01..=0.35)
                                    .step_by(0.01)
                                    .text("Miękkość (Feather)"),
                            )
                            .changed()
                        {
                            limb_edited = true;
                        }
                    }
                    if limb_edited {
                        if self.mirror_edit {
                            self.rig.mirror_limb(sel_limb);
                        }
                        rig_changed = true;
                    }
                });
            });

        if rig_changed {
            self.rebuild_preview();
        }

        let vp_rect = ctx.available_rect();
        (action, Some(vp_rect))
    }
}
