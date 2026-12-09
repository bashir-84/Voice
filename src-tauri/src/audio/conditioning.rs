/// Zero-allocation adaptive multi-channel downmixer for CPAL real-time callbacks.
/// Automatically detects dead/muted secondary channels on Windows dual-mic arrays
/// so active mono speech does not suffer a -6 dB amplitude drop.
pub struct StereoSmartDownmixer {
    ch0_energy: f32,
    ch1_energy: f32,
    frames_seen: u64,
}

impl StereoSmartDownmixer {
    pub fn new() -> Self {
        Self {
            ch0_energy: 0.0,
            ch1_energy: 0.0,
            frames_seen: 0,
        }
    }

    #[inline(always)]
    pub fn downmix_stereo_sample(&mut self, left: f32, right: f32) -> f32 {
        let l2 = left * left;
        let r2 = right * right;
        let alpha = if self.frames_seen < 4800 { 0.01 } else { 0.001 };
        self.ch0_energy = self.ch0_energy * (1.0 - alpha) + l2 * alpha;
        self.ch1_energy = self.ch1_energy * (1.0 - alpha) + r2 * alpha;
        self.frames_seen = self.frames_seen.saturating_add(1);

        if self.frames_seen > 2400 {
            let max_e = self.ch0_energy.max(self.ch1_energy);
            let min_e = self.ch0_energy.min(self.ch1_energy);
            if max_e > 1e-7 && min_e < max_e * 0.04 {
                return if self.ch0_energy >= self.ch1_energy {
                    left.clamp(-1.0, 1.0)
                } else {
                    right.clamp(-1.0, 1.0)
                };
            }
        }

        ((left + right) * 0.5).clamp(-1.0, 1.0)
    }
}

impl Default for StereoSmartDownmixer {
    fn default() -> Self {
        Self::new()
    }
}

/// Real-time 16 kHz speech conditioning front-end:
/// 1. 1st-order high-pass DC / rumble filter (~65 Hz cutoff at 16 kHz)
/// 2. Noise-floor-gated gentle AGC (boosts weak speech up to 3.0x without boosting fan hiss)
/// 3. Soft-knee limiter preventing clipping on loud close-mic bursts
pub struct AudioConditioner {
    hp_prev_in: f32,
    hp_prev_out: f32,
    hp_alpha: f32,
    noise_floor_rms: f32,
    gain: f32,
    initialized: bool,
}

impl AudioConditioner {
    pub fn new(sample_rate: u32) -> Self {
        // 1st-order RC high-pass: alpha = RC / (RC + dt) -> ~65 Hz cutoff
        let dt = 1.0 / (sample_rate.max(8000) as f32);
        let rc = 1.0 / (2.0 * std::f32::consts::PI * 65.0);
        let hp_alpha = rc / (rc + dt);

        Self {
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            hp_alpha,
            noise_floor_rms: 0.0015,
            gain: 1.0,
            initialized: false,
        }
    }

    pub fn noise_floor_rms(&self) -> f32 {
        self.noise_floor_rms
    }

    pub fn current_gain(&self) -> f32 {
        self.gain
    }

    /// Conditions a mono PCM frame in-place (removes DC/rumble, applies gated AGC & soft ceiling).
    pub fn process_in_place(&mut self, samples: &mut [f32]) {
        if samples.is_empty() {
            return;
        }

        // Step 1: High-pass filter (DC offset & <65 Hz mechanical/HVAC rumble removal)
        let mut sum_sq = 0.0_f64;
        for s in samples.iter_mut() {
            let x = *s;
            let y = self.hp_alpha * (self.hp_prev_out + x - self.hp_prev_in);
            self.hp_prev_in = x;
            self.hp_prev_out = y;
            *s = y;
            sum_sq += (y as f64) * (y as f64);
        }

        let rms = (sum_sq / samples.len() as f64).sqrt() as f32;

        // Step 2: Adaptive noise-floor tracker
        if !self.initialized {
            self.noise_floor_rms = rms.clamp(0.0005, 0.02);
            self.initialized = true;
        } else if rms < self.noise_floor_rms {
            self.noise_floor_rms = self.noise_floor_rms * 0.92 + rms * 0.08;
        } else if rms < self.noise_floor_rms * 1.8 {
            self.noise_floor_rms = self.noise_floor_rms * 0.992 + rms * 0.008;
        }
        self.noise_floor_rms = self.noise_floor_rms.clamp(0.0004, 0.025);

        // Step 3: Noise-gated gentle AGC toward target RMS = 0.08 (~-22 dBFS)
        let speech_threshold = (self.noise_floor_rms * 2.2).max(0.0025);
        let desired_gain = if rms > speech_threshold {
            let target_rms = 0.08_f32;
            if rms < target_rms {
                (target_rms / rms).clamp(1.0, 3.0)
            } else {
                1.0
            }
        } else {
            // During silence/noise, gently relax gain back toward 1.0 so fan hiss stays quiet.
            1.0
        };

        let coeff = if desired_gain > self.gain { 0.08 } else { 0.03 };
        self.gain += (desired_gain - self.gain) * coeff;

        // Step 4: Apply gain + smooth soft-knee ceiling above 0.85
        let g = self.gain;
        if (g - 1.0).abs() > 0.01 {
            for s in samples.iter_mut() {
                *s = soft_limit(*s * g);
            }
        } else {
            for s in samples.iter_mut() {
                if s.abs() > 0.85 {
                    *s = soft_limit(*s);
                }
            }
        }
    }
}

#[inline(always)]
fn soft_limit(x: f32) -> f32 {
    let ax = x.abs();
    if ax <= 0.85 {
        x
    } else {
        // Smooth asymptotic knee approaching +-0.98
        let excess = ax - 0.85;
        let compressed = 0.85 + 0.13 * (excess / (excess + 0.13));
        compressed.copysign(x)
    }
}
