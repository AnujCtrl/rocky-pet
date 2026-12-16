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
//! The mixer never copies sample data: every voice borrows the `&'static` WAV bytes that
//! `include_bytes!` embedded, and samples are decoded with `i16::from_le_bytes` (embedded
//! data is only 1-byte aligned, so it is never cast to `&[i16]`). Up to [`MAX_VOICES`]
//! clips overlap; when all are busy a new clip replaces the voice closest to its end, so a
//! burst of footstep taps never cuts off one of Rocky's long chords.

use crate::anim::Sound;
use crate::assets;

/// Output stream format (`WAVEFORMATEX`): 44.1 kHz, mono, signed 16-bit little-endian.
pub const SAMPLE_RATE: u32 = 44_100;
pub const CHANNELS: u16 = 1;
pub const BITS_PER_SAMPLE: u16 = 16;

/// Most clips that play at once.
pub const MAX_VOICES: usize = 8;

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

impl WavPcm<'_> {
    /// True for the mixer's native format (44.1 kHz mono s16).
    pub fn is_mixer_format(&self) -> bool {
        self.sample_rate == SAMPLE_RATE
            && self.channels == CHANNELS
            && self.bits_per_sample == BITS_PER_SAMPLE
    }

    /// Sample frames in `data`.
    pub fn frames(&self) -> usize {
        let block = usize::from(self.channels) * usize::from(self.bits_per_sample / 8);
        self.data.len().checked_div(block).unwrap_or(0)
    }

    /// Duration in milliseconds.
    pub fn duration_ms(&self) -> u64 {
        if self.sample_rate == 0 {
            return 0;
        }
        self.frames() as u64 * 1000 / u64::from(self.sample_rate)
    }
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

fn err<T>(msg: &str) -> Result<T, WavError> {
    Err(WavError(msg.to_owned()))
}

fn le_u16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn le_u32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;

/// Find the `fmt ` and `data` chunks of a RIFF/WAVE file (any chunk order, odd-size padding
/// honoured, unknown chunks skipped). Only uncompressed PCM is accepted.
///
/// Zero-copy: `data` borrows `wav`. A `data` chunk whose size runs past the end of the
/// file (a truncated or streamed file) is cut at the end of the file, and partial sample
/// frames at the end are dropped.
pub fn parse_wav_pcm(wav: &[u8]) -> Result<WavPcm<'_>, WavError> {
    if wav.len() < 12 {
        return err("shorter than a RIFF header");
    }
    if &wav[0..4] != b"RIFF" {
        return err("missing RIFF tag");
    }
    if &wav[8..12] != b"WAVE" {
        return err("not a WAVE file");
    }
    let riff_end = (le_u32(wav, 4) as usize).saturating_add(8).min(wav.len());
    let mut pos = 12usize;
    let mut fmt: Option<&[u8]> = None;
    let mut data: Option<&[u8]> = None;
    while pos.saturating_add(8) <= riff_end && (fmt.is_none() || data.is_none()) {
        let id = &wav[pos..pos + 4];
        let size = le_u32(wav, pos + 4) as usize;
        let start = pos + 8;
        let end = start.saturating_add(size);
        match id {
            b"fmt " => {
                if end > riff_end {
                    return err("truncated fmt chunk");
                }
                fmt = Some(&wav[start..end]);
            }
            b"data" => data = Some(&wav[start..end.min(riff_end)]),
            _ => {}
        }
        // Chunks are word-aligned: an odd-sized chunk is followed by one pad byte.
        pos = end.saturating_add(size & 1);
    }
    let Some(fmt) = fmt else {
        return err("no fmt chunk");
    };
    let Some(data) = data else {
        return err("no data chunk");
    };
    if fmt.len() < 16 {
        return err("fmt chunk too small");
    }
    let tag = le_u16(fmt, 0);
    let pcm = match tag {
        WAVE_FORMAT_PCM => true,
        // WAVEFORMATEXTENSIBLE: the sub-format GUID starts with the real format tag.
        WAVE_FORMAT_EXTENSIBLE => fmt.len() >= 40 && le_u16(fmt, 24) == WAVE_FORMAT_PCM,
        _ => false,
    };
    if !pcm {
        return err(&format!("format tag {tag:#06x} is not uncompressed PCM"));
    }
    let channels = le_u16(fmt, 2);
    let sample_rate = le_u32(fmt, 4);
    let block_align = le_u16(fmt, 12);
    let bits = le_u16(fmt, 14);
    if channels == 0 {
        return err("zero channels");
    }
    if sample_rate == 0 {
        return err("zero sample rate");
    }
    if !matches!(bits, 8 | 16 | 24 | 32) {
        return err(&format!("{bits} bits per sample"));
    }
    let block = usize::from(channels) * usize::from(bits / 8);
    if usize::from(block_align) != block {
        return err(&format!("block align {block_align} != {block}"));
    }
    let whole = data.len() - data.len() % block;
    Ok(WavPcm {
        sample_rate,
        channels,
        bits_per_sample: bits,
        data: &data[..whole],
    })
}

/// One playing clip: mono s16le bytes, the read position (bytes) and its gain in Q16.
#[derive(Clone, Debug)]
struct Voice {
    pcm: &'static [u8],
    pos: usize,
    gain_q16: i64,
}

impl Voice {
    fn remaining(&self) -> usize {
        (self.pcm.len() - self.pos) / 2
    }
}

/// `0.0..=1.0` (NaN = 0) as Q16 fixed point.
fn q16(v: f32) -> i64 {
    let v = if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) };
    (f64::from(v) * 65536.0).round() as i64
}

/// Mixes any number of overlapping clips with per-voice gain and a master volume,
/// saturating to `i16`.
#[derive(Clone, Debug)]
pub struct Mixer {
    master: f32,
    muted: bool,
    voices: Vec<Voice>,
    /// Reused i32 accumulator so `render` never allocates after warm-up.
    acc: Vec<i32>,
}

impl Default for Mixer {
    fn default() -> Self {
        Self::new()
    }
}

impl Mixer {
    /// No voices, master volume 1.0.
    pub fn new() -> Self {
        Self {
            master: 1.0,
            muted: false,
            voices: Vec::with_capacity(MAX_VOICES),
            acc: Vec::new(),
        }
    }

    /// Start `sound` (from `assets::sound_bytes`) at `gain` 0.0..=1.0.
    pub fn play(&mut self, sound: Sound, gain: f32) {
        // The embedded clips are checked by tests; a bad one is skipped, never a panic.
        if let Ok(wav) = parse_wav_pcm(assets::sound_bytes(sound))
            && wav.is_mixer_format()
        {
            self.play_pcm(wav.data, gain);
        }
    }

    /// Start a complete WAV file (it must be 44.1 kHz mono s16) at `gain`.
    pub fn play_wav(&mut self, wav: &'static [u8], gain: f32) -> Result<(), WavError> {
        let pcm = parse_wav_pcm(wav)?;
        if !pcm.is_mixer_format() {
            return err(&format!(
                "{} Hz, {} channel(s), {} bit: the mixer plays 44100 Hz mono 16 bit",
                pcm.sample_rate, pcm.channels, pcm.bits_per_sample
            ));
        }
        self.play_pcm(pcm.data, gain);
        Ok(())
    }

    /// Start raw mono s16le PCM at `gain` (tests, or clips not in `Sound`).
    ///
    /// Silent requests (gain 0, muted, master 0, empty clip) start nothing, so they never
    /// wake the audio thread.
    pub fn play_pcm(&mut self, pcm: &'static [u8], gain: f32) {
        let gain_q16 = q16(gain);
        if gain_q16 == 0 || self.muted || self.master <= 0.0 || pcm.len() < 2 {
            return;
        }
        let pcm = &pcm[..pcm.len() & !1];
        if self.voices.len() >= MAX_VOICES {
            // Replace the voice closest to its end (a footstep, not a chord).
            if let Some(i) = (0..self.voices.len()).min_by_key(|&i| self.voices[i].remaining()) {
                self.voices.swap_remove(i);
            }
        }
        self.voices.push(Voice {
            pcm,
            pos: 0,
            gain_q16,
        });
    }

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

    /// Mute (drops every voice, and ignores `play` until unmuted) or unmute.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        if muted {
            self.stop_all();
        }
    }

    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Drop every playing voice.
    pub fn stop_all(&mut self) {
        self.voices.clear();
    }

    /// Number of voices still playing.
    pub fn active_voices(&self) -> usize {
        self.voices.len()
    }

    /// Fill `out` with the next mono samples (silence when nothing plays). Returns `true`
    /// while any voice is still playing after this block.
    pub fn render(&mut self, out: &mut [i16]) -> bool {
        if self.voices.is_empty() {
            out.fill(0);
            return false;
        }
        self.acc.clear();
        self.acc.resize(out.len(), 0);
        for v in &mut self.voices {
            let n = v.remaining().min(out.len());
            let bytes = &v.pcm[v.pos..v.pos + n * 2];
            for (acc, b) in self.acc.iter_mut().zip(bytes.as_chunks::<2>().0) {
                let s = i64::from(i16::from_le_bytes([b[0], b[1]]));
                *acc += ((s * v.gain_q16) >> 16) as i32;
            }
            v.pos += n * 2;
        }
        let master = if self.muted { 0 } else { q16(self.master) };
        for (o, &a) in out.iter_mut().zip(&self.acc) {
            let v = (i64::from(a) * master) >> 16;
            *o = v.clamp(i64::from(i16::MIN), i64::from(i16::MAX)) as i16;
        }
        self.voices.retain(|v| v.remaining() > 0);
        !self.voices.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_plays_then_drains_and_clamps_master() {
        let mut m = Mixer::default();
        m.play(Sound::Happy, 1.0);
        assert_eq!(m.active_voices(), 1);
        let mut buf = [7i16; 64];
        assert!(m.render(&mut buf));
        m.stop_all();
        assert!(!m.render(&mut buf));
        assert!(buf.iter().all(|&s| s == 0));
        m.set_master(3.0);
        assert_eq!(m.master(), 1.0);
        m.set_master(f32::NAN);
        assert_eq!(m.master(), 0.0);
    }

    #[test]
    fn q16_is_exact_at_the_ends() {
        assert_eq!(q16(1.0), 65536);
        assert_eq!(q16(0.0), 0);
        assert_eq!(q16(f32::NAN), 0);
        assert_eq!(q16(7.0), 65536);
        assert_eq!(q16(0.5), 32768);
    }
}
