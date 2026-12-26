//! What a block is called, by its first line: the function, class or section
//! that a bar over hidden lines names. This goes by the look of the line, as
//! nothing here understands a language.

/// Longer lines do not begin anything that has a name.
const LONGEST: usize = 500;

/// What comes right before a name.
const NAMING: &[&str] = &[
    "class",
    "struct",
    "enum",
    "trait",
    "impl",
    "interface",
    "namespace",
    "module",
    "mod",
    "package",
    "record",
    "union",
    "object",
    "protocol",
    "extension",
    "type",
    "func",
    "function",
    "fn",
    "def",
    "sub",
    "fun",
    "macro_rules!",
    "describe",
    "test",
];

/// They have brackets after them and are no functions.
const NO_NAME: &[&str] = &[
    "if", "else", "for", "foreach", "while", "switch", "catch", "match", "return", "with", "using", "lock",
    "elif", "when", "do", "try", "finally", "unless", "until", "case", "new", "await", "throw", "and", "or",
    "not", "in", "function", "fn", "sizeof",
];

fn is_part(char: char) -> bool {
    char.is_alphanumeric() || matches!(char, '_' | '$')
}

/// The name that a text begins with. Parts of it can have `::`, `.` or `~`
/// between them.
fn name_at(text: &str) -> Option<&str> {
    let mut end = 0;
    for (at, char) in text.char_indices() {
        if !is_part(char) && !matches!(char, ':' | '.' | '~' | '#' | '-') {
            break;
        }
        end = at + char.len_utf8();
    }
    let name = text.get(..end)?.trim_end_matches([':', '.', '-']);
    name.starts_with(|char: char| is_part(char) || matches!(char, '~' | '#')).then_some(name)
}

/// The name of the block that begins with a line.
pub fn name(line: &str) -> Option<&str> {
    let line = line.trim();
    if line.len() > LONGEST || line.starts_with(['/', '*', '\'', '"', '}', ')', ']', '<']) {
        return None;
    }
    // A heading of Markdown.
    let heading = line.trim_start_matches('#');
    if heading.len() < line.len() && heading.starts_with(' ') {
        return Some(heading.trim()).filter(|name| !name.is_empty());
    }

    // It has brackets, and they are none of a function.
    let line = match line.strip_prefix("pub(").and_then(|rest| rest.split_once(')')) {
        Some((_, rest)) => rest.trim_start(),
        None => line,
    };
    let mut from = 0;
    for word in line.split_whitespace() {
        // Where it is in the line, as they are one after the other.
        let at = from + line.get(from..)?.find(word)?;
        from = at + word.len();
        let bare = word.split(['<', '(', '*']).next().unwrap_or(word);
        if NAMING.contains(&bare) {
            let mut rest = line.get(at + bare.len()..)?.trim_start_matches(['*', ' ']);
            if rest.starts_with('<') {
                rest = after_brackets(rest)?.trim_start();
            }
            // In Go what it belongs to comes first: func (s *Server) Run().
            if bare == "func" && rest.starts_with('(') {
                rest = rest.split_once(')')?.1.trim_start();
            }
            // An implementation of something is named by both.
            if bare == "impl" {
                let whole = rest.split(['{']).next()?.split(" where ").next()?.trim();
                return Some(whole).filter(|name| !name.is_empty());
            }
            let found = name_at(rest).filter(|name| !matches!(*name, "extends" | "implements"));
            if found.is_some() {
                return found;
            }
        }
        if word.contains(['(', '=', '{']) {
            break;
        }
    }

    // What stands before the first bracket.
    let (before, _) = line.split_once('(')?;
    let before = before.trim_end();
    if let Some((left, _)) = before.split_once('=') {
        // const name = (a) => {
        let name = left.split(':').next()?.split_whitespace().next_back()?;
        return name_at(name).filter(|found| found.len() == name.len());
    }
    // Without its types: load<T>(
    let before = match before.strip_suffix('>') {
        Some(_) => before.get(
            ..before.rfind([' ', '.']).map_or(0, |at| at + 1)
                + before.rsplit([' ', '.']).next()?.find('<')?,
        )?,
        None => before,
    };
    let start = before
        .char_indices()
        .rev()
        .take_while(|(_, char)| is_part(*char) || matches!(char, ':' | '~' | '#'))
        .last()
        .map(|(at, _)| at)?;
    let name = before.get(start..)?;
    // What is called is no beginning of it: a.load(, return load(
    let is_call = before.get(..start).is_some_and(|before| {
        before.ends_with('.') || before.split_whitespace().any(|word| NO_NAME.contains(&word))
    });
    let starts_well = name.starts_with(|char: char| !char.is_numeric() && char != ':');
    (starts_well && !is_call && !NO_NAME.contains(&name)).then_some(name)
}

/// What follows `<…>` at the start.
fn after_brackets(text: &str) -> Option<&str> {
    let mut depth = 0;
    for (at, char) in text.char_indices() {
        match char {
            '<' => depth += 1,
            '>' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return text.get(at + char.len_utf8()..);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_is_named_by_its_first_line() {
        for (line, expected) in [
            ("function load(a, b) {", Some("load")),
            ("export default async function* walk<T>(tree: T) {", Some("walk")),
            ("  const load = useCallback(async (a) => {", Some("load")),
            ("export const load: Loader = (a) => {", Some("load")),
            ("  private async load(a: string): Promise<void> {", Some("load")),
            ("  load<T>(a: T) {", Some("load")),
            ("  constructor(private a: A) {", Some("constructor")),
            ("export class Tree<T> extends Node<T> {", Some("Tree")),
            ("pub(crate) fn load<'a>(a: &'a str) -> usize {", Some("load")),
            ("impl<T: Copy> Tree<T> for List<T> where T: Eq {", Some("Tree<T> for List<T>")),
            ("mod tests {", Some("tests")),
            ("void Tree::load(int a) {", Some("Tree::load")),
            ("public static int Load(int a)", Some("Load")),
            ("def load(self, a):", Some("load")),
            ("func (s *Server) Run(a int) error {", Some("Run")),
            ("## How it works", Some("How it works")),
            ("if (a) {", None),
            ("} else if (load(a)) {", None),
            ("for (const a of b) {", None),
            ("a.forEach((b) => {", None),
            ("return load(a, {", None),
            ("switch(a) {", None),
            ("{", None),
            ("", None),
            ("// function load(", None),
        ] {
            assert_eq!(name(line), expected, "{line}");
        }
        assert_eq!(name(&format!("fn a({}) {{", "b, ".repeat(300))), None);
    }
}
