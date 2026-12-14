//! WAV parsing and the software mixer that feeds the shell's `waveOut` thread.
//! **Owned by W3.**
//!
//! The shell opens one `waveOut` stream with the format below, and whenever a buffer
//! comes back it calls [`Mixer::render`] to refill it. Commands arrive over a channel
//! (`PlaySound` -> [`Mixer::play`], `SetMasterVolume` -> [`Mixer::set_master`]). While
//! `render` returns `false` the shell may stop submitting buffers and block until the next
//! command, so an idle Rocky costs zero CPU. Volume is software gain; never
//! `waveOutSetVolume`.
//!
//! PHASE 0 STUB: the mixer is silent and `parse_wav_pcm` is unimplemented.

use crate::anim::Sound;

/// Output stream format (`WAVEFORMATEX`): 44.1 kHz, mono, signed 16-bit little-endian.
pub const SAMPLE_RATE: u32 = 44_100;
pub const CHANNELS: u16 = 1;
pub const BITS_PER_SAMPLE: u16 = 16;

/// The PCM payload of a WAV file, borrowed from the file bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WavPcm<'a> {
    pub sample_rate: u32,
    pub channels: u16,
    pub bits_per_sample: u16,
    /// The `data` chunk: interleaved little-endian samples (1-byte aligned: decode with
    /// `i16::from_le_bytes`).
    pub data: &'a [u8],
}

/// Why a WAV file was rejected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WavError(pub String);

impl std::fmt::Display for WavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "bad WAV: {}", self.0)
    }
}

impl std::error::Error for WavError {}

/// Find the `fmt ` and `data` chunks of a RIFF/WAVE file (any chunk order, odd-size padding
/// honoured, unknown chunks skipped). Only uncompressed PCM is accepted.
pub fn parse_wav_pcm(_wav: &[u8]) -> Result<WavPcm<'_>, WavError> {
    todo!("W3: parse_wav_pcm")
}

/// Mixes any number of overlapping clips with per-voice gain and a master volume,
/// saturating to `i16`.
#[derive(Clone, Debug)]
pub struct Mixer {
    master: f32,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    /// No voices, master volume 1.0.
    pub fn new() -> Self {
        Self { master: 1.0 }
    }

    /// Start `sound` (from `assets::sound_bytes`) at `gain` 0.0..=1.0.
    pub fn play(&mut self, _sound: Sound, _gain: f32) {}

    /// Start raw mono s16le PCM at `gain` (tests, or clips not in `Sound`).
    pub fn play_pcm(&mut self, _pcm: &'static [u8], _gain: f32) {}

    /// Master volume 0.0..=1.0 (clamped).
    pub fn set_master(&mut self, volume: f32) {
        self.master = if volume.is_nan() {
            0.0
        } else {
            volume.clamp(0.0, 1.0)
        };
    }

    pub fn master(&self) -> f32 {
        self.master
    }

    /// Drop every playing voice.
    pub fn stop_all(&mut self) {}

    /// Number of voices still playing.
    pub fn active_voices(&self) -> usize {
        0
    }

    /// Fill `out` with the next mono samples (silence when nothing plays). Returns `true`
    /// while any voice is still playing after this block.
    pub fn render(&mut self, out: &mut [i16]) -> bool {
        out.fill(0);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stub_mixer_is_silent_and_clamps_master() {
        let mut m = Mixer::default();
        m.play(Sound::Happy, 1.0);
        let mut buf = [7i16; 64];
        assert!(!m.render(&mut buf));
        assert!(buf.iter().all(|&s| s == 0));
        m.set_master(3.0);
        assert_eq!(m.master(), 1.0);
        m.set_master(f32::NAN);
        assert_eq!(m.master(), 0.0);
    }
}
