//! Output frame rates, including the NTSC rates cameras really record (23.976 = 24000/1001),
//! and snapping cut points to frames on the millisecond timeline.

use serde::{Deserialize, Serialize};

use crate::project::Project;

/// A frame rate as a fraction: `num / den` frames per second.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fps {
    pub num: u32,
    pub den: u32,
}

/// The rates Stagehand outputs, slowest first.
pub const STANDARD: [Fps; 8] = [
    Fps { num: 24000, den: 1001 },
    Fps { num: 24, den: 1 },
    Fps { num: 25, den: 1 },
    Fps { num: 30000, den: 1001 },
    Fps { num: 30, den: 1 },
    Fps { num: 50, den: 1 },
    Fps { num: 60000, den: 1001 },
    Fps { num: 60, den: 1 },
];

impl Default for Fps {
    fn default() -> Self {
        Fps { num: 30, den: 1 }
    }
}

/// `23.976`, `29.97`, `25`: how editors write frame rates.
impl std::fmt::Display for Fps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.den == 1 {
            return write!(f, "{}", self.num);
        }
        let s = format!("{:.3}", self.as_f64());
        write!(f, "{}", s.trim_end_matches('0').trim_end_matches('.'))
    }
}

impl Fps {
    pub fn as_f64(self) -> f64 {
        self.num as f64 / self.den as f64
    }

    /// The standard rate nearest a camera's reported rate (29.97 stays 29.97, not 30).
    pub fn nearest(fps: f32) -> Fps {
        let f = fps as f64;
        if !(f > 0.0) {
            return Fps::default();
        }
        *STANDARD.iter().min_by(|a, b| (a.as_f64() - f).abs().total_cmp(&(b.as_f64() - f).abs())).unwrap()
    }

    /// A rate light enough for live preview (50/59.94/60 play at half rate).
    pub fn preview(self) -> Fps {
        if self.as_f64() > 31.0 {
            Fps { num: self.num / 2, den: self.den }
        } else {
            self
        }
    }

    /// Exact start of frame `k`, in ms.
    pub fn frame_start_ms(self, k: u64) -> f64 {
        k as f64 * 1000.0 * self.den as f64 / self.num as f64
    }

    /// The frame whose start is nearest `t_ms`.
    pub fn nearest_frame(self, t_ms: u64) -> u64 {
        (t_ms as f64 * self.num as f64 / (1000.0 * self.den as f64)).round() as u64
    }

    /// Snap a cut to the nearest frame start. The result is rounded *down* to the millisecond so
    /// the frame at the cut already shows the new shot (a frame at 41.708 ms belongs to a cut
    /// at 41 ms, not 42).
    pub fn snap(self, t_ms: u64) -> u64 {
        self.frame_start_ms(self.nearest_frame(t_ms)).floor() as u64
    }
}

/// The output rate for a project: the fastest camera's rate, so no camera is slowed down.
pub fn project_fps(p: &Project) -> Fps {
    Fps::nearest(p.angles.iter().map(|a| a.fps).fold(0.0f32, f32::max))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cameras_keep_their_ntsc_rate() {
        assert_eq!(Fps::nearest(23.976), Fps { num: 24000, den: 1001 });
        assert_eq!(Fps::nearest(29.97), Fps { num: 30000, den: 1001 });
        assert_eq!(Fps::nearest(30.0), Fps { num: 30, den: 1 });
        assert_eq!(Fps::nearest(59.94).preview(), Fps { num: 30000, den: 1001 });
        assert_eq!(Fps::nearest(0.0), Fps::default());
        let shown: Vec<String> = STANDARD.iter().map(|f| f.to_string()).collect();
        assert_eq!(shown, ["23.976", "24", "25", "29.97", "30", "50", "59.94", "60"]);
    }

    #[test]
    fn cuts_land_on_the_frame_they_start() {
        let f = Fps::nearest(23.976);
        // frame 1 starts at 41.708 ms: a cut there sits at 41 so that frame shows the new shot
        assert_eq!(f.snap(40), 41);
        assert_eq!(f.snap(41), 41);
        assert_eq!(f.snap(60), 41);
        assert_eq!(f.snap(63), 83);
        // one minute in: frame 1438 starts at 59976.583 ms
        assert_eq!(f.snap(59_980), 59_976);
        let f = Fps::nearest(25.0);
        assert_eq!(f.snap(1_019), 1_000);
        assert_eq!(f.snap(1_021), 1_040);
        // snapping is stable
        for t in (0..100_000).step_by(997) {
            assert_eq!(f.snap(f.snap(t)), f.snap(t));
            let n = Fps::nearest(23.976);
            assert_eq!(n.snap(n.snap(t)), n.snap(t));
        }
    }
}
