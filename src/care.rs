//! What counts when there is no room for everything: how smoothly the picture moves, or how sharp it is. All limits
//! for that are here.
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, clap::ValueEnum)]
pub enum Care {
    /// Many pictures with little delay, for games. The picture may get coarse.
    Motion,
    /// A clear picture of full size. First there are fewer pictures, then they come later, and only at the very end they
    /// get smaller.
    #[default]
    #[value(name = "auto")]
    Quality,
    /// Sharp text and true colours, whatever that costs in pictures per second and delay.
    #[value(name = "text")]
    Sharp,
}

impl std::fmt::Display for Care {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            Self::Motion => "motion first",
            Self::Quality => "quality first",
            Self::Sharp => "text first",
        })
    }
}

/// What somebody cares about, and how strictly.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Aim {
    pub care: Care,
    /// How coarse a picture may get before there are fewer of them, in place of the first `ugly` of the policy. All
    /// others move with it.
    pub coarse: Option<u8>,
}

impl From<Care> for Aim {
    fn from(care: Care) -> Self {
        Self { care, coarse: None }
    }
}

/// One way to need fewer bits than the way before.
pub struct Step {
    /// As a share of the full width and height.
    pub size: f64,
    /// The most pictures per second, or see `Policy::floats`.
    pub fps: u32,
    /// How coarse a picture may get before the next step is better, by HEVC's scale of 0 to 51. Halving the bits adds
    /// about 6. Around 20, nobody sees a difference, and from 35 on, small text suffers.
    pub ugly: f64,
}

pub struct Policy {
    pub steps: &'static [Step],
    /// How much finer than `ugly` a picture has to come out after a step down, and before one up.
    pub fall: f64,
    pub rise: f64,
    /// With enough bits for most pictures, go on however coarse this one is.
    pub rushes: bool,
    /// How long a better picture has to look possible before trying it. Longer each time it was not.
    pub patience: Duration,
    /// How long it has to stay ugly before there are fewer pictures, and before they get smaller.
    pub fewer: Duration,
    pub smaller: Duration,
    /// How many seconds of the bitrate one picture may take, if the bits are scarce, and in any case.
    pub scarce: f64,
    pub always: f64,
    /// The bits are shared out for as many pictures as the step says, but up to so many come if they need less.
    pub floats: Option<u32>,
    /// Nobody sees a difference if a picture gets finer than this, so what is left goes to the next one.
    pub finest: Option<u32>,
    /// How much longer than usual pictures may wait on their way before it counts as trouble.
    pub wait: Duration,
}

const fn step(size: f64, fps: u32, ugly: f64) -> Step {
    Step { size, fps, ugly }
}

/// 30 pictures that are sharp are better than 60 that are not.
const MOTION: Policy = Policy {
    steps: &[
        step(1.0, u32::MAX, 42.0),
        step(1.0, 60, 42.0),
        step(1.0, 30, 42.0),
        step(2.0 / 3.0, 30, 42.0),
        step(1.0 / 2.0, 30, 42.0),
        step(1.0 / 3.0, 30, 42.0),
    ],
    fall: 6.0,
    rise: 6.0,
    rushes: true,
    patience: Duration::from_secs(2),
    fewer: Duration::ZERO,
    smaller: Duration::ZERO,
    scarce: 1.0 / 6.0,
    always: 0.0,
    floats: None,
    finest: None,
    wait: Duration::ZERO,
};

/// Below 30 a second it takes more to go on, because each step hurts more. A smaller picture only looks better than a
/// coarse one of full size from about 46 on.
const QUALITY: Policy = Policy {
    steps: &[
        step(1.0, u32::MAX, 32.0),
        step(1.0, 60, 34.0),
        step(1.0, 30, 38.0),
        step(1.0, 20, 41.0),
        step(1.0, 15, 43.0),
        step(1.0, 10, 47.0),
        step(2.0 / 3.0, 10, 47.0),
        step(1.0 / 2.0, 10, 47.0),
        step(1.0 / 3.0, 10, 47.0),
    ],
    fall: 1.0,
    rise: 4.0,
    rushes: false,
    patience: Duration::from_secs(3),
    fewer: Duration::from_millis(700),
    smaller: Duration::from_secs(3),
    scarce: 1.0 / 3.0,
    always: 1.0 / 4.0,
    floats: None,
    finest: None,
    wait: Duration::from_millis(250),
};

/// Each picture gets the bits it needs, and the next one waits until they are through. So there are 60 a second while
/// somebody types, and few while a whole page moves, and the encoder does not have to start anew for that.
const SHARP: Policy = Policy {
    steps: &[
        step(1.0, 10, 45.0),
        step(1.0, 5, 48.0),
        step(2.0 / 3.0, 5, 48.0),
        step(1.0 / 2.0, 5, 48.0),
        step(1.0 / 3.0, 5, 48.0),
    ],
    fall: 1.0,
    rise: 4.0,
    rushes: false,
    patience: Duration::from_secs(3),
    fewer: Duration::from_secs(2),
    smaller: Duration::from_secs(4),
    scarce: 1.0,
    always: 1.0,
    floats: Some(60),
    finest: Some(5),
    wait: Duration::from_secs(1),
};

impl Care {
    /// As on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Self::Motion => "motion",
            Self::Quality => "auto",
            Self::Sharp => "text",
        }
    }

    pub fn policy(self) -> &'static Policy {
        match self {
            Self::Motion => &MOTION,
            Self::Quality => &QUALITY,
            Self::Sharp => &SHARP,
        }
    }

    /// The highest bitrate worth sending, if `usual` is what suits quick motion and `most` is the same for 120 fps.
    /// A calm picture takes far less, whatever is allowed.
    pub fn bitrate(self, usual: u64, most: u64) -> u64 {
        match self {
            Self::Motion => usual,
            Self::Quality => usual * 3 / 2,
            Self::Sharp => most * 2,
        }
    }
}

impl Aim {
    /// How coarse a picture may get at this step.
    pub fn ugly(&self, at: usize) -> f64 {
        let steps = self.care.policy().steps;
        let shift = self.coarse.map_or(0.0, |c| c as f64 - steps[0].ugly);
        // The encoder cannot say more than 51, so a higher limit would never be reached.
        (steps[at].ugly + shift).clamp(1.0, 50.0)
    }
}
