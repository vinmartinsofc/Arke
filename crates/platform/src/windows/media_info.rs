//! A video's or audio file's details (#574) from the Windows property system, as File Explorer's
//! Details pane shows them: frame size, length, bitrate and music tags.
//!
//! The property system loads the property handler registered for the file type, which may be a
//! third party's, and media parsers can hang or crash on a damaged file: Arke calls this only in
//! its thumbnail host process (`thumb_host.rs`), like video thumbnails.

use std::path::Path;

use arke_core::media_info::{MediaDetails, MusicMetadata};
use arke_core::wide;
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Storage::EnhancedStorage::{
    PKEY_Audio_EncodingBitrate, PKEY_Media_DateEncoded, PKEY_Media_Duration, PKEY_Music_AlbumTitle,
    PKEY_Music_Artist, PKEY_Music_Genre, PKEY_Music_TrackNumber, PKEY_Title,
    PKEY_Video_EncodingBitrate, PKEY_Video_FrameHeight, PKEY_Video_FrameWidth,
    PKEY_Video_TotalBitrate,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantToStringAlloc};
use windows::Win32::UI::Shell::PropertiesSystem::{
    GPS_DEFAULT, IPropertyStore, SHGetPropertyStoreFromParsingName,
};
use windows::core::PCWSTR;

use crate::windows::fileops::Com;

/// The details Windows has for the file at `path`; `None` when it has none (not a media file, no
/// property handler, or one that failed).
pub fn media_details(path: &Path) -> Option<MediaDetails> {
    let _com = Com::init().ok()?;
    let w = wide(path.as_os_str());
    // SAFETY: COM is initialized on this thread; w is NUL-terminated and outlives the call.
    let store: IPropertyStore =
        unsafe { SHGetPropertyStoreFromParsingName(PCWSTR(w.as_ptr()), None, GPS_DEFAULT) }.ok()?;
    let read = |key: PROPERTYKEY| -> Option<PROPVARIANT> {
        // SAFETY: a COM call on the store made above; key outlives it.
        unsafe { store.GetValue(&raw const key) }.ok()
    };
    let small = |key: PROPERTYKEY| {
        read(key)
            .and_then(|value| u32::try_from(&value).ok())
            .unwrap_or(0)
    };
    let text = |key| read(key).and_then(|value| property_text(&value));
    let duration = read(PKEY_Media_Duration)
        .and_then(|value| u64::try_from(&value).ok())
        .unwrap_or(0);
    // A video's total (picture and sound) first, else its picture's; an audio file's encoding.
    let bitrate = [
        PKEY_Video_TotalBitrate,
        PKEY_Video_EncodingBitrate,
        PKEY_Audio_EncodingBitrate,
    ]
    .into_iter()
    .map(&small)
    .find(|&rate| rate > 0)
    .unwrap_or(0);
    let details = MediaDetails::from_raw(
        small(PKEY_Video_FrameWidth),
        small(PKEY_Video_FrameHeight),
        duration,
        bitrate,
    )
    .with_track_number(small(PKEY_Music_TrackNumber))
    .with_music_metadata(MusicMetadata {
        title: text(PKEY_Title),
        artist: text(PKEY_Music_Artist),
        album: text(PKEY_Music_AlbumTitle),
        genre: text(PKEY_Music_Genre),
        year: year(text(PKEY_Media_DateEncoded)),
    });
    (!details.is_empty()).then_some(details)
}

fn property_text(value: &PROPVARIANT) -> Option<String> {
    // SAFETY: `value` is alive and was returned by the property store.
    let allocated = unsafe { PropVariantToStringAlloc(&raw const *value) }.ok()?;
    // SAFETY: the property system allocated a valid, NUL-terminated UTF-16 string.
    let text = unsafe { allocated.to_string() }.ok();
    // SAFETY: PropVariantToStringAlloc uses the COM task allocator.
    unsafe { CoTaskMemFree(Some(allocated.0.cast_const().cast())) };
    text.map(|text| text.trim().to_owned())
        .filter(|text| !text.is_empty())
}

fn year(date: Option<String>) -> Option<String> {
    let date = date?;
    let digits = date
        .split(|c: char| !c.is_ascii_digit())
        .find(|digits| digits.len() >= 4)?;
    let year = digits.get(..4)?.parse::<u32>().ok()?;
    (year > 0).then(|| year.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file that isn't media has nothing to say; one that doesn't exist neither.
    #[test]
    fn files_that_are_not_media_have_no_details() {
        let windir = std::env::var("windir").unwrap_or_else(|_| r"C:\Windows".into());
        assert_eq!(
            media_details(&Path::new(&windir).join(r"System32\notepad.exe")),
            None
        );
        assert_eq!(media_details(Path::new(r"C:\no\such\clip.mp4")), None);
    }

    /// A short WAV that Windows ships, when it is there: its length is known.
    #[test]
    fn a_system_sound_has_a_length() {
        let windir = std::env::var("windir").unwrap_or_else(|_| r"C:\Windows".into());
        let wav = Path::new(&windir).join(r"Media\Windows Ding.wav");
        if !wav.exists() {
            return;
        }
        let details = media_details(&wav).expect("details of a WAV");
        assert!(details.duration_ms.is_some_and(|ms| ms > 0), "{details:?}");
        assert_eq!(details.resolution(), None);
    }

    #[test]
    fn year_comes_from_media_date() {
        assert_eq!(year(Some("2024".into())).as_deref(), Some("2024"));
        assert_eq!(year(Some("2024-06-17".into())).as_deref(), Some("2024"));
        assert_eq!(year(Some("06/17/2024".into())).as_deref(), Some("2024"));
        assert_eq!(year(Some("not a date".into())), None);
    }
}
