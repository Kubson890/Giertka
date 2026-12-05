use std::borrow::Cow;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3};
use wgpu::util::DeviceExt;
use winit::window::Window;

use crate::level::textures::{load_all_textures, TEX_SIZE};
use crate::level::{PointLight, Vertex};

const MAX_LIGHTS: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetroResolution {
    P240,
    P360,
    P480,
    Native,
}

impl RetroResolution {
    pub const ALL: [RetroResolution; 4] = [
        RetroResolution::P240,
        RetroResolution::P360,
        RetroResolution::P480,
        RetroResolution::Native,
    ];

    pub fn label(self) -> &'static str {
        match self {
            RetroResolution::P240 => "240p (Ultra Retro)",
            RetroResolution::P360 => "360p (Classic)",
            RetroResolution::P480 => "480p (GLQuake)",
            RetroResolution::Native => "Native",
        }
    }

    pub fn target_height(self) -> Option<u32> {
        match self {
            RetroResolution::P240 => Some(240),
            RetroResolution::P360 => Some(360),
            RetroResolution::P480 => Some(480),
            RetroResolution::Native => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Camera {
    pub position: Vec3,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub fov_y_deg: f32,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            position: Vec3::new(0.0, 2.0, 8.0),
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            fov_y_deg: 75.0,
        }
    }
}

impl Camera {
    pub fn forward(&self) -> Vec3 {
        Vec3::new(
            self.yaw.sin() * self.pitch.cos(),
            self.pitch.sin(),
            -self.yaw.cos() * self.pitch.cos(),
        )
        .normalize()
    }

    #[allow(dead_code)]
    pub fn forward_flat(&self) -> Vec3 {
        Vec3::new(self.yaw.sin(), 0.0, -self.yaw.cos()).normalize()
    }

    pub fn right_flat(&self) -> Vec3 {
        Vec3::new(self.yaw.cos(), 0.0, self.yaw.sin()).normalize()
    }

    pub fn view_proj(&self, aspect: f32) -> Mat4 {
        let fwd = self.forward();
        let right = fwd.cross(Vec3::Y).normalize_or(Vec3::X);
        let base_up = right.cross(fwd).normalize();
        let up = (base_up * self.roll.cos() + right * self.roll.sin()).normalize();

        let view = Mat4::look_at_rh(self.position, self.position + fwd, up);
        let proj = Mat4::perspective_rh(
            self.fov_y_deg.to_radians(),
            aspect.max(0.1),
            0.08,
            160.0,
        );
        proj * view
    }

    /// Converts normalized device coords (-1..1, +Y up) into a world-space ray (origin, dir).
    pub fn screen_ray(&self, ndc_x: f32, ndc_y: f32, aspect: f32) -> (Vec3, Vec3) {
        let inv = self.view_proj(aspect).inverse();
        let near = inv.project_point3(Vec3::new(ndc_x, ndc_y, 0.0));
        let far = inv.project_point3(Vec3::new(ndc_x, ndc_y, 1.0));
        (self.position, (far - near).normalize())
    }
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct LineVertex {
    pub position: [f32; 3],
    pub color: [f32; 4],
}

impl LineVertex {
    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<LineVertex>() as wgpu::BufferAddress,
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
                format: wgpu::VertexFormat::Float32x4,
            },
        ],
    };
}

pub fn push_wire_box(out: &mut Vec<LineVertex>, min: Vec3, max: Vec3, color: [f32; 4]) {
    let p = [
        [min.x, min.y, min.z],
        [max.x, min.y, min.z],
        [max.x, min.y, max.z],
        [min.x, min.y, max.z],
        [min.x, max.y, min.z],
        [max.x, max.y, min.z],
        [max.x, max.y, max.z],
        [min.x, max.y, max.z],
    ];
    let edges = [
        (0, 1), (1, 2), (2, 3), (3, 0),
        (4, 5), (5, 6), (6, 7), (7, 4),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ];
    for (a, b) in edges {
        out.push(LineVertex { position: p[a], color });
        out.push(LineVertex { position: p[b], color });
    }
}

pub fn push_cross_marker(out: &mut Vec<LineVertex>, pos: Vec3, radius: f32, color: [f32; 4]) {
    let axes = [
        Vec3::new(radius, 0.0, 0.0),
        Vec3::new(0.0, radius, 0.0),
        Vec3::new(0.0, 0.0, radius),
    ];
    for axis in axes {
        out.push(LineVertex {
            position: (pos - axis).to_array(),
            color,
        });
        out.push(LineVertex {
            position: (pos + axis).to_array(),
            color,
        });
    }
}

/// Highlights a single axis-aligned face of `[bmin, bmax]` plus an outward handle arrow.
pub fn push_face_highlight(
    out: &mut Vec<LineVertex>,
    bmin: Vec3,
    bmax: Vec3,
    normal: Vec3,
    color: [f32; 4],
) {
    let eps = 0.02;
    let corners = if normal.x > 0.5 {
        let x = bmax.x + eps;
        [
            Vec3::new(x, bmin.y, bmin.z),
            Vec3::new(x, bmax.y, bmin.z),
            Vec3::new(x, bmax.y, bmax.z),
            Vec3::new(x, bmin.y, bmax.z),
        ]
    } else if normal.x < -0.5 {
        let x = bmin.x - eps;
        [
            Vec3::new(x, bmin.y, bmin.z),
            Vec3::new(x, bmax.y, bmin.z),
            Vec3::new(x, bmax.y, bmax.z),
            Vec3::new(x, bmin.y, bmax.z),
        ]
    } else if normal.y > 0.5 {
        let y = bmax.y + eps;
        [
            Vec3::new(bmin.x, y, bmin.z),
            Vec3::new(bmax.x, y, bmin.z),
            Vec3::new(bmax.x, y, bmax.z),
            Vec3::new(bmin.x, y, bmax.z),
        ]
    } else if normal.y < -0.5 {
        let y = bmin.y - eps;
        [
            Vec3::new(bmin.x, y, bmin.z),
            Vec3::new(bmax.x, y, bmin.z),
            Vec3::new(bmax.x, y, bmax.z),
            Vec3::new(bmin.x, y, bmax.z),
        ]
    } else if normal.z > 0.5 {
        let z = bmax.z + eps;
        [
            Vec3::new(bmin.x, bmin.y, z),
            Vec3::new(bmax.x, bmin.y, z),
            Vec3::new(bmax.x, bmax.y, z),
            Vec3::new(bmin.x, bmax.y, z),
        ]
    } else {
        let z = bmin.z - eps;
        [
            Vec3::new(bmin.x, bmin.y, z),
            Vec3::new(bmax.x, bmin.y, z),
            Vec3::new(bmax.x, bmax.y, z),
            Vec3::new(bmin.x, bmax.y, z),
        ]
    };

    for i in 0..4 {
        out.push(LineVertex {
            position: corners[i].to_array(),
            color,
        });
        out.push(LineVertex {
            position: corners[(i + 1) % 4].to_array(),
            color,
        });
    }
    // Cross diagonals + outward pull handle
    out.push(LineVertex {
        position: corners[0].to_array(),
        color,
    });
    out.push(LineVertex {
        position: corners[2].to_array(),
        color,
    });
    out.push(LineVertex {
        position: corners[1].to_array(),
        color,
    });
    out.push(LineVertex {
        position: corners[3].to_array(),
        color,
    });

    let center = (corners[0] + corners[2]) * 0.5;
    let tip = center + normal * 0.65;
    out.push(LineVertex {
        position: center.to_array(),
        color: [1.0, 1.0, 1.0, 1.0],
    });
    out.push(LineVertex {
        position: tip.to_array(),
        color: [1.0, 1.0, 1.0, 1.0],
    });
    push_cross_marker(out, tip, 0.1, color);
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct PointLightGpu {
    pos_radius: [f32; 4],
    color_intensity: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct SceneUniform {
    view_proj: [[f32; 4]; 4],
    inv_view_proj: [[f32; 4]; 4],
    camera_pos: [f32; 4],
    fog_color: [f32; 4],
    ambient_and_fog: [f32; 4],
    sky_zenith: [f32; 4],
    sky_horizon: [f32; 4],
    sky_cloud: [f32; 4],
    sun_dir: [f32; 4],
    flags: [u32; 4],
    lights: [PointLightGpu; MAX_LIGHTS],
}

#[derive(Clone, Copy)]
struct EnvKey {
    hour: f32,
    fog_color: [f32; 4],
    ambient_and_fog: [f32; 4],
    sky_zenith: [f32; 4],
    sky_horizon: [f32; 4],
    sky_cloud: [f32; 4],
    sun_dir: [f32; 4],
}

fn lerp4(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
        a[3] + (b[3] - a[3]) * t,
    ]
}

fn environment_for_hour(hour: f32) -> ([f32; 4], [f32; 4], [f32; 4], [f32; 4], [f32; 4], [f32; 4]) {
    let h = hour.rem_euclid(24.0);
    // Keyframes around 0..24h cycle: Night -> Dawn -> Day -> Sunset -> Quake Storm Dusk -> Night
    const KEYS: [EnvKey; 6] = [
        EnvKey {
            // 0:00 Noc
            hour: 0.0,
            fog_color: [0.02, 0.025, 0.055, 8.0],
            ambient_and_fog: [0.085, 0.095, 0.14, 42.0],
            sky_zenith: [0.014, 0.018, 0.045, 1.0],
            sky_horizon: [0.04, 0.055, 0.11, 0.75],
            sky_cloud: [0.09, 0.12, 0.20, 0.0],
            sun_dir: [-0.35, 0.75, 0.40, 0.14],
        },
        EnvKey {
            // 6:00 Świt
            hour: 6.0,
            fog_color: [0.22, 0.16, 0.18, 16.0],
            ambient_and_fog: [0.28, 0.24, 0.26, 60.0],
            sky_zenith: [0.11, 0.15, 0.34, 0.2],
            sky_horizon: [0.58, 0.34, 0.30, 0.95],
            sky_cloud: [0.85, 0.56, 0.36, 0.0],
            sun_dir: [0.82, 0.28, 0.30, 0.36],
        },
        EnvKey {
            // 13:00 Dzień
            hour: 13.0,
            fog_color: [0.46, 0.58, 0.70, 22.0],
            ambient_and_fog: [0.48, 0.48, 0.50, 78.0],
            sky_zenith: [0.16, 0.40, 0.78, 0.0],
            sky_horizon: [0.52, 0.68, 0.86, 1.0],
            sky_cloud: [0.92, 0.94, 0.96, 0.0],
            sun_dir: [0.42, 0.88, 0.32, 0.48],
        },
        EnvKey {
            // 18:30 Zachód słońca
            hour: 18.5,
            fog_color: [0.24, 0.12, 0.11, 14.0],
            ambient_and_fog: [0.30, 0.22, 0.23, 56.0],
            sky_zenith: [0.12, 0.09, 0.24, 0.3],
            sky_horizon: [0.68, 0.26, 0.16, 1.0],
            sky_cloud: [0.88, 0.44, 0.18, 0.0],
            sun_dir: [-0.82, 0.26, -0.32, 0.38],
        },
        EnvKey {
            // 20:00 Klasyczny Quake Zmierzch/Burza
            hour: 20.0,
            fog_color: [0.05, 0.045, 0.055, 10.0],
            ambient_and_fog: [0.24, 0.23, 0.26, 48.0],
            sky_zenith: [0.055, 0.04, 0.085, 0.45],
            sky_horizon: [0.18, 0.11, 0.21, 0.45],
            sky_cloud: [0.36, 0.16, 0.14, 0.0],
            sun_dir: [0.45, 0.85, 0.35, 0.24],
        },
        EnvKey {
            // 24:00 Noc (pętla do 0:00)
            hour: 24.0,
            fog_color: [0.02, 0.025, 0.055, 8.0],
            ambient_and_fog: [0.085, 0.095, 0.14, 42.0],
            sky_zenith: [0.014, 0.018, 0.045, 1.0],
            sky_horizon: [0.04, 0.055, 0.11, 0.75],
            sky_cloud: [0.09, 0.12, 0.20, 0.0],
            sun_dir: [-0.35, 0.75, 0.40, 0.14],
        },
    ];

    for w in KEYS.windows(2) {
        if h >= w[0].hour && h <= w[1].hour {
            let t = ((h - w[0].hour) / (w[1].hour - w[0].hour).max(1e-4)).clamp(0.0, 1.0);
            let mut sun = lerp4(w[0].sun_dir, w[1].sun_dir, t);
            let len = (sun[0] * sun[0] + sun[1] * sun[1] + sun[2] * sun[2]).sqrt().max(1e-4);
            sun[0] /= len;
            sun[1] /= len;
            sun[2] /= len;
            return (
                lerp4(w[0].fog_color, w[1].fog_color, t),
                lerp4(w[0].ambient_and_fog, w[1].ambient_and_fog, t),
                lerp4(w[0].sky_zenith, w[1].sky_zenith, t),
                lerp4(w[0].sky_horizon, w[1].sky_horizon, t),
                lerp4(w[0].sky_cloud, w[1].sky_cloud, t),
                sun,
            );
        }
    }
    (
        KEYS[4].fog_color,
        KEYS[4].ambient_and_fog,
        KEYS[4].sky_zenith,
        KEYS[4].sky_horizon,
        KEYS[4].sky_cloud,
        KEYS[4].sun_dir,
    )
}

struct OffscreenTarget {
    width: u32,
    height: u32,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    blit_bind_group: wgpu::BindGroup,
}

struct MeshGpu {
    vertex_buf: wgpu::Buffer,
    index_buf: wgpu::Buffer,
    index_count: u32,
}

impl MeshGpu {
    fn empty(device: &wgpu::Device, label: &str) -> Self {
        Self {
            vertex_buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            index_buf: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 64,
                usage: wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            index_count: 0,
        }
    }

    fn upload(&mut self, device: &wgpu::Device, label: &str, vertices: &[Vertex], indices: &[u32]) {
        if vertices.is_empty() || indices.is_empty() {
            self.index_count = 0;
            return;
        }
        self.vertex_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        self.index_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some(label),
            contents: bytemuck::cast_slice(indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        self.index_count = indices.len() as u32;
    }
}

pub struct Renderer {
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    size: winit::dpi::PhysicalSize<u32>,

    retro_res: RetroResolution,
    offscreen: OffscreenTarget,
    nearest_sampler: wgpu::Sampler,
    blit_bind_group_layout: wgpu::BindGroupLayout,
    blit_pipeline: wgpu::RenderPipeline,

    scene_uniform_buf: wgpu::Buffer,
    weapon_uniform_buf: wgpu::Buffer,
    scene_bgl: wgpu::BindGroupLayout,
    repeat_nearest_sampler: wgpu::Sampler,
    scene_bind_group: wgpu::BindGroup,
    weapon_bind_group: wgpu::BindGroup,
    sky_pipeline: wgpu::RenderPipeline,
    world_pipeline: wgpu::RenderPipeline,
    line_pipeline: wgpu::RenderPipeline,

    static_mesh: MeshGpu,
    dyn_mesh: MeshGpu,
    weapon_mesh: MeshGpu,

    line_buf: wgpu::Buffer,
    line_vertex_count: u32,
    line_capacity: usize,

    last_viewport_px: [f32; 4],
    egui_renderer: egui_wgpu::Renderer,
}

impl Renderer {
    pub fn new(window: Arc<Window>) -> Self {
        let size = window.inner_size();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..Default::default()
        });
        let surface = instance
            .create_surface(window)
            .expect("Failed to create wgpu surface");

        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
        }))
        .expect("No suitable GPU adapter found");

        let mut required_limits = wgpu::Limits::default();
        required_limits.max_texture_array_layers = adapter
            .limits()
            .max_texture_array_layers
            .clamp(256, 2048);

        let (device, queue) = pollster::block_on(adapter.request_device(
            &wgpu::DeviceDescriptor {
                label: Some("Giertka Device"),
                required_features: wgpu::Features::empty(),
                required_limits,
                memory_hints: wgpu::MemoryHints::default(),
            },
            None,
        ))
        .expect("Failed to create wgpu device");

        let caps = surface.get_capabilities(&adapter);
        let surface_format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: surface_format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);

        // Upload 64x64 procedural + custom PNG + active GLB skin texture array
        let repeat_nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Retro Repeat Nearest"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("Blit Nearest"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let initial_uniform = SceneUniform {
            view_proj: Mat4::IDENTITY.to_cols_array_2d(),
            inv_view_proj: Mat4::IDENTITY.to_cols_array_2d(),
            camera_pos: [0.0; 4],
            fog_color: [0.06, 0.05, 0.06, 12.0],
            ambient_and_fog: [0.22, 0.21, 0.24, 48.0],
            sky_zenith: [0.055, 0.04, 0.085, 0.0],
            sky_horizon: [0.18, 0.11, 0.21, 0.4],
            sky_cloud: [0.36, 0.16, 0.14, 0.0],
            sun_dir: [0.45, 0.85, 0.35, 0.24],
            flags: [0; 4],
            lights: [PointLightGpu {
                pos_radius: [0.0; 4],
                color_intensity: [0.0; 4],
            }; MAX_LIGHTS],
        };
        let scene_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Scene Uniform Buffer"),
            contents: bytemuck::bytes_of(&initial_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
        let weapon_uniform_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Weapon Uniform Buffer"),
            contents: bytemuck::bytes_of(&initial_uniform),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let scene_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Scene BGL"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });

        let (scene_bind_group, weapon_bind_group) = Self::build_atlas_bind_groups(
            &device,
            &queue,
            &scene_bgl,
            &repeat_nearest_sampler,
            &scene_uniform_buf,
            &weapon_uniform_buf,
        );

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("World Shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("shader.wgsl"))),
        });

        let world_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("World Pipeline Layout"),
            bind_group_layouts: &[&scene_bgl],
            push_constant_ranges: &[],
        });

        let offscreen_format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let depth_format = wgpu::TextureFormat::Depth32Float;

        let sky_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Quake Sky Pipeline"),
            layout: Some(&world_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_sky",
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_sky",
                targets: &[Some(wgpu::ColorTargetState {
                    format: offscreen_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let world_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("World Pipeline"),
            layout: Some(&world_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_main",
                buffers: &[Vertex::LAYOUT],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_main",
                targets: &[Some(wgpu::ColorTargetState {
                    format: offscreen_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: true,
                depth_compare: wgpu::CompareFunction::Less,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let line_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Line Gizmo Pipeline"),
            layout: Some(&world_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: "vs_line",
                buffers: &[LineVertex::LAYOUT],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: "fs_line",
                targets: &[Some(wgpu::ColorTargetState {
                    format: offscreen_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::LineList,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::LessEqual,
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let blit_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Blit Shader"),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(include_str!("blit.wgsl"))),
        });

        let blit_bind_group_layout =
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Blit BGL"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D2,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });

        let blit_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("Blit Pipeline Layout"),
            bind_group_layouts: &[&blit_bind_group_layout],
            push_constant_ranges: &[],
        });

        let blit_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("Blit Pipeline"),
            layout: Some(&blit_layout),
            vertex: wgpu::VertexState {
                module: &blit_shader,
                entry_point: "vs_blit",
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &blit_shader,
                entry_point: "fs_blit",
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface_format,
                    blend: Some(wgpu::BlendState::REPLACE),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        });

        let retro_res = RetroResolution::P360;
        let offscreen = Self::create_offscreen_target(
            &device,
            &blit_bind_group_layout,
            &nearest_sampler,
            config.width,
            config.height,
            retro_res,
        );

        let static_mesh = MeshGpu::empty(&device, "Static World");
        let dyn_mesh = MeshGpu::empty(&device, "Dynamic Entities");
        let weapon_mesh = MeshGpu::empty(&device, "Weapon Viewmodel");

        let line_capacity = 2048;
        let line_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Line Gizmo VB"),
            size: (line_capacity * std::mem::size_of::<LineVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let egui_renderer = egui_wgpu::Renderer::new(&device, surface_format, None, 1, false);

        Self {
            surface,
            device,
            queue,
            config,
            size,
            retro_res,
            offscreen,
            nearest_sampler,
            blit_bind_group_layout,
            blit_pipeline,
            scene_uniform_buf,
            weapon_uniform_buf,
            scene_bgl,
            repeat_nearest_sampler,
            scene_bind_group,
            weapon_bind_group,
            sky_pipeline,
            world_pipeline,
            line_pipeline,
            static_mesh,
            dyn_mesh,
            weapon_mesh,
            line_buf,
            line_vertex_count: 0,
            line_capacity,
            last_viewport_px: [0.0, 0.0, size.width.max(1) as f32, size.height.max(1) as f32],
            egui_renderer,
        }
    }

    fn compute_offscreen_dims(
        win_w: u32,
        win_h: u32,
        res: RetroResolution,
    ) -> (u32, u32) {
        let w = win_w.max(1);
        let h = win_h.max(1);
        match res.target_height() {
            Some(target_h) if h > target_h => {
                let target_w = ((w as f32 * target_h as f32) / h as f32).round().max(1.0) as u32;
                (target_w, target_h)
            }
            _ => (w, h),
        }
    }

    fn create_offscreen_target(
        device: &wgpu::Device,
        blit_bgl: &wgpu::BindGroupLayout,
        nearest_sampler: &wgpu::Sampler,
        win_w: u32,
        win_h: u32,
        res: RetroResolution,
    ) -> OffscreenTarget {
        let (width, height) = Self::compute_offscreen_dims(win_w, win_h, res);

        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Retro Color Target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Retro Depth Target"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let blit_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Blit BG"),
            layout: blit_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(nearest_sampler),
                },
            ],
        });

        OffscreenTarget {
            width,
            height,
            color_view,
            depth_view,
            blit_bind_group,
        }
    }

    pub fn viewport_rect_px(&self) -> [f32; 4] {
        self.last_viewport_px
    }

    pub fn offscreen_size(&self) -> (u32, u32) {
        (self.offscreen.width, self.offscreen.height)
    }

    pub fn retro_resolution(&self) -> RetroResolution {
        self.retro_res
    }

    pub fn set_retro_resolution(&mut self, res: RetroResolution) {
        if self.retro_res != res {
            self.retro_res = res;
            self.offscreen = Self::create_offscreen_target(
                &self.device,
                &self.blit_bind_group_layout,
                &self.nearest_sampler,
                self.config.width,
                self.config.height,
                self.retro_res,
            );
        }
    }

    pub fn resize(&mut self, new_size: winit::dpi::PhysicalSize<u32>) {
        if new_size.width > 0 && new_size.height > 0 {
            self.size = new_size;
            self.config.width = new_size.width;
            self.config.height = new_size.height;
            self.surface.configure(&self.device, &self.config);
            self.offscreen = Self::create_offscreen_target(
                &self.device,
                &self.blit_bind_group_layout,
                &self.nearest_sampler,
                self.config.width,
                self.config.height,
                self.retro_res,
            );
        }
    }

    pub fn upload_level_mesh(&mut self, vertices: &[Vertex], indices: &[u32]) {
        self.static_mesh.upload(&self.device, "Static World", vertices, indices);
    }

    pub fn upload_dynamic_mesh(&mut self, vertices: &[Vertex], indices: &[u32]) {
        self.dyn_mesh.upload(&self.device, "Dynamic Entities", vertices, indices);
    }

    pub fn upload_weapon_mesh(&mut self, vertices: &[Vertex], indices: &[u32]) {
        self.weapon_mesh.upload(&self.device, "Weapon Viewmodel", vertices, indices);
    }

    pub fn reload_textures(&mut self) {
        let (scene_bg, weapon_bg) = Self::build_atlas_bind_groups(
            &self.device,
            &self.queue,
            &self.scene_bgl,
            &self.repeat_nearest_sampler,
            &self.scene_uniform_buf,
            &self.weapon_uniform_buf,
        );
        self.scene_bind_group = scene_bg;
        self.weapon_bind_group = weapon_bg;
    }

    fn build_atlas_bind_groups(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        scene_bgl: &wgpu::BindGroupLayout,
        repeat_nearest_sampler: &wgpu::Sampler,
        scene_uniform_buf: &wgpu::Buffer,
        weapon_uniform_buf: &wgpu::Buffer,
    ) -> (wgpu::BindGroup, wgpu::BindGroup) {
        let mut tex_entries = load_all_textures();
        let max_layers = device.limits().max_texture_array_layers.max(1) as usize;
        if tex_entries.len() > max_layers {
            tex_entries.truncate(max_layers);
        }
        let tex_array = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Retro Texture Array"),
            size: wgpu::Extent3d {
                width: TEX_SIZE,
                height: TEX_SIZE,
                depth_or_array_layers: tex_entries.len().max(1) as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        for (i, entry) in tex_entries.iter().enumerate() {
            queue.write_texture(
                wgpu::ImageCopyTexture {
                    texture: &tex_array,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: i as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &entry.pixels,
                wgpu::ImageDataLayout {
                    offset: 0,
                    bytes_per_row: Some(TEX_SIZE * 4),
                    rows_per_image: Some(TEX_SIZE),
                },
                wgpu::Extent3d {
                    width: TEX_SIZE,
                    height: TEX_SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }

        let tex_array_view = tex_array.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });

        let scene_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Scene BG"),
            layout: scene_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: scene_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&tex_array_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(repeat_nearest_sampler),
                },
            ],
        });
        let weapon_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Weapon BG"),
            layout: scene_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: weapon_uniform_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&tex_array_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(repeat_nearest_sampler),
                },
            ],
        });
        (scene_bind_group, weapon_bind_group)
    }

    pub fn upload_lines(&mut self, lines: &[LineVertex]) {
        self.line_vertex_count = lines.len() as u32;
        if lines.is_empty() {
            return;
        }
        if lines.len() > self.line_capacity {
            self.line_capacity = lines.len().next_power_of_two();
            self.line_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Line Gizmo VB"),
                size: (self.line_capacity * std::mem::size_of::<LineVertex>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        self.queue
            .write_buffer(&self.line_buf, 0, bytemuck::cast_slice(lines));
    }

    pub fn render(
        &mut self,
        window: &Window,
        camera: &Camera,
        lights: &[PointLight],
        time: f32,
        time_hour: f32,
        dither: bool,
        muzzle_flash: f32,
        egui_ctx: &egui::Context,
        egui_state: &mut egui_winit::State,
        mut build_ui: impl FnMut(&egui::Context) -> Option<egui::Rect>,
    ) -> Result<(), wgpu::SurfaceError> {
        let output = self.surface.get_current_texture()?;
        let surface_view = output
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let raw_input = egui_state.take_egui_input(window);
        let mut viewport_rect_pts: Option<egui::Rect> = None;
        let full_output = egui_ctx.run(raw_input, |ctx| {
            viewport_rect_pts = build_ui(ctx);
        });
        egui_state.handle_platform_output(window, full_output.platform_output);

        let ppp = full_output.pixels_per_point;
        let surf_w = self.config.width.max(1) as f32;
        let surf_h = self.config.height.max(1) as f32;
        let viewport_px = if let Some(r) = viewport_rect_pts {
            let x = (r.min.x * ppp).clamp(0.0, surf_w - 1.0);
            let y = (r.min.y * ppp).clamp(0.0, surf_h - 1.0);
            let w = (r.width() * ppp).clamp(1.0, surf_w - x);
            let h = (r.height() * ppp).clamp(1.0, surf_h - y);
            [x, y, w, h]
        } else {
            [0.0, 0.0, surf_w, surf_h]
        };
        self.last_viewport_px = viewport_px;

        let aspect = viewport_px[2] / viewport_px[3].max(1.0);
        let mut lights_gpu = [PointLightGpu {
            pos_radius: [0.0; 4],
            color_intensity: [0.0; 4],
        }; MAX_LIGHTS];

        let light_count = lights.len().min(MAX_LIGHTS);
        for (i, l) in lights.iter().take(MAX_LIGHTS).enumerate() {
            lights_gpu[i] = PointLightGpu {
                pos_radius: [l.position[0], l.position[1], l.position[2], l.radius],
                color_intensity: [l.color[0], l.color[1], l.color[2], l.intensity],
            };
        }

        let (fog_color, ambient_and_fog, sky_zenith, sky_horizon, sky_cloud, sun_dir) =
            environment_for_hour(time_hour);
        let vp = camera.view_proj(aspect);
        let uniform = SceneUniform {
            view_proj: vp.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            camera_pos: [camera.position.x, camera.position.y, camera.position.z, time],
            fog_color,
            ambient_and_fog,
            sky_zenith,
            sky_horizon,
            sky_cloud,
            sun_dir,
            flags: [light_count as u32, u32::from(dither), 0, 0],
            lights: lights_gpu,
        };
        self.queue
            .write_buffer(&self.scene_uniform_buf, 0, bytemuck::bytes_of(&uniform));

        if self.weapon_mesh.index_count > 0 {
            let w_proj = Mat4::perspective_rh(65.0_f32.to_radians(), aspect.max(0.1), 0.02, 10.0);
            let mut w_lights = [PointLightGpu {
                pos_radius: [0.0; 4],
                color_intensity: [0.0; 4],
            }; MAX_LIGHTS];
            let mut w_light_count = 1_u32;
            w_lights[0] = PointLightGpu {
                pos_radius: [0.15, 0.35, -0.25, 4.0],
                color_intensity: [0.85, 0.85, 0.9, 1.2],
            };
            if muzzle_flash > 0.05 {
                w_lights[1] = PointLightGpu {
                    pos_radius: [0.22, -0.15, -1.0, 4.0],
                    color_intensity: [1.0, 0.65, 0.25, 3.2 * muzzle_flash],
                };
                w_light_count = 2;
            }
            let w_uniform = SceneUniform {
                view_proj: w_proj.to_cols_array_2d(),
                inv_view_proj: w_proj.inverse().to_cols_array_2d(),
                camera_pos: [0.0, 0.0, 0.0, time],
                fog_color: [0.05, 0.045, 0.055, 50.0],
                ambient_and_fog: [0.35, 0.35, 0.38, 100.0],
                sky_zenith: [0.0; 4],
                sky_horizon: [0.0; 4],
                sky_cloud: [0.0; 4],
                sun_dir: [0.25, 0.8, 0.4, 0.3],
                flags: [w_light_count, u32::from(dither), 0, 0],
                lights: w_lights,
            };
            self.queue
                .write_buffer(&self.weapon_uniform_buf, 0, bytemuck::bytes_of(&w_uniform));
        }

        let paint_jobs = egui_ctx.tessellate(full_output.shapes, full_output.pixels_per_point);
        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [self.config.width, self.config.height],
            pixels_per_point: full_output.pixels_per_point,
        };

        for (id, image_delta) in &full_output.textures_delta.set {
            self.egui_renderer
                .update_texture(&self.device, &self.queue, *id, image_delta);
        }

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Main Encoder"),
            });

        self.egui_renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &paint_jobs,
            &screen_descriptor,
        );

        // Pass 1: 3D Retro Offscreen Pass
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Retro 3D Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.offscreen.color_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.05,
                            g: 0.045,
                            b: 0.055,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.offscreen.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            pass.set_pipeline(&self.sky_pipeline);
            pass.set_bind_group(0, &self.scene_bind_group, &[]);
            pass.draw(0..3, 0..1);

            if self.static_mesh.index_count > 0 {
                pass.set_pipeline(&self.world_pipeline);
                pass.set_bind_group(0, &self.scene_bind_group, &[]);
                pass.set_vertex_buffer(0, self.static_mesh.vertex_buf.slice(..));
                pass.set_index_buffer(
                    self.static_mesh.index_buf.slice(..),
                    wgpu::IndexFormat::Uint32,
                );
                pass.draw_indexed(0..self.static_mesh.index_count, 0, 0..1);
            }

            if self.dyn_mesh.index_count > 0 {
                pass.set_pipeline(&self.world_pipeline);
                pass.set_bind_group(0, &self.scene_bind_group, &[]);
                pass.set_vertex_buffer(0, self.dyn_mesh.vertex_buf.slice(..));
                pass.set_index_buffer(
                    self.dyn_mesh.index_buf.slice(..),
                    wgpu::IndexFormat::Uint32,
                );
                pass.draw_indexed(0..self.dyn_mesh.index_count, 0, 0..1);
            }

            if self.line_vertex_count > 0 {
                pass.set_pipeline(&self.line_pipeline);
                pass.set_bind_group(0, &self.scene_bind_group, &[]);
                pass.set_vertex_buffer(0, self.line_buf.slice(..));
                pass.draw(0..self.line_vertex_count, 0..1);
            }
        }

        // Pass 1b: FPP Weapon Viewmodel (clears depth so weapon never clips into walls)
        if self.weapon_mesh.index_count > 0 {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Weapon Viewmodel Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.offscreen.color_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.offscreen.depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            pass.set_pipeline(&self.world_pipeline);
            pass.set_bind_group(0, &self.weapon_bind_group, &[]);
            pass.set_vertex_buffer(0, self.weapon_mesh.vertex_buf.slice(..));
            pass.set_index_buffer(
                self.weapon_mesh.index_buf.slice(..),
                wgpu::IndexFormat::Uint32,
            );
            pass.draw_indexed(0..self.weapon_mesh.index_count, 0, 0..1);
        }

        // Pass 2: Blit retro offscreen buffer to swapchain
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Blit Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &surface_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });

            pass.set_viewport(
                viewport_px[0],
                viewport_px[1],
                viewport_px[2],
                viewport_px[3],
                0.0,
                1.0,
            );
            pass.set_pipeline(&self.blit_pipeline);
            pass.set_bind_group(0, &self.offscreen.blit_bind_group, &[]);
            pass.draw(0..3, 0..1);
        }

        // Pass 3: Native-resolution egui overlay
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Egui Overlay Pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &surface_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            let mut pass = pass.forget_lifetime();
            self.egui_renderer
                .render(&mut pass, &paint_jobs, &screen_descriptor);
        }

        self.queue.submit(std::iter::once(encoder.finish()));
        output.present();

        for id in &full_output.textures_delta.free {
            self.egui_renderer.free_texture(id);
        }

        Ok(())
    }
}
