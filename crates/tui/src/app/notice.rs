//! The message under the lists: how long it stays, and how it fades.

use super::App;

/// A message under the lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
    /// When it was put up: it fades away from there.
    pub shown: std::time::Instant,
}

/// How long a notice of `characters` stays at full strength: time to read it, longer for an error.
pub(super) fn hold_time(characters: usize, error: bool) -> std::time::Duration {
    let reading = std::time::Duration::from_millis(3000 + 45 * characters as u64);
    if error {
        reading + std::time::Duration::from_secs(4)
    } else {
        reading
    }
}

/// How long the fade itself takes.
pub(super) const FADE: std::time::Duration = std::time::Duration::from_millis(1500);

impl Notice {
    pub fn new(text: impl Into<String>, error: bool) -> Notice {
        Notice {
            text: text.into(),
            error,
            shown: std::time::Instant::now(),
        }
    }

    /// How strong the notice is after `age`: 1.0 while it is read, then down to 0.0, when it is
    /// gone.
    pub fn strength_at(&self, age: std::time::Duration) -> f32 {
        let hold = hold_time(self.text.chars().count(), self.error);
        match age.checked_sub(hold) {
            None => 1.0,
            Some(fading) if fading >= FADE => 0.0,
            Some(fading) => 1.0 - fading.as_secs_f32() / FADE.as_secs_f32(),
        }
    }

    /// How strong the notice is now.
    pub fn strength(&self) -> f32 {
        self.strength_at(self.shown.elapsed())
    }
}

impl App {
    pub(super) fn info(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::new(text, false));
    }

    pub fn error(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice::new(text, true));
    }
}
