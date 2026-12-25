//! What only the view of code says. Monaco says it in the web interface, and
//! only in English, so the shared language files do not have it.

use gpui::{App, SharedString};

use super::line::Odd;
use super::unicode;
use crate::texts::Translate as _;

macro_rules! words {
    ($($name:ident: $en:literal, $es:literal, $pt:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Word { $($name,)* }

        impl Word {
            #[cfg(test)]
            const ALL: &[Self] = &[$(Self::$name,)*];

            fn texts(self) -> [&'static str; 3] {
                match self { $(Self::$name => [$en, $es, $pt],)* }
            }
        }
    };
}

words! {
    HiddenLine: "1 hidden line", "1 línea oculta", "1 linha oculta";
    HiddenLines: "{n} hidden lines", "{n} líneas ocultas", "{n} linhas ocultas";
    Show: "Show these lines", "Mostrar estas líneas", "Mostrar estas linhas";
    Fold: "Fold", "Contraer", "Recolher";
    Unfold: "Unfold", "Expandir", "Expandir";
    FoldAll: "Fold everything", "Contraer todo", "Recolher tudo";
    UnfoldAll: "Unfold everything", "Expandir todo", "Expandir tudo";
    Found: "{n} found", "{n} encontradas", "{n} encontradas";
    GoTo: "Go to {name}", "Ir a {name}", "Ir para {name}";
    Alike: "The character {a} could be confused with the ASCII character {b}, which is more common in source code.", "El carácter {a} podría confundirse con el carácter ASCII {b}, que es más común en el código fuente.", "O caractere {a} pode confundir-se com o caractere ASCII {b}, que é mais comum em código fonte.";
    Unseen: "The character {a} is invisible.", "El carácter {a} es invisible.", "O caractere {a} é invisível.";
    HideAgain: "Hide these lines again", "Volver a ocultar estas líneas", "Voltar a ocultar estas linhas";
    ShowKeys: "Show these lines. The Up and Down keys show 20 more.", "Mostrar estas líneas. Las teclas Arriba y Abajo muestran 20 más.", "Mostrar estas linhas. As teclas Cima e Baixo mostram mais 20.";
    MoreAtTop: "Show 20 more lines at the top", "Mostrar 20 líneas más arriba", "Mostrar mais 20 linhas em cima";
    MoreAtBottom: "Show 20 more lines at the bottom", "Mostrar 20 líneas más abajo", "Mostrar mais 20 linhas em baixo";
    Sides: "Resize the two sides", "Cambiar el tamaño de los dos lados", "Redimensionar os dois lados";
    FollowLink: "Ctrl+click to open this address", "Ctrl+clic para abrir esta dirección", "Ctrl+clique para abrir este endereço";
    OpenLink: "Open this address", "Abrir esta dirección", "Abrir este endereço";
    ShowAbove: "Click for 20 more lines, or drag", "Haz clic para ver 20 líneas más, o arrastra", "Clica para ver mais 20 linhas, ou arrasta";
    Find: "Find", "Buscar", "Procurar";
    Case: "Match case", "Distinguir mayúsculas y minúsculas", "Distinguir maiúsculas de minúsculas";
    Whole: "Whole word", "Palabra completa", "Palavra inteira";
    Regex: "Regular expression", "Expresión regular", "Expressão regular";
    Within: "Find in selection", "Buscar en la selección", "Procurar na seleção";
    Previous: "Previous match", "Coincidencia anterior", "Ocorrência anterior";
    Next: "Next match", "Coincidencia siguiente", "Ocorrência seguinte";
    CloseFind: "Close the search", "Cerrar la búsqueda", "Fechar a procura";
    Of: "{n} of {total}", "{n} de {total}", "{n} de {total}";
    NoResults: "No results", "Sin resultados", "Sem resultados";
    CopyRemoved: "Copy removed lines", "Copiar líneas eliminadas", "Copiar linhas removidas";
    GoToLine: "Go to line…", "Ir a la línea…", "Ir para a linha…";
    LineNumber: "Line number, from 1 to {total}", "Número de línea, de 1 a {total}", "Número da linha, de 1 a {total}";
    OnlyEndings: "Only the line ends differ.", "Solo cambian los finales de línea.", "Só mudam os fins de linha.";
    Coarse: "This comparison took too long, so it is less exact than usual.", "Esta comparación tardó demasiado, por lo que es menos exacta de lo habitual.", "Esta comparação demorou demasiado, por isso é menos exata do que o habitual.";
    IsCut: "The rest is too long to be shown.", "El resto es demasiado largo para mostrarlo.", "O resto é demasiado longo para ser mostrado.";
    TooNarrow: "There is not enough room for it now.", "Ahora no hay espacio suficiente.", "Agora não há espaço suficiente.";
    Added: "added", "añadida", "adicionada";
    Removed: "removed", "eliminada", "removida";
}

/// The languages differ in this text, and there is no other way to ask which
/// one is chosen.
const TELLS: &str = "diffSurface.fileView";

pub fn say(word: Word, cx: &App) -> SharedString {
    let [en, es, pt] = word.texts();
    match cx.t(TELLS).as_ref() {
        "Archivo" => es.into(),
        "Ficheiro" => pt.into(),
        _ => en.into(),
    }
}

/// With what belongs in the places in brackets.
pub fn fill(word: Word, values: &[(&str, String)], cx: &App) -> SharedString {
    let text = values
        .iter()
        .fold(say(word, cx).to_string(), |text, (name, value)| text.replace(&format!("{{{name}}}"), value));
    text.into()
}

/// `HiddenLines` with its number.
pub fn hidden(lines: u32, cx: &App) -> SharedString {
    if lines == 1 {
        say(Word::HiddenLine, cx)
    } else {
        fill(Word::HiddenLines, &[("n", lines.to_string())], cx)
    }
}

/// The same with how many matches are in them, so that nobody thinks there are
/// none.
pub fn hidden_with(lines: u32, found: usize, cx: &App) -> SharedString {
    let text = hidden(lines, cx);
    if found == 0 {
        return text;
    }
    format!("{text} · {}", fill(Word::Found, &[("n", found.to_string())], cx)).into()
}

/// Why a character is marked: which one it is, and what it looks like.
pub fn about(odd: Odd, cx: &App) -> SharedString {
    let number = |char: char| format!("U+{:04X}", char as u32);
    let name = |char: char| format!("{} \"{char}\"", number(char));
    match unicode::ascii_for(odd.char).filter(|_| !odd.is_unseen) {
        Some(ascii) => fill(Word::Alike, &[("a", name(odd.char)), ("b", name(ascii))], cx),
        None => fill(Word::Unseen, &[("a", number(odd.char))], cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_can_be_told_and_no_place_is_forgotten() {
        for (locale, tells) in [("en", "File"), ("es", "Archivo"), ("pt-PT", "Ficheiro")] {
            assert_eq!(gud_i18n::Texts::new(locale).get(TELLS), tells);
        }
        for word in Word::ALL {
            let places = word.texts().map(|text| (text.contains("{n}"), text.contains("{total}")));
            assert!(places[0] == places[1] && places[0] == places[2], "{word:?}");
        }
    }
}
