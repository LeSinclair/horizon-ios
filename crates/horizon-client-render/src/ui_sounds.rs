//! The launcher's and the startup intro's sounds, before the game's sound engine (and Minecraft's
//! sounds) exist: Kenney's "Interface Sounds" (CC0, `assets/ui-sounds/`), played on a small output
//! stream of their own with a soft room reverb, like a console's menu. The intro's whoosh and
//! chimes are timed to its picture ([`intro_cue`]).
//!
//! Main thread only (the stream lives in a thread local); [`stop`] closes it before the game
//! opens its own. `HORIZON_NO_AUDIO` keeps it silent, as it does the game.

/// One of the interface sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Sfx {
    /// A row or a chip picked.
    Tap,
    /// A tab changed.
    Tab,
    ToggleOn,
    ToggleOff,
    /// Play pressed.
    Play,
    /// A dialog opens / closes.
    Open,
    Close,
    Error,
    /// A download finished.
    Done,
    /// A native mod queued.
    Queue,
    /// The intro: the horizon line shooting out, each bar rising, the wordmark.
    IntroWhoosh,
    IntroBar1,
    IntroBar2,
    IntroChord,
}

impl Sfx {
    fn bytes(self) -> &'static [u8] {
        match self {
            Sfx::Tap => include_bytes!("../assets/ui-sounds/select_002.ogg"),
            Sfx::Tab => include_bytes!("../assets/ui-sounds/tick_002.ogg"),
            Sfx::ToggleOn => include_bytes!("../assets/ui-sounds/toggle_001.ogg"),
            Sfx::ToggleOff => include_bytes!("../assets/ui-sounds/toggle_002.ogg"),
            Sfx::Play => include_bytes!("../assets/ui-sounds/confirmation_002.ogg"),
            Sfx::Open => include_bytes!("../assets/ui-sounds/open_001.ogg"),
            Sfx::Close => include_bytes!("../assets/ui-sounds/close_001.ogg"),
            Sfx::Error => include_bytes!("../assets/ui-sounds/error_006.ogg"),
            Sfx::Done => include_bytes!("../assets/ui-sounds/confirmation_003.ogg"),
            Sfx::Queue => include_bytes!("../assets/ui-sounds/drop_002.ogg"),
            Sfx::IntroWhoosh => include_bytes!("../assets/ui-sounds/maximize_006.ogg"),
            Sfx::IntroBar1 => include_bytes!("../assets/ui-sounds/glass_002.ogg"),
            Sfx::IntroBar2 => include_bytes!("../assets/ui-sounds/glass_006.ogg"),
            Sfx::IntroChord => include_bytes!("../assets/ui-sounds/confirmation_002.ogg"),
        }
    }
    /// Volume, playback speed (pitch), and how much of it goes into the reverb.
    fn mix(self) -> (f32, f32, f32) {
        match self {
            Sfx::Tap | Sfx::Tab => (0.45, 1.0, 0.15),
            Sfx::ToggleOn | Sfx::ToggleOff => (0.5, 1.0, 0.15),
            Sfx::Play => (0.7, 1.0, 0.35),
            Sfx::Open | Sfx::Close => (0.45, 1.0, 0.2),
            Sfx::Error => (0.55, 1.0, 0.2),
            Sfx::Done | Sfx::Queue => (0.55, 1.0, 0.3),
            // The intro rings out in a bigger room, a little lower, like a console's boot.
            Sfx::IntroWhoosh => (0.6, 0.8, 0.5),
            Sfx::IntroBar1 => (0.5, 0.75, 0.6),
            Sfx::IntroBar2 => (0.5, 1.0, 0.6),
            Sfx::IntroChord => (0.7, 0.75, 0.7),
        }
    }
}

/// The intro's sounds that start between `from` and `to` seconds into it.
pub fn intro_cue(from: f32, to: f32) -> Vec<Sfx> {
    [
        (0.12, Sfx::IntroWhoosh),
        (0.62, Sfx::IntroBar1),
        (0.76, Sfx::IntroBar2),
        (1.05, Sfx::IntroChord),
    ]
    .into_iter()
    .filter(|&(at, _)| at >= from && at < to)
    .map(|(_, s)| s)
    .collect()
}

/// Play a sound (nothing when there's no output or it is turned off).
pub fn play(sfx: Sfx) {
    #[cfg(feature = "audio")]
    imp::play(sfx);
    #[cfg(not(feature = "audio"))]
    let _ = sfx;
}

/// No sounds on this thread from now on (tests).
pub fn mute() {
    #[cfg(feature = "audio")]
    imp::mute();
}

/// Close the output: the game's sound engine takes over.
pub fn stop() {
    #[cfg(feature = "audio")]
    imp::stop();
}

/// A clip decoded to mono f32 at its own rate.
fn decode(bytes: &'static [u8]) -> Option<(Vec<f32>, u32)> {
    use symphonia::core::{
        audio::SampleBuffer, codecs::DecoderOptions, formats::FormatOptions, io::MediaSourceStream,
        meta::MetadataOptions, probe::Hint,
    };
    let stream = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("ogg");
    let probed = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .ok()?;
    let mut format = probed.format;
    let track = format.default_track()?;
    let id = track.id;
    let rate = track.codec_params.sample_rate?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .ok()?;
    let mut mono = Vec::new();
    while let Ok(packet) = format.next_packet() {
        if packet.track_id() != id {
            continue;
        }
        let Ok(buffer) = decoder.decode(&packet) else {
            continue;
        };
        let spec = *buffer.spec();
        let channels = spec.channels.count().max(1);
        let mut samples = SampleBuffer::<f32>::new(buffer.capacity() as u64, spec);
        samples.copy_interleaved_ref(buffer);
        for frame in samples.samples().chunks(channels) {
            mono.push(frame.iter().sum::<f32>() / channels as f32);
        }
    }
    Some((mono, rate))
}

/// The mix: voices and a small Schroeder reverb (four combs, two all-passes), in mono, written
/// to every channel.
struct Mixer {
    voices: Vec<Voice>,
    combs: Vec<(Vec<f32>, usize, f32)>,
    allpasses: Vec<(Vec<f32>, usize)>,
    #[cfg_attr(not(feature = "audio"), allow(dead_code))]
    rate: u32,
}

struct Voice {
    clip: std::sync::Arc<Vec<f32>>,
    /// Position in the clip's samples, and the step per output sample.
    at: f64,
    step: f64,
    volume: f32,
    wet: f32,
}

impl Mixer {
    fn new(rate: u32) -> Self {
        let ms = |m: f32| ((m / 1000.0) * rate as f32) as usize;
        Self {
            voices: Vec::new(),
            combs: [29.7, 37.1, 41.1, 43.7]
                .into_iter()
                .map(|m| (vec![0.0; ms(m).max(1)], 0, 0.78))
                .collect(),
            allpasses: [5.0, 1.7]
                .into_iter()
                .map(|m| (vec![0.0; ms(m).max(1)], 0))
                .collect(),
            rate,
        }
    }

    fn sample(&mut self) -> f32 {
        let (mut dry, mut send) = (0.0, 0.0);
        self.voices.retain_mut(|v| {
            let i = v.at as usize;
            let Some(&a) = v.clip.get(i) else {
                return false;
            };
            let b = v.clip.get(i + 1).copied().unwrap_or(0.0);
            let s = (a + (b - a) * (v.at.fract() as f32)) * v.volume;
            dry += s * (1.0 - v.wet * 0.5);
            send += s * v.wet;
            v.at += v.step;
            true
        });
        let mut wet = 0.0;
        for (buf, pos, feedback) in &mut self.combs {
            let out = buf[*pos];
            buf[*pos] = send + out * *feedback;
            *pos = (*pos + 1) % buf.len();
            wet += out;
        }
        wet *= 0.25;
        for (buf, pos) in &mut self.allpasses {
            let delayed = buf[*pos];
            let out = -wet * 0.5 + delayed;
            buf[*pos] = wet + delayed * 0.5;
            *pos = (*pos + 1) % buf.len();
            wet = out;
        }
        (dry + wet * 0.6).clamp(-1.0, 1.0)
    }
}

#[cfg(feature = "audio")]
mod imp {
    use super::*;
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use std::{
        cell::RefCell,
        collections::HashMap,
        sync::{Arc, Mutex},
    };

    struct Output {
        _stream: cpal::Stream,
        mixer: Arc<Mutex<Mixer>>,
        clips: HashMap<Sfx, Arc<Vec<f32>>>,
        rates: HashMap<Sfx, u32>,
    }

    thread_local! {
        static OUTPUT: RefCell<Option<Output>> = const { RefCell::new(None) };
        static FAILED: RefCell<bool> = const { RefCell::new(false) };
    }

    fn open() -> Option<Output> {
        if std::env::var_os("HORIZON_NO_AUDIO").is_some() {
            return None;
        }
        let device = cpal::default_host().default_output_device()?;
        let config = device.default_output_config().ok()?;
        let rate = config.sample_rate().0;
        let channels = config.channels() as usize;
        let mixer = Arc::new(Mutex::new(Mixer::new(rate)));
        let m = mixer.clone();
        let stream = match config.sample_format() {
            cpal::SampleFormat::F32 => device.build_output_stream(
                &config.config(),
                move |data: &mut [f32], _| {
                    let mut m = m.lock().unwrap();
                    for frame in data.chunks_mut(channels) {
                        frame.fill(m.sample());
                    }
                },
                |e| log::warn!("Horizon: launcher sound: {e}"),
                None,
            ),
            cpal::SampleFormat::I16 => device.build_output_stream(
                &config.config(),
                move |data: &mut [i16], _| {
                    let mut m = m.lock().unwrap();
                    for frame in data.chunks_mut(channels) {
                        frame.fill((m.sample() * i16::MAX as f32) as i16);
                    }
                },
                |e| log::warn!("Horizon: launcher sound: {e}"),
                None,
            ),
            _ => return None,
        }
        .ok()?;
        stream.play().ok()?;
        Some(Output {
            _stream: stream,
            mixer,
            clips: HashMap::new(),
            rates: HashMap::new(),
        })
    }

    pub(super) fn play(sfx: Sfx) {
        if FAILED.with_borrow(|f| *f) {
            return;
        }
        OUTPUT.with_borrow_mut(|out| {
            if out.is_none() {
                *out = open();
                if out.is_none() {
                    FAILED.with_borrow_mut(|f| *f = true);
                    return;
                }
            }
            let Some(out) = out.as_mut() else {
                return;
            };
            if !out.clips.contains_key(&sfx) {
                let Some((clip, rate)) = decode(sfx.bytes()) else {
                    return;
                };
                out.clips.insert(sfx, Arc::new(clip));
                out.rates.insert(sfx, rate);
            }
            let clip = out.clips[&sfx].clone();
            let rate = out.rates[&sfx];
            let (volume, speed, wet) = sfx.mix();
            let mut m = out.mixer.lock().unwrap();
            let step = rate as f64 / m.rate as f64 * f64::from(speed);
            m.voices.push(Voice {
                clip,
                at: 0.0,
                step,
                volume,
                wet,
            });
        });
    }

    pub(super) fn mute() {
        FAILED.with_borrow_mut(|f| *f = true);
        stop();
    }

    pub(super) fn stop() {
        OUTPUT.with_borrow_mut(|out| *out = None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_decodes() {
        for sfx in [
            Sfx::Tap,
            Sfx::Tab,
            Sfx::ToggleOn,
            Sfx::ToggleOff,
            Sfx::Play,
            Sfx::Open,
            Sfx::Close,
            Sfx::Error,
            Sfx::Done,
            Sfx::Queue,
            Sfx::IntroWhoosh,
            Sfx::IntroBar1,
            Sfx::IntroBar2,
            Sfx::IntroChord,
        ] {
            let (clip, rate) = decode(sfx.bytes()).unwrap();
            assert!(rate >= 22050 && clip.len() > rate as usize / 100, "{sfx:?}");
        }
    }

    #[test]
    fn the_mix_rings_out_and_stays_in_range() {
        let mut m = Mixer::new(48000);
        let (clip, _) = decode(Sfx::IntroChord.bytes()).unwrap();
        let n = clip.len();
        m.voices.push(Voice {
            clip: std::sync::Arc::new(clip),
            at: 0.0,
            step: 1.0,
            volume: 1.0,
            wet: 0.7,
        });
        let out: Vec<f32> = (0..n + 4800).map(|_| m.sample()).collect();
        assert!(out.iter().all(|s| s.abs() <= 1.0));
        // The reverb is still sounding after the clip ended.
        assert!(out[n + 100..n + 2000].iter().any(|s| s.abs() > 1e-4));
        assert!(m.voices.is_empty());
    }

    #[test]
    fn the_intro_cues_each_sound_once() {
        let mut heard = Vec::new();
        let mut t = 0.0f32;
        while t < 3.0 {
            heard.extend(intro_cue(t, t + 1.0 / 60.0));
            t += 1.0 / 60.0;
        }
        assert_eq!(
            heard,
            [Sfx::IntroWhoosh, Sfx::IntroBar1, Sfx::IntroBar2, Sfx::IntroChord]
        );
    }
}
