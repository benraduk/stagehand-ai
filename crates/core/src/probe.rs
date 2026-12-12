//! Minimal, portable probe of MP4 / MOV camera files: duration, picture size, frame rate and
//! whether there is sound. Walks the ISO-BMFF / QuickTime box tree (`moov/trak/...`) without
//! decoding anything, so the CLI can load a project on any OS. The Mac app uses AVFoundation.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VideoInfo {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub has_audio: bool,
}

struct Boxes<'a> {
    f: &'a mut File,
    end: u64,
}

impl<'a> Boxes<'a> {
    /// Next (type, payload start, payload end) inside the current range.
    fn next(&mut self) -> Option<([u8; 4], u64, u64)> {
        let pos = self.f.stream_position().ok()?;
        if pos + 8 > self.end {
            return None;
        }
        let mut h = [0u8; 8];
        self.f.read_exact(&mut h).ok()?;
        let mut size = u32::from_be_bytes([h[0], h[1], h[2], h[3]]) as u64;
        let kind = [h[4], h[5], h[6], h[7]];
        let mut header = 8u64;
        if size == 1 {
            let mut l = [0u8; 8];
            self.f.read_exact(&mut l).ok()?;
            size = u64::from_be_bytes(l);
            header = 16;
        } else if size == 0 {
            size = self.end - pos;
        }
        if size < header || pos + size > self.end {
            return None;
        }
        Some((kind, pos + header, pos + size))
    }
}

fn read_at(f: &mut File, at: u64, n: usize) -> Option<Vec<u8>> {
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = vec![0u8; n];
    f.read_exact(&mut b).ok()?;
    Some(b)
}

fn be32(b: &[u8], i: usize) -> u64 {
    u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as u64
}

fn be64(b: &[u8], i: usize) -> u64 {
    u64::from_be_bytes(b[i..i + 8].try_into().unwrap())
}

/// Visit every child box of `[start, end)`, calling `f` with (type, payload start, payload end).
fn children(file: &mut File, start: u64, end: u64, mut visit: impl FnMut(&mut File, [u8; 4], u64, u64)) {
    let mut pos = start;
    loop {
        if file.seek(SeekFrom::Start(pos)).is_err() {
            return;
        }
        let Some((kind, a, b)) = (Boxes { f: file, end }).next() else { return };
        visit(file, kind, a, b);
        pos = b;
    }
}

#[derive(Default)]
struct Track {
    handler: [u8; 4],
    width: u32,
    height: u32,
    timescale: u64,
    duration: u64,
    samples: u64,
    sample_time: u64,
}

fn read_track(file: &mut File, a: u64, b: u64) -> Track {
    let mut t = Track::default();
    children(file, a, b, |file, kind, a, b| match &kind {
        b"tkhd" => {
            if let Some(h) = read_at(file, a, (b - a).min(96) as usize) {
                // width/height are the last two 16.16 fixed-point fields
                let n = h.len();
                if n >= 84 {
                    t.width = (be32(&h, n - 8) >> 16) as u32;
                    t.height = (be32(&h, n - 4) >> 16) as u32;
                }
            }
        }
        b"mdia" => children(file, a, b, |file, kind, a, b| match &kind {
            b"mdhd" => {
                if let Some(h) = read_at(file, a, 32.min((b - a) as usize)) {
                    if h[0] == 1 && h.len() >= 32 {
                        t.timescale = be32(&h, 20);
                        t.duration = be64(&h, 24);
                    } else if h.len() >= 20 {
                        t.timescale = be32(&h, 12);
                        t.duration = be32(&h, 16);
                    }
                }
            }
            b"hdlr" => {
                if let Some(h) = read_at(file, a, 12) {
                    t.handler = [h[8], h[9], h[10], h[11]];
                }
            }
            b"minf" => children(file, a, b, |file, kind, a, b| {
                if &kind == b"stbl" {
                    children(file, a, b, |file, kind, a, _| {
                        if &kind == b"stts" {
                            if let Some(h) = read_at(file, a, 8) {
                                let entries = be32(&h, 4).min(1_000_000) as usize;
                                if let Some(e) = read_at(file, a + 8, entries * 8) {
                                    for i in 0..entries {
                                        let (count, delta) = (be32(&e, i * 8), be32(&e, i * 8 + 4));
                                        t.samples += count;
                                        t.sample_time += count * delta;
                                    }
                                }
                            }
                        }
                    })
                }
            }),
            _ => {}
        }),
        _ => {}
    });
    t
}

/// Probe a camera file. Errors if it has no video track.
pub fn probe_video(path: &Path) -> Result<VideoInfo, String> {
    let name = path.display().to_string();
    let mut file = File::open(path).map_err(|e| format!("{name}: {e}"))?;
    let len = file.metadata().map_err(|e| format!("{name}: {e}"))?.len();
    let mut tracks = Vec::new();
    let mut movie = (0u64, 0u64);
    children(&mut file, 0, len, |file, kind, a, b| {
        if &kind == b"moov" {
            children(file, a, b, |file, kind, a, b| match &kind {
                b"trak" => tracks.push(read_track(file, a, b)),
                b"mvhd" => {
                    if let Some(h) = read_at(file, a, 32.min((b - a) as usize)) {
                        movie = if h[0] == 1 && h.len() >= 32 { (be32(&h, 20), be64(&h, 24)) } else if h.len() >= 20 { (be32(&h, 12), be32(&h, 16)) } else { (0, 0) };
                    }
                }
                _ => {}
            });
        }
    });
    let video = tracks.iter().find(|t| &t.handler == b"vide").ok_or_else(|| format!("{name}: no video track in this file"))?;
    let has_audio = tracks.iter().any(|t| &t.handler == b"soun");
    let ms = |ts: u64, d: u64| if ts == 0 { 0 } else { (d as u128 * 1000 / ts as u128) as u64 };
    let duration_ms = if video.timescale > 0 && video.duration > 0 { ms(video.timescale, video.duration) } else { ms(movie.0, movie.1) };
    let fps = if video.sample_time > 0 { (video.samples as f64 * video.timescale as f64 / video.sample_time as f64) as f32 } else { 0.0 };
    Ok(VideoInfo { duration_ms, width: video.width, height: video.height, fps, has_audio })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_the_fixture_mov() {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/take-aac.mov");
        let v = probe_video(&p).unwrap();
        assert_eq!((v.width, v.height), (64, 36));
        assert!((v.fps - 24.0).abs() < 0.01, "{v:?}");
        assert!((v.duration_ms as i64 - 2_000).abs() <= 50, "{v:?}");
        assert!(v.has_audio);
    }

    #[test]
    fn a_wav_is_not_a_camera_file() {
        let dir = std::env::temp_dir().join(format!("sh-probe-{}", crate::project::new_id("")));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("x.wav");
        std::fs::write(&p, b"RIFF\x24\x00\x00\x00WAVEfmt ").unwrap();
        assert!(probe_video(&p).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
