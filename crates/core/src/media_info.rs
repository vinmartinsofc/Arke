//! What the system knows about a video or audio file (#574): its picture size, length and
//! bitrate, plus audio tags. Read by the platform (Windows: the property system, in the thumbnail
//! host process) and shown in the preview's details.

use serde::{Deserialize, Serialize};

/// The music tags the system knows about for an audio file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MusicMetadata {
    /// Track title.
    pub title: Option<String>,
    /// Performing artist.
    pub artist: Option<String>,
    /// Album title.
    pub album: Option<String>,
    /// Music genre.
    pub genre: Option<String>,
    /// Release year.
    pub year: Option<String>,
}

impl MusicMetadata {
    /// Whether the system found none of the supported music tags.
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.artist.is_none()
            && self.album.is_none()
            && self.genre.is_none()
            && self.year.is_none()
    }
}

/// A video's or audio file's details; each one `None` when the system doesn't know it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MediaDetails {
    /// Picture width in pixels (videos).
    pub width: Option<u32>,
    /// Picture height in pixels (videos).
    pub height: Option<u32>,
    /// Length in milliseconds.
    pub duration_ms: Option<u64>,
    /// Bits per second: a video's total bitrate, an audio file's encoding bitrate.
    pub bitrate: Option<u32>,
    /// Track number in an audio file's metadata.
    #[serde(default)]
    pub track_number: Option<u32>,
    /// Music tags in an audio file.
    #[serde(default)]
    pub music: MusicMetadata,
}

impl MediaDetails {
    /// Details from the raw values the system gives: sizes and rates of 0 mean "unknown", and a
    /// length comes in 100-nanosecond units (Windows' `System.Media.Duration`).
    pub fn from_raw(width: u32, height: u32, duration_100ns: u64, bitrate: u32) -> Self {
        let known = |v: u32| (v > 0).then_some(v);
        Self {
            width: known(width).filter(|_| height > 0),
            height: known(height).filter(|_| width > 0),
            duration_ms: (duration_100ns > 0).then_some(duration_100ns / 10_000),
            bitrate: known(bitrate),
            track_number: None,
            music: MusicMetadata::default(),
        }
    }

    /// Adds the media track number, treating zero as unknown.
    #[must_use]
    pub const fn with_track_number(mut self, track_number: u32) -> Self {
        self.track_number = if track_number > 0 {
            Some(track_number)
        } else {
            None
        };
        self
    }

    /// Adds the music tags read from an audio file.
    #[must_use]
    pub fn with_music_metadata(mut self, music: MusicMetadata) -> Self {
        self.music = music;
        self
    }

    /// Nothing is known.
    pub fn is_empty(&self) -> bool {
        self.width.is_none()
            && self.height.is_none()
            && self.duration_ms.is_none()
            && self.bitrate.is_none()
            && self.track_number.is_none()
            && self.music.is_empty()
    }

    /// Width and height, when both are known.
    pub const fn resolution(&self) -> Option<(u32, u32)> {
        match (self.width, self.height) {
            (Some(w), Some(h)) => Some((w, h)),
            _ => None,
        }
    }
}

/// A length as a media player shows it: `0:05`, `3:07`, `1:02:03` (seconds rounded down, so a
/// 59.9 s clip doesn't read as a minute).
pub fn format_duration(ms: u64) -> String {
    let seconds = ms / 1000;
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// A bitrate in kilobits per second, as File Explorer shows it (`128 kbps`, `4,500 kbps`).
pub fn format_bitrate(bits_per_second: u32) -> String {
    let kbps = (u64::from(bits_per_second) + 500) / 1000;
    format!("{} kbps", crate::format::format_count(kbps as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values_of_zero_are_unknown() {
        let video = MediaDetails::from_raw(1920, 1080, 1_234_567_890, 4_500_000);
        assert_eq!(video.resolution(), Some((1920, 1080)));
        assert_eq!(video.duration_ms, Some(123_456));
        assert_eq!(video.bitrate, Some(4_500_000));
        let song = MediaDetails::from_raw(0, 0, 1_870_000_000, 320_000);
        assert_eq!(song.resolution(), None);
        assert_eq!(song.duration_ms, Some(187_000));
        assert!(MediaDetails::from_raw(0, 0, 0, 0).is_empty());
        // Half a size isn't a size.
        assert_eq!(MediaDetails::from_raw(1920, 0, 0, 0).width, None);
    }

    #[test]
    fn durations_read_like_a_player() {
        assert_eq!(format_duration(0), "0:00");
        assert_eq!(format_duration(5_400), "0:05");
        assert_eq!(format_duration(59_999), "0:59");
        assert_eq!(format_duration(187_000), "3:07");
        assert_eq!(format_duration(3_723_000), "1:02:03");
        assert_eq!(format_duration(36_000_000), "10:00:00");
    }

    #[test]
    fn bitrates_are_whole_kilobits() {
        assert_eq!(format_bitrate(128_000), "128 kbps");
        assert_eq!(format_bitrate(320_499), "320 kbps");
        assert_eq!(format_bitrate(4_500_000), "4,500 kbps");
        assert_eq!(format_bitrate(1_411_200), "1,411 kbps");
    }

    #[test]
    fn zero_track_numbers_are_unknown() {
        assert_eq!(
            MediaDetails::default().with_track_number(0).track_number,
            None
        );
        assert_eq!(
            MediaDetails::default().with_track_number(7).track_number,
            Some(7)
        );
    }

    #[test]
    fn music_tags_count_as_known_details() {
        let details = MediaDetails::default().with_music_metadata(MusicMetadata {
            title: Some("Test song".into()),
            ..MusicMetadata::default()
        });
        assert!(!details.is_empty());
    }
}
