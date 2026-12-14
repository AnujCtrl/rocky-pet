//! Audio: one dedicated thread owning a winmm `waveOut` stream (44.1 kHz mono s16,
//! `CALLBACK_EVENT`, 4 x 1024-sample ring of buffers) refilled from
//! `rocky_core::audio::Mixer`. The UI thread sends [`AudioCmd`]s over `std::sync::mpsc`.
//!
//! When the mixer falls silent the thread lets the queued buffers drain and then blocks in
//! `recv()`, so an idle Rocky costs 0 % CPU. Volume is the mixer's software master gain,
//! never `waveOutSetVolume` (that would change the per-app volume in the mixer UI). Mute is
//! the mixer's own `set_muted`: it drops the voices still playing at once (a master gain
//! of 0 would keep rendering them silently to the end) and ignores new sounds.

use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rocky_core::audio::{BITS_PER_SAMPLE, CHANNELS, SAMPLE_RATE};
use rocky_core::{Mixer, Sound};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::Media::Audio::{
    CALLBACK_EVENT, HWAVEOUT, WAVE_FORMAT_PCM, WAVE_MAPPER, WAVEFORMATEX, WAVEHDR, WHDR_DONE,
    waveOutClose, waveOutOpen, waveOutPrepareHeader, waveOutReset, waveOutUnprepareHeader,
    waveOutWrite,
};
use windows_sys::Win32::Media::MMSYSERR_NOERROR;
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

/// Samples per buffer (~23 ms at 44.1 kHz) and buffers in the ring (~93 ms queued).
pub const BLOCK: usize = 1024;
pub const BUFFERS: usize = 4;

/// Commands from the UI thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AudioCmd {
    Play(Sound, f32),
    SetMaster(f32),
    SetMuted(bool),
    Shutdown,
}

/// The UI thread's handle to the audio thread.
#[derive(Debug)]
pub struct AudioOut {
    tx: Sender<AudioCmd>,
    thread: Option<JoinHandle<()>>,
}

impl AudioOut {
    /// Start the thread (the device is opened there, lazily, on the first sound).
    pub fn start() -> Self {
        let (tx, rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("rocky-audio".into())
            .spawn(move || audio_thread(rx))
            .ok();
        Self { tx, thread }
    }

    pub fn send(&self, cmd: AudioCmd) {
        let _ = self.tx.send(cmd);
    }

    /// Stop playback, close the device and join the thread.
    pub fn shutdown(&mut self) {
        let _ = self.tx.send(AudioCmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for AudioOut {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn format() -> WAVEFORMATEX {
    let block_align = CHANNELS * BITS_PER_SAMPLE / 8;
    WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: CHANNELS,
        nSamplesPerSec: SAMPLE_RATE,
        nAvgBytesPerSec: SAMPLE_RATE * u32::from(block_align),
        nBlockAlign: block_align,
        wBitsPerSample: BITS_PER_SAMPLE,
        cbSize: 0,
    }
}

/// One buffer of the ring: the header must not move while the driver owns it, so slots
/// live in a `Box<[Slot]>`. `WAVEHDR` is declared `packed(1)`; `repr(C, align(8))` with the
/// header first keeps every field naturally aligned in memory anyway.
#[repr(C, align(8))]
struct Slot {
    hdr: WAVEHDR,
    samples: Box<[i16; BLOCK]>,
    queued: bool,
}

/// An open `waveOut` stream with its event and prepared buffers.
pub struct Device {
    hwo: HWAVEOUT,
    event: HANDLE,
    slots: Box<[Slot]>,
}

impl Device {
    /// Open the default device. `Err` carries the `MMSYSERR_*` code (2 = no driver,
    /// e.g. a CI runner without a sound card).
    pub fn open() -> Result<Self, u32> {
        // SAFETY: auto-reset event; waveOutOpen signals it on open/done/close. Every
        // header is prepared once against this device and unprepared in Drop.
        unsafe {
            let event = CreateEventW(null(), 0, 0, null());
            if event.is_null() {
                return Err(u32::MAX);
            }
            let mut hwo: HWAVEOUT = null_mut();
            let fmt = format();
            let rc = waveOutOpen(
                &mut hwo,
                WAVE_MAPPER,
                &fmt,
                event as usize,
                0,
                CALLBACK_EVENT,
            );
            if rc != MMSYSERR_NOERROR {
                CloseHandle(event);
                return Err(rc);
            }
            let mut slots: Box<[Slot]> = (0..BUFFERS)
                .map(|_| Slot {
                    hdr: zeroed(),
                    samples: Box::new([0; BLOCK]),
                    queued: false,
                })
                .collect();
            for s in slots.iter_mut() {
                s.hdr.lpData = s.samples.as_mut_ptr().cast();
                s.hdr.dwBufferLength = (BLOCK * 2) as u32;
                waveOutPrepareHeader(hwo, &mut s.hdr, size_of::<WAVEHDR>() as u32);
            }
            Ok(Self { hwo, event, slots })
        }
    }

    /// Mark buffers the driver finished as free; returns how many are still queued.
    fn reap(&mut self) -> usize {
        let mut queued = 0;
        for s in self.slots.iter_mut() {
            // SAFETY: the driver writes dwFlags from its own thread, so read it volatile;
            // the field is 4-byte aligned at runtime (see `Slot`).
            let flags = unsafe { std::ptr::addr_of!(s.hdr.dwFlags).read_volatile() };
            if s.queued && flags & WHDR_DONE != 0 {
                s.queued = false;
            }
            queued += usize::from(s.queued);
        }
        queued
    }

    /// Fill every free buffer from the mixer and queue it. Returns whether the mixer is
    /// still playing after the last block rendered, and whether the driver rejected a
    /// buffer (the device is gone, e.g. unplugged).
    fn fill(&mut self, mixer: &mut Mixer) -> (bool, bool) {
        let mut playing = true;
        for s in self.slots.iter_mut().filter(|s| !s.queued) {
            playing = mixer.render(&mut s.samples[..]);
            // SAFETY: a prepared header we own, not queued; the driver takes it until DONE.
            let rc = unsafe {
                s.hdr.dwFlags &= !WHDR_DONE;
                waveOutWrite(self.hwo, &mut s.hdr, size_of::<WAVEHDR>() as u32)
            };
            if rc != MMSYSERR_NOERROR {
                return (playing, true);
            }
            s.queued = true;
            if !playing {
                break;
            }
        }
        (playing, false)
    }

    /// Wait up to `timeout` for the driver to finish a buffer.
    fn wait(&self, timeout: Duration) -> bool {
        // SAFETY: our event handle.
        unsafe { WaitForSingleObject(self.event, timeout.as_millis() as u32) == WAIT_OBJECT_0 }
    }

    /// Queue one block rendered by `mixer` and wait until the driver has played it
    /// (selftest). Returns whether it completed within `timeout`.
    pub fn play_one_block(&mut self, mixer: &mut Mixer, timeout: Duration) -> bool {
        let slot = &mut self.slots[0];
        mixer.render(&mut slot.samples[..]);
        // SAFETY: prepared header, not queued.
        let rc = unsafe {
            slot.hdr.dwFlags &= !WHDR_DONE;
            waveOutWrite(self.hwo, &mut slot.hdr, size_of::<WAVEHDR>() as u32)
        };
        if rc != MMSYSERR_NOERROR {
            return false;
        }
        slot.queued = true;
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if self.reap() == 0 {
                return true;
            }
            self.wait(Duration::from_millis(10));
        }
        false
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: reset returns every queued buffer, then headers are unprepared and the
        // device and event closed; nothing references them afterwards.
        unsafe {
            waveOutReset(self.hwo);
            for s in self.slots.iter_mut() {
                waveOutUnprepareHeader(self.hwo, &mut s.hdr, size_of::<WAVEHDR>() as u32);
            }
            waveOutClose(self.hwo);
            CloseHandle(self.event);
        }
    }
}

/// How long the thread waits before retrying a device that failed to open.
const REOPEN_AFTER: Duration = Duration::from_secs(5);

fn audio_thread(rx: Receiver<AudioCmd>) {
    let mut mixer = Mixer::new();
    let mut device: Option<Device> = None;
    let mut last_open_attempt: Option<Instant> = None;
    let mut playing = false;

    // Apply one command; false means shut down.
    let apply = |cmd: AudioCmd, mixer: &mut Mixer, playing: &mut bool| -> bool {
        match cmd {
            AudioCmd::Play(sound, gain) => {
                mixer.play(sound, gain);
                *playing = true;
            }
            AudioCmd::SetMaster(v) => mixer.set_master(v),
            AudioCmd::SetMuted(muted) => {
                mixer.set_muted(muted);
                // Muting dropped every voice: let the queued buffers drain, then idle.
                *playing &= !muted;
            }
            AudioCmd::Shutdown => return false,
        }
        true
    };

    loop {
        let queued = device.as_mut().map_or(0, Device::reap);
        if !playing && queued == 0 {
            // Idle: block until there is something to do (0 % CPU).
            match rx.recv() {
                Ok(cmd) => {
                    if !apply(cmd, &mut mixer, &mut playing) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        // Take everything else that is waiting without blocking.
        let mut stop = false;
        while let Ok(cmd) = rx.try_recv() {
            if !apply(cmd, &mut mixer, &mut playing) {
                stop = true;
                break;
            }
        }
        if stop {
            break;
        }
        if playing && device.is_none() {
            let due = last_open_attempt.is_none_or(|t| t.elapsed() >= REOPEN_AFTER);
            if due {
                last_open_attempt = Some(Instant::now());
                device = Device::open().ok();
            }
            if device.is_none() {
                // No device: drop the sound instead of spinning.
                mixer.stop_all();
                playing = false;
                continue;
            }
        }
        if let Some(dev) = device.as_mut() {
            if playing {
                let (still, broken) = dev.fill(&mut mixer);
                playing = still;
                if broken {
                    device = None;
                    mixer.stop_all();
                    playing = false;
                    continue;
                }
            }
            if dev.reap() > 0 {
                // Sleep until the driver finishes a buffer (~23 ms); new commands are
                // picked up on the next pass.
                dev.wait(Duration::from_millis(30));
            }
        }
    }
    drop(device);
}
