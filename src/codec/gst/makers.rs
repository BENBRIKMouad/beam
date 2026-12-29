//! What differs between the encoders of the three GPU makers.
use crate::care::Care;
use crate::codec::{Coding, Style};

type Options = &'static [(&'static str, &'static str)];

pub struct Make {
    /// The part of GStreamer with these encoders.
    pub plugin: &'static str,
    hevc: &'static str,
    av1: Option<&'static str>,
    /// Always used.
    options: Options,
    /// More options for when quality counts more than speed.
    fine: Options,
    /// And for when nothing else counts.
    sharp: Options,
    /// More options for when bits are scarce.
    frugal: Options,
    /// How many bits the encoder takes for a kilobit.
    pub kilobit: u64,
    /// It can be told how many bits one picture may take.
    pub has_room: bool,
    /// It takes limits for how fine and how coarse a picture may be.
    pub has_limits: bool,
}

impl Make {
    pub fn of(maker: u32) -> Option<&'static Self> {
        match maker {
            0x10de => Some(&NVIDIA),
            0x1002 => Some(&AMD),
            0x8086 => Some(&INTEL),
            _ => None,
        }
    }

    /// How the name of the encoder begins, if there is one.
    pub fn encoder(&self, coding: Coding) -> Option<&'static str> {
        if coding == Coding::Hevc { Some(self.hevc) } else { self.av1 }
    }

    /// Later ones win.
    pub fn options_for(&self, style: Style) -> Vec<(&'static str, &'static str)> {
        let mut options = self.options.to_vec();
        if style.frugal {
            options.extend(self.frugal);
        }
        if style.care != Care::Motion {
            options.extend(self.fine);
        }
        if style.care == Care::Sharp {
            options.extend(self.sharp);
        }
        options
    }
}

/// Our own build, because GStreamer's cannot use two encoders for one picture. See vendor/gstreamer.md.
const NVIDIA: Make = Make {
    plugin: "beamnvidia",
    hevc: "nvd3d11h265",
    av1: Some("nvd3d11av1"),
    // P1 is the fastest preset. Two encoder engines, where present, halve the time per frame.
    options: &[
        ("preset", "p1"),
        ("tune", "ultra-low-latency"),
        ("rc-mode", "cbr"),
        ("zerolatency", "true"),
        ("bframes", "0"),
        ("gop-size", "-1"),
        ("split-encode-mode", "2"),
        ("emit-frame-stats", "true"),
    ],
    // With up to 120 pictures a second, slower presets made nothing better that could be measured.
    fine: &[],
    // For text they do, up to P4. P6 is too slow for full colours. With `cbr` it would take no notice of `finest`.
    sharp: &[("preset", "p4"), ("tune", "high-quality"), ("rc-mode", "vbr"), ("multi-pass", "two-pass")],
    // Otherwise a keyframe takes several times the room that it should, and everything after it is late.
    // With a large picture this takes too long, and its bitrate has room for that keyframe.
    frugal: &[("multi-pass", "two-pass")],
    kilobit: 1024,
    has_room: true,
    has_limits: true,
};

/// Our own build, because GStreamer's knows less, and keeps each picture until the next one comes. See
/// vendor/gstreamer.md. Measured on one laptop only, with graphics built into the processor. See BENCHMARKS.md.
const AMD: Make = Make {
    plugin: "beamamd",
    hevc: "amfh265",
    // Nobody could try it yet, and AMD's first AV1 encoders only do sizes that are multiples of 64x16.
    av1: None,
    options: &[
        ("usage", "ultra-low-latency"),
        ("preset", "speed"),
        ("rate-control", "cbr"),
        ("gop-size", "0"), // none by itself
        ("aud", "false"),
    ],
    // The better preset takes half a millisecond more. Without `vbaq`, text and faces come out clearer. The last one makes
    // it say how coarse each picture came out.
    fine: &[("preset", "quality"), ("vbaq", "0"), ("enforce-hrd", "1"), ("statistics", "true")],
    sharp: &[],
    frugal: &[],
    kilobit: 1000,
    has_room: true,
    has_limits: false,
};

/// Never run yet, for want of an Intel GPU.
const INTEL: Make = Make {
    plugin: "gstqsv",
    hevc: "qsvh265",
    av1: Some("qsvav1"),
    options: &[("target-usage", "7"), ("low-latency", "true"), ("rate-control", "cbr"), ("gop-size", "65535")],
    fine: &[],
    sharp: &[],
    frugal: &[],
    kilobit: 1000,
    has_room: false,
    has_limits: false,
};
