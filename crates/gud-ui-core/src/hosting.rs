//! What the lists of pull requests, issues and tickets decide: what a host can
//! do, when its list is asked for, and which answer counts.

use std::collections::HashMap;
use std::hash::Hash;

use icu_normalizer::{ComposingNormalizerBorrowed, DecomposingNormalizerBorrowed};

/// What GitGud knows about a host, besides how to talk to it. The texts are
/// keys. Whatever is the same for all of them is not here.
#[derive(Debug, PartialEq, Eq)]
pub struct Provider {
    /// As in `IntegrationsStatus::provider`.
    pub id: &'static str,
    pub name: &'static str,
    pub connect_title: &'static str,
    /// Has `{owner}` and `{name}` in it, those of the repository.
    pub need_token: &'static str,
    pub connect: &'static str,
    pub open_on: &'static str,
    pub merge_title: &'static str,
    pub confirm_merge: &'static str,
    /// GitLab applies the project's merge method.
    pub can_rebase: bool,
    /// People approve one by one.
    pub has_reviews: bool,
    pub has_stacks: bool,
    /// Bitbucket shut its issue tracker down.
    pub has_issues: bool,
    /// They are called work items there.
    pub work_items: bool,
}

macro_rules! provider {
    ($id:literal, $name:literal, $title:literal, $suffix:literal, $need:literal, $connect:literal, $open:literal, $($field:ident: $value:literal),*) => {
        Provider {
            id: $id,
            name: $name,
            connect_title: concat!("tabs.pulls.emptyNeedToken", $title),
            need_token: concat!("tabs.pulls.", $need),
            connect: concat!("tabs.pulls.", $connect),
            open_on: concat!("tabs.pulls.", $open),
            merge_title: concat!("tabs.pulls.mergeTitle", $suffix),
            confirm_merge: concat!("tabs.pulls.confirmMerge", $suffix),
            $($field: $value),*
        }
    };
}

#[rustfmt::skip]
static PROVIDERS: [Provider; 5] = [
    provider!("github", "GitHub", "Github", "", "needToken", "connect", "openOnGitHub",
        can_rebase: true, has_reviews: true, has_stacks: true, has_issues: true, work_items: false),
    provider!("gitlab", "GitLab", "Gitlab", "Gitlab", "needTokenGitlab", "connectGitLab", "openOnGitLab",
        can_rebase: false, has_reviews: false, has_stacks: false, has_issues: true, work_items: false),
    provider!("bitbucket", "Bitbucket", "Bitbucket", "Bitbucket", "needTokenBitbucket", "connectBitbucket", "openOnBitbucket",
        can_rebase: true, has_reviews: false, has_stacks: false, has_issues: false, work_items: false),
    provider!("azure-devops", "Azure DevOps", "Azure", "Azure", "needTokenAzure", "connectAzure", "openOnAzure",
        can_rebase: true, has_reviews: false, has_stacks: false, has_issues: true, work_items: true),
    provider!("codeberg", "Codeberg", "Codeberg", "Codeberg", "needTokenCodeberg", "connectCodeberg", "openOnCodeberg",
        can_rebase: true, has_reviews: true, has_stacks: false, has_issues: true, work_items: false),
];

pub fn provider(id: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|provider| provider.id == id)
}

/// Whether a line belongs to what is searched for: the words, one after the
/// other, contain it.
pub fn matches<'a>(query: &str, words: impl IntoIterator<Item = &'a str>) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    let words: Vec<_> = words.into_iter().collect();
    words.join(" ").to_lowercase().contains(&query)
}

/// `1275-crash-when-opening`, cut at a word.
pub fn issue_branch(number: u64, title: &str) -> String {
    /// In the units of a JavaScript string.
    const LONGEST: usize = 50;
    let length = |text: &str| text.encode_utf16().count();
    // Whatever comes after that has no room.
    let title: String = title.chars().take(1000).collect();
    let plain = DecomposingNormalizerBorrowed::new_nfd()
        .normalize_iter(title.chars())
        .filter(|letter| !matches!(letter, '\u{300}'..='\u{36f}'));
    let plain: String = ComposingNormalizerBorrowed::new_nfc().normalize_iter(plain).collect();
    let mut name = number.to_string();
    for word in plain.to_lowercase().split(|letter: char| !letter.is_alphanumeric()) {
        if word.is_empty() {
            continue;
        }
        if length(&name) + length(word) > LONGEST {
            break;
        }
        name = name + "-" + word;
    }
    name
}

/// Why a list is asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Its section was opened, or its repository came to the front.
    Shown,
    /// The user wants it anew, or did something to it.
    Refresh,
    /// The accounts are others, or the filter that the host applies. What was
    /// there does not count any more.
    Changed,
    /// A look for news that nobody waits for.
    Poll,
}

/// Why there is no list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The repository has no remote of a host that GitGud knows.
    NoOrigin,
    /// GitGud has no account there. `host` is a [`Provider::id`], `repo` its
    /// owner and name.
    Disconnected {
        host: String,
        repo: Option<(String, String)>,
    },
    Failed(String),
}

/// Goes with a question to a host, and comes back with its answer.
#[derive(Debug)]
#[must_use = "the list waits for the answer"]
pub struct Asked {
    number: u64,
    is_quiet: bool,
}

/// What a host lists, as far as it is known. Nothing at first; then it loads,
/// has items or a [`Problem`]. A look for news changes that only once there is
/// an answer.
#[derive(Debug)]
pub struct Listing<T> {
    items: Option<Vec<T>>,
    problem: Option<Problem>,
    is_loading: bool,
    /// Of the last question.
    number: u64,
    /// Its answer is on its way.
    is_asked: bool,
    revision: u64,
}

impl<T> Default for Listing<T> {
    fn default() -> Self {
        Self { items: None, problem: None, is_loading: false, number: 0, is_asked: false, revision: 0 }
    }
}

impl<T> Listing<T> {
    /// None while they load, and when there is a problem.
    pub fn items(&self) -> Option<&[T]> {
        self.items.as_deref()
    }

    /// For the heading. None while it is not known.
    pub fn count(&self) -> Option<usize> {
        self.items.as_ref().map(Vec::len)
    }

    pub fn problem(&self) -> Option<&Problem> {
        self.problem.as_ref()
    }

    /// Whether to say so: a look for news does not.
    pub fn is_loading(&self) -> bool {
        self.is_loading
    }

    /// Another number whenever something above is different.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Answers whether the host has to be asked now: not while nobody can see
    /// the list. The question overtakes the one before it.
    pub fn ask(&mut self, why: Why, is_visible: bool) -> Option<Asked> {
        if why == Why::Changed || (why == Why::Refresh && is_visible) {
            self.number += 1; // an answer that is under way is about something else
            (self.is_loading, self.is_asked) = (false, false);
            self.set(None, None);
        }
        if !is_visible {
            return None;
        }
        self.number += 1;
        self.is_asked = true;
        let is_quiet = !self.is_loading && (self.items.is_some() || self.problem.is_some());
        if !is_quiet && !self.is_loading {
            self.is_loading = true;
            self.revision += 1;
        }
        Some(Asked { number: self.number, is_quiet })
    }

    /// Answers whether anything is different now.
    pub fn answer(&mut self, asked: Asked, answer: Result<Vec<T>, Problem>) -> bool {
        if asked.number != self.number {
            return false;
        }
        self.is_asked = false;
        if asked.is_quiet && matches!(answer, Err(Problem::Failed(_))) {
            return false;
        }
        self.is_loading = false;
        match answer {
            Ok(items) => self.set(Some(items), None),
            Err(problem) => self.set(None, Some(problem)),
        }
        true
    }

    /// Changes what is there as the host has it by now. An answer that is on its
    /// way may be older and does not count any more. Then this is true, and the
    /// host has to be asked again.
    #[must_use = "the list may wait for another answer"]
    pub fn update(&mut self, change: impl FnOnce(&mut Vec<T>)) -> bool {
        if let Some(items) = &mut self.items {
            change(items);
            self.revision += 1;
        }
        self.number += 1;
        std::mem::take(&mut self.is_asked)
    }

    fn set(&mut self, items: Option<Vec<T>>, problem: Option<Problem>) {
        (self.items, self.problem) = (items, problem);
        self.revision += 1;
    }
}

/// A pull request to show, with all that is known of it: it may not be among
/// those that the list has. `host` is where it is from, which `origin` need not
/// be any more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Jump<H, P> {
    pub path: String,
    pub host: H,
    pub pull: P,
}

/// The one that waits until its repository is there. Another one replaces it.
#[derive(Debug)]
pub struct Jumps<H, P>(Option<Jump<H, P>>);

impl<H, P> Default for Jumps<H, P> {
    fn default() -> Self {
        Self(None)
    }
}

impl<H, P> Jumps<H, P> {
    pub fn set(&mut self, jump: Jump<H, P>) {
        self.0 = Some(jump);
    }

    /// Whoever shows this repository takes it, once.
    pub fn take(&mut self, path: &str) -> Option<Jump<H, P>> {
        self.0.take_if(|jump| jump.path == path)
    }

    /// Whether [`Self::take`] would give one.
    pub fn is_for(&self, path: &str) -> bool {
        self.0.as_ref().is_some_and(|jump| jump.path == path)
    }

    pub fn clear(&mut self) {
        self.0 = None;
    }
}

/// Numbers for the lines of a list, by which the interface tells them apart. A
/// line keeps its number when the list comes again. What a server calls them
/// is not enough: it can send the same one twice.
#[derive(Debug)]
pub struct LineIds<K>(HashMap<(K, usize), u64>);

impl<K> Default for LineIds<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Clone + Eq + Hash> LineIds<K> {
    pub fn of(&mut self, names: impl IntoIterator<Item = K>) -> Vec<u64> {
        let mut seen = HashMap::<K, usize>::new();
        let number = |name: K| {
            let times = seen.entry(name.clone()).or_default();
            *times += 1;
            let next = self.0.len() as u64;
            *self.0.entry((name, *times)).or_insert(next)
        };
        names.into_iter().map(number).collect()
    }
}
