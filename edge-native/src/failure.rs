// Why something did not work, in words for stderr. Shared by the bridges.

use windows::core::HRESULT;
use windows::Win32::Media::Audio::{
    AUDCLNT_E_ALREADY_INITIALIZED, AUDCLNT_E_BUFDURATION_PERIOD_NOT_EQUAL, AUDCLNT_E_BUFFER_ERROR,
    AUDCLNT_E_BUFFER_OPERATION_PENDING, AUDCLNT_E_BUFFER_SIZE_ERROR,
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_E_BUFFER_TOO_LARGE, AUDCLNT_E_CPUUSAGE_EXCEEDED,
    AUDCLNT_E_DEVICE_INVALIDATED, AUDCLNT_E_DEVICE_IN_USE, AUDCLNT_E_ENDPOINT_CREATE_FAILED,
    AUDCLNT_E_EVENTHANDLE_NOT_SET, AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
    AUDCLNT_E_INVALID_DEVICE_PERIOD, AUDCLNT_E_INVALID_SIZE, AUDCLNT_E_INVALID_STREAM_FLAG,
    AUDCLNT_E_NOT_INITIALIZED, AUDCLNT_E_NOT_STOPPED, AUDCLNT_E_OUT_OF_ORDER,
    AUDCLNT_E_RESOURCES_INVALIDATED, AUDCLNT_E_SERVICE_NOT_RUNNING, AUDCLNT_E_UNSUPPORTED_FORMAT,
    AUDCLNT_E_WRONG_ENDPOINT_TYPE,
};

#[derive(Debug, PartialEq)]
pub struct Failure(pub String);

impl From<windows::core::Error> for Failure {
    fn from(error: windows::core::Error) -> Self {
        // A call that hands back nothing comes through as an error without a code.
        if error.code().is_ok() {
            return Self("Windows returned nothing".into());
        }
        Self(describe(error.code(), &error.message()))
    }
}

impl From<String> for Failure {
    fn from(why: String) -> Self {
        Self(why)
    }
}

/// Windows' sound errors (WASAPI) that the audio bridge's calls can come back with. Windows has no text for any of
/// them, so they go by the names they have in its headers. The codes are the `windows` crate's own.
const WASAPI_NAMES: &[(HRESULT, &str)] = {
    macro_rules! named {
        ($($code:ident),* $(,)?) => { &[$(($code, stringify!($code))),*] };
    }
    named![
        AUDCLNT_E_NOT_INITIALIZED,
        AUDCLNT_E_ALREADY_INITIALIZED,
        AUDCLNT_E_WRONG_ENDPOINT_TYPE,
        AUDCLNT_E_DEVICE_INVALIDATED,
        AUDCLNT_E_NOT_STOPPED,
        AUDCLNT_E_BUFFER_TOO_LARGE,
        AUDCLNT_E_OUT_OF_ORDER,
        AUDCLNT_E_UNSUPPORTED_FORMAT,
        AUDCLNT_E_INVALID_SIZE,
        AUDCLNT_E_DEVICE_IN_USE,
        AUDCLNT_E_BUFFER_OPERATION_PENDING,
        AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED,
        AUDCLNT_E_ENDPOINT_CREATE_FAILED,
        AUDCLNT_E_SERVICE_NOT_RUNNING,
        AUDCLNT_E_BUFDURATION_PERIOD_NOT_EQUAL,
        AUDCLNT_E_EVENTHANDLE_NOT_SET,
        AUDCLNT_E_BUFFER_SIZE_ERROR,
        AUDCLNT_E_CPUUSAGE_EXCEEDED,
        AUDCLNT_E_BUFFER_ERROR,
        AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED,
        AUDCLNT_E_INVALID_DEVICE_PERIOD,
        AUDCLNT_E_INVALID_STREAM_FLAG,
        AUDCLNT_E_RESOURCES_INVALIDATED,
    ]
};

/// What stands in for the text when Windows has none and the code has no name here.
const NO_TEXT: &str = "Unknown error";

/// A failed call in words: what Windows says about its code, and the code. `text` is Windows' text for it, which
/// may be empty: then the code's name stands in, so that there are always words before the code.
fn describe(code: HRESULT, text: &str) -> String {
    let text = text.replace(['\r', '\n'], " ");
    let text = match text.trim() {
        "" => WASAPI_NAMES
            .iter()
            .find(|(named, _)| *named == code)
            .map_or(NO_TEXT, |(_, name)| name),
        text => text,
    };
    format!("{text} (0x{:08X})", code.0)
}

// These make no call to a sound device: they only ask Windows for the text of a code.
#[cfg(test)]
mod tests {
    use super::*;

    fn hresult(code: u32) -> HRESULT {
        HRESULT(code as i32)
    }

    #[test]
    fn an_error_windows_describes_reads_as_before() {
        assert_eq!(
            describe(hresult(0x80070490), "Element not found."),
            "Element not found. (0x80070490)"
        );
        assert_eq!(
            describe(hresult(0x80070005), "Access is denied.\r\n"),
            "Access is denied. (0x80070005)"
        );
        // Text that Windows does have for a sound error is not replaced by the name.
        assert_eq!(
            describe(AUDCLNT_E_DEVICE_IN_USE, "The device is in use."),
            "The device is in use. (0x8889000A)"
        );
    }

    #[test]
    fn a_sound_error_without_text_goes_by_its_name() {
        // A device that is unplugged while it is read, one that another program holds, and so on.
        for (code, line) in [
            (0x88890004, "AUDCLNT_E_DEVICE_INVALIDATED (0x88890004)"),
            (0x8889000A, "AUDCLNT_E_DEVICE_IN_USE (0x8889000A)"),
            (0x88890008, "AUDCLNT_E_UNSUPPORTED_FORMAT (0x88890008)"),
            (0x88890010, "AUDCLNT_E_SERVICE_NOT_RUNNING (0x88890010)"),
            (0x8889000F, "AUDCLNT_E_ENDPOINT_CREATE_FAILED (0x8889000F)"),
            (
                0x8889000B,
                "AUDCLNT_E_BUFFER_OPERATION_PENDING (0x8889000B)",
            ),
            (0x88890007, "AUDCLNT_E_OUT_OF_ORDER (0x88890007)"),
            (0x88890001, "AUDCLNT_E_NOT_INITIALIZED (0x88890001)"),
            (
                0x8889000E,
                "AUDCLNT_E_EXCLUSIVE_MODE_NOT_ALLOWED (0x8889000E)",
            ),
            (0x88890026, "AUDCLNT_E_RESOURCES_INVALIDATED (0x88890026)"),
        ] {
            for no_text in ["", " ", "\r\n"] {
                assert_eq!(describe(hresult(code), no_text), line);
            }
        }
    }

    #[test]
    fn every_name_is_its_codes_own() {
        for (at, (code, name)) in WASAPI_NAMES.iter().enumerate() {
            // All of them are errors of Windows' sound service (facility 0x889).
            assert_eq!(code.0 as u32 & 0xFFFF_0000, 0x8889_0000, "{name}");
            assert!(name.starts_with("AUDCLNT_E_"), "{name}");
            for (other, other_name) in &WASAPI_NAMES[..at] {
                assert_ne!(code, other, "{name} and {other_name}");
                assert_ne!(name, other_name);
            }
        }
        assert!(WASAPI_NAMES.len() >= 10);
    }

    #[test]
    fn an_error_without_text_or_name_still_has_words_before_its_code() {
        assert_eq!(
            describe(hresult(0x8889FFFF), ""),
            "Unknown error (0x8889FFFF)"
        );
        assert_eq!(
            describe(hresult(0xA0000001), "\r\n"),
            "Unknown error (0xA0000001)"
        );
    }

    /// The words before the code: never none, and never with a space too many.
    fn words(why: &str, code: HRESULT) -> &str {
        let words = why
            .strip_suffix(&format!(" (0x{:08X})", code.0))
            .unwrap_or_else(|| panic!("{why:?} must end with the code"));
        assert!(!words.is_empty(), "{why:?}");
        assert_eq!(words, words.trim(), "{why:?}");
        assert!(!why.contains("  "), "{why:?}");
        assert!(!why.contains(['\r', '\n']), "{why:?}");
        words
    }

    #[test]
    fn a_failed_call_to_windows_always_has_words_before_its_code() {
        // Through the conversion every call to Windows uses. Windows has no text for any of the sound errors.
        for (code, name) in WASAPI_NAMES {
            let Failure(why) = windows::core::Error::from(*code).into();
            assert_eq!(words(&why, *code), *name);
        }
        // One that Windows describes, and one that nobody knows.
        for code in [
            hresult(0x80070490),
            hresult(0x80070005),
            hresult(0x8889FFFF),
        ] {
            let Failure(why) = windows::core::Error::from(code).into();
            let words = words(&why, code);
            let text = code.message();
            assert_eq!(
                words,
                if text.is_empty() {
                    NO_TEXT
                } else {
                    text.trim()
                }
            );
        }
    }

    #[test]
    fn a_call_that_hands_back_nothing_says_so() {
        let Failure(why) = windows::core::Error::empty().into();
        assert_eq!(why, "Windows returned nothing");
    }
}
