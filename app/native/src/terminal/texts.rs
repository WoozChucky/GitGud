//! What only the native terminal says: the web interface asks nothing of this.

use std::fmt::Display;

use gpui::{App, SharedString};

use crate::texts::locale;

pub(super) struct Own {
    /// The strip above the panel.
    pub resize: &'static str,
    paste_one: &'static str,
    paste_many: &'static str,
    /// Below it stands what would be pasted.
    pub paste_hint: &'static str,
    pub paste_refused: &'static str,
    pub copy_refused: &'static str,
    pub link: &'static str,
    pub link_open: &'static str,
    /// Its output could not be dealt with.
    pub crashed: &'static str,
}

pub(super) const ENGLISH: Own = Own {
    resize: "Resize the terminal",
    paste_one: "Paste and run 1 line?",
    paste_many: "Paste {n} lines?",
    paste_hint: "The shell runs each line as soon as it is there:",
    paste_refused: "The terminal cannot take this. What was pasted before is still being read.",
    copy_refused: "Nothing was copied, because another program is using the clipboard. Try it again.",
    link: "Open this address in the browser?",
    link_open: "Open",
    crashed: "GitGud could not show what the program printed, and ended it",
};

const SPANISH: Own = Own {
    resize: "Cambiar la altura de la terminal",
    paste_one: "¿Pegar y ejecutar 1 línea?",
    paste_many: "¿Pegar {n} líneas?",
    paste_hint: "El intérprete ejecuta cada línea en cuanto llega:",
    paste_refused: "La terminal no puede recibir esto. Todavía se está leyendo lo que se pegó antes.",
    copy_refused: "No se copió nada, porque otro programa está usando el portapapeles. Inténtalo de nuevo.",
    link: "¿Abrir esta dirección en el navegador?",
    link_open: "Abrir",
    crashed: "GitGud no pudo mostrar la salida del programa y lo terminó",
};

const PORTUGUESE: Own = Own {
    resize: "Alterar a altura do terminal",
    paste_one: "Colar e executar 1 linha?",
    paste_many: "Colar {n} linhas?",
    paste_hint: "A shell executa cada linha assim que chega:",
    paste_refused: "O terminal não pode receber isto. O que foi colado antes ainda está a ser lido.",
    copy_refused:
        "Nada foi copiado, porque outro programa está a usar a área de transferência. Tente novamente.",
    link: "Abrir este endereço no navegador?",
    link_open: "Abrir",
    crashed: "O GitGud não conseguiu mostrar a saída do programa e terminou-o",
};

impl Own {
    pub(super) fn paste(&self, lines: usize) -> SharedString {
        match lines {
            1 => self.paste_one.into(),
            _ => filled(self.paste_many, lines),
        }
    }
}

fn filled(text: &str, number: impl Display) -> SharedString {
    text.replace("{n}", &number.to_string()).into()
}

pub(super) fn own(cx: &App) -> &'static Own {
    of(locale(cx))
}

fn of(locale: &str) -> &'static Own {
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
            assert_ne!(of(locale).resize, ENGLISH.resize, "{locale}");
        }
        for own in [&ENGLISH, &SPANISH, &PORTUGUESE] {
            assert!(own.paste(1).contains('1') && own.paste(12).contains("12"));
        }
    }
}
