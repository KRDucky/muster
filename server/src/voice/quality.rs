//! Voice quality presets and the limits owners set with them: a community
//! setting, an optional override per voice or stream channel, and the
//! operator's ceiling (`MUSTER_MAX_AUDIO_KBPS`). The same presets are
//! `VOICE_PROFILES` in `app/src/services/media.ts`.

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

/// The default operator ceiling, in kbps: every preset.
pub const DEFAULT_CEILING_KBPS: u32 = 256;
/// The range `MUSTER_MAX_AUDIO_KBPS` may take (Opus's own range).
pub const CEILING_RANGE: std::ops::RangeInclusive<u32> = 24..=510;

/// What a member in a channel may send.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Limit {
    #[serde(rename = "maxKbps")]
    pub(crate) kbps: u32,
    pub(crate) stereo: bool,
}

/// The channel's preset (or the community's, when the channel has none),
/// capped by the operator's ceiling. Stereo only at `studio`, and only when
/// the ceiling leaves it its full bitrate.
pub(crate) fn effective(community: Preset, channel: Option<Preset>, ceiling_kbps: u32) -> Limit {
    let preset = channel.unwrap_or(community);
    Limit {
        kbps: preset.kbps().min(ceiling_kbps),
        stereo: preset.stereo() && ceiling_kbps >= preset.kbps(),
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
        assert_eq!(Preset::Studio.id(), "studio");
    }

    #[test]
    fn effective_limit() {
        use Preset::*;
        let limit = |kbps, stereo| Limit { kbps, stereo };
        assert_eq!(effective(Broadcast, None, 256), limit(128, false));
        assert_eq!(effective(Studio, None, 256), limit(256, true));
        assert_eq!(effective(Studio, None, 160), limit(160, false));
        assert_eq!(effective(Standard, Some(Studio), 256), limit(256, true));
        assert_eq!(effective(Studio, Some(Low), 256), limit(24, false));
    }
}
