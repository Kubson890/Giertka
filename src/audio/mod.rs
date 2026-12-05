//! Layered procedural 22050 Hz retro Quake-style sound effects via `rodio`.

use rodio::buffer::SamplesBuffer;
use rodio::{OutputStream, OutputStreamHandle};

const SAMPLE_RATE: u32 = 22_050;

pub struct AudioEngine {
    _stream: Option<OutputStream>,
    handle: Option<OutputStreamHandle>,
    pub muted: bool,
    pub master_volume: f32,
    step_samples: Vec<f32>,
    jump_samples: Vec<f32>,
    land_samples: Vec<f32>,
    slide_samples: Vec<f32>,
    shotgun_samples: Vec<f32>,
    nailgun_samples: Vec<f32>,
    hit_samples: Vec<f32>,
    hurt_samples: Vec<f32>,
    door_samples: Vec<f32>,
    pickup_samples: Vec<f32>,
    rocket_samples: Vec<f32>,
    explosion_samples: Vec<f32>,
    enemy_alert_samples: Vec<f32>,
    enemy_death_samples: Vec<f32>,
    portal_samples: Vec<f32>,
    jump_pad_samples: Vec<f32>,
    reload_samples: Vec<f32>,
    dry_fire_samples: Vec<f32>,
    railgun_samples: Vec<f32>,
    powerup_samples: Vec<f32>,
    splash_samples: Vec<f32>,
    secret_samples: Vec<f32>,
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

        Self {
            _stream,
            handle,
            muted: false,
            master_volume: 1.0,
            step_samples: synth_step(),
            jump_samples: synth_jump(),
            land_samples: synth_land(),
            slide_samples: synth_slide(),
            shotgun_samples: synth_shotgun(),
            nailgun_samples: synth_nailgun(),
            hit_samples: synth_hit(),
            hurt_samples: synth_hurt(),
            door_samples: synth_door(),
            pickup_samples: synth_pickup(),
            rocket_samples: synth_rocket(),
            explosion_samples: synth_explosion(),
            enemy_alert_samples: synth_enemy_alert(),
            enemy_death_samples: synth_enemy_death(),
            portal_samples: synth_portal(),
            jump_pad_samples: synth_jump_pad(),
            reload_samples: synth_reload(),
            dry_fire_samples: synth_dry_fire(),
            railgun_samples: synth_railgun(),
            powerup_samples: synth_powerup(),
            splash_samples: synth_splash(),
            secret_samples: synth_secret(),
        }
    }

    fn play_buf(&self, samples: &[f32], volume: f32) {
        if self.muted || self.master_volume <= 0.005 {
            return;
        }
        let Some(handle) = &self.handle else {
            return;
        };
        let vol = volume * self.master_volume.clamp(0.0, 1.5);
        let scaled: Vec<f32> = samples.iter().map(|s| (s * vol).clamp(-0.95, 0.95)).collect();
        let src = SamplesBuffer::new(1, SAMPLE_RATE, scaled);
        let _ = handle.play_raw(src);
    }

    pub fn play_step(&self) {
        self.play_buf(&self.step_samples, 0.34);
    }

    pub fn play_jump(&self) {
        self.play_buf(&self.jump_samples, 0.36);
    }

    pub fn play_land(&self, impact_speed: f32) {
        let vol = (impact_speed / 15.0).clamp(0.25, 0.68);
        self.play_buf(&self.land_samples, vol);
    }

    pub fn play_slide(&self) {
        self.play_buf(&self.slide_samples, 0.38);
    }

    pub fn play_shotgun(&self) {
        self.play_buf(&self.shotgun_samples, 0.46);
    }

    pub fn play_nailgun(&self) {
        self.play_buf(&self.nailgun_samples, 0.34);
    }

    pub fn play_hit(&self) {
        self.play_buf(&self.hit_samples, 0.36);
    }

    pub fn play_hurt(&self) {
        self.play_buf(&self.hurt_samples, 0.44);
    }

    pub fn play_door(&self) {
        self.play_buf(&self.door_samples, 0.38);
    }

    pub fn play_pickup(&self) {
        self.play_buf(&self.pickup_samples, 0.36);
    }

    pub fn play_rocket(&self) {
        self.play_buf(&self.rocket_samples, 0.42);
    }

    pub fn play_explosion(&self) {
        self.play_buf(&self.explosion_samples, 0.62);
    }

    pub fn play_enemy_alert(&self) {
        self.play_buf(&self.enemy_alert_samples, 0.38);
    }

    pub fn play_enemy_death(&self) {
        self.play_buf(&self.enemy_death_samples, 0.44);
    }

    pub fn play_portal(&self) {
        self.play_buf(&self.portal_samples, 0.48);
    }

    pub fn play_jump_pad(&self) {
        self.play_buf(&self.jump_pad_samples, 0.44);
    }

    pub fn play_reload(&self) {
        self.play_buf(&self.reload_samples, 0.36);
    }

    pub fn play_dry_fire(&self) {
        self.play_buf(&self.dry_fire_samples, 0.28);
    }

    pub fn play_railgun(&self) {
        self.play_buf(&self.railgun_samples, 0.48);
    }

    pub fn play_powerup(&self) {
        self.play_buf(&self.powerup_samples, 0.48);
    }

    pub fn play_splash(&self) {
        self.play_buf(&self.splash_samples, 0.44);
    }

    pub fn play_secret(&self) {
        self.play_buf(&self.secret_samples, 0.46);
    }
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
