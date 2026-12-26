//! What only the native interface says here: the web interface does not notice
//! these cases, so the shared language files have no text for them.

use gpui::App;
use gud_ui_core::{Label, Question};

use crate::texts::locale;

pub(crate) struct Says {
    /// Without its tab, which had to do with it, the repository has to be named.
    not_committed_in: &'static str,
    changed: &'static str,
    changed_hint: &'static str,
    resolved: &'static str,
    resolved_hint: &'static str,
    replace: &'static str,
    /// Before one side of a conflict takes the place of the file, or nothing.
    lost_hint: &'static str,
    lost_solution_hint: &'static str,
}

const ENGLISH: Says = Says {
    not_committed_in: "Nothing was committed in {name}: {reason}",
    changed: "File has changed",
    changed_hint: "{path} has changed since you opened it here.\nReplace it with your text?",
    resolved: "Conflict already resolved",
    resolved_hint: "The conflict in {path} was resolved elsewhere.\nReplace that result with your text?",
    replace: "Replace",
    lost_hint: "{path} has changed meanwhile.\nReplace it all the same?",
    lost_solution_hint: "The conflict in {path} was resolved meanwhile.\nReplace that result?",
};

const SPANISH: Says = Says {
    not_committed_in: "No se ha creado ningún commit en {name}: {reason}",
    changed: "El archivo ha cambiado",
    changed_hint: "{path} ha cambiado desde que lo abriste aquí.\n¿Reemplazarlo por tu texto?",
    resolved: "Conflicto ya resuelto",
    resolved_hint:
        "El conflicto de {path} se resolvió en otro sitio.\n¿Reemplazar ese resultado por tu texto?",
    replace: "Reemplazar",
    lost_hint: "{path} ha cambiado mientras tanto.\n¿Reemplazarlo de todos modos?",
    lost_solution_hint: "El conflicto de {path} se ha resuelto mientras tanto.\n¿Reemplazar ese resultado?",
};

const PORTUGUESE: Says = Says {
    not_committed_in: "Nenhum commit foi feito em {name}: {reason}",
    changed: "O ficheiro mudou",
    changed_hint: "{path} mudou desde que o abriu aqui.\nSubstituí-lo pelo seu texto?",
    resolved: "Conflito já resolvido",
    resolved_hint:
        "O conflito em {path} foi resolvido noutro sítio.\nSubstituir esse resultado pelo seu texto?",
    replace: "Substituir",
    lost_hint: "{path} mudou entretanto.\nSubstituí-lo mesmo assim?",
    lost_solution_hint: "O conflito em {path} foi resolvido entretanto.\nSubstituir esse resultado?",
};

impl Says {
    /// Git refused when the tab, which had to do with it, was not there any more.
    pub(crate) fn not_committed_in(&self, name: &str, reason: &str) -> String {
        self.not_committed_in.replace("{name}", name).replace("{reason}", reason)
    }

    /// Before the text of the editor replaces what somebody else has written:
    /// into a file that is still in conflict, or as its solution.
    /// Without a text, by one of the sides or by nothing.
    pub(super) fn replace(&self, path: &str, is_resolved: bool, with_text: bool) -> Question {
        let (title, hint) = match (is_resolved, with_text) {
            (true, true) => (self.resolved, self.resolved_hint),
            (false, true) => (self.changed, self.changed_hint),
            (true, false) => (self.resolved, self.lost_solution_hint),
            (false, false) => (self.changed, self.lost_hint),
        };
        Question {
            title: Label::Plain(title.into()),
            message: Label::Plain(hint.replace("{path}", path)),
            yes: Some(Label::Plain(self.replace.into())),
            danger: true,
        }
    }
}

pub(crate) fn says(cx: &App) -> &'static Says {
    of(locale(cx))
}

fn of(locale: &str) -> &'static Says {
    match locale {
        "es" => &SPANISH,
        "pt-PT" => &PORTUGUESE,
        _ => &ENGLISH,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_texts_of_its_own() {
        for (locale, _) in gud_i18n::LANGUAGES.iter().filter(|(locale, _)| *locale != "en") {
            assert_ne!(of(locale).changed, ENGLISH.changed, "{locale}");
        }
        for says in [&ENGLISH, &SPANISH, &PORTUGUESE] {
            assert!(says.changed_hint.contains("{path}") && says.resolved_hint.contains("{path}"));
            assert!(says.lost_hint.contains("{path}") && says.lost_solution_hint.contains("{path}"));
            assert!(says.not_committed_in.contains("{name}") && says.not_committed_in.contains("{reason}"));
        }
    }
}
