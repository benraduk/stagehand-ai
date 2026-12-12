//! Portable audio decoding for the master track and the takes' sound.
//!
//! Uses [symphonia](https://github.com/pdeljanov/Symphonia) (pure Rust), so loading and syncing run
//! and are tested on any OS. WAV, AIFF, FLAC, MP3, AAC, ALAC and the audio of MP4/MOV files are
//! supported. The Mac app may still decode through AVFoundation; both produce the same
//! [`SYNC_RATE`] mono signal that [`crate::sync`] works on.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Sample rate of the mono signal handed to sync (the same 16 kHz the native layer produces).
pub const SYNC_RATE: u32 = 16_000;

/// What a decoded file contained.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u16,
    /// Exact length from the decoded sample count.
    pub duration_ms: u64,
}

/// Decoded mono audio.
pub struct Decoded {
    pub info: AudioInfo,
    /// Mono samples at [`SYNC_RATE`].
    pub pcm: Vec<f32>,
}

/// Decode the first audio track of `path` to mono [`SYNC_RATE`] samples.
pub fn decode_mono_16k(path: &Path) -> Result<Decoded, String> {
    let name = path.display().to_string();
    let file = File::open(path).map_err(|e| format!("{name}: {e}"))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let mut format = symphonia::default::get_probe()
        .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|e| format!("{name}: not a supported audio or video file ({e})"))?;
    let track = format.default_track(TrackType::Audio).ok_or_else(|| format!("{name}: no audio track"))?;
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| format!("{name}: unknown audio format"))?;
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|e| format!("{name}: unsupported audio codec ({e})"))?;
    let track_id = track.id;

    let mut mono: Vec<f32> = Vec::new();
    let mut rate = 0u32;
    let mut channels = 0usize;
    let mut scratch: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(p)) => p,
            Ok(None) => break,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(format!("{name}: {e}")),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            // a damaged packet: skip it rather than give up on the file
            Err(Error::DecodeError(_)) => continue,
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let spec = buf.spec();
        rate = spec.rate();
        channels = spec.channels().count().max(1);
        scratch.resize(buf.samples_interleaved(), f32::MID);
        buf.copy_to_slice_interleaved(&mut scratch);
        mono.extend(scratch.chunks_exact(channels).map(|f| f.iter().sum::<f32>() / channels as f32));
    }
    if rate == 0 || mono.is_empty() {
        return Err(format!("{name}: the audio track is empty"));
    }
    // MP4/MOV: put the sound where the movie's edit list says (symphonia ignores edit lists)
    if let Some(e) = crate::probe::audio_edit(path) {
        let skip = ((e.skip_secs * rate as f64).round() as usize).min(mono.len());
        let lead = (e.lead_secs * rate as f64).round() as usize;
        mono.drain(..skip);
        mono.splice(0..0, std::iter::repeat(0.0).take(lead));
    }
    let duration_ms = (mono.len() as u64 * 1000 + rate as u64 / 2) / rate as u64;
    Ok(Decoded { info: AudioInfo { sample_rate: rate, channels: channels as u16, duration_ms }, pcm: resample(&mono, rate, SYNC_RATE) })
}

/// Resample mono audio. Downsampling first averages over the ratio (a box low-pass, enough for
/// sync, which only looks below 2 kHz), then interpolates linearly.
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let w = ratio.floor().max(1.0) as usize;
    let smooth: Vec<f32> = if w > 1 {
        let mut acc = 0.0f64;
        let mut out = Vec::with_capacity(x.len());
        for i in 0..x.len() {
            acc += x[i] as f64;
            if i >= w {
                acc -= x[i - w] as f64;
            }
            out.push((acc / w.min(i + 1) as f64) as f32);
        }
        out
    } else {
        x.to_vec()
    };
    // the box filter delays by (w - 1) / 2 samples; read that much later to stay aligned
    let delay = (w as f64 - 1.0) / 2.0;
    let n = ((x.len() as f64) / ratio).floor() as usize;
    (0..n)
        .map(|i| {
            let p = i as f64 * ratio + delay;
            let j = p.floor() as usize;
            let f = (p - j as f64) as f32;
            match (smooth.get(j), smooth.get(j + 1)) {
                (Some(a), Some(b)) => a * (1.0 - f) + b * f,
                (Some(a), None) => *a,
                _ => 0.0,
            }
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal 16-bit PCM WAV writer for tests.
    pub(crate) fn write_wav(path: &Path, rate: u32, channels: u16, frames: &[Vec<f32>]) {
        let n = frames.len() as u32;
        let block = 2 * channels as u32;
        let mut b: Vec<u8> = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + n * block).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(channels.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * block).to_le_bytes());
        b.extend((block as u16).to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((n * block).to_le_bytes());
        for f in frames {
            for &s in f {
                b.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
            }
        }
        std::fs::write(path, b).unwrap();
    }

    #[test]
    fn decodes_a_stereo_48k_wav_to_mono_16k() {
        let dir = std::env::temp_dir().join(format!("sh-audio-{}", crate::project::new_id("")));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("song.wav");
        // 2.5 s: left a 440 Hz tone, right silent, with a click at exactly 1.0 s on both
        let frames: Vec<Vec<f32>> = (0..120_000)
            .map(|i| {
                let t = i as f32 / 48_000.0;
                let click = if (48_000..48_048).contains(&i) { 0.9 } else { 0.0 };
                vec![0.3 * (t * 440.0 * std::f32::consts::TAU).sin() + click, click]
            })
            .collect();
        write_wav(&p, 48_000, 2, &frames);
        let d = decode_mono_16k(&p).unwrap();
        assert_eq!(d.info, AudioInfo { sample_rate: 48_000, channels: 2, duration_ms: 2_500 });
        assert_eq!(d.pcm.len(), 40_000);
        // the click starts at 1.0 s in the 16 kHz signal (within a sample or two)
        let onset = d.pcm.iter().position(|v| *v > 0.5).unwrap();
        assert!((onset as i64 - 16_000).abs() <= 2, "click starts at sample {onset}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decodes_the_sound_of_a_camera_file() {
        // 2 s MOV (H.264 + stereo AAC 48 kHz, 440 Hz tone) made with ffmpeg; see fixtures/README.md
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/take-aac.mov");
        let d = decode_mono_16k(&p).unwrap();
        assert_eq!((d.info.sample_rate, d.info.channels), (48_000, 2));
        assert!((d.info.duration_ms as i64 - 2_000).abs() <= 50, "{:?}", d.info);
        let rms = (d.pcm.iter().map(|v| v * v).sum::<f32>() / d.pcm.len() as f32).sqrt();
        assert!(rms > 0.05, "the tone is there (rms {rms})");
    }

    #[test]
    fn rejects_files_that_are_not_audio() {
        let dir = std::env::temp_dir().join(format!("sh-audio-{}", crate::project::new_id("")));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("notes.wav");
        std::fs::write(&p, b"not really a wav").unwrap();
        assert!(decode_mono_16k(&p).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resample_keeps_timing() {
        // an impulse at 0.5 s stays at 0.5 s for 44.1k -> 16k
        let mut x = vec![0.0f32; 44_100];
        x[22_050] = 1.0;
        let y = resample(&x, 44_100, 16_000);
        let peak = y.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap().0;
        assert!((peak as i64 - 8_000).abs() <= 1, "peak at {peak}");
    }
}
