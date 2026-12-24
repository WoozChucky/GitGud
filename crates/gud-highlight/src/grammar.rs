//! Monarch, the language in which Monaco's grammars are written: how a grammar
//! is compiled and how it takes a line apart.
//!
//! Follows `monarchCompile.js`, `monarchCommon.js` and `monarchLexer.js` in
//! `editor/standalone/common/monarch` of Monaco (MIT, Copyright (c) Microsoft
//! Corporation), including what looks odd there: both interfaces have to agree.
//! What no grammar uses (`goBack`, `includeLF`) is refused when compiling, so
//! that a new version of Monaco cannot bring it unnoticed.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::json::Json;
use crate::languages::LanguageId;
use crate::regex::{escape, Flags, Groups, Pattern};
use crate::state::{At, Embedded, Resume, Stack, State};
use crate::theme::{style_of, Style};

/// Languages inside languages: a script in a page in a fence in Markdown is
/// three. Deeper ones are plain.
const MAX_EMBEDDED: usize = 6;
/// Patterns with a part of the text in them, such as the end of a raw string,
/// that are kept for the next line.
const MAX_DYNAMIC: usize = 32;
/// Time for one line, after which it is plain. Real lines take well under a
/// millisecond. Compiling what the grammar brings does not count, see
/// [`Budget::free`]. The tests in this file must not depend on what else runs.
const TIME_LIMIT: Duration = Duration::from_millis(if cfg!(any(debug_assertions, test)) { 500 } else { 35 });
/// The clock counts only after this many bytes were offered to patterns, which
/// lines of ordinary length never reach. A computer that is busy elsewhere must
/// not take their colours away.
const WORK_BEFORE_CLOCK: usize = 1024 * 1024;
const WORK_BETWEEN_LOOKS: usize = 128 * 1024;

/// Why a line has no tokens. Monaco throws in most of these cases, and shows
/// the line plain as well.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Fault(pub &'static str);

type Step<T> = Result<T, Fault>;

#[derive(Debug)]
pub(crate) struct Grammar {
    flags: Flags,
    /// Added to each token's name.
    postfix: String,
    /// The texts among the attributes, for `$@name`.
    texts: HashMap<String, String>,
    brackets: Vec<Bracket>,
    states: HashMap<String, usize>,
    rules: Vec<Vec<Arc<Rule>>>,
    start: Stack,
    /// For text that no rule matches, and cases of which none does.
    default: Action,
    dynamic: Mutex<Vec<(String, Arc<Pattern>)>>,
}

#[derive(Debug)]
struct Bracket {
    open: String,
    close: String,
    token: String,
}

#[derive(Debug)]
struct Rule {
    at_start: bool,
    matcher: Matcher,
    /// The same without the anchor, if the rule can end an embedded language.
    leaves: Option<Matcher>,
    /// Whether anybody asks for the groups.
    groups: bool,
    /// See [`starts_with_word`].
    word: bool,
    action: Action,
}

#[derive(Debug)]
enum Matcher {
    Fixed(Pattern),
    /// With `$S1` and the like, which are parts of the state's name.
    OfState(String),
}

#[derive(Debug)]
enum Action {
    Token(Box<TokenAction>),
    /// One for each group of the pattern.
    Groups(Vec<Action>),
    Cases(Vec<(Guard, Action)>),
}

#[derive(Debug)]
struct TokenAction {
    out: Out,
    next: Next,
    switch_to: Option<Target>,
    embed: Embed,
}

#[derive(Debug)]
enum Out {
    Named(Name),
    /// Named after the bracket that matched, in the order of the grammar's list.
    Bracket(Vec<Name>),
    /// Nothing: the text is matched again in the new state.
    Again,
    /// With parts of the text in it.
    Template(String),
}

#[derive(Debug)]
struct Name {
    text: String,
    style: Style,
}

#[derive(Debug)]
enum Next {
    Stay,
    Push,
    Pop,
    PopAll,
    To(Target),
}

#[derive(Debug)]
enum Target {
    State(Arc<str>, usize),
    Template(String),
}

#[derive(Debug)]
enum Embed {
    Stay,
    Leave,
    Enter(String),
}

#[derive(Debug)]
struct Guard {
    subject: Subject,
    test: Test,
}

#[derive(Debug)]
enum Subject {
    Matched,
    Group(usize),
    State(usize),
}

#[derive(Debug)]
enum Test {
    Always,
    AtEnd,
    In(HashSet<String>, bool),
    Matches(Pattern, bool),
    MatchesTemplate(String),
    Is(String, bool),
    IsTemplate(String, bool),
}

/// Receives the tokens of a line.
pub(crate) trait Sink {
    /// `language` is `None` for one that has no colours.
    fn token(&mut self, start: usize, name: &str, style: Style, language: Option<LanguageId>);
    /// The next token starts anew, even if it is the same as the last one.
    fn part(&mut self);
}

// --- Compiling ---

/// The digits `\d\d?` at the beginning, and what follows.
fn number(text: &str) -> Option<(usize, &str)> {
    let digits = text.bytes().take(2).take_while(u8::is_ascii_digit).count();
    let (digits, rest) = text.split_at_checked(digits)?;
    Some((digits.parse().ok()?, rest))
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

struct Compiler<'a> {
    source: &'a serde_json::Map<String, Value>,
    grammar: Grammar,
    /// By state and position, so that included rules are compiled once.
    done: HashMap<(String, usize), Arc<Rule>>,
}

impl Grammar {
    pub fn new(source: &str) -> Result<Grammar, String> {
        let source: Value = serde_json::from_str(source).map_err(|error| error.to_string())?;
        let source = source.as_object().ok_or("not an object")?;
        let on = |name: &str| source.get(name).and_then(Value::as_bool).unwrap_or(false);
        if on("includeLF") {
            return Err("includeLF is not supported".into());
        }
        let flags = Flags { ignore_case: on("ignoreCase"), unicode: on("unicode") };
        let text = |name: &str| source.get(name).and_then(Value::as_str).map(str::to_string);
        let postfix = text("tokenPostfix").ok_or("no tokenPostfix")?;
        let tokenizer = source.get("tokenizer").and_then(Value::as_array).ok_or("no tokenizer")?;
        let mut states = HashMap::new();
        let mut lists = Vec::new();
        for (at, state) in tokenizer.iter().enumerate() {
            let name = state.get(0).and_then(Value::as_str).ok_or("a state without a name")?;
            states.insert(name.to_string(), at);
            lists.push((
                name.to_string(),
                state.get(1).and_then(Value::as_array).ok_or("a state without rules")?,
            ));
        }
        let start: Arc<str> = text("start").ok_or("no start")?.into();
        let mut grammar = Grammar {
            flags,
            postfix,
            texts: source
                .iter()
                .filter_map(|(name, value)| Some((name.clone(), value.as_str()?.to_string())))
                .collect(),
            brackets: Vec::new(),
            start: Stack::new(start.clone(), *states.get(&*start).ok_or("start is no state")?),
            states,
            rules: Vec::new(),
            default: Action::Cases(Vec::new()),
            dynamic: Mutex::default(),
        };
        grammar.add_brackets(source.get("brackets"))?;
        grammar.default = grammar.plain_action(&text("defaultToken").unwrap_or("source".into()));
        let mut compiler = Compiler { source, grammar, done: HashMap::new() };
        for (name, rules) in lists {
            let mut out = Vec::new();
            compiler.rules(&name, rules, &mut out, 0)?;
            compiler.grammar.rules.push(out);
        }
        Ok(compiler.grammar)
    }

    /// Compiles every pattern, for the tests: a mistake in one would only show
    /// where it is used.
    #[cfg(test)]
    pub fn check(&self) -> Result<(), String> {
        fn check(action: &Action) -> Result<(), String> {
            match action {
                Action::Token(_) => Ok(()),
                Action::Groups(actions) => actions.iter().try_for_each(check),
                Action::Cases(cases) => cases.iter().try_for_each(|(guard, action)| {
                    if let Test::Matches(pattern, _) = &guard.test {
                        pattern.check()?;
                    }
                    check(action)
                }),
            }
        }
        for rule in self.rules.iter().flatten() {
            for matcher in std::iter::once(&rule.matcher).chain(&rule.leaves) {
                match matcher {
                    Matcher::Fixed(pattern) => pattern.check()?,
                    Matcher::OfState(source) => {
                        Pattern::new(self.with_state(source, "a.b(c"), self.flags).check()?
                    }
                }
            }
            check(&rule.action)?;
        }
        Ok(())
    }

    /// Whether patterns see characters instead of their UTF-16 halves.
    pub fn whole_characters(&self) -> bool {
        self.flags.unicode
    }

    fn fold(&self, text: &str) -> String {
        if self.flags.ignore_case {
            text.to_lowercase()
        } else {
            text.to_string()
        }
    }

    fn add_brackets(&mut self, source: Option<&Value>) -> Result<(), String> {
        let default = serde_json::json!([
            ["{", "}", "delimiter.curly"],
            ["[", "]", "delimiter.square"],
            ["(", ")", "delimiter.parenthesis"],
            ["<", ">", "delimiter.angle"]
        ]);
        for bracket in source.unwrap_or(&default).as_array().ok_or("brackets are no list")? {
            let part = |at: usize, name: &str| {
                let value = bracket.get(at).or_else(|| bracket.get(name));
                value.and_then(Value::as_str).ok_or(format!("a bracket without {name}"))
            };
            let bracket = Bracket {
                open: self.fold(part(0, "open")?),
                close: self.fold(part(1, "close")?),
                token: part(2, "token")?.to_string() + &self.postfix,
            };
            self.brackets.push(bracket);
        }
        Ok(())
    }

    /// The rules of a state: its own, or those of the longest beginning of its
    /// name up to a dot.
    fn rules_of(&self, state: &str) -> Option<usize> {
        let mut name = state;
        loop {
            if let Some(&rules) = self.states.get(name) {
                return Some(rules);
            }
            name = name.get(..name.rfind('.')?)?;
        }
    }

    fn name(&self, token: &str) -> Name {
        named(if token.is_empty() { String::new() } else { format!("{token}{}", self.postfix) })
    }

    /// The meaning of a token's text once nothing is left to fill in.
    fn out(&self, token: &str) -> Out {
        if token == "@rematch" {
            Out::Again
        } else if let Some(rest) = token.strip_prefix("@brackets") {
            Out::Bracket(
                self.brackets.iter().map(|bracket| named(format!("{}{rest}", bracket.token))).collect(),
            )
        } else {
            Out::Named(self.name(token))
        }
    }

    fn plain_action(&self, token: &str) -> Action {
        let out = self.out(token);
        Action::Token(Box::new(TokenAction { out, next: Next::Stay, switch_to: None, embed: Embed::Stay }))
    }

    fn target(&self, name: &str) -> Result<Target, String> {
        let name = name.strip_prefix('@').unwrap_or(name);
        if name.contains('$') {
            return Ok(Target::Template(name.to_string()));
        }
        let rules = self.rules_of(name).ok_or(format!("the state {name} is not defined"))?;
        Ok(Target::State(name.into(), rules))
    }
}

fn named(text: String) -> Name {
    // Monaco makes class names of them.
    let text = if text.contains(['&', '<', '>', '\'', '"', '_']) {
        text.replace(['&', '<', '>', '\'', '"', '_'], "-")
    } else {
        text
    };
    Name { style: style_of(&text), text }
}

/// A pattern as text: written as such or as a regular expression.
fn pattern_text(value: &Value) -> Option<&str> {
    value.as_str().or_else(|| value.get("regex")?.as_str())
}

impl Compiler<'_> {
    fn rules(
        &mut self,
        state: &str,
        rules: &[Value],
        out: &mut Vec<Arc<Rule>>,
        depth: usize,
    ) -> Result<(), String> {
        if depth > 20 {
            return Err(format!("{state} includes itself"));
        }
        for (at, rule) in rules.iter().enumerate() {
            if let Some(include) = rule.get("include") {
                let name = include.as_str().ok_or("an include that is no text")?;
                let name = name.strip_prefix('@').unwrap_or(name);
                let tokenizer = self.source.get("tokenizer").and_then(Value::as_array);
                let found = tokenizer
                    .and_then(|states| states.iter().find(|state| state.get(0).is_some_and(|it| it == name)));
                let included = found
                    .and_then(|state| state.get(1)?.as_array())
                    .ok_or(format!("{name} is not defined"))?;
                self.rules(name, included, out, depth + 1)?;
                continue;
            }
            let key = (state.to_string(), at);
            if let Some(rule) = self.done.get(&key) {
                out.push(rule.clone());
                continue;
            }
            let rule = Arc::new(self.rule(rule).map_err(|reason| format!("{state}: {reason}"))?);
            self.done.insert(key, rule.clone());
            out.push(rule);
        }
        Ok(())
    }

    fn rule(&self, rule: &Value) -> Result<Rule, String> {
        let (pattern, action) = match rule.as_array().map(Vec::as_slice) {
            Some([pattern]) => (pattern, self.action(None, None)?),
            Some([pattern, action]) => (pattern, self.action(Some(action), None)?),
            Some([pattern, action, next]) => (pattern, self.action(Some(action), Some(next))?),
            Some(_) => return Err("a rule with too many parts".into()),
            None => {
                (rule.get("regex").ok_or("a rule without a pattern")?, self.action(rule.get("action"), None)?)
            }
        };
        let source = pattern_text(pattern).ok_or("a pattern that is no text")?;
        let (at_start, source) = source.strip_prefix('^').map_or((false, source), |rest| (true, rest));
        let source = self.expand(source)?;
        let matcher = |source: String| {
            if source.contains("$S") || source.contains("$s") {
                Matcher::OfState(source)
            } else {
                Matcher::Fixed(Pattern::new(source, self.grammar.flags))
            }
        };
        Ok(Rule {
            at_start,
            leaves: leaves(&action).then(|| matcher(source.clone())),
            matcher: matcher(format!("^(?:{source})")),
            groups: needs_groups(&action),
            word: starts_with_word(&source),
            action,
        })
    }

    /// Fills in `@name`, up to five levels deep.
    fn expand(&self, source: &str) -> Result<String, String> {
        let mut text = source.replace("@@", "\u{1}");
        for _ in 0..5 {
            let mut out = String::with_capacity(text.len());
            let mut rest = text.as_str();
            let mut changed = false;
            while let Some((before, after)) = rest.split_once('@') {
                out.push_str(before);
                let (name, after) = after.split_at(after.find(|c| !is_word(c)).unwrap_or(after.len()));
                rest = after;
                if name.is_empty() {
                    out.push('@');
                    continue;
                }
                changed = true;
                let value =
                    self.source.get(name).and_then(pattern_text).ok_or(format!("@{name} is not defined"))?;
                if !value.is_empty() {
                    out.push_str("(?:");
                    out.push_str(value);
                    out.push(')');
                }
            }
            out.push_str(rest);
            text = out;
            if !changed {
                break;
            }
        }
        Ok(text.replace('\u{1}', "@"))
    }

    /// `next` is the third part of a rule.
    fn action(&self, action: Option<&Value>, next: Option<&Value>) -> Result<Action, String> {
        let grammar = &self.grammar;
        let next = next.map(|next| next.as_str().ok_or("a next state that is no text")).transpose()?;
        let action = match action {
            None | Some(Value::Null) if next.is_none() => return Ok(grammar.plain_action("")),
            None | Some(Value::Null) => return Err("a next state without an action".into()),
            Some(action) => action,
        };
        if let Some(token) = action.as_str() {
            let Some(next) = next else { return Ok(grammar.plain_action(token)) };
            return self.token_action(token, Some(next), action);
        }
        if let Some(actions) = action.as_array() {
            // A next state after such a list has no effect in Monaco either.
            return Ok(Action::Groups(
                actions.iter().map(|it| self.action(Some(it), None)).collect::<Result<_, _>>()?,
            ));
        }
        if let Some(token) = action.get("token") {
            let token = token.as_str().ok_or("a token that is no text")?;
            let next = next.or_else(|| action.get("next").and_then(Value::as_str));
            return self.token_action(token, next, action);
        }
        let cases =
            action.get("cases").and_then(Value::as_array).ok_or(format!("an action like {action}"))?;
        let case = |case: &Value| {
            let guard = case.get(0).and_then(Value::as_str).ok_or("a case without a guard")?;
            Ok((self.guard(guard)?, self.action(case.get(1), None)?))
        };
        Ok(Action::Cases(cases.iter().map(case).collect::<Result<_, String>>()?))
    }

    fn token_action(&self, token: &str, next: Option<&str>, action: &Value) -> Result<Action, String> {
        for unsupported in ["goBack", "transform"] {
            if action.get(unsupported).is_some() {
                return Err(format!("{unsupported} is not supported"));
            }
        }
        let text = |name: &str| action.get(name).and_then(Value::as_str);
        let grammar = &self.grammar;
        Ok(Action::Token(Box::new(TokenAction {
            out: if token.contains('$') { Out::Template(token.to_string()) } else { grammar.out(token) },
            next: match next {
                None | Some("") => Next::Stay,
                Some("@push") => Next::Push,
                Some("@pop") => Next::Pop,
                Some("@popall") => Next::PopAll,
                Some(name) => Next::To(grammar.target(name)?),
            },
            switch_to: text("switchTo")
                .filter(|name| !name.is_empty())
                .map(|name| grammar.target(name))
                .transpose()?,
            embed: match text("nextEmbedded") {
                None | Some("") => Embed::Stay,
                Some("@pop") => Embed::Leave,
                Some(name) => Embed::Enter(name.to_string()),
            },
        })))
    }

    fn guard(&self, guard: &str) -> Result<Guard, String> {
        let always = |test| Guard { subject: Subject::Matched, test };
        match guard {
            "@default" | "@" | "" => return Ok(always(Test::Always)),
            "@eos" => return Ok(always(Test::AtEnd)),
            _ => {}
        }
        let mut subject = Subject::Matched;
        let mut test = guard;
        if let Some(rest) = guard.strip_prefix('$') {
            if let Some(rest) = rest.strip_prefix('#') {
                test = rest;
            } else if let Some((group, rest)) = number(rest) {
                (subject, test) = (Subject::Group(group), rest);
            } else if let Some((part, rest)) = rest.strip_prefix(['s', 'S']).and_then(number) {
                (subject, test) = (Subject::State(part), rest);
            }
        }
        let (kind, text) = if test.is_empty() {
            ("!=", "")
        } else if test.chars().all(is_word) {
            ("==", test)
        } else {
            let kinds = ["@", "!@", "~", "!~", "==", "!="];
            kinds.iter().find_map(|kind| Some((*kind, test.strip_prefix(kind)?))).unwrap_or(("~", test))
        };
        let grammar = &self.grammar;
        let wanted = !kind.starts_with('!');
        let test = match kind {
            "~" | "!~" if text.chars().all(|c| is_word(c) || c == '|') => {
                Test::In(text.split('|').map(|word| grammar.fold(word)).collect(), wanted)
            }
            "@" | "!@" => {
                let words =
                    self.source.get(text).and_then(Value::as_array).ok_or(format!("no list {text}"))?;
                let words =
                    words.iter().map(|word| Some(grammar.fold(word.as_str()?))).collect::<Option<_>>();
                Test::In(words.ok_or(format!("{text} has more than words"))?, wanted)
            }
            // Monaco forgets the `!` once there is a dollar sign.
            "~" | "!~" if text.contains('$') => Test::MatchesTemplate(self.expand(&format!("^{text}$"))?),
            "~" | "!~" => {
                Test::Matches(Pattern::new(self.expand(&format!("^{text}$"))?, grammar.flags), wanted)
            }
            _ if text.contains('$') => Test::IsTemplate(grammar.fold(text), wanted),
            _ => Test::Is(grammar.fold(text), wanted),
        };
        Ok(Guard { subject, test })
    }
}

/// Whether the action, or the direct result of one of its cases, ends an
/// embedded language.
fn leaves(action: &Action) -> bool {
    match action {
        Action::Token(token) => matches!(token.embed, Embed::Leave),
        Action::Groups(_) => false,
        Action::Cases(cases) => cases.iter().any(|(_, action)| leaves(action)),
    }
}

/// Whether the pattern is `\w+` and something after it. Where that fails, it
/// fails at every later place in the same word too: a match there could begin
/// with the letters before it as well. Without this, a rule like the one for
/// `key =` in INI files reads a long word again from each of its letters.
fn starts_with_word(source: &str) -> bool {
    let rest = source.trim_start_matches("(?:").trim_start_matches(['(', '^']);
    // With a choice, or a group that repeats, there may be another beginning.
    let other = ["|", ")*", ")+", ")?", "){", "$S", "$s"];
    rest.strip_prefix(r"\w+").is_some_and(|rest| !other.iter().any(|it| rest.contains(it)))
}

fn needs_groups(action: &Action) -> bool {
    let template = |target: &Target| matches!(target, Target::Template(_));
    match action {
        Action::Token(token) => {
            matches!(token.out, Out::Template(_))
                || matches!(&token.next, Next::To(target) if template(target))
                || token.switch_to.as_ref().is_some_and(template)
                || matches!(&token.embed, Embed::Enter(name) if name.contains('$'))
        }
        Action::Groups(_) => true,
        Action::Cases(cases) => cases.iter().any(|(guard, action)| {
            matches!(guard.subject, Subject::Group(_))
                || matches!(guard.test, Test::IsTemplate(..) | Test::MatchesTemplate(_))
                || needs_groups(action)
        }),
    }
}

// --- Taking a line apart ---

/// Keeps one line from taking for ever.
pub(crate) struct Budget {
    began: Instant,
    /// Rules may go in circles without getting on.
    steps: usize,
    work: usize,
    look_at: usize,
}

impl Budget {
    pub fn new(line: &str) -> Budget {
        Budget { began: Instant::now(), steps: 16 * (line.len() + 64), work: 0, look_at: WORK_BEFORE_CLOCK }
    }

    fn step(&mut self) -> Step<()> {
        self.steps = self.steps.checked_sub(1).ok_or(Fault("goes in circles"))?;
        Ok(())
    }

    /// Does what the line cannot be blamed for: compiling a grammar or one of
    /// its patterns, or waiting until another thread has. That happens once for
    /// the whole program, whatever the text, and must not cost the first long
    /// line its colours. A pattern with parts of the text in it does count.
    fn free<T>(&mut self, run: impl FnOnce() -> T) -> T {
        let began = Instant::now();
        let out = run();
        self.began += began.elapsed();
        out
    }

    fn prepare(&mut self, pattern: &Pattern) {
        if !pattern.is_compiled() {
            self.free(|| pattern.prepare());
        }
    }

    /// Before a pattern looks at `bytes` of text.
    fn look(&mut self, bytes: usize) -> Step<()> {
        self.work += bytes;
        if self.work >= self.look_at {
            self.look_at = self.work + WORK_BETWEEN_LOOKS;
            if self.began.elapsed() > TIME_LIMIT {
                return Err(Fault("takes too long"));
            }
        }
        Ok(())
    }
}

/// What one match gives to fill in.
struct Match<'a> {
    text: &'a str,
    /// The text of each group, the whole match first.
    groups: &'a [Option<&'a str>],
    state: &'a str,
}

impl Grammar {
    /// The part `n` of a state's name; 0 is all of it.
    fn part(state: &str, n: usize) -> Option<&str> {
        n.checked_sub(1).map_or(Some(state), |n| state.split('.').nth(n))
    }

    /// Fills in `$1`, `$S1`, `$#`, `$$` and `$@name`.
    fn fill(&self, template: &str, found: &Match) -> String {
        let mut out = String::new();
        let mut rest = template;
        while let Some((before, after)) = rest.split_once('$') {
            out.push_str(before);
            rest = after;
            if let Some(after) = rest.strip_prefix('$') {
                out.push('$');
                rest = after;
            } else if let Some(after) = rest.strip_prefix('#') {
                out.push_str(&self.fold(found.text));
                rest = after;
            } else if let Some((n, after)) = number(rest) {
                // What JavaScript writes for a group that took no part.
                out.push_str(
                    &found
                        .groups
                        .get(n)
                        .map_or(String::new(), |group| group.map_or("undefined".into(), |it| self.fold(it))),
                );
                rest = after;
            } else if let Some((n, after)) = rest.strip_prefix(['s', 'S']).and_then(number) {
                out.push_str(&self.fold(Self::part(found.state, n).unwrap_or("")));
                rest = after;
            } else if let Some(after) = rest.strip_prefix('@').filter(|after| after.starts_with(is_word)) {
                let (name, after) = after.split_at(after.find(|c| !is_word(c)).unwrap_or(after.len()));
                out.push_str(self.texts.get(name).map_or("", String::as_str));
                rest = after;
            } else {
                out.push('$');
            }
        }
        out.push_str(rest);
        out
    }

    /// Fills `$S1` and the like into a pattern.
    fn with_state(&self, source: &str, state: &str) -> String {
        let mut out = String::new();
        let mut rest = source;
        while let Some((before, after)) = rest.split_once('$') {
            out.push_str(before);
            rest = after;
            if let Some((n, after)) = rest.strip_prefix(['s', 'S']).and_then(number) {
                out.push_str(&escape(&self.fold(Self::part(state, n).unwrap_or(""))));
                rest = after;
            } else {
                out.push('$');
            }
        }
        out.push_str(rest);
        out
    }

    /// A pattern that has parts of the text in it.
    fn dynamic(&self, source: String) -> Arc<Pattern> {
        let mut known = self.dynamic.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, pattern)) = known.iter().find(|(text, _)| *text == source) {
            return pattern.clone();
        }
        let pattern = Arc::new(Pattern::new(source.clone(), self.flags));
        if known.len() >= MAX_DYNAMIC {
            known.remove(0);
        }
        known.push((source, pattern.clone()));
        pattern
    }

    fn with_pattern<T>(
        &self,
        matcher: &Matcher,
        state: &str,
        budget: &mut Budget,
        search: impl FnOnce(&Pattern) -> T,
    ) -> T {
        match matcher {
            Matcher::Fixed(pattern) => {
                budget.prepare(pattern);
                search(pattern)
            }
            Matcher::OfState(source) => search(&self.dynamic(self.with_state(source, state))),
        }
    }

    fn passes(&self, guard: &Guard, found: &Match, at_end: bool, budget: &mut Budget) -> Step<bool> {
        let subject = match guard.subject {
            Subject::Matched => found.text,
            Subject::Group(n) => found.groups.get(n).copied().flatten().unwrap_or(""),
            Subject::State(n) => Self::part(found.state, n).unwrap_or(""),
        };
        Ok(match &guard.test {
            Test::Always => true,
            Test::AtEnd => at_end,
            Test::In(words, wanted) if self.flags.ignore_case => {
                words.contains(&subject.to_lowercase()) == *wanted
            }
            Test::In(words, wanted) => words.contains(subject) == *wanted,
            Test::Matches(pattern, wanted) => {
                budget.prepare(pattern);
                pattern.find(subject).map_err(|_| GAVE_UP)?.is_some() == *wanted
            }
            Test::MatchesTemplate(template) => {
                let pattern = self.dynamic(self.fill(template, found));
                pattern.find(subject).map_err(|_| GAVE_UP)?.is_some()
            }
            Test::Is(text, wanted) => (subject == text) == *wanted,
            Test::IsTemplate(template, wanted) => (subject == self.fill(template, found)) == *wanted,
        })
    }

    fn resolve(&self, target: &Target, found: &Match) -> Step<(Arc<str>, usize)> {
        match target {
            Target::State(name, rules) => Ok((name.clone(), *rules)),
            Target::Template(template) => {
                let name = self.fill(template, found);
                let name = name.strip_prefix('@').unwrap_or(&name);
                Ok((name.into(), self.rules_of(name).ok_or(Fault("goes to a state that is not defined"))?))
            }
        }
    }

    /// Where in the line the embedded language ends.
    fn end_of_embedded(&self, line: &str, stack: &Stack, budget: &mut Budget) -> Step<Option<usize>> {
        let mut end: Option<usize> = None;
        let mut any = false;
        for rule in self.rules.get(stack.rules()).ok_or(NO_STATE)? {
            let Some(leaves) = &rule.leaves else { continue };
            any = true;
            budget.look(line.len())?;
            let found = self.with_pattern(leaves, stack.name(), budget, |pattern| pattern.find(line));
            let Some((start, _)) = found.map_err(|_| GAVE_UP)? else { continue };
            if (start == 0 || !rule.at_start) && end.is_none_or(|end| start < end) {
                end = Some(start);
            }
        }
        if any {
            Ok(end)
        } else {
            Err(Fault("cannot leave the embedded language"))
        }
    }
}

const GAVE_UP: Fault = Fault("a pattern takes too long");
const NO_STATE: Fault = Fault("a state that is not defined");
const NO_GROUP: Fault = Fault("groups that do not fit the actions");

/// The groups of a match that still wait for their actions.
struct Waiting<'a, 'l> {
    actions: &'a [Action],
    /// The groups themselves, the whole match first.
    groups: Vec<Option<&'l str>>,
    next: usize,
}

/// Takes a line apart in the given language and gives the state after it.
/// `offset` is where the line begins for `sink`.
pub(crate) fn tokenize(
    language: LanguageId,
    line: &str,
    state: &State,
    offset: usize,
    depth: usize,
    budget: &mut Budget,
    sink: &mut dyn Sink,
) -> Step<State> {
    // A state of another language can only come from a mistake of the caller.
    let resume = state.0.as_deref().filter(|resume| resume.language == language);
    sink.part();
    if language.is_json() {
        let start = Json::default();
        let json = match resume {
            Some(Resume { at: At::Json(json), .. }) => json,
            _ => &start,
        };
        let end = json.line(line, |at, name| {
            sink.part();
            sink.token(offset + at, name, style_of(name), Some(language));
        });
        let changed = end != start;
        return Ok(State(changed.then(|| Arc::new(Resume { language, at: At::Json(end) }))));
    }
    let grammar = budget.free(|| language.grammar()).ok_or(Fault("a grammar that does not compile"))?;
    let (mut stack, mut embedded) = match resume {
        Some(Resume { at: At::Rules { stack, embedded }, .. }) => (stack.clone(), embedded.clone()),
        _ => (grammar.start.clone(), None),
    };
    let mut at = 0;
    // Each round is one stretch in the embedded language and one in this. Monaco
    // calls itself instead, which a long line could make too deep.
    loop {
        let rest = line.get(at..).ok_or(NO_STATE)?;
        if let Some(inside) = &embedded {
            budget.step()?;
            let end = grammar.end_of_embedded(rest, &stack, budget)?;
            let inner = rest.get(..end.unwrap_or(rest.len())).ok_or(NO_STATE)?;
            if end.is_none() || !inner.is_empty() {
                let state = match inside.language {
                    Some(language) => {
                        let state =
                            tokenize(language, inner, &inside.state, offset + at, depth + 1, budget, sink)?;
                        sink.part();
                        state
                    }
                    None => {
                        sink.token(offset + at, "", Style::PLAIN, None);
                        State::default()
                    }
                };
                if end.is_none() {
                    embedded = Some(Embedded { language: inside.language, state });
                    break;
                }
            }
            at += inner.len();
        }
        let rest = line.get(at..).ok_or(NO_STATE)?;
        let run = Run {
            grammar,
            language,
            line: rest,
            offset: offset + at,
            budget: &mut *budget,
            failed: Vec::new(),
        };
        let entered = run.run(&mut stack, &mut embedded, sink)?;
        let Some((used, name)) = entered else { break };
        let inside = LanguageId::named(&name).filter(|_| depth < MAX_EMBEDDED);
        embedded = Some(Embedded { language: inside, state: State::default() });
        at += used;
        if at >= line.len() {
            break;
        }
    }
    let unchanged = embedded.is_none() && stack == grammar.start;
    Ok(State((!unchanged).then(|| Arc::new(Resume { language, at: At::Rules { stack, embedded } }))))
}

struct Run<'a, 'b> {
    grammar: &'static Grammar,
    language: LanguageId,
    line: &'a str,
    offset: usize,
    budget: &'b mut Budget,
    /// Rules that match nowhere before a place in the line.
    failed: Vec<(&'static Rule, usize)>,
}

impl<'a> Run<'a, '_> {
    /// The first rule that matches at `at`, the length and the groups.
    #[allow(clippy::type_complexity)]
    fn first(
        &mut self,
        stack: &Stack,
        at: usize,
    ) -> Step<Option<(&'static Action, &'a str, Vec<Option<&'a str>>)>> {
        let rest = self.line.get(at..).ok_or(NO_STATE)?;
        for rule in self.grammar.rules.get(stack.rules()).ok_or(NO_STATE)? {
            if rule.at_start && at > 0 || rule.word && self.has_failed(rule, at) {
                continue;
            }
            self.budget.look(rest.len())?;
            let cut = |range: (usize, usize)| rest.get(range.0..range.1);
            if rule.groups {
                let found = self
                    .grammar
                    .with_pattern(&rule.matcher, stack.name(), self.budget, |pattern| pattern.groups(rest));
                let Some(groups) = found.map_err(|_| GAVE_UP)? else {
                    self.fails(rule, at, rest);
                    continue;
                };
                let groups: Groups = groups;
                let groups: Vec<_> = groups.into_iter().map(|group| group.and_then(cut)).collect();
                let matched = groups.first().copied().flatten().ok_or(NO_GROUP)?;
                return Ok(Some((&rule.action, matched, groups)));
            }
            let found = self
                .grammar
                .with_pattern(&rule.matcher, stack.name(), self.budget, |pattern| pattern.find(rest));
            if let Some(matched) = found.map_err(|_| GAVE_UP)?.and_then(cut) {
                return Ok(Some((&rule.action, matched, Vec::new())));
            }
            self.fails(rule, at, rest);
        }
        Ok(None)
    }

    fn has_failed(&self, rule: &Rule, at: usize) -> bool {
        self.failed.iter().any(|&(failed, end)| std::ptr::eq(failed, rule) && at < end)
    }

    /// Remembers a rule that does not match `rest`, which begins at `at`.
    fn fails(&mut self, rule: &'static Rule, at: usize, rest: &str) {
        let word = rest.bytes().take_while(|&byte| is_word(char::from(byte)));
        // At the last letter there is nothing more to save.
        let end = if rule.word { at + word.count() } else { at };
        if end > at + 1 {
            self.failed.retain(|&(failed, _)| !std::ptr::eq(failed, rule));
            self.failed.push((rule, end));
        }
    }

    /// Goes on until the end of the line, or until another language begins:
    /// then gives where, and its name.
    fn run(
        mut self,
        stack: &mut Stack,
        embedded: &mut Option<Embedded>,
        sink: &mut dyn Sink,
    ) -> Step<Option<(usize, String)>> {
        let grammar = self.grammar;
        let length = self.line.len();
        let mut at = 0;
        let mut waiting: Option<Waiting> = None;
        // An empty line has its chance too.
        let mut first = true;
        while first || at < length {
            self.budget.step()?;
            let start = at;
            let depth_before = stack.depth();
            let state = stack.name().clone();
            let waiting_before = waiting.as_ref().map_or(0, |it| it.actions.len() - it.next);

            let (mut action, matched, groups);
            if let Some(mut it) = waiting.take() {
                action = it.actions.get(it.next).ok_or(NO_GROUP)?;
                it.next += 1;
                matched = it.groups.get(it.next).copied().flatten().ok_or(NO_GROUP)?;
                if it.next < it.actions.len() {
                    groups = it.groups.clone();
                    waiting = Some(it);
                } else {
                    groups = it.groups;
                }
            } else {
                first = false;
                match self.first(stack, at)? {
                    Some(found) => (action, matched, groups) = found,
                    None => {
                        let rest = self.line.get(at..).ok_or(NO_STATE)?;
                        let one = rest.chars().next().map_or(0, char::len_utf8);
                        action = &grammar.default;
                        matched = rest.get(..one).ok_or(NO_STATE)?;
                        groups = vec![Some(matched)];
                    }
                }
            }
            at += matched.len();

            let found = Match { text: matched, groups: &groups, state: &state };
            while let Action::Cases(cases) = action {
                let mut chosen = &grammar.default;
                for (guard, action) in cases {
                    if grammar.passes(guard, &found, at == length, self.budget)? {
                        chosen = action;
                        break;
                    }
                }
                action = chosen;
            }
            let token = match action {
                Action::Token(token) => token,
                Action::Cases(_) => return Err(NO_GROUP),
                Action::Groups(actions) => {
                    // All of the match has to be in groups that follow each other.
                    let parts = groups.get(1..).unwrap_or_default();
                    let mut total = 0;
                    for part in parts {
                        total += part.ok_or(NO_GROUP)?.len();
                    }
                    if waiting.is_some() || parts.len() != actions.len() || total != matched.len() {
                        return Err(NO_GROUP);
                    }
                    at -= matched.len();
                    waiting = Some(Waiting { actions, groups, next: 0 });
                    continue;
                }
            };

            let mut entering = None;
            match &token.embed {
                Embed::Stay => {}
                Embed::Leave => {
                    *embedded = embedded.take().map(|_| None).ok_or(Fault("not in an embedded language"))?
                }
                Embed::Enter(_) if embedded.is_some() => {
                    return Err(Fault("already in an embedded language"))
                }
                Embed::Enter(name) => entering = Some(grammar.fill(name, &found)),
            }
            let too_deep = Fault("too many states");
            if let Some(target) = &token.switch_to {
                let (name, rules) = grammar.resolve(target, &found)?;
                *stack = stack.switch(name, rules).ok_or(too_deep)?;
            } else {
                match &token.next {
                    Next::Stay => {}
                    // Monaco's own limit, only here.
                    Next::Push if stack.depth() >= 100 => return Err(too_deep),
                    Next::Push => *stack = stack.push(state.clone(), stack.rules()).ok_or(too_deep)?,
                    Next::Pop => *stack = stack.pop().ok_or(Fault("nothing to go back to"))?,
                    Next::PopAll => *stack = stack.lowest(),
                    Next::To(target) => {
                        let (name, rules) = grammar.resolve(target, &found)?;
                        *stack = stack.push(name, rules).ok_or(too_deep)?;
                    }
                }
            }

            let filled;
            let out = match &token.out {
                Out::Template(template) => {
                    filled = grammar.out(&grammar.fill(template, &found));
                    &filled
                }
                out => out,
            };
            let mut matched = matched;
            if matches!(out, Out::Again) {
                at -= matched.len();
                matched = "";
                if let Some(name) = entering {
                    return Ok(Some((at, name)));
                }
            }
            if matched.is_empty() {
                let waiting_now = waiting.as_ref().map_or(0, |it| it.actions.len() - it.next);
                let moved =
                    depth_before != stack.depth() || state != *stack.name() || waiting_now != waiting_before;
                if length == 0 || moved {
                    continue;
                }
                return Err(Fault("does not get on"));
            }
            let name = match out {
                Out::Named(name) => name,
                Out::Bracket(names) => {
                    let text = grammar.fold(matched);
                    let position = grammar.brackets.iter().position(|it| it.open == text || it.close == text);
                    position.and_then(|position| names.get(position)).ok_or(Fault("not a bracket"))?
                }
                Out::Again | Out::Template(_) => return Err(NO_GROUP),
            };
            sink.token(self.offset + start, &name.text, name.style, Some(self.language));
            if let Some(name) = entering {
                return Ok(Some((at, name)));
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use super::*;
    use crate::regex::held::{hold, waits, Kind};
    use crate::Highlighter;

    /// Long enough for the clock to be looked at.
    fn long(unit: &str) -> String {
        unit.repeat(5_000 / unit.len())
    }

    fn names(language: &str, line: &str) -> Option<Vec<(u32, String)>> {
        let highlighter = Highlighter::new(LanguageId::named(language).unwrap());
        highlighter.names(line, &State::default()).map(|(names, _)| names)
    }

    #[test]
    fn a_word_that_fails_once_is_not_read_again() {
        for source in [r"\w+", r"(^\w+)(\s*)(\=)", r"(?:(\w+)\b[^)])", r"\w+(?=\))"] {
            assert!(starts_with_word(source), "{source}");
        }
        for source in [r"\w", r"\w*=", r"\w+=|\d", r"(\w+)?=", r"(\w+ )+=", r"\s*\w+", r"(?!\w+)a", r"\w+$S2"]
        {
            assert!(!starts_with_word(source), "{source}");
        }
        // Every letter up to the end of the word, and not one more.
        let line = "abc=1 abc abc=1";
        let expected = ["key", "delimiter", "number", "", "key", "delimiter", "number"];
        let expected: Vec<_> = [0, 3, 4, 5, 10, 13, 14].into_iter().zip(expected).collect();
        let found = names("ini", line).unwrap();
        let found: Vec<_> = found.iter().map(|(at, name)| (*at, name.trim_end_matches(".ini"))).collect();
        assert_eq!(found, expected);
    }

    /// What Monaco 0.58.0 did with a grammar made for the question. None of its
    /// own fills in a group that can be missing, so no reference shows it.
    #[test]
    fn a_missing_group_is_undefined_when_filled_in_and_empty_when_compared() {
        let source = r#"{"start":"root","tokenPostfix":"","tokenizer":[["root",[]]]}"#;
        let grammar = Grammar::new(source).unwrap();
        let found = Match { text: "d", groups: &[Some("d"), None, Some("")], state: "a.b" };
        assert_eq!(grammar.fill("in.$1", &found), "in.undefined");
        assert_eq!(grammar.fill("$0|$2|$3|$S2|$$|$#", &found), "d|||b|$|d");
        let passes = |test| {
            let guard = Guard { subject: Subject::Group(1), test };
            grammar.passes(&guard, &found, false, &mut Budget::new("d")).unwrap()
        };
        assert!(passes(Test::Is(String::new(), true)));
        assert!(!passes(Test::Is("undefined".into(), true)));
    }

    // Each of these tests has a language to itself: grammars are compiled once.

    #[test]
    fn compiling_does_not_count_as_time_for_the_line() {
        for (language, kind, unit) in [
            ("twig", Kind::Pattern, "<p class=\"a\">{{ a|b }}</p> "),
            // The grammar of the script inside.
            ("handlebars", Kind::Grammar, "<script>let a = 1;</script> "),
        ] {
            let line = long(unit);
            if kind == Kind::Grammar {
                // Its own is compiled before the clock starts.
                names(language, "");
            }
            hold(kind, || thread::sleep(TIME_LIMIT * 2));
            let first = names(language, &line);
            assert!(!waits(), "{language} compiled nothing");
            assert!(first.is_some(), "{language} is plain at first");
            assert_eq!(first, names(language, &line), "{language}");
        }
    }

    #[test]
    fn waiting_for_a_thread_that_compiles_does_not_count_either() {
        let line = long("<#if a == 1>${a?upper_case}</#if> ");
        let (compiles, compiling) = mpsc::channel();
        let (one, other) = thread::scope(|scope| {
            let one = scope.spawn(|| {
                hold(Kind::Pattern, move || {
                    compiles.send(()).unwrap();
                    thread::sleep(TIME_LIMIT * 2);
                });
                names("freemarker2", &line)
            });
            compiling.recv().unwrap();
            let other = scope.spawn(|| names("freemarker2", &line));
            (one.join().unwrap(), other.join().unwrap())
        });
        assert!(one.is_some(), "the one that compiles");
        assert!(other.is_some(), "the one that waits");
        assert_eq!(one, other);
        assert_eq!(one, names("freemarker2", &line));
    }
}
