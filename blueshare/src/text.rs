use std::{fmt, time::Duration};

use keycode::{KeyMap, KeyMappingCode};

use crate::bluetooth::{Target, keyboard::{Keyboard, KeyboardDeliveryError}};

/// Maximum delay accepted between individual HID keyboard reports.
pub const MAX_DELAY_MS: u32 = 1_000;

// USB HID usage for the left shift key. The keyboard server treats 0xE0..=0xE7 as modifiers.
const LEFT_SHIFT: u8 = 0xE1;

const LETTERS: [KeyMappingCode; 26] = [
    KeyMappingCode::KeyA, KeyMappingCode::KeyB, KeyMappingCode::KeyC, KeyMappingCode::KeyD,
    KeyMappingCode::KeyE, KeyMappingCode::KeyF, KeyMappingCode::KeyG, KeyMappingCode::KeyH,
    KeyMappingCode::KeyI, KeyMappingCode::KeyJ, KeyMappingCode::KeyK, KeyMappingCode::KeyL,
    KeyMappingCode::KeyM, KeyMappingCode::KeyN, KeyMappingCode::KeyO, KeyMappingCode::KeyP,
    KeyMappingCode::KeyQ, KeyMappingCode::KeyR, KeyMappingCode::KeyS, KeyMappingCode::KeyT,
    KeyMappingCode::KeyU, KeyMappingCode::KeyV, KeyMappingCode::KeyW, KeyMappingCode::KeyX,
    KeyMappingCode::KeyY, KeyMappingCode::KeyZ,
];

const DIGITS: [KeyMappingCode; 9] = [
    KeyMappingCode::Digit1, KeyMappingCode::Digit2, KeyMappingCode::Digit3,
    KeyMappingCode::Digit4, KeyMappingCode::Digit5, KeyMappingCode::Digit6,
    KeyMappingCode::Digit7, KeyMappingCode::Digit8, KeyMappingCode::Digit9,
];

/// Map a character to a USB HID keyboard usage and whether shift must be held.
///
/// The mapping assumes a US keyboard layout, as HID usages are interpreted by the host's layout.
pub fn char_to_hid(character: char) -> Option<(u8, bool)> {
    let (code, shift) = match character {
        'a'..='z' => (LETTERS[(character as u8 - b'a') as usize], false),
        'A'..='Z' => (LETTERS[(character as u8 - b'A') as usize], true),
        '1'..='9' => (DIGITS[(character as u8 - b'1') as usize], false),
        '0' => (KeyMappingCode::Digit0, false),

        '!' => (KeyMappingCode::Digit1, true),
        '@' => (KeyMappingCode::Digit2, true),
        '#' => (KeyMappingCode::Digit3, true),
        '$' => (KeyMappingCode::Digit4, true),
        '%' => (KeyMappingCode::Digit5, true),
        '^' => (KeyMappingCode::Digit6, true),
        '&' => (KeyMappingCode::Digit7, true),
        '*' => (KeyMappingCode::Digit8, true),
        '(' => (KeyMappingCode::Digit9, true),
        ')' => (KeyMappingCode::Digit0, true),

        '\n' | '\r' => (KeyMappingCode::Enter, false),
        '\t' => (KeyMappingCode::Tab, false),
        ' ' => (KeyMappingCode::Space, false),
        '\x08' => (KeyMappingCode::Backspace, false),
        '\x1b' => (KeyMappingCode::Escape, false),
        '\x7f' => (KeyMappingCode::Delete, false),

        '-' => (KeyMappingCode::Minus, false),
        '_' => (KeyMappingCode::Minus, true),
        '=' => (KeyMappingCode::Equal, false),
        '+' => (KeyMappingCode::Equal, true),
        '[' => (KeyMappingCode::BracketLeft, false),
        '{' => (KeyMappingCode::BracketLeft, true),
        ']' => (KeyMappingCode::BracketRight, false),
        '}' => (KeyMappingCode::BracketRight, true),
        '\\' => (KeyMappingCode::Backslash, false),
        '|' => (KeyMappingCode::Backslash, true),
        ';' => (KeyMappingCode::Semicolon, false),
        ':' => (KeyMappingCode::Semicolon, true),
        '\'' => (KeyMappingCode::Quote, false),
        '"' => (KeyMappingCode::Quote, true),
        '`' => (KeyMappingCode::Backquote, false),
        '~' => (KeyMappingCode::Backquote, true),
        ',' => (KeyMappingCode::Comma, false),
        '<' => (KeyMappingCode::Comma, true),
        '.' => (KeyMappingCode::Period, false),
        '>' => (KeyMappingCode::Period, true),
        '/' => (KeyMappingCode::Slash, false),
        '?' => (KeyMappingCode::Slash, true),

        _ => return None,
    };

    Some((KeyMap::from(code).usb as u8, shift))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextError {
    UnsupportedCharacter { character: char, position: usize },
    DelayTooLong { requested_ms: u32, maximum_ms: u32 },
    DeliveryFailed(KeyboardDeliveryError),
}
impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedCharacter { character, position } => write!(
                f,
                "cannot type character {:?} at position {}; only US keyboard characters are supported",
                character, position
            ),
            Self::DelayTooLong { requested_ms, maximum_ms } => write!(
                f,
                "delay {} ms exceeds the maximum of {} ms",
                requested_ms, maximum_ms
            ),
            Self::DeliveryFailed(error) => write!(f, "keyboard delivery failed: {}", error),
        }
    }
}
impl std::error::Error for TextError {}

/// Convert an API delay to a bounded duration. Zero retains the historical 1 ms minimum.
pub fn delay_from_ms(delay_ms: u32) -> Result<Duration, TextError> {
    if delay_ms > MAX_DELAY_MS {
        return Err(TextError::DelayTooLong {
            requested_ms: delay_ms,
            maximum_ms: MAX_DELAY_MS,
        });
    }
    Ok(Duration::from_millis(delay_ms.max(1) as u64))
}

/// Check that every character in `text` can be typed before sending anything.
pub fn validate_text(text: &str) -> Result<(), TextError> {
    for (position, character) in text.chars().enumerate() {
        if char_to_hid(character).is_none() {
            return Err(TextError::UnsupportedCharacter { character, position });
        }
    }
    Ok(())
}

trait KeySink {
    async fn press(&self, target: Target, keycode: u8) -> Result<(), KeyboardDeliveryError>;
    async fn release(&self, target: Target, keycode: u8) -> Result<(), KeyboardDeliveryError>;
}

impl KeySink for Keyboard {
    async fn press(&self, target: Target, keycode: u8) -> Result<(), KeyboardDeliveryError> {
        self.press_and_confirm(target, keycode).await
    }

    async fn release(&self, target: Target, keycode: u8) -> Result<(), KeyboardDeliveryError> {
        self.release_and_confirm(target, keycode).await
    }
}

/// Type `text` using acknowledged keyboard reports, with a bounded delay between events.
pub async fn type_text(
    keyboard: &Keyboard,
    target: Target,
    text: &str,
    delay_ms: u32,
) -> Result<(), TextError> {
    type_text_with_sink(keyboard, target, text, delay_ms).await
}

async fn type_text_with_sink(
    keyboard: &impl KeySink,
    target: Target,
    text: &str,
    delay_ms: u32,
) -> Result<(), TextError> {
    let delay = delay_from_ms(delay_ms)?;
    // Normalize Windows line endings so they produce a single Enter.
    let text = text.replace("\r\n", "\n");
    validate_text(&text)?;

    for character in text.chars() {
        let (keycode, shift) = char_to_hid(character).expect("text was validated");

        if shift {
            if let Err(error) = keyboard.press(target, LEFT_SHIFT).await {
                let _ = keyboard.release(target, LEFT_SHIFT).await;
                return Err(TextError::DeliveryFailed(error));
            }
            tokio::time::sleep(delay).await;
        }

        if let Err(error) = keyboard.press(target, keycode).await {
            let _ = keyboard.release(target, keycode).await;
            if shift {
                let _ = keyboard.release(target, LEFT_SHIFT).await;
            }
            return Err(TextError::DeliveryFailed(error));
        }
        tokio::time::sleep(delay).await;

        if let Err(error) = keyboard.release(target, keycode).await {
            let _ = keyboard.release(target, keycode).await;
            if shift {
                let _ = keyboard.release(target, LEFT_SHIFT).await;
            }
            return Err(TextError::DeliveryFailed(error));
        }
        tokio::time::sleep(delay).await;

        if shift {
            if let Err(error) = keyboard.release(target, LEFT_SHIFT).await {
                let _ = keyboard.release(target, LEFT_SHIFT).await;
                return Err(TextError::DeliveryFailed(error));
            }
            tokio::time::sleep(delay).await;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_lowercase_letters() {
        assert_eq!(char_to_hid('a'), Some((0x04, false)));
        assert_eq!(char_to_hid('z'), Some((0x1d, false)));
    }

    #[test]
    fn maps_uppercase_letters_with_shift() {
        assert_eq!(char_to_hid('A'), Some((0x04, true)));
        assert_eq!(char_to_hid('Z'), Some((0x1d, true)));
    }

    #[test]
    fn maps_digits_and_shifted_digits() {
        assert_eq!(char_to_hid('1'), Some((0x1e, false)));
        assert_eq!(char_to_hid('0'), Some((0x27, false)));
        assert_eq!(char_to_hid('!'), Some((0x1e, true)));
        assert_eq!(char_to_hid(')'), Some((0x27, true)));
    }

    #[test]
    fn maps_control_characters() {
        assert_eq!(char_to_hid('\n'), Some((0x28, false)));
        assert_eq!(char_to_hid('\t'), Some((0x2b, false)));
        assert_eq!(char_to_hid(' '), Some((0x2c, false)));
        assert_eq!(char_to_hid('\x08'), Some((0x2a, false)));
    }

    #[test]
    fn rejects_non_ascii() {
        assert_eq!(char_to_hid('é'), None);
        assert_eq!(char_to_hid('😀'), None);
    }

    #[test]
    fn validates_whole_text() {
        assert!(validate_text("hello\n").is_ok());
        assert_eq!(
            validate_text("héllo"),
            Err(TextError::UnsupportedCharacter { character: 'é', position: 1 })
        );
    }

    #[test]
    fn maps_all_printable_us_punctuation() {
        let mappings = [
            ('!', 0x1e, true), ('"', 0x34, true), ('#', 0x20, true), ('$', 0x21, true),
            ('%', 0x22, true), ('&', 0x24, true), ('\'', 0x34, false), ('(', 0x26, true),
            (')', 0x27, true), ('*', 0x25, true), ('+', 0x2e, true), (',', 0x36, false),
            ('-', 0x2d, false), ('.', 0x37, false), ('/', 0x38, false), (':', 0x33, true),
            (';', 0x33, false), ('<', 0x36, true), ('=', 0x2e, false), ('>', 0x37, true),
            ('?', 0x38, true), ('@', 0x1f, true), ('[', 0x2f, false), ('\\', 0x31, false),
            (']', 0x30, false), ('^', 0x23, true), ('_', 0x2d, true), ('`', 0x35, false),
            ('{', 0x2f, true), ('|', 0x31, true), ('}', 0x30, true), ('~', 0x35, true),
        ];

        for (character, keycode, shift) in mappings {
            assert_eq!(char_to_hid(character), Some((keycode, shift)), "{character:?}");
        }
        for character in ' '..='~' {
            assert!(char_to_hid(character).is_some(), "{character:?}");
        }
    }

    #[test]
    fn enforces_delay_bounds_and_preserves_zero_minimum() {
        assert_eq!(delay_from_ms(0), Ok(Duration::from_millis(1)));
        assert_eq!(delay_from_ms(MAX_DELAY_MS), Ok(Duration::from_millis(MAX_DELAY_MS as u64)));
        assert_eq!(
            delay_from_ms(MAX_DELAY_MS + 1),
            Err(TextError::DelayTooLong { requested_ms: MAX_DELAY_MS + 1, maximum_ms: MAX_DELAY_MS })
        );
        assert!(matches!(
            delay_from_ms(u32::MAX),
            Err(TextError::DelayTooLong { requested_ms: u32::MAX, maximum_ms: MAX_DELAY_MS })
        ));
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum RecordedEvent {
        Press(u8),
        Release(u8),
    }

    struct TestKeyboard {
        events: std::sync::Mutex<Vec<RecordedEvent>>,
        fail_at: Option<usize>,
    }

    impl TestKeyboard {
        fn new(fail_at: Option<usize>) -> Self {
            Self { events: std::sync::Mutex::new(Vec::new()), fail_at }
        }

        fn record(&self, event: RecordedEvent) -> Result<(), KeyboardDeliveryError> {
            let mut events = self.events.lock().unwrap();
            let index = events.len();
            events.push(event);
            if self.fail_at == Some(index) {
                Err(KeyboardDeliveryError::ReportFailed("test failure".into()))
            } else {
                Ok(())
            }
        }
    }

    impl KeySink for TestKeyboard {
        async fn press(&self, _target: Target, keycode: u8) -> Result<(), KeyboardDeliveryError> {
            self.record(RecordedEvent::Press(keycode))
        }

        async fn release(&self, _target: Target, keycode: u8) -> Result<(), KeyboardDeliveryError> {
            self.record(RecordedEvent::Release(keycode))
        }
    }

    #[tokio::test]
    async fn emits_press_release_sequence_and_releases_shift() {
        let keyboard = TestKeyboard::new(None);
        type_text_with_sink(&keyboard, Target::Broadcast, "aA", 0).await.unwrap();
        assert_eq!(
            *keyboard.events.lock().unwrap(),
            vec![
                RecordedEvent::Press(0x04),
                RecordedEvent::Release(0x04),
                RecordedEvent::Press(LEFT_SHIFT),
                RecordedEvent::Press(0x04),
                RecordedEvent::Release(0x04),
                RecordedEvent::Release(LEFT_SHIFT),
            ]
        );
    }

    #[tokio::test]
    async fn normalizes_crlf_to_one_enter_and_prevalidates_before_sending() {
        let keyboard = TestKeyboard::new(None);
        type_text_with_sink(&keyboard, Target::Broadcast, "\r\n", 0).await.unwrap();
        assert_eq!(
            *keyboard.events.lock().unwrap(),
            vec![RecordedEvent::Press(0x28), RecordedEvent::Release(0x28)]
        );

        let invalid = TestKeyboard::new(None);
        assert!(matches!(
            type_text_with_sink(&invalid, Target::Broadcast, "aé", 0).await,
            Err(TextError::UnsupportedCharacter { character: 'é', position: 1 })
        ));
        assert!(invalid.events.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn reports_delivery_failure_and_attempts_release_cleanup() {
        let keyboard = TestKeyboard::new(Some(1));
        assert_eq!(
            type_text_with_sink(&keyboard, Target::Broadcast, "a", 0).await,
            Err(TextError::DeliveryFailed(KeyboardDeliveryError::ReportFailed("test failure".into())))
        );
        assert_eq!(
            *keyboard.events.lock().unwrap(),
            vec![
                RecordedEvent::Press(0x04),
                RecordedEvent::Release(0x04),
                RecordedEvent::Release(0x04),
            ]
        );
    }
}
