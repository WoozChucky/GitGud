//! What only the native interface says here: the web interface does not notice
//! these cases, so the shared language files have no text for them.

use gpui::App;
use gud_ui_core::{Label, Question};

use crate::texts::locale;

pub(crate) struct Says {
    /// The files of the commit are not those that the button has counted.
    nothing_committed: &'static str,
    not_committed: &'static str,
    /// Without its tab, which had to do with it, the repository has to be named.
    not_committed_in: &'static str,
    other_profile: &'static str,
    other_branch: &'static str,
    changed: &'static str,
    changed_hint: &'static str,
    resolved: &'static str,
    resolved_hint: &'static str,
    replace: &'static str,
}

const ENGLISH: Says = Says {
    nothing_committed: "Nothing was committed: the staged files have just changed.",
    not_committed: "Nothing was committed, because the step before it failed: {reason}",
    not_committed_in: "Nothing was committed in {name}: {reason}",
    other_profile: "Nothing was committed in {name}, because another profile was chosen before.",
    other_branch: "Nothing was committed, because another branch is checked out by now.",
    changed: "File has changed",
    changed_hint: "{path} has changed since you opened it here.\nReplace it with your text?",
    resolved: "Conflict already resolved",
    resolved_hint: "The conflict in {path} was resolved elsewhere.\nReplace that result with your text?",
    replace: "Replace",
};

const SPANISH: Says = Says {
    nothing_committed: "No se ha creado ningún commit: los archivos preparados acaban de cambiar.",
    not_committed: "No se ha creado ningún commit, porque falló el paso anterior: {reason}",
    not_committed_in: "No se ha creado ningún commit en {name}: {reason}",
    other_profile: "No se ha creado ningún commit en {name}, porque antes se eligió otro perfil.",
    other_branch: "No se ha creado ningún commit, porque ahora hay otra rama activa.",
    changed: "El archivo ha cambiado",
    changed_hint: "{path} ha cambiado desde que lo abriste aquí.\n¿Reemplazarlo por tu texto?",
    resolved: "Conflicto ya resuelto",
    resolved_hint:
        "El conflicto de {path} se resolvió en otro sitio.\n¿Reemplazar ese resultado por tu texto?",
    replace: "Reemplazar",
};

const PORTUGUESE: Says = Says {
    nothing_committed: "Nenhum commit foi feito: os ficheiros preparados acabaram de mudar.",
    not_committed: "Nenhum commit foi feito, porque o passo anterior falhou: {reason}",
    not_committed_in: "Nenhum commit foi feito em {name}: {reason}",
    other_profile: "Nenhum commit foi feito em {name}, porque antes foi escolhido outro perfil.",
    other_branch: "Nenhum commit foi feito, porque agora está ativa outra branch.",
    changed: "O ficheiro mudou",
    changed_hint: "{path} mudou desde que o abriu aqui.\nSubstituí-lo pelo seu texto?",
    resolved: "Conflito já resolvido",
    resolved_hint:
        "O conflito em {path} foi resolvido noutro sítio.\nSubstituir esse resultado pelo seu texto?",
    replace: "Substituir",
};

impl Says {
    pub(crate) fn nothing_committed(&self) -> Label {
        Label::Plain(self.nothing_committed.into())
    }

    /// Staging a file did not work, so the commit would not be what was meant.
    pub(crate) fn not_committed(&self, reason: &str) -> String {
        self.not_committed.replace("{reason}", reason)
    }

    /// Another profile is there by now, and Git refused, or was not asked any
    /// more.
    pub(crate) fn not_committed_in(&self, name: &str, reason: Option<&str>) -> String {
        match reason {
            Some(reason) => self.not_committed_in.replace("{name}", name).replace("{reason}", reason),
            None => self.other_profile.replace("{name}", name),
        }
    }

    pub(crate) fn other_branch(&self) -> &'static str {
        self.other_branch
    }

    /// Before the text of the editor replaces what somebody else has written:
    /// into a file that is still in conflict, or as its solution.
    pub(super) fn replace(&self, path: &str, is_resolved: bool) -> Question {
        let (title, hint) = match is_resolved {
            true => (self.resolved, self.resolved_hint),
            false => (self.changed, self.changed_hint),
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
            assert!(says.not_committed.contains("{reason}"));
            assert!(says.other_profile.contains("{name}") && says.not_committed_in.contains("{name}"));
        }
    }
}
