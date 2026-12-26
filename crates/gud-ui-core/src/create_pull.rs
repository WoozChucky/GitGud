//! The form for a new pull request: from which branch into which, what it says,
//! and whether it can be sent. What was typed is kept until it was sent, for
//! each repository and branch, under the key of the web interface.

use std::fmt;

use serde_json::{json, Value};

use crate::drafts::{split_message, Message, Request, Written};
use crate::Save;

/// Followed by the path of the repository, a dot and the branch.
pub const KEY: &str = "gg.pull-draft.";

#[derive(Clone, Default, PartialEq, Eq)]
pub struct PullText {
    pub title: String,
    pub body: String,
}

impl PullText {
    fn is_blank(&self) -> bool {
        self.title.trim().is_empty() && self.body.trim().is_empty()
    }

    /// None for what does not have the right form.
    fn read(saved: &Value) -> Option<Self> {
        let text = |name: &str| saved.get(name).and_then(Value::as_str).map(str::to_owned);
        Some(Self { title: text("title")?, body: text("body")? })
    }
}

/// Texts are private and must not get into a log.
impl fmt::Debug for PullText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PullText(…)")
    }
}

/// A repository the pull request can go into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    /// With its owner.
    pub name: String,
    pub branches: Vec<String>,
    pub default_branch: Option<String>,
    /// The remote here that is this repository.
    pub remote: Option<String>,
}

/// Between which revisions the commits are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Range {
    pub base: String,
    pub head: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Commits {
    range: Range,
    total: usize,
    /// What the only one says.
    only: Option<PullText>,
}

/// What is new is told from the last fetch, so there has to be a recent one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fetched {
    Waiting,
    Done,
    Failed,
}

/// Why it cannot be sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    Base,
    Commits { base: String },
    Title,
}

/// What is said about the commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Commented {
    New {
        total: usize,
        base: String,
    },
    /// There seem to be none, but GitGud still looks.
    Looking,
    None {
        base: String,
    },
}

/// What is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPull {
    /// Which of the targets.
    pub target: usize,
    pub head: String,
    pub base: String,
    pub text: PullText,
    pub draft: bool,
}

#[derive(Debug)]
pub struct PullForm {
    path: String,
    /// Where the branch has been pushed to.
    remote: String,
    branch: String,
    /// The repository of the branch first, then the one that is a fork of.
    targets: Vec<Target>,
    target: usize,
    head: String,
    base: Option<String>,
    fetched: Fetched,
    commits: Option<Commits>,
    /// None until the user or the AI wrote something: the commits fill it in.
    own: Option<PullText>,
    /// What stood there before the AI's text took its place.
    replaced: Option<PullText>,
    writing: Option<Request>,
    requests: u64,
    pub draft: bool,
}

impl PullForm {
    pub fn key(path: &str, branch: &str) -> String {
        format!("{KEY}{path}.{branch}")
    }

    /// `saved` is what is remembered under [`Self::key`].
    pub fn new(path: &str, remote: &str, branch: &str, saved: Option<&Value>) -> Self {
        Self {
            path: path.into(),
            remote: remote.into(),
            branch: branch.into(),
            targets: Vec::new(),
            target: 0,
            head: branch.into(),
            base: None,
            fetched: Fetched::Waiting,
            commits: None,
            own: saved.and_then(PullText::read),
            replaced: None,
            writing: None,
            requests: 0,
            draft: false,
        }
    }

    // ---- from where, and into what ----

    /// Forks are mostly made to contribute to their parent, so that is chosen.
    pub fn set_targets(&mut self, targets: Vec<Target>) {
        self.target = targets.len().saturating_sub(1);
        self.targets = targets;
        self.base = None;
    }

    pub fn targets(&self) -> &[Target] {
        &self.targets
    }

    pub fn source(&self) -> Option<&Target> {
        self.targets.first()
    }

    pub fn target(&self) -> Option<&Target> {
        self.targets.get(self.target)
    }

    pub fn target_at(&self) -> usize {
        self.target
    }

    /// Another repository has other branches, so its default one is chosen.
    pub fn choose_target(&mut self, target: usize) {
        if target < self.targets.len() && target != self.target {
            (self.target, self.base) = (target, None);
        }
    }

    pub fn head(&self) -> &str {
        &self.head
    }

    pub fn choose_head(&mut self, head: &str) {
        self.head = head.into();
    }

    /// The branches that can be merged. The one the form is for is always there.
    pub fn heads(&self) -> Vec<&str> {
        let others = self.source().into_iter().flat_map(|source| &source.branches);
        let others = others.map(String::as_str).filter(|name| *name != self.branch);
        std::iter::once(self.branch.as_str()).chain(others).collect()
    }

    /// Those it can be merged into: no branch into itself.
    pub fn bases(&self) -> impl Iterator<Item = &str> {
        let branches = self.target().into_iter().flat_map(|target| &target.branches);
        branches.map(String::as_str).filter(|name| self.target != 0 || *name != self.head)
    }

    pub fn choose_base(&mut self, base: &str) {
        self.base = Some(base.into());
    }

    /// None as long as one has to be chosen.
    pub fn base(&self) -> Option<&str> {
        let default = || self.target()?.default_branch.as_deref();
        let wanted = self.base.as_deref().or_else(default)?;
        self.bases().find(|name| *name == wanted)
    }

    // ---- the commits ----

    pub fn fetched(&self) -> Fetched {
        self.fetched
    }

    pub fn set_fetched(&mut self, fetched: Fetched) {
        self.fetched = fetched;
    }

    /// What to ask Git for. None while no branch is chosen.
    pub fn range(&self) -> Option<Range> {
        let remote = self.target()?.remote.as_deref().unwrap_or(&self.remote);
        Some(Range {
            base: format!("refs/remotes/{remote}/{}", self.base()?),
            head: format!("refs/remotes/{}/{}", self.remote, self.head),
        })
    }

    /// `newest` are subject and rest of the first ones, without merges. An
    /// answer about other branches, or from before the fetch, does not count.
    pub fn set_commits(
        &mut self,
        (range, fetched): (Range, Fetched),
        total: usize,
        newest: Option<(String, String)>,
    ) {
        if self.range().as_ref() != Some(&range) || self.fetched != fetched {
            return;
        }
        let only = newest.filter(|_| total == 1).map(|(title, body)| PullText { title, body });
        self.commits = Some(Commits { range, total, only });
    }

    fn known(&self) -> Option<&Commits> {
        let range = self.range()?;
        self.commits.as_ref().filter(|commits| commits.range == range)
    }

    /// Without a remote for the target, its branches here may be other ones.
    fn is_nothing(&self) -> bool {
        let is_seen = self.target == 0 || self.target().is_some_and(|target| target.remote.is_some());
        is_seen && self.known().is_some_and(|commits| commits.total == 0)
    }

    pub fn commented(&self) -> Option<Commented> {
        let (total, base) = (self.known()?.total, self.base()?.to_owned());
        match (self.is_nothing(), self.fetched) {
            (true, Fetched::Waiting) => Some(Commented::Looking),
            (true, _) => Some(Commented::None { base }),
            (false, _) => (total > 0).then_some(Commented::New { total, base }),
        }
    }

    // ---- what it says ----

    /// What was written, or what the only commit says.
    pub fn text(&self) -> PullText {
        let only = || self.known().and_then(|commits| commits.only.clone());
        self.own.clone().or_else(only).unwrap_or_default()
    }

    fn write(&mut self, text: Option<PullText>) -> Save {
        self.own = text;
        let kept = self.own.as_ref().filter(|text| !text.is_blank());
        let value = kept.map_or(Value::Null, |text| json!({ "title": text.title, "body": text.body }));
        Save { key: Self::key(&self.path, &self.branch), value }
    }

    /// None when that is there already.
    pub fn edit(&mut self, text: PullText) -> Option<Save> {
        (text != self.text()).then(|| self.write(Some(text)))
    }

    /// It is at the host now.
    pub fn sent(path: &str, branch: &str) -> Save {
        Save { key: Self::key(path, branch), value: Value::Null }
    }

    // ---- writing with the AI ----

    pub fn is_writing(&self) -> bool {
        self.writing.is_some()
    }

    pub fn can_undo(&self) -> bool {
        self.replaced.is_some()
    }

    /// Why there is nothing to write about.
    pub fn no_range(&self) -> Option<Missing> {
        let Some(base) = self.base() else { return Some(Missing::Base) };
        self.is_nothing().then(|| Missing::Commits { base: base.into() })
    }

    /// The request, and what the AI is to go on from.
    pub fn start_writing(&mut self) -> (Request, String) {
        self.requests += 1;
        let request = Request::new(self.requests);
        self.writing = Some(request);
        let own = self.own.clone().unwrap_or_default();
        (request, Message { summary: own.title, description: own.body }.join())
    }

    pub fn stop_writing(&mut self) {
        self.writing = None;
    }

    /// The answer is there, or None when the AI had none.
    pub fn finish_writing(&mut self, request: Request, answer: Option<&str>) -> Written {
        if self.writing != Some(request) {
            return Written::Unwanted;
        }
        self.writing = None;
        let Some(answer) = answer else { return Written::Failed };
        self.replaced = Some(self.text()).filter(|text| !text.is_blank());
        let Message { summary, description } = split_message(answer);
        Written::Text(Some(self.write(Some(PullText { title: summary, body: description }))))
    }

    /// Brings back what was there.
    pub fn undo_writing(&mut self) -> Option<Save> {
        let before = self.replaced.take()?;
        Some(self.write(Some(before)))
    }

    // ---- sending ----

    /// After a failed fetch the host decides: it may know of commits that are
    /// not seen here.
    pub fn missing(&self) -> Option<Missing> {
        let no_range = self.no_range();
        let counts = |missing: &Missing| *missing == Missing::Base || self.fetched != Fetched::Failed;
        let title = || self.text().title.trim().is_empty().then_some(Missing::Title);
        no_range.filter(counts).or_else(title)
    }

    pub fn can_send(&self) -> bool {
        self.missing().is_none() && self.writing.is_none()
    }

    /// What to send, or None when that cannot be done.
    pub fn new_pull(&self) -> Option<NewPull> {
        let text = self.text();
        let text = PullText { title: text.title.trim().into(), body: text.body.trim().into() };
        let (target, head, base) = (self.target, self.head.clone(), self.base()?.to_owned());
        self.can_send().then_some(NewPull { target, head, base, text, draft: self.draft })
    }
}
