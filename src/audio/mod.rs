//! Quake Sound Bulb WAV/PAK sound loader with layered procedural 22050 Hz synth fallbacks via `rodio`.

use flate2::read::DeflateDecoder;
use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, OutputStreamHandle};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};

const SAMPLE_RATE: u32 = 22_050;
const SOUNDS_DIR: &str = "assets/sounds";
/// Minimum downward impact speed (m/s) required to play the heavy/pain fall sound
/// (normal flat-ground jump lands around ~8.2 m/s and stays silent).
pub const HIGH_FALL_IMPACT_SPEED: f32 = 10.8;

#[derive(Clone)]
struct SoundClip {
    sample_rate: u32,
    samples: Vec<f32>,
}

impl SoundClip {
    fn from_synth(samples: Vec<f32>) -> Self {
        Self {
            sample_rate: SAMPLE_RATE,
            samples,
        }
    }
}

pub struct AudioEngine {
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    pub muted: bool,
    pub master_volume: f32,
    rr_counter: AtomicUsize,
    step_clips: Vec<SoundClip>,
    jump_clips: Vec<SoundClip>,
    land_soft_clips: Vec<SoundClip>,
    land_heavy_clips: Vec<SoundClip>,
    slide_clips: Vec<SoundClip>,
    shotgun_clips: Vec<SoundClip>,
    nailgun_clips: Vec<SoundClip>,
    hit_clips: Vec<SoundClip>,
    hurt_clips: Vec<SoundClip>,
    door_clips: Vec<SoundClip>,
    pickup_clips: Vec<SoundClip>,
    rocket_clips: Vec<SoundClip>,
    explosion_clips: Vec<SoundClip>,
    enemy_alert_clips: Vec<SoundClip>,
    enemy_death_clips: Vec<SoundClip>,
    portal_clips: Vec<SoundClip>,
    jump_pad_clips: Vec<SoundClip>,
    reload_clips: Vec<SoundClip>,
    dry_fire_clips: Vec<SoundClip>,
    railgun_clips: Vec<SoundClip>,
    powerup_clips: Vec<SoundClip>,
    splash_clips: Vec<SoundClip>,
    secret_clips: Vec<SoundClip>,
    fish_alert_clips: Vec<SoundClip>,
    fish_bite_clips: Vec<SoundClip>,
    fish_death_clips: Vec<SoundClip>,
    backpack_clips: Vec<SoundClip>,
    gib_clips: Vec<SoundClip>,
    frag_clips: Vec<SoundClip>,
}

impl AudioEngine {
    pub fn new() -> Self {
        let (_stream, handle) = match OutputStream::try_default() {
            Ok((s, h)) => (Some(s), Some(h)),
            Err(e) => {
                log::warn!("Audio output unavailable ({e}); continuing muted.");
                (None, None)
            }
        };
        Self::with_backend(_stream, handle, Path::new(SOUNDS_DIR))
    }

    fn with_backend(
        stream: Option<OutputStream>,
        handle: Option<OutputStreamHandle>,
        sounds_dir: &Path,
    ) -> Self {
        let bank = SoundBank::load_from_dir(sounds_dir);
        let pick = |candidates: &[(&str, &str)], fallback: fn() -> Vec<f32>| -> Vec<SoundClip> {
            let found = bank.collect_clips(candidates);
            if found.is_empty() {
                vec![SoundClip::from_synth(fallback())]
            } else {
                found
            }
        };

        let engine = Self {
            _stream: stream,
            handle,
            muted: false,
            master_volume: 1.0,
            rr_counter: AtomicUsize::new(0),
            step_clips: pick(
                &[
                    ("hipnotic", "sound/misc/foot1.wav"),
                    ("hipnotic", "sound/misc/foot2.wav"),
                    ("hipnotic", "sound/misc/foot3.wav"),
                    ("hipnotic", "sound/misc/foot4.wav"),
                    ("hipnotic", "sound/misc/foot5.wav"),
                    ("hipnotic", "sound/misc/foot6.wav"),
                    ("hipnotic", "sound/misc/foot7.wav"),
                ],
                synth_step,
            ),
            jump_clips: pick(&[("id1", "sound/player/plyrjmp8.wav")], synth_jump),
            land_soft_clips: pick(&[("id1", "sound/player/land.wav")], synth_land),
            land_heavy_clips: pick(&[("id1", "sound/player/land2.wav")], synth_land),
            slide_clips: pick(
                &[
                    ("id1", "sound/demon/dland2.wav"),
                    ("hipnotic", "sound/misc/rockthud.wav"),
                ],
                synth_slide,
            ),
            shotgun_clips: pick(&[("id1", "sound/weapons/guncock.wav")], synth_shotgun),
            nailgun_clips: pick(&[("id1", "sound/weapons/rocket1i.wav")], synth_nailgun),
            hit_clips: pick(&[("id1", "sound/player/axhit2.wav")], synth_hit),
            hurt_clips: pick(
                &[
                    ("id1", "sound/player/pain1.wav"),
                    ("id1", "sound/player/pain2.wav"),
                    ("id1", "sound/player/pain3.wav"),
                    ("id1", "sound/player/pain4.wav"),
                    ("id1", "sound/player/pain5.wav"),
                    ("id1", "sound/player/pain6.wav"),
                ],
                synth_hurt,
            ),
            door_clips: pick(
                &[
                    ("id1", "sound/doors/stndr1.wav"),
                    ("id1", "sound/doors/doormv1.wav"),
                    ("id1", "sound/doors/airdoor1.wav"),
                ],
                synth_door,
            ),
            pickup_clips: pick(
                &[
                    ("id1", "sound/items/health1.wav"),
                    ("id1", "sound/items/armor1.wav"),
                    ("id1", "sound/weapons/pkup.wav"),
                    ("id1", "sound/items/itembk2.wav"),
                ],
                synth_pickup,
            ),
            rocket_clips: pick(&[("id1", "sound/weapons/sgun1.wav")], synth_rocket),
            explosion_clips: pick(&[("id1", "sound/weapons/r_exp3.wav")], synth_explosion),
            enemy_alert_clips: pick(
                &[
                    ("id1", "sound/soldier/sight1.wav"),
                    ("id1", "sound/enforcer/sight1.wav"),
                    ("id1", "sound/enforcer/sight2.wav"),
                    ("id1", "sound/enforcer/sight3.wav"),
                    ("id1", "sound/enforcer/sight4.wav"),
                    ("id1", "sound/knight/ksight.wav"),
                    ("id1", "sound/demon/sight1.wav"),
                    ("id1", "sound/ogre/ogwake.wav"),
                ],
                synth_enemy_alert,
            ),
            enemy_death_clips: pick(
                &[
                    ("id1", "sound/soldier/death1.wav"),
                    ("id1", "sound/enforcer/death1.wav"),
                    ("id1", "sound/knight/kdeath.wav"),
                    ("id1", "sound/demon/ddeath.wav"),
                    ("id1", "sound/ogre/ogdth.wav"),
                ],
                synth_enemy_death,
            ),
            portal_clips: pick(
                &[
                    ("id1", "sound/misc/r_tele1.wav"),
                    ("id1", "sound/misc/r_tele2.wav"),
                    ("id1", "sound/misc/r_tele3.wav"),
                    ("id1", "sound/misc/r_tele4.wav"),
                    ("id1", "sound/misc/r_tele5.wav"),
                ],
                synth_portal,
            ),
            jump_pad_clips: pick(
                &[
                    ("hipnotic", "sound/hipitems/empathy.wav"),
                    ("id1", "sound/misc/trigger1.wav"),
                ],
                synth_jump_pad,
            ),
            reload_clips: pick(&[("id1", "sound/weapons/lock4.wav")], synth_reload),
            dry_fire_clips: pick(
                &[
                    ("hipnotic", "sound/misc/click.wav"),
                    ("id1", "sound/misc/menu3.wav"),
                ],
                synth_dry_fire,
            ),
            railgun_clips: pick(
                &[
                    ("hipnotic", "sound/hipweap/laserg.wav"),
                    ("id1", "sound/weapons/lstart.wav"),
                ],
                synth_railgun,
            ),
            powerup_clips: pick(
                &[
                    ("id1", "sound/items/damage.wav"),
                    ("id1", "sound/items/protect.wav"),
                    ("id1", "sound/items/inv1.wav"),
                ],
                synth_powerup,
            ),
            splash_clips: pick(
                &[
                    ("id1", "sound/player/inh2o.wav"),
                    ("id1", "sound/misc/h2ohit1.wav"),
                    ("id1", "sound/misc/water1.wav"),
                    ("id1", "sound/misc/water2.wav"),
                ],
                synth_splash,
            ),
            secret_clips: pick(&[("id1", "sound/misc/secret.wav")], synth_secret),
            fish_alert_clips: pick(&[("id1", "sound/fish/idle.wav")], synth_enemy_alert),
            fish_bite_clips: pick(&[("id1", "sound/fish/bite.wav")], synth_hit),
            fish_death_clips: pick(&[("id1", "sound/fish/death.wav")], synth_enemy_death),
            backpack_clips: pick(&[("id1", "sound/items/itembk2.wav")], synth_pickup),
            gib_clips: pick(
                &[
                    ("id1", "sound/player/gib.wav"),
                    ("id1", "sound/player/udeath.wav"),
                    ("id1", "sound/zombie/z_gib.wav"),
                ],
                synth_explosion,
            ),
            frag_clips: pick(
                &[
                    ("id1", "sound/misc/talk.wav"),
                    ("id1", "sound/player/axhit2.wav"),
                ],
                synth_hit,
            ),
        };

        log::info!(
            "SoundBank loaded {} WAV entries from {}",
            bank.entry_count(),
            sounds_dir.display()
        );
        engine
    }

    fn play_variant(&self, clips: &[SoundClip], volume: f32) {
        if self.muted || self.master_volume <= 0.005 || clips.is_empty() {
            return;
        }
        let Some(handle) = &self.handle else {
            return;
        };
        let idx = self.rr_counter.fetch_add(1, Ordering::Relaxed) % clips.len();
        let clip = &clips[idx];
        let vol = volume * self.master_volume.clamp(0.0, 1.5);
        let scaled: Vec<f32> = clip
            .samples
            .iter()
            .map(|s| (s * vol).clamp(-0.95, 0.95))
            .collect();
        let src = SamplesBuffer::new(1, clip.sample_rate, scaled);
        let _ = handle.play_raw(src);
    }

    pub fn play_step(&self) {
        self.play_variant(&self.step_clips, 0.30);
    }

    pub fn play_jump(&self) {
        self.play_variant(&self.jump_clips, 0.36);
    }

    pub fn play_land(&self, impact_speed: f32) {
        if impact_speed <= HIGH_FALL_IMPACT_SPEED {
            return;
        }
        let vol = (impact_speed / 16.0).clamp(0.32, 0.65);
        if impact_speed > 14.5 {
            self.play_variant(&self.land_heavy_clips, vol);
        } else {
            self.play_variant(&self.land_soft_clips, vol);
        }
    }

    pub fn play_slide(&self) {
        self.play_variant(&self.slide_clips, 0.34);
    }

    pub fn play_shotgun(&self) {
        self.play_variant(&self.shotgun_clips, 0.44);
    }

    pub fn play_nailgun(&self) {
        self.play_variant(&self.nailgun_clips, 0.30);
    }

    pub fn play_hit(&self) {
        self.play_variant(&self.hit_clips, 0.34);
    }

    pub fn play_hurt(&self) {
        self.play_variant(&self.hurt_clips, 0.42);
    }

    pub fn play_door(&self) {
        self.play_variant(&self.door_clips, 0.36);
    }

    pub fn play_pickup(&self) {
        self.play_variant(&self.pickup_clips, 0.36);
    }

    pub fn play_rocket(&self) {
        self.play_variant(&self.rocket_clips, 0.42);
    }

    pub fn play_explosion(&self) {
        self.play_variant(&self.explosion_clips, 0.56);
    }

    pub fn play_enemy_alert(&self) {
        self.play_variant(&self.enemy_alert_clips, 0.36);
    }

    pub fn play_enemy_death(&self) {
        self.play_variant(&self.enemy_death_clips, 0.42);
    }

    pub fn play_portal(&self) {
        self.play_variant(&self.portal_clips, 0.44);
    }

    pub fn play_jump_pad(&self) {
        self.play_variant(&self.jump_pad_clips, 0.42);
    }

    pub fn play_reload(&self) {
        self.play_variant(&self.reload_clips, 0.34);
    }

    pub fn play_dry_fire(&self) {
        self.play_variant(&self.dry_fire_clips, 0.28);
    }

    pub fn play_railgun(&self) {
        self.play_variant(&self.railgun_clips, 0.44);
    }

    pub fn play_powerup(&self) {
        self.play_variant(&self.powerup_clips, 0.46);
    }

    pub fn play_splash(&self) {
        self.play_variant(&self.splash_clips, 0.42);
    }

    pub fn play_secret(&self) {
        self.play_variant(&self.secret_clips, 0.44);
    }

    pub fn play_fish_alert(&self) {
        self.play_variant(&self.fish_alert_clips, 0.42);
    }

    pub fn play_fish_bite(&self) {
        self.play_variant(&self.fish_bite_clips, 0.46);
    }

    pub fn play_fish_death(&self) {
        self.play_variant(&self.fish_death_clips, 0.46);
    }

    pub fn play_backpack(&self) {
        self.play_variant(&self.backpack_clips, 0.44);
    }

    pub fn play_gib(&self) {
        self.play_variant(&self.gib_clips, 0.48);
    }

    pub fn play_frag(&self) {
        self.play_variant(&self.frag_clips, 0.45);
    }
}

struct SoundBank {
    /// Keyed by `(pak_scope, lowercase_entry_path)` e.g. `("id1", "sound/weapons/sgun1.wav")`.
    clips: HashMap<(String, String), SoundClip>,
    /// Fallback keyed by lowercase entry path regardless of scope.
    by_path: HashMap<String, SoundClip>,
}

impl SoundBank {
    fn empty() -> Self {
        Self {
            clips: HashMap::new(),
            by_path: HashMap::new(),
        }
    }

    fn entry_count(&self) -> usize {
        self.clips.len()
    }

    fn insert_wav(&mut self, scope: &str, entry_path: &str, wav_bytes: &[u8]) {
        let Some(clip) = parse_pcm_wav(wav_bytes) else {
            return;
        };
        let norm_scope = scope.to_ascii_lowercase();
        let norm_path = entry_path.replace('\\', "/").to_ascii_lowercase();
        self.by_path.entry(norm_path.clone()).or_insert_with(|| clip.clone());
        self.clips.insert((norm_scope, norm_path), clip);
    }

    fn ingest_pak(&mut self, scope: &str, pak_bytes: &[u8]) {
        if pak_bytes.len() < 12 || &pak_bytes[0..4] != b"PACK" {
            return;
        }
        let dir_off = u32::from_le_bytes(pak_bytes[4..8].try_into().unwrap()) as usize;
        let dir_len = u32::from_le_bytes(pak_bytes[8..12].try_into().unwrap()) as usize;
        if dir_off.saturating_add(dir_len) > pak_bytes.len() {
            return;
        }
        for i in 0..(dir_len / 64) {
            let e = &pak_bytes[dir_off + i * 64..dir_off + (i + 1) * 64];
            let name_end = e[0..56].iter().position(|&b| b == 0).unwrap_or(56);
            let name = String::from_utf8_lossy(&e[0..name_end]).to_string();
            if !name.to_ascii_lowercase().ends_with(".wav") {
                continue;
            }
            let off = u32::from_le_bytes(e[56..60].try_into().unwrap()) as usize;
            let sz = u32::from_le_bytes(e[60..64].try_into().unwrap()) as usize;
            if off.saturating_add(sz) > pak_bytes.len() {
                continue;
            }
            self.insert_wav(scope, &name, &pak_bytes[off..off + sz]);
        }
    }

    fn ingest_zip(&mut self, zip_bytes: &[u8]) {
        let search_start = zip_bytes.len().saturating_sub(65_558);
        let mut eocd_ofs = None;
        for i in (search_start..=zip_bytes.len().saturating_sub(22)).rev() {
            if &zip_bytes[i..i + 4] == b"PK\x05\x06" {
                eocd_ofs = Some(i);
                break;
            }
        }
        let Some(eocd) = eocd_ofs else {
            return;
        };
        let cd_count = u16::from_le_bytes(zip_bytes[eocd + 10..eocd + 12].try_into().unwrap()) as usize;
        let cd_ofs = u32::from_le_bytes(zip_bytes[eocd + 16..eocd + 20].try_into().unwrap()) as usize;

        let mut cur = cd_ofs;
        for _ in 0..cd_count {
            if cur + 46 > zip_bytes.len() || &zip_bytes[cur..cur + 4] != b"PK\x01\x02" {
                break;
            }
            let method = u16::from_le_bytes(zip_bytes[cur + 10..cur + 12].try_into().unwrap());
            let comp_size = u32::from_le_bytes(zip_bytes[cur + 20..cur + 24].try_into().unwrap()) as usize;
            let name_len = u16::from_le_bytes(zip_bytes[cur + 28..cur + 30].try_into().unwrap()) as usize;
            let extra_len = u16::from_le_bytes(zip_bytes[cur + 30..cur + 32].try_into().unwrap()) as usize;
            let comment_len = u16::from_le_bytes(zip_bytes[cur + 32..cur + 34].try_into().unwrap()) as usize;
            let lfh_ofs = u32::from_le_bytes(zip_bytes[cur + 42..cur + 46].try_into().unwrap()) as usize;
            if cur + 46 + name_len > zip_bytes.len() {
                break;
            }
            let fname = String::from_utf8_lossy(&zip_bytes[cur + 46..cur + 46 + name_len]).to_string();
            cur += 46 + name_len + extra_len + comment_len;

            let lower = fname.replace('\\', "/").to_ascii_lowercase();
            let is_pak = lower.ends_with(".pak");
            let is_wav = lower.ends_with(".wav");
            if (!is_pak && !is_wav)
                || lfh_ofs + 30 > zip_bytes.len()
                || &zip_bytes[lfh_ofs..lfh_ofs + 4] != b"PK\x03\x04"
            {
                continue;
            }
            let lfh_nlen = u16::from_le_bytes(zip_bytes[lfh_ofs + 26..lfh_ofs + 28].try_into().unwrap()) as usize;
            let lfh_elen = u16::from_le_bytes(zip_bytes[lfh_ofs + 28..lfh_ofs + 30].try_into().unwrap()) as usize;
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

            if is_pak {
                let scope = lower
                    .split('/')
                    .next()
                    .unwrap_or("pak");
                self.ingest_pak(scope, &decompressed);
            } else if is_wav {
                self.insert_wav("zip", &lower, &decompressed);
            }
        }
    }

    fn load_from_dir(dir: &Path) -> Self {
        let mut bank = Self::empty();
        let Ok(rd) = fs::read_dir(dir) else {
            return bank;
        };
        let mut paths: Vec<_> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            match ext.as_str() {
                "zip" => {
                    if let Ok(bytes) = fs::read(&path) {
                        bank.ingest_zip(&bytes);
                    }
                }
                "pak" => {
                    let scope = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("pak");
                    if let Ok(bytes) = fs::read(&path) {
                        bank.ingest_pak(scope, &bytes);
                    }
                }
                "wav" => {
                    if let (Some(fname), Ok(bytes)) = (path.file_name().and_then(|s| s.to_str()), fs::read(&path)) {
                        bank.insert_wav("loose", fname, &bytes);
                    }
                }
                _ => {}
            }
        }
        bank
    }

    fn collect_clips(&self, specs: &[(&str, &str)]) -> Vec<SoundClip> {
        let mut out = Vec::new();
        for (scope, path) in specs {
            let key_scope = scope.to_ascii_lowercase();
            let key_path = path.to_ascii_lowercase();
            if let Some(c) = self
                .clips
                .get(&(key_scope, key_path.clone()))
                .or_else(|| self.by_path.get(&key_path))
            {
                out.push(c.clone());
            }
        }
        out
    }
}

fn parse_pcm_wav(bytes: &[u8]) -> Option<SoundClip> {
    if bytes.len() < 44 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut pos = 12usize;
    let mut audio_format = 0u16;
    let mut channels = 0u16;
    let mut sample_rate = 0u32;
    let mut bits_per_sample = 0u16;
    let mut pcm_slice: Option<&[u8]> = None;

    while pos + 8 <= bytes.len() {
        let cid = &bytes[pos..pos + 4];
        let csz = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().ok()?) as usize;
        let data_start = pos + 8;
        let data_end = data_start.saturating_add(csz).min(bytes.len());
        if cid == b"fmt " && data_end - data_start >= 16 {
            let f = &bytes[data_start..data_end];
            audio_format = u16::from_le_bytes(f[0..2].try_into().ok()?);
            channels = u16::from_le_bytes(f[2..4].try_into().ok()?);
            sample_rate = u32::from_le_bytes(f[4..8].try_into().ok()?);
            bits_per_sample = u16::from_le_bytes(f[14..16].try_into().ok()?);
        } else if cid == b"data" {
            pcm_slice = Some(&bytes[data_start..data_end]);
            break;
        }
        pos = data_start + csz + (csz & 1);
    }

    let data = pcm_slice?;
    if channels == 0 || channels > 2 || sample_rate < 4_000 {
        return None;
    }
    let ch = channels as usize;
    let mut samples = match (audio_format, bits_per_sample) {
        (1, 8) => {
            let frames = data.len() / ch;
            let mut out = Vec::with_capacity(frames);
            for frame in data.chunks_exact(ch) {
                let mut sum = 0.0_f32;
                for &b in frame {
                    sum += (b as f32 - 128.0) / 128.0;
                }
                out.push((sum / ch as f32).clamp(-1.0, 1.0));
            }
            out
        }
        (1, 16) => {
            let stride = ch * 2;
            let frames = data.len() / stride;
            let mut out = Vec::with_capacity(frames);
            for frame in data.chunks_exact(stride) {
                let mut sum = 0.0_f32;
                for c in 0..ch {
                    let v = i16::from_le_bytes([frame[c * 2], frame[c * 2 + 1]]);
                    sum += v as f32 / 32768.0;
                }
                out.push((sum / ch as f32).clamp(-1.0, 1.0));
            }
            out
        }
        (3, 32) => {
            let stride = ch * 4;
            let frames = data.len() / stride;
            let mut out = Vec::with_capacity(frames);
            for frame in data.chunks_exact(stride) {
                let mut sum = 0.0_f32;
                for c in 0..ch {
                    let v = f32::from_le_bytes([
                        frame[c * 4],
                        frame[c * 4 + 1],
                        frame[c * 4 + 2],
                        frame[c * 4 + 3],
                    ]);
                    sum += v;
                }
                out.push((sum / ch as f32).clamp(-1.0, 1.0));
            }
            out
        }
        _ => return None,
    };

    // Trim pure digital silence at the very end without clipping reverb tails
    while samples.len() > 256 && samples.last().is_some_and(|s| s.abs() < 0.0002) {
        samples.pop();
    }
    if samples.is_empty() {
        return None;
    }

    Some(SoundClip {
        sample_rate,
        samples,
    })
}

fn lcg(state: &mut u32) -> f32 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    ((*state >> 16) as f32 / 32768.0) - 1.0
}

fn soft_clip(x: f32) -> f32 {
    x / (1.0 + x.abs())
}

fn synth_step() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.075) as usize;
    let mut rng = 0x1234_5678;
    let mut lp1 = 0.0_f32;
    let mut lp2 = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (1.0 - frac).powf(2.0);
            let boot = (t * (105.0 - frac * 45.0) * std::f32::consts::TAU).sin() * 0.65;
            let grit = lcg(&mut rng);
            lp1 = lp1 * 0.68 + grit * 0.32;
            lp2 = lp2 * 0.45 + (grit - lp1) * 0.55;
            soft_clip((boot + lp1 * 0.6 + lp2 * 0.25) * env)
        })
        .collect()
}

fn synth_jump() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.14) as usize;
    let mut rng = 0x9ABC_DEF0;
    let mut phase = 0.0_f32;
    let mut lp = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let freq = 115.0 + frac * 155.0 - (frac * frac * 55.0);
            phase += freq / SAMPLE_RATE as f32;
            let env = (1.0 - frac).powf(1.5) * (frac * 18.0).min(1.0);
            let grunt = soft_clip((phase * std::f32::consts::TAU).sin() * 1.4) * 0.55;
            lp = lp * 0.6 + lcg(&mut rng) * 0.4;
            (grunt + lp * 0.35) * env
        })
        .collect()
}

fn synth_land() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.13) as usize;
    let mut rng = 0xCAFE_BABE;
    let mut lp = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (1.0 - frac).powf(1.9);
            let sub = (t * (82.0 - frac * 38.0) * std::f32::consts::TAU).sin() * 0.85;
            let slap = (t * 210.0 * std::f32::consts::TAU).sin() * (1.0 - frac * 5.0).max(0.0) * 0.35;
            lp = lp * 0.78 + lcg(&mut rng) * 0.22;
            soft_clip((sub + slap + lp * 0.55) * env)
        })
        .collect()
}

fn synth_slide() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.30) as usize;
    let mut rng = 0xDEAD_BEEF;
    let mut lp = 0.0_f32;
    let mut hp_prev = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (1.0 - frac).powf(1.1) * (frac * 20.0).min(1.0);
            let white = lcg(&mut rng);
            lp = lp * (0.45 + frac * 0.3) + white * (0.55 - frac * 0.3);
            let band = lp - hp_prev * 0.35;
            hp_prev = lp;
            let rumble = (t * (68.0 - frac * 22.0) * std::f32::consts::TAU).sin() * 0.22;
            soft_clip((band * 1.1 + rumble) * env)
        })
        .collect()
}

fn synth_shotgun() -> Vec<f32> {
    // Punchy blast followed by subtle retro pump-action click-clack at the tail
    let n = (SAMPLE_RATE as f32 * 0.44) as usize;
    let mut rng = 0x5150_7777;
    let mut lp = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let white = lcg(&mut rng);
            lp = lp * 0.55 + white * 0.45;

            let blast = if frac < 0.62 {
                let b_frac = frac / 0.62;
                let env = (1.0 - b_frac).powf(1.7);
                let punch = (t * (145.0 - b_frac * 95.0) * std::f32::consts::TAU).sin()
                    * (1.0 - b_frac * 2.4).max(0.0);
                soft_clip((punch * 1.1 + lp * 0.95 + white * 0.25) * env)
            } else {
                0.0
            };

            // Pump clack around 68% and 82%
            let pump = if (0.68..0.74).contains(&frac) || (0.81..0.87).contains(&frac) {
                (t * 780.0 * std::f32::consts::TAU).sin() * 0.22 + white * 0.16
            } else {
                0.0
            };

            blast + pump
        })
        .collect()
}

fn synth_nailgun() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.085) as usize;
    let mut rng = 0x4242_1337;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (1.0 - frac).powf(2.1);
            let metallic = (t * (580.0 - frac * 340.0) * std::f32::consts::TAU).sin();
            let sub = (t * 140.0 * std::f32::consts::TAU).sin() * 0.45;
            soft_clip((metallic * 0.75 + sub + lcg(&mut rng) * 0.45) * env)
        })
        .collect()
}

fn synth_hit() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.075) as usize;
    let mut rng = 0x1996_0622;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (1.0 - frac).powf(2.0);
            let thud = (t * (260.0 - frac * 140.0) * std::f32::consts::TAU).sin() * 0.85;
            soft_clip((thud + lcg(&mut rng) * 0.35) * env)
        })
        .collect()
}

fn synth_hurt() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.20) as usize;
    let mut rng = 0xAA55_00FF;
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let freq = 165.0 - frac * 75.0;
            phase += freq / SAMPLE_RATE as f32;
            let env = (1.0 - frac).powf(1.4) * (frac * 24.0).min(1.0);
            let growl = (phase.fract() * 2.0 - 1.0) * 0.65;
            soft_clip((growl + lcg(&mut rng) * 0.3) * env)
        })
        .collect()
}

fn synth_door() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.42) as usize;
    let mut rng = 0x7788_99AA;
    let mut lp = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (frac * 9.0).min(1.0) * (1.0 - frac).powf(0.75);
            lp = lp * 0.86 + lcg(&mut rng) * 0.14;
            let motor = (t * 54.0 * std::f32::consts::TAU).sin() * 0.6;
            let harmonic = (t * 108.0 * std::f32::consts::TAU).sin() * 0.25;
            soft_clip((motor + harmonic + lp * 0.75) * env)
        })
        .collect()
}

fn synth_pickup() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.22) as usize;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let freq = if frac < 0.35 {
                523.25
            } else if frac < 0.7 {
                659.25
            } else {
                783.99
            };
            let env = (1.0 - frac).powf(1.2);
            (t * freq * std::f32::consts::TAU).sin() * 0.55 * env
        })
        .collect()
}

fn synth_rocket() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.28) as usize;
    let mut rng = 0x3344_5566;
    let mut lp = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (1.0 - frac).powf(1.3);
            let thump = (t * (185.0 - frac * 125.0) * std::f32::consts::TAU).sin() * 0.65;
            lp = lp * 0.58 + lcg(&mut rng) * 0.42;
            soft_clip((thump + lp * 0.85) * env)
        })
        .collect()
}

fn synth_explosion() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.68) as usize;
    let mut rng = 0x9988_7766;
    let mut lp = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (1.0 - frac).powf(1.55);
            let sub = (t * (70.0 - frac * 42.0) * std::f32::consts::TAU).sin() * 0.95;
            let crack = if frac < 0.15 { lcg(&mut rng) * 0.7 } else { 0.0 };
            lp = lp * 0.84 + lcg(&mut rng) * 0.16;
            soft_clip((sub + crack + lp * 1.1) * env)
        })
        .collect()
}

fn synth_enemy_alert() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.24) as usize;
    let mut rng = 0x55AA_1234;
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let freq = 110.0 + (frac * std::f32::consts::PI).sin() * 55.0;
            phase += freq / SAMPLE_RATE as f32;
            let env = (frac * 12.0).min(1.0) * (1.0 - frac).powf(1.1);
            let saw = (phase.fract() * 2.0 - 1.0) * 0.65;
            soft_clip((saw + lcg(&mut rng) * 0.25) * env)
        })
        .collect()
}

fn synth_enemy_death() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.36) as usize;
    let mut rng = 0xBEEF_4321;
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let freq = 155.0 - frac * 105.0;
            phase += freq / SAMPLE_RATE as f32;
            let env = (frac * 15.0).min(1.0) * (1.0 - frac).powf(1.3);
            let buzz = (phase.fract() * 2.0 - 1.0) * 0.6;
            soft_clip((buzz + lcg(&mut rng) * 0.32) * env)
        })
        .collect()
}

fn synth_portal() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.48) as usize;
    let mut phase1 = 0.0_f32;
    let mut phase2 = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let f1 = 220.0 + frac * 440.0;
            let f2 = 330.0 + (frac * 6.0).sin() * 45.0 + frac * 330.0;
            phase1 += f1 / SAMPLE_RATE as f32;
            phase2 += f2 / SAMPLE_RATE as f32;
            let env = (frac * 10.0).min(1.0) * (1.0 - frac).powf(1.2);
            let s1 = (phase1 * std::f32::consts::TAU).sin();
            let s2 = (phase2 * std::f32::consts::TAU).sin();
            (s1 * 0.5 + s2 * 0.4) * env
        })
        .collect()
}

fn synth_jump_pad() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.34) as usize;
    let mut rng = 0x71CE_BEEF;
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let freq = 140.0 + frac * 540.0;
            phase += freq / SAMPLE_RATE as f32;
            let env = (frac * 16.0).min(1.0) * (1.0 - frac).powf(1.35);
            let osc = (phase * std::f32::consts::TAU).sin() * 0.65;
            let air = lcg(&mut rng) * 0.25 * (1.0 - frac * 0.5);
            soft_clip((osc + air) * env)
        })
        .collect()
}

fn synth_reload() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.36) as usize;
    let mut rng = 0x4123_5567;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let c1 = if frac < 0.22 {
                let f = frac / 0.22;
                let e = (1.0 - f).powf(2.0);
                let tone = (t * 620.0 * std::f32::consts::TAU).sin() * 0.55;
                (tone + lcg(&mut rng) * 0.45) * e
            } else {
                0.0
            };
            let c2 = if frac > 0.48 {
                let f = (frac - 0.48) / 0.52;
                let e = (f * 14.0).min(1.0) * (1.0 - f).powf(1.7);
                let tone = (t * 440.0 * std::f32::consts::TAU).sin() * 0.55
                    + (t * 890.0 * std::f32::consts::TAU).sin() * 0.30;
                (tone + lcg(&mut rng) * 0.35) * e
            } else {
                0.0
            };
            soft_clip(c1 + c2)
        })
        .collect()
}

fn synth_dry_fire() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.065) as usize;
    let mut rng = 0x91A0_3311;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let e = (1.0 - frac).powf(2.6);
            let tone = (t * 2150.0 * std::f32::consts::TAU).sin() * 0.55;
            soft_clip((tone + lcg(&mut rng) * 0.38) * e)
        })
        .collect()
}

fn synth_railgun() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.42) as usize;
    let mut rng = 0xDEAD_7722;
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let freq = 1400.0 - frac * 1240.0;
            phase += freq / SAMPLE_RATE as f32;
            let env = (frac * 35.0).min(1.0) * (1.0 - frac).powf(1.3);
            let zap = (phase * std::f32::consts::TAU).sin() * 0.7;
            let hum = (phase * 0.25 * std::f32::consts::TAU).sin() * 0.5;
            let crack = if frac < 0.14 { lcg(&mut rng) * 0.5 } else { 0.0 };
            soft_clip((zap + hum + crack) * env)
        })
        .collect()
}

fn synth_powerup() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.55) as usize;
    let mut p1 = 0.0_f32;
    let mut p2 = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let f1 = 220.0 * (1.0 + frac * 1.5);
            let f2 = f1 * 1.498;
            p1 += f1 / SAMPLE_RATE as f32;
            p2 += f2 / SAMPLE_RATE as f32;
            let env = (frac * 12.0).min(1.0) * (1.0 - frac).powf(1.1);
            let chord = (p1 * std::f32::consts::TAU).sin() * 0.55 + (p2 * std::f32::consts::TAU).sin() * 0.45;
            soft_clip(chord * env)
        })
        .collect()
}

fn synth_splash() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.38) as usize;
    let mut rng = 0x3A9C_4421;
    let mut lp = 0.0_f32;
    (0..n)
        .map(|i| {
            let t = i as f32 / SAMPLE_RATE as f32;
            let frac = i as f32 / n as f32;
            let env = (frac * 20.0).min(1.0) * (1.0 - frac).powf(1.4);
            let bubble = (t * (180.0 + (frac * 18.0).sin() * 90.0) * std::f32::consts::TAU).sin() * 0.45;
            lp = lp * 0.65 + lcg(&mut rng) * 0.35;
            soft_clip((bubble + lp * 0.85) * env)
        })
        .collect()
}

fn synth_secret() -> Vec<f32> {
    let n = (SAMPLE_RATE as f32 * 0.48) as usize;
    let mut phase = 0.0_f32;
    (0..n)
        .map(|i| {
            let frac = i as f32 / n as f32;
            let freq = if frac < 0.33 {
                392.0
            } else if frac < 0.66 {
                523.25
            } else {
                784.0
            };
            phase += freq / SAMPLE_RATE as f32;
            let env = (frac * 18.0).min(1.0) * (1.0 - frac).powf(0.85);
            soft_clip((phase * std::f32::consts::TAU).sin() * 0.65 * env)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_pcm16_wav(sr: u32, ch: u16, samples: &[i16]) -> Vec<u8> {
        let data_len = (samples.len() * 2) as u32;
        let mut out = Vec::with_capacity(44 + data_len as usize);
        out.extend_from_slice(b"RIFF");
        out.extend_from_slice(&(36 + data_len).to_le_bytes());
        out.extend_from_slice(b"WAVEfmt ");
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&ch.to_le_bytes());
        out.extend_from_slice(&sr.to_le_bytes());
        let byte_rate = sr * ch as u32 * 2;
        out.extend_from_slice(&byte_rate.to_le_bytes());
        out.extend_from_slice(&(ch * 2).to_le_bytes());
        out.extend_from_slice(&16u16.to_le_bytes());
        out.extend_from_slice(b"data");
        out.extend_from_slice(&data_len.to_le_bytes());
        for &s in samples {
            out.extend_from_slice(&s.to_le_bytes());
        }
        out
    }

    #[test]
    fn parses_pcm16_stereo_and_mono_wav() {
        let mut pcm = Vec::new();
        for i in 0..300 {
            let v = if i % 2 == 0 { 16384i16 } else { -16384i16 };
            pcm.push(v);
            pcm.push(v);
        }
        let wav = make_pcm16_wav(44_100, 2, &pcm);
        let clip = parse_pcm_wav(&wav).expect("stereo 16-bit PCM WAV should parse");
        assert_eq!(clip.sample_rate, 44_100);
        assert_eq!(clip.samples.len(), 300);
        assert!((clip.samples[0] - 0.5).abs() < 1e-3);
    }

    #[test]
    fn loads_quake_sound_bulb_pack_into_all_audio_slots() {
        let engine = AudioEngine::with_backend(None, None, Path::new(SOUNDS_DIR));
        let all_slots: [(&str, &[SoundClip]); 29] = [
            ("step", &engine.step_clips),
            ("jump", &engine.jump_clips),
            ("land_soft", &engine.land_soft_clips),
            ("land_heavy", &engine.land_heavy_clips),
            ("slide", &engine.slide_clips),
            ("shotgun", &engine.shotgun_clips),
            ("nailgun", &engine.nailgun_clips),
            ("hit", &engine.hit_clips),
            ("hurt", &engine.hurt_clips),
            ("door", &engine.door_clips),
            ("pickup", &engine.pickup_clips),
            ("rocket", &engine.rocket_clips),
            ("explosion", &engine.explosion_clips),
            ("enemy_alert", &engine.enemy_alert_clips),
            ("enemy_death", &engine.enemy_death_clips),
            ("fish_alert", &engine.fish_alert_clips),
            ("fish_bite", &engine.fish_bite_clips),
            ("fish_death", &engine.fish_death_clips),
            ("backpack", &engine.backpack_clips),
            ("gib", &engine.gib_clips),
            ("frag", &engine.frag_clips),
            ("portal", &engine.portal_clips),
            ("jump_pad", &engine.jump_pad_clips),
            ("reload", &engine.reload_clips),
            ("dry_fire", &engine.dry_fire_clips),
            ("railgun", &engine.railgun_clips),
            ("powerup", &engine.powerup_clips),
            ("splash", &engine.splash_clips),
            ("secret", &engine.secret_clips),
        ];

        assert_eq!(engine.step_clips.len(), 7);
        assert_eq!(engine.hurt_clips.len(), 6);
        assert_eq!(engine.portal_clips.len(), 5);
        for (name, clips) in all_slots {
            assert!(!clips.is_empty(), "slot {name} should not be empty");
            for c in clips {
                assert!(c.sample_rate == 22_050 || c.sample_rate == 44_100);
                assert!(c.samples.len() > 500, "slot {name} too short");
                assert!(c.samples.iter().all(|s| s.is_finite()));
            }
        }
        // Check missing directory cleanly falls back to procedural synths
        let fallback = AudioEngine::with_backend(None, None, Path::new("/nonexistent_sounds_dir"));
        assert_eq!(fallback.shotgun_clips.len(), 1);
        assert_eq!(fallback.shotgun_clips[0].sample_rate, SAMPLE_RATE);
    }

    #[test]
    fn high_fall_threshold_skips_normal_jump_landings() {
        let cfg = crate::physics::PlayerConfig::default();
        assert!(
            HIGH_FALL_IMPACT_SPEED > cfg.jump_speed + 1.5,
            "normal flat-ground jump impact (~{:.1}) must stay below high-fall threshold ({HIGH_FALL_IMPACT_SPEED})",
            cfg.jump_speed
        );
    }
}
