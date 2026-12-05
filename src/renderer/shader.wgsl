struct PointLightGpu {
    pos_radius: vec4<f32>,
    color_intensity: vec4<f32>,
};

struct SceneUniform {
    view_proj: mat4x4<f32>,
    inv_view_proj: mat4x4<f32>,
    camera_pos: vec4<f32>,
    fog_color: vec4<f32>,      // rgb = color, w = fog_start
    ambient_and_fog: vec4<f32>, // rgb = ambient, w = fog_end
    sky_zenith: vec4<f32>,     // rgb = zenith color, w = star_amount (0..1)
    sky_horizon: vec4<f32>,    // rgb = mid/horizon cloud color, w = sun_disc_strength
    sky_cloud: vec4<f32>,      // rgb = cloud highlight color, w = unused
    sun_dir: vec4<f32>,        // xyz = normalized light dir, w = directional intensity
    flags: vec4<u32>,          // x = light_count, y = quantize_dither
    lights: array<PointLightGpu, 16>,
};

@group(0) @binding(0)
var<uniform> u_scene: SceneUniform;

@group(0) @binding(1)
var t_array: texture_2d_array<f32>;

@group(0) @binding(2)
var s_retro: sampler;

struct VertexIn {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) tex_index: u32,
};

struct VertexOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_pos: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    @location(3) @interpolate(flat) tex_index: u32,
};

@vertex
fn vs_main(in: VertexIn) -> VertexOut {
    var out: VertexOut;
    out.clip_position = u_scene.view_proj * vec4<f32>(in.position, 1.0);
    out.world_pos = in.position;
    out.normal = in.normal;
    out.uv = in.uv;
    out.tex_index = in.tex_index;
    return out;
}

fn bayer4x4(pos: vec2<f32>) -> f32 {
    let x = i32(pos.x) & 3;
    let y = i32(pos.y) & 3;
    let idx = y * 4 + x;
    var m: f32 = 0.0;
    if (idx == 0) { m = 0.0; }
    else if (idx == 1) { m = 8.0; }
    else if (idx == 2) { m = 2.0; }
    else if (idx == 3) { m = 10.0; }
    else if (idx == 4) { m = 12.0; }
    else if (idx == 5) { m = 4.0; }
    else if (idx == 6) { m = 14.0; }
    else if (idx == 7) { m = 6.0; }
    else if (idx == 8) { m = 3.0; }
    else if (idx == 9) { m = 11.0; }
    else if (idx == 10) { m = 1.0; }
    else if (idx == 11) { m = 9.0; }
    else if (idx == 12) { m = 15.0; }
    else if (idx == 13) { m = 7.0; }
    else if (idx == 14) { m = 13.0; }
    else { m = 5.0; }
    return (m / 16.0) - 0.5;
}

@fragment
fn fs_main(in: VertexOut) -> @location(0) vec4<f32> {
    let t = u_scene.camera_pos.w;
    let is_water = (in.tex_index == 70u || in.tex_index == 71u);
    let is_lava = (in.tex_index == 5u);
    let is_slime = (in.tex_index == 11u);
    let is_flat = abs(in.normal.y) > 0.5;
    var sample_uv = in.uv;
    if (is_water) {
        let flow = select(0.28, 0.14, in.tex_index == 71u);
        if (is_flat) {
            sample_uv.x += t * flow + sin(in.world_pos.z * 2.2 + t * 2.8) * 0.055 + cos(in.world_pos.x * 1.5 - t * 2.0) * 0.025;
            sample_uv.y += t * (flow * 0.65) + cos(in.world_pos.x * 2.2 + t * 2.4) * 0.055 + sin(in.world_pos.z * 1.5 + t * 1.8) * 0.025;
        } else {
            sample_uv.x += sin(in.world_pos.y * 3.0 + t * 3.6) * 0.045;
            sample_uv.y -= t * (flow * 2.1);
        }
    } else if (is_lava || is_slime) {
        let lava_spd = select(0.11, 0.085, is_lava);
        if (is_flat) {
            sample_uv.x += t * lava_spd + sin(in.world_pos.z * 1.6 + t * 1.8) * 0.045 + cos(in.world_pos.x * 2.1 - t * 1.3) * 0.025;
            sample_uv.y += t * (lava_spd * 0.65) + cos(in.world_pos.x * 1.6 + t * 1.5) * 0.045 + sin(in.world_pos.z * 2.1 + t * 1.1) * 0.025;
        } else {
            sample_uv.x += sin(in.world_pos.y * 2.4 + t * 2.2) * 0.04;
            sample_uv.y -= t * 0.24;
        }
    }
    let texel = textureSample(t_array, s_retro, sample_uv, i32(in.tex_index));

    // Self-illuminated animated surfaces: Lava (5), ToxicSlime (11), Slipgate (12),
    // PlasmaCore (41), MagmaCracks (42), NeonTech (43), GoldRune (44), CrimsonPortal (45).
    if (is_lava || is_slime || in.tex_index == 12u
        || (in.tex_index >= 41u && in.tex_index <= 45u)
        || (in.tex_index >= 65u && in.tex_index <= 67u)) {
        let pulse = select(
            0.90 + 0.12 * sin(t * 3.5 + in.world_pos.x + in.world_pos.z),
            0.94 + 0.16 * sin(t * 3.8 + in.world_pos.x * 1.7 + in.world_pos.z * 1.3),
            is_lava
        );
        var lit_glow = texel.rgb * 1.18 * pulse;
        let dist = distance(in.world_pos, u_scene.camera_pos.xyz);
        let fog_factor = clamp(
            (dist - u_scene.fog_color.w) / max(u_scene.ambient_and_fog.w - u_scene.fog_color.w, 0.001),
            0.0,
            0.85
        );
        lit_glow = mix(lit_glow, u_scene.fog_color.rgb, fog_factor);
        return vec4<f32>(lit_glow, 1.0);
    }

    // Subtle directional shading by face orientation (driven by time-of-day sun/moon light).
    let sun_dir = normalize(u_scene.sun_dir.xyz);
    let n_dot_l = max(dot(normalize(in.normal), sun_dir), 0.0);
    let sun_tint = mix(vec3<f32>(0.55, 0.65, 0.9), vec3<f32>(1.0, 0.96, 0.88), clamp(u_scene.sun_dir.w * 2.2, 0.0, 1.0));
    var total_light = u_scene.ambient_and_fog.rgb + sun_tint * (u_scene.sun_dir.w * n_dot_l);

    let count = min(u_scene.flags.x, 16u);
    for (var i: u32 = 0u; i < count; i = i + 1u) {
        let light = u_scene.lights[i];
        let to_light = light.pos_radius.xyz - in.world_pos;
        let d = length(to_light);
        let radius = max(light.pos_radius.w, 0.001);
        if (d < radius) {
            let atten = 1.0 - (d / radius);
            let falloff = atten * atten;
            let dir_factor = max(dot(normalize(in.normal), normalize(to_light)), 0.15);
            total_light += light.color_intensity.rgb * (light.color_intensity.w * falloff * dir_factor);
        }
    }

    var color = texel.rgb * total_light;
    if (is_water) {
        let shimmer = 0.14 + 0.08 * sin(in.world_pos.x * 2.5 + in.world_pos.z * 1.9 + t * 3.4);
        let water_tint = select(vec3<f32>(0.25, 0.55, 0.95), vec3<f32>(0.22, 0.65, 0.35), in.tex_index == 71u);
        color = max(color, texel.rgb * 0.42) + water_tint * shimmer;
    }

    // Quake-style distance fog.
    let dist = distance(in.world_pos, u_scene.camera_pos.xyz);
    let fog_factor = clamp(
        (dist - u_scene.fog_color.w) / max(u_scene.ambient_and_fog.w - u_scene.fog_color.w, 0.001),
        0.0,
        1.0
    );
    color = mix(color, u_scene.fog_color.rgb, fog_factor);

    // Optional retro 5-bit color quantization with 4x4 Bayer dithering.
    if (u_scene.flags.y != 0u) {
        let dither = bayer4x4(in.clip_position.xy) / 31.0;
        color = clamp(floor((color + dither) * 31.0 + 0.5) / 31.0, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(color, 1.0);
}

// --- Line / wireframe gizmo shader ---

struct LineIn {
    @location(0) position: vec3<f32>,
    @location(1) color: vec4<f32>,
};

struct LineOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
};

@vertex
fn vs_line(in: LineIn) -> LineOut {
    var out: LineOut;
    out.clip_position = u_scene.view_proj * vec4<f32>(in.position, 1.0);
    out.color = in.color;
    return out;
}

@fragment
fn fs_line(in: LineOut) -> @location(0) vec4<f32> {
    return in.color;
}

// --- Quake 1 style dual-layer scrolling storm sky ---

struct SkyOut {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) ndc: vec2<f32>,
};

@vertex
fn vs_sky(@builtin(vertex_index) idx: u32) -> SkyOut {
    var pos = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0)
    );
    var out: SkyOut;
    out.clip_position = vec4<f32>(pos[idx], 0.9999, 1.0);
    out.ndc = pos[idx];
    return out;
}

fn sky_hash(p: vec2<f32>) -> f32 {
    let h = dot(p, vec2<f32>(127.1, 311.7));
    return fract(sin(h) * 43758.5453123);
}

fn sky_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = sky_hash(i);
    let b = sky_hash(i + vec2<f32>(1.0, 0.0));
    let c = sky_hash(i + vec2<f32>(0.0, 1.0));
    let d = sky_hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn sky_fbm(p: vec2<f32>) -> f32 {
    var v: f32 = 0.0;
    var amp: f32 = 0.55;
    var q = p;
    for (var i: i32 = 0; i < 3; i = i + 1) {
        v += amp * sky_noise(q);
        q = q * 2.07 + vec2<f32>(7.3, 11.1);
        amp *= 0.5;
    }
    return v;
}

@fragment
fn fs_sky(in: SkyOut) -> @location(0) vec4<f32> {
    let far_clip = u_scene.inv_view_proj * vec4<f32>(in.ndc, 1.0, 1.0);
    let world_far = far_clip.xyz / max(far_clip.w, 0.0001);
    let dir = normalize(world_far - u_scene.camera_pos.xyz);

    let time = u_scene.camera_pos.w;
    let dome_uv = dir.xz / (abs(dir.y) + 0.22);
    // Retro texel snap on sky dome
    let uv_base = floor(dome_uv * 28.0) / 28.0;

    let layer1 = sky_fbm(uv_base * 1.15 + vec2<f32>(time * 0.055, time * 0.03));
    let layer2 = sky_fbm(uv_base * 2.1 + vec2<f32>(-time * 0.09, time * 0.05));
    let cloud = clamp(layer1 * 0.6 + layer2 * 0.55, 0.0, 1.0);

    let deep_sky = u_scene.sky_zenith.rgb;
    let mid_cloud = u_scene.sky_horizon.rgb;
    let storm_glow = u_scene.sky_cloud.rgb;

    var sky_col = mix(deep_sky, mid_cloud, smoothstep(0.25, 0.65, cloud));
    sky_col = mix(sky_col, storm_glow, smoothstep(0.62, 0.92, cloud));

    // Pixel stars at night / twilight when cloud cover lets them shine through
    let star_amt = u_scene.sky_zenith.w;
    if (star_amt > 0.02 && dir.y > 0.02) {
        let star_cell = floor(dir.xz / (abs(dir.y) + 0.15) * 95.0);
        let h = sky_hash(star_cell);
        if (h > 0.986) {
            let twinkle = 0.65 + 0.35 * sin(time * 2.5 + h * 120.0);
            sky_col += vec3<f32>(0.85, 0.9, 1.0) * (star_amt * twinkle * (1.0 - cloud * 0.65));
        }
    }

    // Crisp retro sun / moon disc aligned with sky sun_dir
    let sun_align = max(dot(dir, normalize(u_scene.sun_dir.xyz)), 0.0);
    let disc = smoothstep(0.9965, 0.9985, sun_align);
    let halo = pow(sun_align, 28.0) * 0.35;
    let disc_tint = mix(vec3<f32>(0.78, 0.86, 1.0), vec3<f32>(1.0, 0.92, 0.65), 1.0 - star_amt * 0.85);
    sky_col += disc_tint * (disc * u_scene.sky_horizon.w + halo * u_scene.sky_horizon.w);

    let horizon = smoothstep(-0.04, 0.18, dir.y);
    sky_col = mix(u_scene.fog_color.rgb, sky_col, horizon);

    if (u_scene.flags.y != 0u) {
        let dither = bayer4x4(in.clip_position.xy) / 31.0;
        sky_col = clamp(floor((sky_col + dither) * 31.0 + 0.5) / 31.0, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return vec4<f32>(sky_col, 1.0);
}
