//! What happened while nobody was looking, newest first. Each profile has its
//! own list, which survives restarts and which the web interface uses as well.

use gud_git::StatusReport;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::news::{Item, Kind};
use crate::{t, Label, Millis, Save};

/// Followed by the profile.
const KEY: &str = "gg.notices.";
const LIMIT: usize = 100;
/// More than this at once become a single notice.
const LISTED: usize = 5;

/// Facts rather than text, so that they follow the language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Facts {
    Update {
        version: String,
    },
    Commits {
        path: String,
        repo: String,
        upstream: String,
        count: u32,
    },
    Pull {
        path: String,
        repo: String,
        number: u64,
        title: String,
        author: String,
        url: String,
    },
    Issue {
        path: String,
        repo: String,
        number: u64,
        title: String,
        author: String,
        url: String,
    },
    Pulls {
        path: String,
        repo: String,
        count: usize,
    },
    Issues {
        path: String,
        repo: String,
        count: usize,
    },
    /// Work that was in no commit when something was ended, and its copy.
    Kept {
        path: String,
        repo: String,
        copy: String,
    },
    Error {
        text: String,
    },
    /// The native interface can be tried. Only the web interface tells it.
    Native,
}

impl Facts {
    /// The same for the same news.
    fn id(&self) -> String {
        match self {
            Facts::Update { version } => format!("update:{version}"),
            Facts::Commits { path, upstream, .. } => format!("commits\0{path}\0{upstream}"),
            Facts::Pull { path, number, .. } => format!("pull\0{path}\0{number}"),
            Facts::Issue { path, number, .. } => format!("issue\0{path}\0{number}"),
            Facts::Pulls { path, .. } => format!("pulls\0{path}"),
            Facts::Issues { path, .. } => format!("issues\0{path}"),
            Facts::Kept { path, copy, .. } => format!("kept\0{path}\0{copy}"),
            Facts::Error { text } => format!("error:{text}"),
            Facts::Native => "native".into(),
        }
    }

    /// The name of the repository, shown in front of the text.
    pub fn repo(&self) -> Option<&str> {
        match self {
            Facts::Update { .. } | Facts::Error { .. } | Facts::Native => None,
            Facts::Commits { repo, .. }
            | Facts::Pull { repo, .. }
            | Facts::Issue { repo, .. }
            | Facts::Pulls { repo, .. }
            | Facts::Issues { repo, .. }
            | Facts::Kept { repo, .. } => Some(repo),
        }
    }

    pub fn label(&self) -> Label {
        let one = |label: Label, number: &u64, title: &str, author: &str| {
            label.with("number", number).with("title", title).with("author", author)
        };
        match self {
            Facts::Update { version } => t("notices.update").with("version", version),
            Facts::Commits { upstream, count: 1, .. } => t("notices.commit").with("upstream", upstream),
            Facts::Commits { upstream, count, .. } => {
                t("notices.commits").with("upstream", upstream).with("count", count)
            }
            Facts::Pull { number, title, author, .. } => one(t("notices.pull"), number, title, author),
            Facts::Issue { number, title, author, .. } => one(t("notices.issue"), number, title, author),
            Facts::Pulls { count, .. } => t("notices.pulls").with("count", count),
            Facts::Issues { count, .. } => t("notices.issues").with("count", count),
            Facts::Kept { .. } => t("notices.kept"),
            Facts::Error { text } => Label::Plain(text.clone()),
            Facts::Native => t("interface.offerTitle"),
        }
    }
}

/// What to note about new pull requests or issues of a repository.
pub fn from_news(path: &str, repo: &str, kind: Kind, items: Vec<Item>) -> Vec<Facts> {
    let (path, repo, count) = (path.to_owned(), repo.to_owned(), items.len());
    if count > LISTED {
        return vec![match kind {
            Kind::Pulls => Facts::Pulls { path, repo, count },
            Kind::Issues => Facts::Issues { path, repo, count },
        }];
    }
    items
        .into_iter()
        .map(|Item { number, title, author, url }| {
            let (path, repo) = (path.clone(), repo.clone());
            match kind {
                Kind::Pulls => Facts::Pull { path, repo, number, title, author, url },
                Kind::Issues => Facts::Issue { path, repo, number, title, author, url },
            }
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Notice {
    #[serde(flatten)]
    pub facts: Facts,
    pub id: String,
    pub at: Millis,
    pub read: bool,
}

/// What is left of a profile that was deleted.
pub fn forget(profile: &str) -> Save {
    Save { key: format!("{KEY}{profile}"), value: Value::Null }
}

#[derive(Debug, Default)]
pub struct Notices {
    profile: Option<String>,
    /// Newest first.
    items: Vec<Notice>,
}

impl Notices {
    pub fn items(&self) -> &[Notice] {
        &self.items
    }

    pub fn unread(&self) -> usize {
        self.items.iter().filter(|notice| !notice.read).count()
    }

    /// The number at the bell.
    pub fn badge(&self) -> Option<String> {
        match self.unread() {
            0 => None,
            unread @ 1..=99 => Some(unread.to_string()),
            _ => Some("99+".into()),
        }
    }

    fn changed(&mut self) -> Option<Save> {
        self.items.truncate(LIMIT);
        let value = serde_json::to_value(&self.items).ok()?;
        Some(Save { key: format!("{KEY}{}", self.profile.as_deref()?), value })
    }

    /// Another profile is shown, with what was saved for it. What came in
    /// before the first one was known belongs to that one.
    pub fn load(&mut self, profile: &str, saved: Option<&Value>) -> Option<Save> {
        if self.profile.as_deref() == Some(profile) {
            return None;
        }
        if self.profile.is_some() {
            self.items.clear();
        }
        let early = self.items.len();
        let saved = saved.and_then(Value::as_array).into_iter().flatten();
        self.items.extend(saved.filter_map(|notice| Notice::deserialize(notice).ok()));
        self.items.truncate(LIMIT);
        self.profile = Some(profile.to_owned());
        if early > 0 {
            self.changed()
        } else {
            None
        }
    }

    /// The same news again replaces the older entry. `read` for what the user
    /// has seen as a message already.
    pub fn add(&mut self, now: Millis, facts: Facts, read: bool) -> Option<Save> {
        let id = facts.id();
        self.items.retain(|notice| notice.id != id);
        self.items.insert(0, Notice { facts, id, at: now, read });
        self.changed()
    }

    pub fn set_read(&mut self, read: bool, which: impl Fn(&Notice) -> bool) -> Option<Save> {
        let mut any = false;
        for notice in self.items.iter_mut().filter(|notice| notice.read != read) {
            if which(notice) {
                notice.read = read;
                any = true;
            }
        }
        if any {
            self.changed()
        } else {
            None
        }
    }

    pub fn remove(&mut self, id: &str) -> Option<Save> {
        let before = self.items.len();
        self.items.retain(|notice| notice.id != id);
        if self.items.len() < before {
            self.changed()
        } else {
            None
        }
    }

    pub fn clear(&mut self) -> Option<Save> {
        self.items.clear();
        self.changed()
    }

    /// Commits that have been pulled are no news any more. Call this with
    /// every status.
    pub fn settle_commits(&mut self, repo: &str, status: &StatusReport) -> Option<Save> {
        if status.behind != 0 {
            return None;
        }
        self.set_read(true, |notice| {
            matches!(&notice.facts, Facts::Commits { path, upstream, .. }
                if path == repo && status.upstream.as_ref() == Some(upstream))
        })
    }

    /// Neither is a version that is installed, or older than the `latest`.
    pub fn settle_updates(&mut self, latest: Option<&str>) -> Option<Save> {
        self.set_read(
            true,
            |notice| matches!(&notice.facts, Facts::Update { version } if Some(version.as_str()) != latest),
        )
    }
}
