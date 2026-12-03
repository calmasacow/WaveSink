//! Parametric EQ settings and RBJ filter coefficients used by audio and the native editor.

use serde::{Deserialize, Serialize};

/// A config value clamped to its range, or the default when it is not a
/// number at all.
fn finite(v: f32, fallback: f32, lo: f32, hi: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

/// Hard cap on parametric EQ bands per channel. Ten matches the Sonar EQ users
/// know, keeps preset validation simple, and bounds the RT cost.
pub const MAX_EQ_BANDS: usize = 10;

/// Parametric EQ band shapes (RBJ Audio EQ Cookbook designs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EqBandKind {
    Peaking,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
}

fn default_band_q() -> f32 {
    1.0
}

/// One parametric EQ band.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub kind: EqBandKind,
    pub freq_hz: f32,
    /// Ignored by LowPass/HighPass (their shape has no gain parameter).
    #[serde(default)]
    pub gain_db: f32,
    /// Peaking/LowPass/HighPass: filter Q. Shelves: RBJ shelf slope S -
    /// one field, two meanings, so presets stay a flat 4-field record.
    #[serde(default = "default_band_q")]
    pub q: f32,
}

impl EqBand {
    /// Clamp to DSP-safe ranges, replacing non-finite values, so a hostile
    /// IPC payload or preset file can't blow up the filter design.
    pub fn clamp_ranges(&mut self) {
        self.freq_hz = finite(self.freq_hz, 1000.0, 20.0, 20000.0);
        self.gain_db = finite(self.gain_db, 0.0, -24.0, 24.0);
        self.q = finite(self.q, default_band_q(), 0.1, 10.0);
    }
}

/// The Sonar-style starting layout: shelves at the extremes, three mids,
/// everything flat. Five bands; the UI can add up to MAX_EQ_BANDS.
pub fn default_eq_bands() -> Vec<EqBand> {
    [
        (EqBandKind::LowShelf, 100.0, 0.71),
        (EqBandKind::Peaking, 500.0, 1.0),
        (EqBandKind::Peaking, 1500.0, 1.0),
        (EqBandKind::Peaking, 5000.0, 1.0),
        (EqBandKind::HighShelf, 10000.0, 0.71),
    ]
    .into_iter()
    .map(|(kind, freq_hz, q)| EqBand {
        kind,
        freq_hz,
        gain_db: 0.0,
        q,
    })
    .collect()
}

/// A channel's parametric EQ (persisted per channel; applied live).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Headroom trim applied before the band cascade (dB). Boost-heavy
    /// curves need this negative to avoid clipping.
    #[serde(default)]
    pub preamp_db: f32,
    #[serde(default = "default_eq_bands")]
    pub bands: Vec<EqBand>,
}

impl EqConfig {
    /// Same sanitization as `EqBand::clamp_ranges`, applied to the whole
    /// config.
    pub fn clamp_ranges(&mut self) {
        if !self.preamp_db.is_finite() {
            self.preamp_db = 0.0;
        }
        self.preamp_db = self.preamp_db.clamp(-24.0, 24.0);
        self.bands.truncate(MAX_EQ_BANDS);
        for band in &mut self.bands {
            band.clamp_ranges();
        }
    }
}

impl Default for EqConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            preamp_db: 0.0,
            bands: default_eq_bands(),
        }
    }
}

/// Biquad transfer-function coefficients, normalized so a0 == 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiquadCoeffs {
    pub b0: f32,
    pub b1: f32,
    pub b2: f32,
    pub a1: f32,
    pub a2: f32,
}

impl BiquadCoeffs {
    /// RBJ Audio EQ Cookbook design. For shelves, `q` is the shelf slope S, not
    /// resonance Q - one field, two meanings (see `EqBand::q`).
    pub fn design(kind: EqBandKind, freq_hz: f32, gain_db: f32, q: f32, sample_rate: f32) -> Self {
        // Guard the math: freq below Nyquist, q positive - last line of defense
        // against a divide-by-zero (config clamps handle real input).
        let freq = freq_hz.clamp(1.0, sample_rate * 0.49);
        let q = q.max(0.01);
        let w0 = 2.0 * std::f32::consts::PI * freq / sample_rate;
        let (sin_w0, cos_w0) = w0.sin_cos();
        let a = 10.0f32.powf(gain_db / 40.0);

        let (b0, b1, b2, a0, a1, a2) = match kind {
            EqBandKind::Peaking => {
                let alpha = sin_w0 / (2.0 * q);
                (
                    1.0 + alpha * a,
                    -2.0 * cos_w0,
                    1.0 - alpha * a,
                    1.0 + alpha / a,
                    -2.0 * cos_w0,
                    1.0 - alpha / a,
                )
            }
            EqBandKind::LowShelf | EqBandKind::HighShelf => {
                // Shelf slope form: alpha from S, the cookbook's
                // "shelf slope" parameterization.
                let s = q;
                let alpha = sin_w0 / 2.0 * ((a + 1.0 / a) * (1.0 / s - 1.0) + 2.0).max(0.0).sqrt();
                let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
                let (ap1, am1) = (a + 1.0, a - 1.0);
                if kind == EqBandKind::LowShelf {
                    (
                        a * (ap1 - am1 * cos_w0 + two_sqrt_a_alpha),
                        2.0 * a * (am1 - ap1 * cos_w0),
                        a * (ap1 - am1 * cos_w0 - two_sqrt_a_alpha),
                        ap1 + am1 * cos_w0 + two_sqrt_a_alpha,
                        -2.0 * (am1 + ap1 * cos_w0),
                        ap1 + am1 * cos_w0 - two_sqrt_a_alpha,
                    )
                } else {
                    (
                        a * (ap1 + am1 * cos_w0 + two_sqrt_a_alpha),
                        -2.0 * a * (am1 + ap1 * cos_w0),
                        a * (ap1 + am1 * cos_w0 - two_sqrt_a_alpha),
                        ap1 - am1 * cos_w0 + two_sqrt_a_alpha,
                        2.0 * (am1 - ap1 * cos_w0),
                        ap1 - am1 * cos_w0 - two_sqrt_a_alpha,
                    )
                }
            }
            EqBandKind::LowPass => {
                let alpha = sin_w0 / (2.0 * q);
                let b1 = 1.0 - cos_w0;
                (
                    b1 / 2.0,
                    b1,
                    b1 / 2.0,
                    1.0 + alpha,
                    -2.0 * cos_w0,
                    1.0 - alpha,
                )
            }
            EqBandKind::HighPass => {
                let alpha = sin_w0 / (2.0 * q);
                let b1 = 1.0 + cos_w0;
                (
                    b1 / 2.0,
                    -b1,
                    b1 / 2.0,
                    1.0 + alpha,
                    -2.0 * cos_w0,
                    1.0 - alpha,
                )
            }
        };

        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
        }
    }
}
