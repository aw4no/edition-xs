//! Test-signal player for the hearing test: 1/3-octave noise bands, alternating
//! reference (1 kHz) and test band so you can match their loudness.

use crate::core::{REF_BAND, TEST_BANDS};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mode {
    Off,
    Alternate,
    RefOnly,
    TestOnly,
}

pub struct PlayState {
    /// [0] = reference band, [1..] = TEST_BANDS
    bands: Vec<Vec<f32>>,
    pub mode: Mode,
    pub test: usize,
    pub test_gain_db: f32,
    pub master_db: f32,
    frame: u64,
    seg: u64,
}

pub struct Player {
    _stream: cpal::Stream,
    pub state: Arc<Mutex<PlayState>>,
    pub device: String,
}

fn db(x: f32) -> f32 {
    10f32.powf(x / 20.0)
}

/// RBJ band-pass (0 dB peak).
fn bandpass(sr: f32, f0: f32, q: f32) -> [f32; 5] {
    let w = 2.0 * std::f32::consts::PI * f0 / sr;
    let a = w.sin() / (2.0 * q);
    let a0 = 1.0 + a;
    [a / a0, 0.0, -a / a0, -2.0 * w.cos() / a0, (1.0 - a) / a0]
}

fn noise_band(sr: f32, f0: f32, seconds: f32, seed: u32) -> Vec<f32> {
    let n = (sr * seconds) as usize;
    let warm = (sr * 0.2) as usize;
    let c = bandpass(sr, f0, 4.32);
    let mut st = [[0.0f32; 4]; 2];
    let mut x = seed.max(1);
    let mut out = Vec::with_capacity(n);
    for i in 0..n + warm {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let mut v = (x as f32 / u32::MAX as f32) * 2.0 - 1.0;
        for s in st.iter_mut() {
            let y = c[0] * v + c[1] * s[0] + c[2] * s[1] - c[3] * s[2] - c[4] * s[3];
            s[1] = s[0];
            s[0] = v;
            s[3] = s[2];
            s[2] = y;
            v = y;
        }
        if i >= warm {
            out.push(v);
        }
    }
    let rms = (out.iter().map(|v| v * v).sum::<f32>() / out.len() as f32).sqrt().max(1e-9);
    let g = db(-30.0) / rms; // every band at -30 dBFS RMS
    out.iter_mut().for_each(|v| *v *= g);
    out
}

impl PlayState {
    fn next(&mut self, sr: f32) -> f32 {
        if self.mode == Mode::Off {
            self.frame = 0;
            return 0.0;
        }
        let seg_i = self.frame / self.seg;
        let pos = self.frame % self.seg;
        self.frame += 1;
        let tone = (self.seg as f32 * 0.8) as u64;
        if pos >= tone {
            return 0.0;
        }
        let which = match self.mode {
            Mode::Alternate => {
                if seg_i % 2 == 0 {
                    0
                } else {
                    self.test + 1
                }
            }
            Mode::RefOnly => 0,
            Mode::TestOnly => self.test + 1,
            Mode::Off => 0,
        };
        let ramp = (sr * 0.025) as u64;
        let env = if pos < ramp {
            pos as f32 / ramp as f32
        } else if pos > tone - ramp {
            (tone - pos) as f32 / ramp as f32
        } else {
            1.0
        };
        let env = 0.5 - 0.5 * (std::f32::consts::PI * env).cos();
        let buf = &self.bands[which.min(self.bands.len() - 1)];
        let idx = ((seg_i * self.seg + pos) as usize) % buf.len();
        let g = db(self.master_db) * if which == 0 { 1.0 } else { db(self.test_gain_db) };
        buf[idx] * g * env
    }
}

fn build<T: SizedSample + FromSample<f32>>(
    dev: &cpal::Device,
    cfg: &cpal::StreamConfig,
    st: Arc<Mutex<PlayState>>,
) -> Result<cpal::Stream, String> {
    let ch = cfg.channels as usize;
    let sr = cfg.sample_rate.0 as f32;
    dev.build_output_stream(
        cfg,
        move |data: &mut [T], _: &cpal::OutputCallbackInfo| {
            if let Ok(mut s) = st.try_lock() {
                for frame in data.chunks_mut(ch) {
                    let v = s.next(sr).clamp(-1.0, 1.0);
                    for o in frame.iter_mut() {
                        *o = T::from_sample(v);
                    }
                }
            } else {
                for o in data.iter_mut() {
                    *o = T::from_sample(0.0f32);
                }
            }
        },
        |e| crate::paths::log(&format!("audio error: {e}")),
        None,
    )
    .map_err(|e| e.to_string())
}

impl Player {
    /// Plays on the output whose name contains `device` (the Edition XS DAC), else the default.
    pub fn start(device: &str) -> Result<Player, String> {
        let host = cpal::default_host();
        let want = device.trim().to_lowercase();
        let named = if want.is_empty() {
            None
        } else {
            host.output_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().map(|n| n.to_lowercase().contains(&want)).unwrap_or(false)))
        };
        let dev = match named {
            Some(d) => d,
            None => host.default_output_device().ok_or("no playback device")?,
        };
        let name = dev.name().unwrap_or_else(|_| "default device".into());
        let sup = dev.default_output_config().map_err(|e| e.to_string())?;
        let fmt = sup.sample_format();
        let cfg: cpal::StreamConfig = sup.into();
        let sr = cfg.sample_rate.0 as f32;
        let mut bands = vec![noise_band(sr, REF_BAND, 2.2, 17)];
        for (i, f) in TEST_BANDS.iter().enumerate() {
            bands.push(noise_band(sr, *f, 2.2, 101 + i as u32 * 7));
        }
        let state = Arc::new(Mutex::new(PlayState {
            bands,
            mode: Mode::Off,
            test: 0,
            test_gain_db: 0.0,
            master_db: 0.0,
            frame: 0,
            seg: (sr * 0.55) as u64,
        }));
        let stream = match fmt {
            cpal::SampleFormat::F32 => build::<f32>(&dev, &cfg, state.clone())?,
            cpal::SampleFormat::I16 => build::<i16>(&dev, &cfg, state.clone())?,
            cpal::SampleFormat::I32 => build::<i32>(&dev, &cfg, state.clone())?,
            other => return Err(format!("unsupported sample format {other:?}")),
        };
        stream.play().map_err(|e| e.to_string())?;
        Ok(Player { _stream: stream, state, device: name })
    }

    pub fn set(&self, mode: Mode, test: usize, gain_db: f32, master_db: f32) {
        if let Ok(mut s) = self.state.lock() {
            s.mode = mode;
            s.test = test;
            s.test_gain_db = gain_db;
            s.master_db = master_db;
        }
    }
}
