use gud_i18n::Texts;

/// A text for the screen that does not know the language yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    /// The key of a text in `app/ui/i18n`, and what its placeholders stand for.
    Text { key: &'static str, values: Vec<(&'static str, String)> },
    /// The same in every language, such as the name of a branch.
    Plain(String),
}

/// The text with this key. Write the whole key into the call: a test looks for
/// the calls to find texts that are missing or that nothing shows.
pub fn t(key: &'static str) -> Label {
    Label::Text { key, values: Vec::new() }
}

impl Label {
    /// Fills in the placeholder `{name}`.
    pub fn with(mut self, name: &'static str, value: impl ToString) -> Self {
        if let Label::Text { values, .. } = &mut self {
            values.push((name, value.to_string()));
        }
        self
    }

    pub fn text(&self, texts: &Texts) -> String {
        match self {
            Label::Plain(text) => text.clone(),
            Label::Text { key, values } if values.is_empty() => texts.get(key).to_owned(),
            Label::Text { key, values } => {
                let values: Vec<(&str, &dyn std::fmt::Display)> =
                    values.iter().map(|(name, value)| (*name, value as &dyn std::fmt::Display)).collect();
                texts.with(key, &values)
            }
        }
    }
}
