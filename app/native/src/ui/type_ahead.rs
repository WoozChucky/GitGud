use std::time::{Duration, Instant};

use gpui::Keystroke;

/// After this long without a key the next letter starts a new text.
const PAUSE: Duration = Duration::from_secs(1);

/// Finds an option by the letters its text begins with, as a browser does.
#[derive(Default)]
pub struct TypeAhead {
    typed: String,
    last: Option<Instant>,
}

/// What a key writes, unless it is a shortcut.
pub fn letter(key: &Keystroke) -> Option<&str> {
    let modifiers = key.modifiers;
    if modifiers.control || modifiers.alt || modifiers.platform {
        return None;
    }
    if key.key == "space" {
        return Some(" ");
    }
    let text = key.key_char.as_deref().unwrap_or(&key.key);
    let mut letters = text.chars();
    (letters.next().is_some_and(|letter| !letter.is_control()) && letters.next().is_none()).then_some(text)
}

impl TypeAhead {
    /// Whether the next letter belongs to those before it.
    pub fn is_going(&self, now: Instant) -> bool {
        self.last.is_some_and(|last| now.saturating_duration_since(last) < PAUSE)
    }

    /// The option that fits, looked for after `from`. The same letter again
    /// and again goes from one option that begins with it to the next.
    pub fn find<'a>(
        &mut self,
        letter: &str,
        from: usize,
        labels: impl Iterator<Item = &'a str>,
        now: Instant,
    ) -> Option<usize> {
        if !self.is_going(now) {
            self.typed.clear();
        }
        self.last = Some(now);
        let letter = letter.to_lowercase();
        self.typed.push_str(&letter);
        let again = self.typed.replace(&letter, "").is_empty();
        let (text, from) = if again { (letter.as_str(), from + 1) } else { (self.typed.as_str(), from) };
        let labels: Vec<_> = labels.map(|label| label.trim_start().to_lowercase()).collect();
        let order = (0..labels.len()).map(|step| (from + step) % labels.len());
        order.into_iter().find(|at| labels.get(*at).is_some_and(|label| label.starts_with(text)))
    }
}
