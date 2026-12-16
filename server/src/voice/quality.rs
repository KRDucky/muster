//! Voice quality presets and the limits owners set with them: a community
//! setting, an optional override per voice or stream channel, and the
//! operator's ceiling (`MUSTER_MAX_AUDIO_KBPS`). The same presets are
//! `VOICE_PROFILES` in `app/src/services/media.ts`.

/// The preset ids, lowest first.
pub(crate) const PRESET_IDS: [&str; 5] = ["low", "standard", "high", "broadcast", "studio"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Preset {
    Low,
    Standard,
    High,
    Broadcast,
    Studio,
}

impl Preset {
    pub(crate) fn parse(id: &str) -> Option<Self> {
        Some(match id {
            "low" => Self::Low,
            "standard" => Self::Standard,
            "high" => Self::High,
            "broadcast" => Self::Broadcast,
            "studio" => Self::Studio,
            _ => return None,
        })
    }

    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Standard => "standard",
            Self::High => "high",
            Self::Broadcast => "broadcast",
            Self::Studio => "studio",
        }
    }

    pub(crate) fn kbps(self) -> u32 {
        match self {
            Self::Low => 24,
            Self::Standard => 64,
            Self::High => 96,
            Self::Broadcast => 128,
            Self::Studio => 256,
        }
    }

    pub(crate) fn stereo(self) -> bool {
        self == Self::Studio
    }
}

/// Why a `voiceQuality` is refused.
pub(crate) const PRESET_PROBLEM: &str = "Must be low, standard, high, broadcast or studio";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_match_the_app() {
        let studio = Preset::parse("studio").unwrap();
        assert_eq!(studio.kbps(), 256);
        assert!(studio.stereo());
        assert_eq!(Preset::parse("low").unwrap().kbps(), 24);
        assert!(!Preset::parse("broadcast").unwrap().stereo());
        assert!(Preset::parse("x").is_none());
        assert_eq!(
            PRESET_IDS,
            ["low", "standard", "high", "broadcast", "studio"]
        );
    }
}
