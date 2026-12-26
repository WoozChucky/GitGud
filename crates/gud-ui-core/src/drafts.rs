//! Unfinished commit messages, one for each repository. They outlive the panel
//! they are typed in, so that switching tabs loses neither the text nor an
//! answer of the AI, and they outlive GitGud.

use std::collections::HashMap;
use std::fmt;

use gud_git::StatusReport;
use serde_json::{json, Value};

use crate::repo::head;
use crate::Save;

/// Followed by the path of the repository.
pub const KEY: &str = "gg.draft.";

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub summary: String,
    pub description: String,
}

/// Git's convention: the first line, an empty line, the rest.
pub fn split_message(message: &str) -> Message {
    let (summary, description) = message.split_once('\n').unwrap_or((message, ""));
    Message { summary: summary.trim().into(), description: description.trim().into() }
}

fn join(summary: &str, description: &str) -> String {
    match (summary.trim(), description.trim()) {
        (summary, "") => summary.into(),
        ("", description) => description.into(),
        (summary, description) => format!("{summary}\n\n{description}"),
    }
}

impl Message {
    /// The reverse of [`split_message`], as git stores it.
    pub fn join(&self) -> String {
        join(&self.summary, &self.description)
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct CommitDraft {
    pub summary: String,
    pub description: String,
    pub amend: bool,
    pub sign_off: bool,
    /// The commit that amending replaces.
    pub head: Option<String>,
}

impl CommitDraft {
    /// The whole message, as git stores it.
    pub fn message(&self) -> String {
        join(&self.summary, &self.description)
    }

    fn set_message(&mut self, message: Message) {
        self.summary = message.summary;
        self.description = message.description;
    }

    /// What does not have the right form is left out. The web interface and
    /// older versions write the same key.
    fn read(saved: &Value) -> Self {
        let text = |name: &str| saved.get(name).and_then(Value::as_str).map(str::to_owned);
        let ticked = |name: &str| saved.get(name) == Some(&Value::Bool(true));
        let amend = ticked("amend");
        CommitDraft {
            summary: text("summary").unwrap_or_default(),
            description: text("description").unwrap_or_default(),
            amend,
            sign_off: ticked("signOff"),
            head: text("head").filter(|_| amend),
        }
    }

    fn write(&self) -> Value {
        if *self == CommitDraft::default() {
            return Value::Null;
        }
        let mut value = json!({
            "summary": self.summary, "description": self.description,
            "amend": self.amend, "signOff": self.sign_off,
        });
        if let (Some(head), Some(fields)) = (&self.head, value.as_object_mut()) {
            fields.insert("head".into(), head.as_str().into());
        }
        value
    }
}

/// Tells one request to the AI from the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request(u64);

impl Request {
    pub(crate) fn new(number: u64) -> Self {
        Self(number)
    }
}

#[derive(Clone, Default)]
struct State {
    draft: CommitDraft,
    /// The answer that is waited for, and what was there when it was asked for.
    writing: Option<(Request, String)>,
    /// What was typed before the AI's message took its place.
    replaced: Option<Message>,
    /// The AI's message, when something was typed while it was written.
    offered: Option<Message>,
    /// The message of Git for the merge, revert or cherry-pick that waits.
    suggested: Option<String>,
}

/// What became of an answer of the AI.
#[derive(Debug)]
pub enum Written {
    /// It is in the box.
    Text(Option<Save>),
    /// Something was typed meanwhile, which stays. The message can be had with
    /// [`Drafts::take_offered`].
    Offered,
    /// There was none: say why.
    Failed,
    /// Stopped or replaced meanwhile: say nothing.
    Unwanted,
}

/// The commit to amend is not the last one any more.
#[derive(Debug)]
pub struct Moved {
    pub save: Option<Save>,
    /// The box may still have the message of this commit. Read that message
    /// and give it to [`Drafts::forget_message`].
    pub message_of: Option<String>,
}

#[derive(Default)]
pub struct Drafts {
    repos: HashMap<String, State>,
    empty: State,
    requests: u64,
}

impl Drafts {
    /// From everything that is remembered; other keys are passed over.
    pub fn load<'a>(saved: impl IntoIterator<Item = (&'a str, &'a Value)>) -> Self {
        let repos = saved.into_iter().filter_map(|(key, value)| {
            let state = State { draft: CommitDraft::read(value), ..State::default() };
            Some((key.strip_prefix(KEY)?.to_owned(), state))
        });
        Drafts { repos: repos.collect(), ..Drafts::default() }
    }

    fn state(&self, path: &str) -> &State {
        self.repos.get(path).unwrap_or(&self.empty)
    }

    fn state_mut(&mut self, path: &str) -> &mut State {
        self.repos.entry(path.to_owned()).or_default()
    }

    pub fn get(&self, path: &str) -> &CommitDraft {
        &self.state(path).draft
    }

    pub fn is_writing(&self, path: &str) -> bool {
        self.state(path).writing.is_some()
    }

    pub fn can_undo(&self, path: &str) -> bool {
        self.state(path).replaced.is_some()
    }

    pub fn edit(&mut self, path: &str, change: impl FnOnce(&mut CommitDraft)) -> Option<Save> {
        let state = self.state_mut(path);
        let before = state.draft.clone();
        change(&mut state.draft);
        if !state.draft.amend {
            state.draft.head = None;
        }
        (state.draft != before).then(|| Save { key: format!("{KEY}{path}"), value: state.draft.write() })
    }

    // ---- amending ----

    /// Ticks or clears "Amend". The other answer says whether to read the
    /// message of `head` for [`Self::head_message`]. Without a commit there is
    /// nothing to amend.
    pub fn amend(&mut self, path: &str, on: bool, head: Option<&str>) -> (Option<Save>, bool) {
        if on && head.is_none() {
            return (None, false);
        }
        let save = self.edit(path, |draft| {
            draft.amend = on;
            draft.head = head.map(str::to_owned);
        });
        (save, on && self.get(path).message().is_empty())
    }

    /// The message of the commit to amend goes into the box, unless something
    /// was typed or the tick was taken away in the meantime.
    pub fn head_message(&mut self, path: &str, oid: &str, message: &str) -> Option<Save> {
        let draft = self.get(path);
        if draft.head.as_deref() != Some(oid) || !draft.message().is_empty() {
            return None;
        }
        self.edit(path, |draft| draft.set_message(split_message(message)))
    }

    /// Amending is meant for the commit that was the last one when it was
    /// ticked. After another one, made in a terminal or while GitGud was
    /// closed, it would replace the wrong one. Call this with every status.
    pub fn follow_head(&mut self, path: &str, status: &StatusReport) -> Option<Moved> {
        let draft = self.get(path);
        if !draft.amend || (draft.head.is_some() && draft.head.as_deref() == head(status)) {
            return None;
        }
        let message_of = draft.head.clone();
        Some(Moved { save: self.edit(path, |draft| draft.amend = false), message_of })
    }

    /// Clears the box if it still has exactly this message.
    pub fn forget_message(&mut self, path: &str, message: &str) -> Option<Save> {
        if self.get(path).message() != split_message(message).join() {
            return None;
        }
        self.edit(path, |draft| draft.set_message(Message::default()))
    }

    /// What Git has prepared for the merge, revert or cherry-pick that waits; None
    /// when nothing does. It goes into an empty box, once: who clears it wants
    /// another one. When the operation is over, or it is the turn of the next
    /// commit, it goes again, unless something was changed in it.
    pub fn suggest(&mut self, path: &str, message: Option<&str>) -> Option<Save> {
        let message = message.map(|message| split_message(message).join());
        let state = self.state_mut(path);
        if state.suggested == message {
            return None;
        }
        let last = std::mem::replace(&mut state.suggested, message.clone());
        let forgotten = last.and_then(|last| self.forget_message(path, &last));
        let state = self.state(path);
        let is_free = state.draft.message().is_empty() && !state.draft.amend && state.writing.is_none();
        let written = message
            .filter(|_| is_free)
            .and_then(|message| self.edit(path, |draft| draft.set_message(split_message(&message))));
        written.or(forgotten)
    }

    // ---- committing ----

    /// The commit with this draft was made. What was typed since then stays,
    /// and so does signing off, which is a habit and not part of one message.
    pub fn committed(&mut self, path: &str, sent: &CommitDraft) -> Option<Save> {
        let state = self.state_mut(path);
        (state.writing, state.replaced, state.offered) = (None, None, None);
        self.edit(path, |draft| {
            if draft.summary == sent.summary {
                draft.summary.clear();
            }
            if draft.description == sent.description {
                draft.description.clear();
            }
            draft.amend = false;
        })
    }

    // ---- writing with the AI ----

    pub fn start_writing(&mut self, path: &str) -> Request {
        self.requests += 1;
        let request = Request(self.requests);
        let state = self.state_mut(path);
        state.writing = Some((request, state.draft.message()));
        state.offered = None;
        request
    }

    pub fn stop_writing(&mut self, path: &str) {
        self.state_mut(path).writing = None;
    }

    /// Another profile comes, and it was asked with the account of this one.
    pub fn stop_all_writing(&mut self) {
        self.repos.values_mut().for_each(|state| state.writing = None);
    }

    /// The answer is there, or None when the AI had none.
    pub fn finish_writing(&mut self, path: &str, request: Request, message: Option<&str>) -> Written {
        let state = self.state_mut(path);
        let Some((_, before)) = state.writing.take_if(|(waited, _)| *waited == request) else {
            return Written::Unwanted;
        };
        let Some(message) = message.map(split_message) else { return Written::Failed };
        if state.draft.message() != before {
            state.offered = Some(message);
            return Written::Offered;
        }
        Written::Text(self.replace(path, message))
    }

    /// The AI's message takes the place of the one in the box, which can be
    /// brought back.
    fn replace(&mut self, path: &str, message: Message) -> Option<Save> {
        let state = self.state_mut(path);
        let CommitDraft { summary, description, .. } = &state.draft;
        let typed = Message { summary: summary.clone(), description: description.clone() };
        state.replaced = (!typed.join().is_empty()).then_some(typed);
        self.edit(path, |draft| draft.set_message(message))
    }

    /// Whether there is a message that came while something was typed.
    pub fn is_offered(&self, path: &str) -> bool {
        self.state(path).offered.is_some()
    }

    /// Takes that message after all.
    pub fn take_offered(&mut self, path: &str) -> Option<Save> {
        let message = self.state_mut(path).offered.take()?;
        self.replace(path, message)
    }

    /// Brings back what was typed.
    pub fn undo_writing(&mut self, path: &str) -> Option<Save> {
        let typed = self.state_mut(path).replaced.take()?;
        self.edit(path, |draft| draft.set_message(typed))
    }
}

/// Messages are private and must not get into a log.
macro_rules! no_contents {
    ($($type:ty),*) => {$(
        impl fmt::Debug for $type {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(concat!(stringify!($type), "(…)"))
            }
        }
    )*};
}
no_contents!(Message, CommitDraft, Drafts);
