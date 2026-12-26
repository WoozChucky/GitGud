//! Which words are spelled wrong, as Windows knows it: in the texts for people,
//! where the browser checks them in the web interface.
//!
//! A field asks at every key and gets its answer at once, from what is known by
//! then. What is not goes to a thread of its own, which has the dictionaries;
//! once it has answered, the fields ask again. So an answer is always about a
//! word, never about a text that may have changed meanwhile.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use futures::channel::mpsc::{unbounded, UnboundedReceiver, UnboundedSender};
use futures::StreamExt as _;
use gpui::{App, Entity, EntityId, Global, SharedString, WeakEntity};
use gpui_base::input::{SpellChecker, TextareaState};

use crate::texts;

/// Longer texts, in bytes, were not typed here, and nobody looks through them
/// for a red line.
const LONGEST: usize = 20 * 1024;
/// So many are offered in the menu.
const GUESSES: usize = 5;
/// From so many words on, a text of which most are wrong is in a language that
/// nobody has a dictionary for.
const ENOUGH: usize = 8;
/// More words than this are forgotten all at once.
const MOST_WORDS: usize = 50_000;

/// One language.
pub trait Dictionary {
    fn script(&self) -> Script;
    fn is_right(&self, word: &str) -> bool;
    /// What was meant, the best first.
    fn guesses(&self, word: &str) -> Vec<String>;
    /// From now on it is right, in all programs.
    fn learn(&self, word: &str);
}

/// Letters that belong together. A dictionary says nothing about a word in
/// others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    Latin,
    Cyrillic,
    Greek,
    Hebrew,
    Arabic,
}

impl Script {
    fn of(char: char) -> Option<Self> {
        Some(match char {
            'a'..='z' | 'A'..='Z' | '\u{aa}' | '\u{ba}' | '\u{c0}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' => {
                Self::Latin
            }
            '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}' => Self::Greek,
            '\u{400}'..='\u{52f}' => Self::Cyrillic,
            '\u{590}'..='\u{5ff}' => Self::Hebrew,
            '\u{600}'..='\u{6ff}' => Self::Arabic,
            _ => return None,
        })
    }

    /// Of a whole word, if it is in one.
    fn of_word(word: &str) -> Option<Self> {
        let mut letters = word.chars().filter(|char| char.is_alphabetic()).map(Self::of);
        let first = letters.next()??;
        letters.all(|script| script == Some(first)).then_some(first)
    }

    /// Of a language, by its name such as `pt-PT`.
    fn of_language(tag: &str) -> Self {
        match tag.split('-').next().unwrap_or(tag) {
            "ru" | "uk" | "bg" | "be" | "mk" | "sr" | "kk" | "ky" | "mn" | "tg" | "tt" => Self::Cyrillic,
            "el" => Self::Greek,
            "he" => Self::Hebrew,
            "ar" | "fa" | "ur" => Self::Arabic,
            _ => Self::Latin,
        }
    }
}

fn is_foreign(words: usize, wrong: usize) -> bool {
    words >= ENOUGH && wrong * 2 > words
}

/// What the thread is asked.
pub enum Ask {
    Words(Vec<Box<str>>),
    Learn(Box<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The thread has it.
    Asked,
    Right,
    Wrong(Rc<[SharedString]>),
}

/// Words with what was meant, if they are wrong.
pub type Answers = Vec<(Box<str>, Option<Vec<String>>)>;

/// A word is wrong if no language has it. Without a language for its letters
/// nobody knows.
fn judge(word: &str, dictionaries: &[Box<dyn Dictionary>]) -> Option<Vec<String>> {
    let script = Script::of_word(word)?;
    let of_it = || dictionaries.iter().filter(|one| one.script() == script);
    if of_it().next().is_none() || of_it().any(|one| one.is_right(word)) {
        return None;
    }
    // The best of each language, then the second best.
    let all: Vec<_> = of_it().map(|one| one.guesses(word)).collect();
    let longest = all.iter().map(Vec::len).max().unwrap_or(0);
    let mut guesses: Vec<String> = Vec::new();
    for guess in (0..longest).flat_map(|n| all.iter().filter_map(move |one| one.get(n))) {
        if guesses.len() < GUESSES && !guesses.contains(guess) {
            guesses.push(guess.clone());
        }
    }
    Some(guesses)
}

/// What the thread does with a question.
pub fn answer(ask: Ask, dictionaries: &[Box<dyn Dictionary>]) -> Answers {
    match ask {
        Ask::Words(words) => words
            .into_iter()
            .map(|word| {
                let wrong = judge(&word, dictionaries);
                (word, wrong)
            })
            .collect(),
        Ask::Learn(word) => {
            let script = Script::of_word(&word);
            // One is enough for it to be right.
            if let Some(one) = dictionaries.iter().find(|one| Some(one.script()) == script) {
                one.learn(&word);
            }
            Vec::new()
        }
    }
}

pub struct Spelling {
    known: RefCell<HashMap<Box<str>, Verdict>>,
    asks: UnboundedSender<Ask>,
    fields: RefCell<Vec<WeakEntity<TextareaState>>>,
}

struct Shared(Rc<Spelling>);

impl Global for Shared {}

/// From now on fields are checked. `work` gets the questions and gives the
/// answers, on another thread. Without this nothing is checked, as in tests.
pub fn init(work: impl FnOnce(UnboundedReceiver<Ask>, UnboundedSender<Answers>, &mut App), cx: &mut App) {
    let (asks, questions) = unbounded();
    let (answers, mut all) = unbounded::<Answers>();
    work(questions, answers, cx);
    let spelling = Rc::new(Spelling { known: RefCell::default(), asks, fields: RefCell::default() });
    let of = Rc::downgrade(&spelling);
    cx.set_global(Shared(spelling));
    cx.spawn(async move |cx| {
        while let Some(answers) = all.next().await {
            let Some(spelling) = of.upgrade() else { break };
            cx.update(|cx| spelling.know(answers, cx));
        }
    })
    .detach();
}

impl Spelling {
    pub fn shared(cx: &App) -> Option<Rc<Self>> {
        cx.try_global::<Shared>().map(|shared| shared.0.clone())
    }

    /// Checks a field for as long as it is there.
    pub fn check(field: &Entity<TextareaState>, cx: &mut App) {
        let Some(spelling) = Self::shared(cx) else { return };
        spelling.fields.borrow_mut().push(field.downgrade());
        field.update(cx, |field, cx| field.set_spell_checker(Some(spelling), cx));
    }

    pub fn checks(&self, field: EntityId) -> bool {
        self.fields.borrow().iter().any(|one| one.entity_id() == field)
    }

    fn know(self: &Rc<Self>, answers: Answers, cx: &mut App) {
        let is_any_wrong = answers.iter().any(|(_, wrong)| wrong.is_some());
        let mut known = self.known.borrow_mut();
        for (word, wrong) in answers {
            // Learned while it was being looked up.
            if known.get(&word) == Some(&Verdict::Right) {
                continue;
            }
            let verdict = wrong.map_or(Verdict::Right, |guesses| {
                Verdict::Wrong(guesses.into_iter().map(SharedString::from).collect())
            });
            known.insert(word, verdict);
        }
        drop(known);
        // Whatever is right looks as it did before.
        if is_any_wrong {
            self.ask_again(cx);
        }
    }

    /// A field asks again when it is given its checker again.
    fn ask_again(self: &Rc<Self>, cx: &mut App) {
        self.fields.borrow_mut().retain(|field| field.upgrade().is_some());
        let fields = self.fields.borrow().clone();
        for field in fields {
            let _ = field.update(cx, |field, cx| field.set_spell_checker(Some(self.clone()), cx));
        }
    }

    /// The wrong word at a place of a text, with what was meant.
    pub fn wrong_at(&self, text: &str, at: usize) -> Option<(Range<usize>, Rc<[SharedString]>)> {
        if text.len() > LONGEST {
            return None;
        }
        let all = words(text);
        // Without a line under it the menu has nothing for it either.
        if self.is_foreign(text, &all) {
            return None;
        }
        let range = all.into_iter().find(|range| range.start <= at && at <= range.end)?;
        match self.known.borrow().get(key(text.get(range.clone())?).as_ref())? {
            Verdict::Wrong(guesses) => Some((range, guesses.clone())),
            Verdict::Asked | Verdict::Right => None,
        }
    }

    /// Whether more than half of the words are wrong.
    fn is_foreign(&self, text: &str, all: &[Range<usize>]) -> bool {
        let known = self.known.borrow();
        let is_wrong = |range: &&Range<usize>| {
            let word = key(text.get((*range).clone()).unwrap_or(""));
            matches!(known.get(word.as_ref()), Some(Verdict::Wrong(_)))
        };
        is_foreign(all.len(), all.iter().filter(is_wrong).count())
    }

    pub fn learn(self: &Rc<Self>, word: &str, cx: &mut App) {
        let word: Box<str> = key(word).as_ref().into();
        self.known.borrow_mut().insert(word.clone(), Verdict::Right);
        let _ = self.asks.unbounded_send(Ask::Learn(word));
        self.ask_again(cx);
    }
}

impl SpellChecker for Spelling {
    fn misspelled_words(&self, text: &str, _: &App) -> Vec<Range<usize>> {
        if text.len() > LONGEST {
            return Vec::new();
        }
        let mut known = self.known.borrow_mut();
        if known.len() > MOST_WORDS {
            known.clear();
        }
        let all = words(text);
        let count = all.len();
        let (mut wrong, mut unknown) = (Vec::new(), Vec::new());
        for range in all {
            let word = key(text.get(range.clone()).unwrap_or(""));
            match known.get(word.as_ref()) {
                Some(Verdict::Wrong(_)) => wrong.push(range),
                Some(Verdict::Asked | Verdict::Right) => {}
                None => {
                    let word: Box<str> = word.as_ref().into();
                    known.insert(word.clone(), Verdict::Asked);
                    unknown.push(word);
                }
            }
        }
        if !unknown.is_empty() {
            let _ = self.asks.unbounded_send(Ask::Words(unknown));
        }
        if is_foreign(count, wrong.len()) {
            wrong.clear();
        }
        wrong
    }

    // The menu is GitGud's, and does these two itself.

    fn guesses(&self, _: &str, _: &App) -> Vec<SharedString> {
        Vec::new()
    }

    fn learn(&self, _: &str, _: &mut App) {}
}

/// The browser has this in its own menu, so the shared language files do not.
pub fn learn_text(cx: &App) -> SharedString {
    match texts::locale(cx) {
        "es" => "Agregar al diccionario",
        "pt-PT" => "Adicionar ao dicionário",
        _ => "Add to dictionary",
    }
    .into()
}

// ---- which words are checked ----

/// Dictionaries have the plain apostrophe.
fn key(word: &str) -> std::borrow::Cow<'_, str> {
    match word.contains('\u{2019}') {
        true => word.replace('\u{2019}', "'").into(),
        false => word.into(),
    }
}

/// What a word of a language does not have in it, but a name in code, a path, an
/// address or a mention.
const OF_CODE: &[char] = &['_', '/', '\\', '.', '@', '#', '$', '=', '<', '>', '{', '}', '|'];

/// The words of a text that a dictionary can know.
fn words(text: &str) -> Vec<Range<usize>> {
    let code = code_in(text);
    let mut code = code.iter().peekable();
    let mut all = Vec::new();
    let mut from = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        let start = from;
        from += part.len();
        let part = part.trim_end();
        while code.next_if(|range| range.end <= start).is_some() {}
        if part.is_empty() || code.peek().is_some_and(|range| range.start < start + part.len()) {
            continue;
        }
        words_in(part, start, &mut all);
    }
    all
}

/// The words of what stands between two blanks.
fn words_in(part: &str, start: usize, all: &mut Vec<Range<usize>>) {
    // The end of a sentence is none of a name.
    let inside = part
        .trim_end_matches(|char: char| !char.is_alphanumeric() && (char == '.' || !OF_CODE.contains(&char)));
    let is_code = |char: char| char.is_numeric() || OF_CODE.contains(&char);
    if inside.contains(is_code) || inside.contains("::") || part.contains("()") {
        return;
    }
    let mut begin = None;
    let mut chars = part.char_indices().peekable();
    while let Some((at, char)) = chars.next() {
        let next = chars.peek().map(|(_, next)| *next);
        let is_in = char.is_alphabetic()
            || matches!(char, '\u{300}'..='\u{36f}')
            || (matches!(char, '\'' | '\u{2019}')
                && begin.is_some()
                && next.is_some_and(char::is_alphabetic));
        if is_in {
            begin.get_or_insert(at);
        }
        if let (Some(first), true) = (begin, !is_in || next.is_none()) {
            let end = if is_in { at + char.len_utf8() } else { at };
            if part.get(first..end).is_some_and(is_checked) {
                all.push(start + first..start + end);
            }
            begin = None;
        }
    }
}

/// Neither a single letter nor a name such as `HTML`, `useMemo` or `GitGud`.
fn is_checked(word: &str) -> bool {
    word.chars().nth(1).is_some() && !word.chars().skip(1).any(char::is_uppercase)
}

/// Where code is, between as many backticks before it as after it.
fn code_in(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut runs = Vec::new();
    let mut at = 0;
    while let Some(next) = bytes.get(at..).and_then(|rest| rest.iter().position(|byte| *byte == b'`')) {
        let start = at + next;
        let count =
            bytes.get(start..).map_or(1, |rest| rest.iter().take_while(|byte| **byte == b'`').count());
        at = start + count;
        runs.push(start..at);
    }
    // The next run of the same length, looked up from behind.
    let mut nearest: HashMap<usize, usize> = HashMap::new();
    let mut ends = vec![None; runs.len()];
    for (n, run) in runs.iter().enumerate().rev() {
        if let Some(end) = ends.get_mut(n) {
            *end = nearest.insert(run.len(), n);
        }
    }
    let mut all = Vec::new();
    let mut n = 0;
    while let Some(run) = runs.get(n) {
        match ends.get(n).copied().flatten().and_then(|end| Some((end, runs.get(end)?))) {
            Some((end, last)) => {
                all.push(run.start..last.end);
                n = end + 1;
            }
            None => n += 1,
        }
    }
    all
}

// ---- Windows ----

/// Answers with the dictionaries of Windows, on a thread of its own. They are
/// looked for when the first word is asked for.
pub fn windows(questions: UnboundedReceiver<Ask>, answers: UnboundedSender<Answers>, _: &mut App) {
    let work = move || {
        let mut dictionaries = None;
        // It ends with the program, or when nobody hears it any more.
        for ask in futures::executor::block_on_stream(questions) {
            let answered = answer(ask, dictionaries.get_or_insert_with(of_windows::all));
            if !answered.is_empty() && answers.unbounded_send(answered).is_err() {
                return;
            }
        }
    };
    // Without a thread nothing is checked.
    let _ = std::thread::Builder::new().name("spelling".into()).spawn(work);
}

mod of_windows {
    use windows::core::{HSTRING, PWSTR};
    use windows::System::UserProfile::GlobalizationPreferences;
    use windows::Win32::Foundation::S_OK;
    use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };

    use super::{Dictionary, Script, GUESSES};

    /// The languages that the user has in Windows, and English, as commits are
    /// mostly in it. Only those that Windows has a dictionary for.
    pub fn all() -> Vec<Box<dyn Dictionary>> {
        // SAFETY: this thread is ours, uses these objects alone, and ends only
        // with the program or after them.
        let factory: windows::core::Result<ISpellCheckerFactory> = unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)
        };
        let Ok(factory) = factory else { return Vec::new() };
        let mut tags: Vec<String> = GlobalizationPreferences::Languages()
            .map(|tags| tags.into_iter().map(|tag| tag.to_string()).collect())
            .unwrap_or_default();
        if !tags.iter().any(|tag| tag.starts_with("en")) {
            tags.push("en-US".into());
        }
        tags.iter()
            .filter_map(|tag| {
                let name = HSTRING::from(tag.as_str());
                // SAFETY: `name` lives until both have returned.
                let checker = unsafe {
                    let is_there = factory.IsSupported(&name).is_ok_and(|is_there| is_there.as_bool());
                    is_there.then(|| factory.CreateSpellChecker(&name).ok())??
                };
                Some(Box::new(Language { checker, script: Script::of_language(tag) }) as Box<dyn Dictionary>)
            })
            .collect()
    }

    struct Language {
        checker: ISpellChecker,
        script: Script,
    }

    impl Dictionary for Language {
        fn script(&self) -> Script {
            self.script
        }

        fn is_right(&self, word: &str) -> bool {
            let word = HSTRING::from(word);
            // SAFETY: `word` lives until the call has returned, and `first` is
            // where the one mistake asked for can go.
            unsafe {
                let Ok(errors) = self.checker.Check(&word) else { return true };
                let mut first = None;
                errors.Next(&mut first) != S_OK
            }
        }

        fn guesses(&self, word: &str) -> Vec<String> {
            let word = HSTRING::from(word);
            let mut all = Vec::new();
            // SAFETY: as above. Each text is ours once it was given, and is freed
            // after it was copied.
            unsafe {
                let Ok(guesses) = self.checker.Suggest(&word) else { return all };
                let mut one = [PWSTR::null()];
                while all.len() < GUESSES && guesses.Next(&mut one, None) == S_OK {
                    let [text] = one;
                    if text.is_null() {
                        break;
                    }
                    all.extend(text.to_string().ok());
                    CoTaskMemFree(Some(text.as_ptr().cast()));
                    one = [PWSTR::null()];
                }
            }
            all
        }

        fn learn(&self, word: &str) {
            // SAFETY: the text lives until the call has returned.
            let _ = unsafe { self.checker.Add(&HSTRING::from(word)) };
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use gpui::{prelude::*, px, size, Context, TestAppContext, Window, WindowHandle};
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::ui::TextArea;

    /// Knows a few words, and as guesses has those that begin alike.
    struct Few(Script, Vec<&'static str>, Arc<Mutex<Vec<String>>>);

    impl Dictionary for Few {
        fn script(&self) -> Script {
            self.0
        }
        fn is_right(&self, word: &str) -> bool {
            self.1.contains(&word.to_lowercase().as_str())
        }
        fn guesses(&self, word: &str) -> Vec<String> {
            let start = word.chars().next();
            self.1.iter().filter(|one| one.chars().next() == start).map(|one| (*one).to_owned()).collect()
        }
        fn learn(&self, word: &str) {
            self.2.lock().unwrap().push(word.to_owned());
        }
    }

    fn few(words: &str) -> Box<dyn Dictionary> {
        let words: &'static str = words.to_owned().leak();
        Box::new(Few(Script::Latin, words.split(' ').collect(), Arc::default()))
    }

    struct Holder(Entity<TextArea>);

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            gpui::div().size_full().child(self.0.clone())
        }
    }

    struct Set {
        window: WindowHandle<Holder>,
        learned: Arc<Mutex<Vec<String>>>,
        asked: Arc<Mutex<Vec<String>>>,
    }

    /// A field with English and Portuguese, or without any dictionary.
    fn set(has_any: bool, cx: &mut TestAppContext) -> Set {
        let (learned, asked) = (Arc::<Mutex<Vec<String>>>::default(), Arc::<Mutex<Vec<String>>>::default());
        let (of_test, seen) = (learned.clone(), asked.clone());
        cx.update(|cx| {
            crate::theme::init(cx);
            crate::texts::init(Some("en"), cx);
            crate::ui::init(cx);
            init(
                move |mut questions, answers, cx| {
                    let work = async move {
                        while let Some(ask) = questions.next().await {
                            if let Ask::Words(words) = &ask {
                                seen.lock().unwrap().extend(words.iter().map(|word| word.to_string()));
                            }
                            let english = vec!["the", "wrong", "word", "is", "write", "don't"];
                            let all: Vec<Box<dyn Dictionary>> = match has_any {
                                true => vec![
                                    Box::new(Few(Script::Latin, english, of_test.clone())),
                                    few("a palavra está errada word worda"),
                                ],
                                false => Vec::new(),
                            };
                            let _ = answers.unbounded_send(answer(ask, &all));
                        }
                    };
                    cx.background_executor().spawn(work).detach();
                },
                cx,
            );
        });
        let window = cx.open_window(size(px(400.), px(200.)), |window, cx| {
            let area = cx.new(|cx| TextArea::new("Text", window, cx).spelled(cx));
            Holder(area)
        });
        cx.run_until_parked();
        Set { window, learned, asked }
    }

    impl Set {
        fn with<R>(
            &self,
            cx: &mut TestAppContext,
            act: impl FnOnce(&Entity<TextareaState>, &mut Window, &mut App) -> R,
        ) -> R {
            let given = cx
                .update_window(self.window.into(), |view, window, cx| {
                    let area = view.downcast::<Holder>().unwrap().read(cx).0.clone();
                    let state = area.read(cx).state().clone();
                    let given = act(&state, window, cx);
                    window.render_frame(cx);
                    given
                })
                .unwrap();
            cx.run_until_parked();
            given
        }

        fn write(&self, text: &str, cx: &mut TestAppContext) {
            let text = text.to_owned();
            self.with(cx, |field, window, cx| {
                field.update(cx, |field, cx| field.set_value(text, window, cx));
            });
        }

        /// The words that have a line under them.
        fn marked(&self, cx: &mut TestAppContext) -> Vec<String> {
            self.with(cx, |field, _, cx| {
                let text = field.read(cx).value();
                let wrong = Spelling::shared(cx).unwrap().misspelled_words(&text, cx);
                wrong.into_iter().map(|range| text[range].to_owned()).collect()
            })
        }
    }

    #[gpui_kit::test]
    fn what_is_learned_is_right_at_once(cx: &mut TestAppContext) {
        let set = set(true, cx);
        set.write("The wrogn word", cx);
        assert_eq!(set.marked(cx), ["wrogn"]);
        set.with(cx, |field, _, cx| {
            let spelling = Spelling::shared(cx).unwrap();
            assert!(spelling.checks(field.entity_id()));
            let (range, guesses) = spelling.wrong_at("The wrogn word", 6).unwrap();
            // The best of each language first.
            assert_eq!((range, guesses.join(" ")), (4..9, "wrong word worda write".into()));
            spelling.learn("wrogn", cx);
        });
        assert_eq!(set.marked(cx), [""; 0]);
        assert_eq!(*set.learned.lock().unwrap(), ["wrogn"]);
    }

    #[test]
    fn names_from_code_are_left_alone() {
        let found = |text: &str| -> Vec<String> {
            words(text).into_iter().map(|range| text[range].to_owned()).collect()
        };
        assert_eq!(
            found("Fix the thing, don\u{2019}t (really) \"wait\"."),
            ["Fix", "the", "thing", "don\u{2019}t", "really", "wait"]
        );
        assert_eq!(found("guarda-chuva é a\u{301}gua"), ["guarda", "chuva", "a\u{301}gua"]);
        for none in [
            "load_all",
            "src/main",
            "C:\\dir",
            "main.rs",
            "@somebody",
            "#12",
            "v2",
            "sha256sum",
            "useMemo",
            "HTML",
            "GitGud",
            "`wrogn`",
            "`git wrogn it`",
            "```\nwrogn\nwrogn\n```",
            "a",
            "Vec::new",
            "memo()",
            "<div>",
            "e.g.",
            ".gitignore",
            "https://example.com/wrogn",
            "2 + 3 = 5",
            "",
            "...",
        ] {
            assert_eq!(found(none), [""; 0], "{none}");
        }
        // A backtick alone begins nothing, and one more is something else.
        assert_eq!(found("its ``wrogn` here`` now ` then"), ["its", "now", "then"]);
        assert_eq!(found("one `two three"), ["one", "two", "three"]);
    }

    #[gpui_kit::test]
    fn a_word_right_in_one_language_is_right(cx: &mut TestAppContext) {
        let set = set(true, cx);
        set.write("The palavra errada wrogn привет 漢字", cx);
        // Nobody here knows Russian.
        assert_eq!(set.marked(cx), ["wrogn"]);
    }

    #[gpui_kit::test]
    fn a_long_text_is_not_checked_and_stays_quick(cx: &mut TestAppContext) {
        let set = set(true, cx);
        let long = "wrogn ".repeat(LONGEST / 6 + 1);
        set.write(&long, cx);
        assert_eq!((set.marked(cx).len(), set.asked.lock().unwrap().len()), (0, 0));
        // The longest that is, with every second word wrong.
        let long: String = (0..)
            .map(|n: u32| {
                let letter = |n: u32| char::from(b'a' + (n % 26) as u8);
                let odd = format!("{}{}{}x ", letter(n), letter(n / 26), letter(n / 676));
                if n.is_multiple_of(2) {
                    odd
                } else {
                    "word ".to_owned()
                }
            })
            .take(LONGEST / 5)
            .collect();
        set.write(&long, cx);
        let spelling = cx.update(|cx| Spelling::shared(cx).unwrap());
        let best = Cell::new(std::time::Duration::MAX);
        cx.update(|cx| {
            for _ in 0..10 {
                let start = Instant::now();
                assert_eq!(spelling.misspelled_words(&long, cx).len(), LONGEST / 10);
                best.set(best.get().min(start.elapsed()));
            }
        });
        println!("20 KB looked through in {:?}", best.get());
        assert!(best.get().as_millis() < 50, "{:?} without optimization", best.get());
    }

    #[gpui_kit::test]
    fn a_text_in_a_language_without_a_dictionary_stays_clean(cx: &mut TestAppContext) {
        let set = set(true, cx);
        // Seven words are too few to know.
        set.write("the word is wrogn eins zwei drei", cx);
        assert_eq!(set.marked(cx), ["wrogn", "eins", "zwei", "drei"]);
        // Four of eight are half of them, and five of nine are more.
        set.write("the word is wrong eins zwei drei vier", cx);
        assert_eq!(set.marked(cx), ["eins", "zwei", "drei", "vier"]);
        let foreign = "the word is wrong eins zwei drei vier wrogn";
        set.write(foreign, cx);
        assert_eq!(set.marked(cx), [""; 0]);
        set.with(cx, |_, _, cx| {
            let spelling = Spelling::shared(cx).unwrap();
            assert!(spelling.wrong_at(foreign, 20).is_none(), "and the menu has nothing for them");
        });
        // With more that is right they are back.
        set.write(&format!("{foreign} the word"), cx);
        assert_eq!(set.marked(cx).len(), 5);
    }

    #[gpui_kit::test]
    fn without_dictionaries_nothing_happens(cx: &mut TestAppContext) {
        let set = set(false, cx);
        set.write("The wrogn word", cx);
        assert_eq!(set.marked(cx), [""; 0]);
    }

    #[gpui_kit::test]
    fn an_answer_for_an_older_text_is_not_drawn(cx: &mut TestAppContext) {
        let set = set(true, cx);
        cx.update_window(set.window.into(), |view, window, cx| {
            let area = view.downcast::<Holder>().unwrap().read(cx).0.clone();
            let field = area.read(cx).state().clone();
            field.update(cx, |field, cx| field.set_value("wrogn", window, cx));
            window.render_frame(cx);
            // Before anybody has answered.
            field.update(cx, |field, cx| field.set_value("a word", window, cx));
        })
        .unwrap();
        cx.run_until_parked();
        assert!(set.asked.lock().unwrap().contains(&"wrogn".to_owned()));
        assert_eq!(set.marked(cx), [""; 0]);
        // It is known by now, and marked at once where it is.
        set.with(cx, |_, _, cx| {
            assert_eq!(Spelling::shared(cx).unwrap().misspelled_words("is it wrogn", cx).len(), 1);
        });
    }

    /// `cargo test -p gitgud-native --lib windows_knows -- --ignored --nocapture`.
    /// It only asks, and adds nothing to the dictionary of the user.
    #[test]
    #[ignore = "asks the dictionaries of this Windows"]
    fn windows_knows_words() {
        std::thread::spawn(|| {
            let start = Instant::now();
            let all = of_windows::all();
            println!("{} dictionaries in {:?}", all.len(), start.elapsed());
            assert!(!all.is_empty(), "this Windows has none");
            let start = Instant::now();
            for word in ["the", "word", "Commit", "don't"] {
                assert_eq!(judge(word, &all), None, "{word}");
            }
            println!("four right ones in {:?}", start.elapsed());
            let start = Instant::now();
            let guesses = judge("wrogn", &all).unwrap();
            println!("{guesses:?} in {:?}", start.elapsed());
            assert!(guesses.contains(&"wrong".to_owned()) && guesses.len() <= GUESSES);
            // As when a word is typed: each part of it is asked for.
            let start = Instant::now();
            let parts = ["desc", "descr", "descri", "descrip", "descript", "descripti", "descriptio"];
            let wrong = parts.iter().filter(|part| judge(part, &all).is_some()).count();
            println!("{wrong} parts of a word in {:?}", start.elapsed());
        })
        .join()
        .unwrap();
    }
}
