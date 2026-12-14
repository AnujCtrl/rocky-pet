import sys
import wave
from pathlib import Path

import numpy as np
import pytest

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "tools"))

import process_sheets as ps  # noqa: E402


REAL_SHEET = Path("/home/anujp/orca/workspaces/rocky-pet/ningyo/assets_raw/rocky_excited.png")
FAST_AUDIO = ps.AudioOptions(duration=0.6, n_iter=16)


# -- helpers -------------------------------------------------------------------

def strip_row_for(freq: float, n_rows: int, fmin: float = 150.0, fmax: float = 8000.0) -> int:
    """Row of an n_rows strip whose centre frequency is closest to freq (log axis)."""
    return int(round(np.log(freq / fmax) / np.log(fmin / fmax) * n_rows - 0.5))


def make_composite(width: int = 432, tones=(), cmap: str = "inferno", seam_noise: bool = False) -> np.ndarray:
    """Synthetic 3:4 composite: 3x3 coloured squares over transparency + a spectrogram strip.

    ``tones`` draws one brightest-colour row per frequency between 20% and 80% of the width.
    """
    height = width * 4 // 3
    img = np.zeros((height, width, 4), dtype=np.uint8)
    split = height * 3 // 4
    cell = width // 3
    for r in range(3):
        for c in range(3):
            y, x = r * cell, c * cell
            img[y + cell // 4:y + 3 * cell // 4, x + cell // 4:x + 3 * cell // 4] = (40 * r, 40 * c, 200, 255)
    sprite = img[:split]
    sprite[sprite[..., 3] == 0, :3] = 120  # junk RGB under transparency, like the AI sheets

    strip = img[split:]
    strip[...] = (0, 0, 0, 255)
    n_rows = strip.shape[0]
    lut = ps.COLORMAPS[cmap]
    for freq in tones:
        strip[strip_row_for(freq, n_rows), width // 5:width * 4 // 5, :3] = lut[255]
    if seam_noise:
        strip[:3, :, :3] = lut[255]
    return img


def read_wav(path: Path):
    with wave.open(str(path), "rb") as wf:
        assert wf.getnchannels() == 1
        assert wf.getsampwidth() == 2
        sr = wf.getframerate()
        y = np.frombuffer(wf.readframes(wf.getnframes()), dtype="<i2").astype(np.float64) / 32768.0
    return y, sr


def dominant_freq(y: np.ndarray, sr: int) -> float:
    spec = np.abs(np.fft.rfft(y * np.hanning(len(y))))
    return float(np.fft.rfftfreq(len(y), 1.0 / sr)[np.argmax(spec)])


def band_fraction(y: np.ndarray, sr: int, lo: float, hi: float) -> float:
    power = np.abs(np.fft.rfft(y)) ** 2
    freqs = np.fft.rfftfreq(len(y), 1.0 / sr)
    return float(power[(freqs >= lo) & (freqs <= hi)].sum() / power.sum())


# -- colormap ---------------------------------------------------------------------

def test_colormap_luts_match_matplotlib_endpoints():
    assert ps._INFERNO_RGB.shape == (256, 3)
    assert ps._MAGMA_RGB.shape == (256, 3)
    assert tuple(ps._INFERNO_RGB[0]) == (0, 0, 4)
    assert tuple(ps._INFERNO_RGB[-1]) == (252, 255, 164)
    assert tuple(ps._MAGMA_RGB[-1]) == (252, 253, 191)


@pytest.mark.parametrize("cmap", ["inferno", "magma"])
def test_lut_colors_invert_to_their_position(cmap):
    lut = ps.COLORMAPS[cmap]
    got = ps.colormap_to_intensity(lut[None, :, :], cmap, black_level=-1)[0]
    np.testing.assert_allclose(got, np.arange(256) / 255.0, atol=2 / 255)


def test_black_and_near_black_are_exactly_zero():
    px = np.array([[[0, 0, 0], [0, 0, 4], [3, 2, 9], [10, 4, 12]]], dtype=np.uint8)
    assert np.all(ps.colormap_to_intensity(px) == 0.0)


def test_off_palette_pixels_project_onto_the_curve():
    rng = np.random.default_rng(1)
    idx = np.arange(40, 256, 7)
    noisy = ps._INFERNO_RGB[idx].astype(int) + rng.integers(-4, 5, size=(len(idx), 3))
    got = ps.colormap_to_intensity(np.clip(noisy, 0, 255).astype(np.uint8)[None])[0]
    np.testing.assert_allclose(got, idx / 255.0, atol=0.03)


def test_unknown_colormap_rejected():
    with pytest.raises(ValueError):
        ps.colormap_to_intensity(np.zeros((1, 1, 3), np.uint8), "viridis")


def test_intensity_to_magnitude_db_scale_and_gate():
    mag = ps.intensity_to_magnitude(np.array([1.0, 0.5, 0.25, 0.05, 0.0]), top_db=80, gate=0.08)
    np.testing.assert_allclose(mag[:3], [1.0, 10 ** (-40 / 20), 10 ** (-60 / 20)])
    assert mag[3] == 0.0 and mag[4] == 0.0


def test_log_rows_map_to_bins_inside_band_only():
    weights = ps.log_rows_to_linear_bins(288, 150.0, 8000.0, 22050, 2048, first_row=3)
    freqs = np.arange(weights.shape[0]) * 22050 / 2048
    assert weights.shape == (1025, 285)
    assert np.all(weights[freqs < 140] == 0)
    assert np.all(weights[freqs > 8010] == 0)
    inside = (freqs > 170) & (freqs < 7500)
    np.testing.assert_allclose(weights[inside].sum(axis=1), 1.0)
    # low bins average several dense rows; the bottom row sits at the low end
    assert weights[np.argmin(np.abs(freqs - 155))].argmax() > 270


# -- spectrogram -> audio ---------------------------------------------------------

@pytest.mark.parametrize("freq", [300.0, 1000.0, 3000.0])
def test_tone_band_decodes_to_its_frequency(freq):
    _, strip = ps.split_composite(make_composite(tones=[freq]))
    y = ps.decode_spectrogram(strip, ps.AudioOptions(duration=1.0, n_iter=32, trim="none"))
    assert abs(dominant_freq(y, 44100) - freq) < 0.03 * freq


def test_chord_keeps_all_notes():
    notes = [330.0, 415.0, 495.0]
    _, strip = ps.split_composite(make_composite(tones=notes))
    y = ps.decode_spectrogram(strip, ps.AudioOptions(duration=1.0, n_iter=32))
    spec = np.abs(np.fft.rfft(y))
    freqs = np.fft.rfftfreq(len(y), 1 / 44100)
    for note in notes:
        near = (freqs > note * 0.97) & (freqs < note * 1.03)
        far = (freqs > 600) & (freqs < 4000)
        assert spec[near].max() > 10 * spec[far].max()


def test_black_strip_is_strict_digital_silence():
    _, strip = ps.split_composite(make_composite())
    y = ps.decode_spectrogram(strip, FAST_AUDIO)
    assert len(y) > 0
    assert np.all(y == 0.0)


def test_seam_rows_are_cropped():
    _, strip = ps.split_composite(make_composite(seam_noise=True))
    assert np.all(ps.decode_spectrogram(strip, FAST_AUDIO) == 0.0)


def test_duration_scales_with_strip_time():
    _, strip = ps.split_composite(make_composite(tones=[440.0]))
    y = ps.decode_spectrogram(strip, ps.AudioOptions(duration=2.0, n_iter=8, trim="none"))
    assert abs(len(y) / 44100 - 2.0) < 0.02


def test_lead_trim_removes_leading_silence():
    _, strip = ps.split_composite(make_composite(tones=[440.0]))  # tone starts at 20% of width
    full = ps.decode_spectrogram(strip, ps.AudioOptions(duration=2.0, n_iter=8, trim="none"))
    lead = ps.decode_spectrogram(strip, ps.AudioOptions(duration=2.0, n_iter=8, trim="lead"))
    both = ps.decode_spectrogram(strip, ps.AudioOptions(duration=2.0, n_iter=8, trim="both"))
    assert len(both) < len(lead) < len(full)
    assert len(full) - len(lead) > 0.25 * 44100


def test_postprocessing_fades_and_normalizes():
    _, strip = ps.split_composite(make_composite(tones=[440.0]))
    y = ps.decode_spectrogram(strip, FAST_AUDIO)
    assert np.max(np.abs(y)) == pytest.approx(0.85, abs=1e-9)
    assert y[0] == 0.0 and y[-1] == 0.0


def test_griffin_lim_recovers_a_consistent_spectrogram():
    sr, n_fft, hop = 22050, 1024, 256
    t = np.arange(sr // 2) / sr
    y = np.sin(2 * np.pi * 440 * t) + 0.5 * np.sin(2 * np.pi * 660 * t)
    window = ps._hann(n_fft)
    target = np.abs(ps.stft(y, n_fft, hop, window))
    rebuilt = ps.griffin_lim(target, n_fft, hop, n_iter=48)
    err = np.linalg.norm(np.abs(ps.stft(rebuilt, n_fft, hop, window)) - target) / np.linalg.norm(target)
    assert err < 0.1


def test_istft_inverts_stft():
    rng = np.random.default_rng(0)
    y = rng.standard_normal(5000)
    window = ps._hann(512)
    back = ps.istft(ps.stft(y, 512, 128, window), 512, 128, window, len(y))
    np.testing.assert_allclose(back[512:-512], y[512:-512], atol=1e-9)


def test_resample_fft_keeps_pitch():
    sr = 22050
    y = np.sin(2 * np.pi * 500 * np.arange(sr) / sr)
    up = ps.resample_fft(y, sr, 44100)
    assert len(up) == 44100
    assert abs(dominant_freq(up, 44100) - 500) < 2


def test_write_wav_is_16bit_mono(tmp_path):
    path = tmp_path / "x.wav"
    ps.write_wav(path, np.array([0.0, 0.5, -0.5, 1.2]), 44100)
    y, sr = read_wav(path)
    assert sr == 44100
    np.testing.assert_allclose(y, [0.0, 0.5, -0.5, 32767 / 32768], atol=1e-4)


def test_invalid_frequency_range_rejected():
    _, strip = ps.split_composite(make_composite())
    with pytest.raises(ValueError):
        ps.decode_spectrogram(strip, ps.AudioOptions(fmin=9000, fmax=8000))
    with pytest.raises(ValueError):
        ps.decode_spectrogram(strip, ps.AudioOptions(fmax=12000, sr=22050))


# -- sprite sheet -------------------------------------------------------------------

def test_sprite_sheet_is_exact_top_three_quarters():
    comp = make_composite(width=864)
    assert comp.shape == (1152, 864, 4)
    sprite, strip = ps.split_composite(comp)
    assert sprite.shape == (864, 864, 4) and strip.shape == (288, 864, 4)
    sheet = ps.process_sprite_sheet(sprite)
    assert sheet.shape == (864, 864, 4)
    opaque = sprite[..., 3] > 0
    np.testing.assert_array_equal(sheet[opaque], sprite[opaque])
    assert not sheet[~opaque].any()  # transparent pixels: alpha kept 0, junk RGB zeroed


def test_trim_uses_one_box_for_every_cell():
    sprite, _ = ps.split_composite(make_composite(width=432))
    sheet = ps.process_sprite_sheet(sprite, ps.SheetOptions(trim=True, pad=2))
    cells = ps.slice_cells(sheet, 3)
    side = cells[0].shape[0]
    assert sheet.shape[0] == sheet.shape[1] == 3 * side
    assert side < 432 // 3
    masks = [c[..., 3] > 0 for c in cells]
    assert all(np.array_equal(masks[0], m) for m in masks)  # registration preserved


def test_cell_size_resizes_every_cell():
    sprite, _ = ps.split_composite(make_composite(width=432))
    sheet = ps.process_sprite_sheet(sprite, ps.SheetOptions(cell_size=64))
    assert sheet.shape == (192, 192, 4)


def test_resize_upscale_is_nearest_neighbour():
    img = np.array([[[255, 0, 0, 255], [0, 0, 255, 255]]], dtype=np.uint8)
    up = ps.resize_rgba(img, 2, 4)
    np.testing.assert_array_equal(up[:, :2], np.broadcast_to(img[:, :1], (2, 2, 4)))
    np.testing.assert_array_equal(up[:, 2:], np.broadcast_to(img[:, 1:], (2, 2, 4)))


def test_resize_downscale_does_not_bleed_transparent_rgb():
    img = np.array([[[255, 0, 0, 255], [0, 255, 0, 0]]], dtype=np.uint8)  # red | invisible green
    out = ps.resize_rgba(img, 1, 1)[0, 0]
    assert tuple(out[:3]) == (255, 0, 0)
    assert out[3] in (127, 128)


# -- files, batch, CLI ---------------------------------------------------------------

def test_image_roundtrip_through_qimage(tmp_path):
    comp = make_composite(width=96)
    path = tmp_path / "x.png"
    ps._save_rgba_qt(path, comp)
    np.testing.assert_array_equal(ps._load_rgba_qt(path), comp)


def test_process_composite_writes_sheet_and_wav(tmp_path):
    src = tmp_path / "raw" / "rocky_happy.png"
    ps.save_rgba(src, make_composite(tones=[440.0]))
    result = ps.process_composite(src, tmp_path / "assets", audio_opts=FAST_AUDIO)
    assert result.emotion == "happy"
    assert result.sheet.path == tmp_path / "assets" / "emotions" / "happy.png"
    assert result.audio.path == tmp_path / "assets" / "sounds" / "happy.wav"
    assert ps.load_rgba(result.sheet.path).shape == (432, 432, 4)
    y, sr = read_wav(result.audio.path)
    assert sr == 44100 and len(y) == result.audio.n_samples


def test_batch_processes_emotions_and_iso_sheets(qapp, tmp_path):
    from rocky_pet.sprites import AnimState, Direction, SpriteSheet

    raw, assets = tmp_path / "raw", tmp_path / "assets"
    ps.save_rgba(raw / "rocky_happy.png", make_composite(width=216, tones=[400.0]))
    ps.save_rgba(raw / "rocky_sad.png", make_composite(width=216, tones=[250.0]))
    ps.save_rgba(raw / "notes.png", make_composite(width=48))  # ignored: no rocky_ prefix
    idle = np.zeros((256, 256, 4), np.uint8)
    idle[..., :3] = 90  # junk RGB under transparency
    idle[20:40, 20:40] = (200, 100, 50, 255)
    ps.save_rgba(raw / "idle_iso.png", idle)
    ps.save_rgba(raw / "run_iso.png", np.full((256, 385, 4), 255, np.uint8))  # not a 6x4 multiple

    composites, iso = ps.process_batch(raw, assets, audio_opts=FAST_AUDIO)
    assert sorted(r.emotion for r in composites) == ["happy", "sad"]
    assert {s.path.name for s in iso} == {"idle.png", "run.png"}
    for name in ("emotions/happy.png", "emotions/sad.png", "sounds/happy.wav", "sounds/sad.wav"):
        assert (assets / name).is_file()
    assert not (assets / "emotions" / "notes.png").exists()
    norm_idle = ps.load_rgba(assets / "idle.png")
    assert not norm_idle[norm_idle[..., 3] == 0, :3].any()
    assert ps.load_rgba(assets / "run.png").shape == (256, 384, 4)

    sheet = SpriteSheet(assets)  # the app can load what the pipeline wrote
    assert sheet.tile_size(AnimState.IDLE) == (64, 64)
    assert sheet.has_emotion(AnimState.HAPPY) and sheet.has_emotion(AnimState.SAD)
    assert not sheet.has_emotion(AnimState.EXCITED)
    assert sheet.frame_count(AnimState.HAPPY) == 9
    assert sheet.get(AnimState.HAPPY, Direction.SE, 0).width() == 192


def test_cli_single_and_errors(tmp_path, capsys):
    src = tmp_path / "rocky_curious.png"
    ps.save_rgba(src, make_composite(width=216, tones=[500.0]))
    out = tmp_path / "assets"
    assert ps.main([str(src), "--assets-dir", str(out), "--duration", "0.5", "--iters", "8",
                    "--cell-size", "48", "--emotion", "curious"]) == 0
    assert "curious:" in capsys.readouterr().out
    assert ps.load_rgba(out / "emotions" / "curious.png").shape == (144, 144, 4)
    assert (out / "sounds" / "curious.wav").is_file()

    assert ps.main([str(tmp_path / "missing.png"), "--assets-dir", str(out)]) == 1
    with pytest.raises(SystemExit):
        ps.main([])


def test_cli_batch(tmp_path):
    raw = tmp_path / "raw"
    ps.save_rgba(raw / "rocky_excited.png", make_composite(width=216, tones=[600.0]))
    out = tmp_path / "assets"
    assert ps.main(["--batch", str(raw), "--assets-dir", str(out), "--no-audio"]) == 0
    assert (out / "emotions" / "excited.png").is_file()
    assert not (out / "sounds").exists()


# -- the real Nano Banana sheet ------------------------------------------------------

@pytest.mark.skipif(not REAL_SHEET.is_file(), reason="real composite sheet not available")
def test_real_excited_sheet(tmp_path):
    result = ps.process_composite(REAL_SHEET, tmp_path)

    sheet = ps.load_rgba(result.sheet.path)
    assert sheet.shape == (864, 864, 4)
    assert (sheet[..., 3] == 0).mean() > 0.5       # transparent background survived
    assert (sheet[..., 3] == 255).mean() > 0.1     # and so did Rocky

    y, sr = read_wav(result.audio.path)            # asserts 16-bit mono
    assert sr == 44100
    assert 1.5 <= len(y) / sr <= 2.5
    assert np.sqrt(np.mean(y ** 2)) > 0.03         # clearly audible, not silence
    assert np.max(np.abs(y)) == pytest.approx(0.85, abs=0.01)
    assert band_fraction(y, sr, 150, 4000) > 0.95  # chord energy lives in 150-4000 Hz
    assert abs(y[0]) < 1e-3 and abs(y[-1]) < 1e-3  # faded, click-free ends
