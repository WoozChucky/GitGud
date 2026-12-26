//! The menus have to be those of the web interface. `menus.txt` has every one
//! of them for the situations in `menu-cases.json`, written by the web version
//! itself; this builds the same text and compares.

use std::fmt::Write;

use gud_git::{
    BranchInfo, GraphRow, RemoteBranchInfo, RemoteInfo, StashEntry, StatusEntry, StatusReport, SubmoduleInfo,
    SubmoduleState, TagInfo, WorktreeInfo,
};
use gud_i18n::Texts;
use gud_ui_core::changes::{Change, Discard, Kind, Side};
use gud_ui_core::menus::{self, Action, End, Entry, Facts, ResetMode, Start};
use gud_ui_core::repo::{Failure, Push, RemoteCheckout, Review};
use gud_ui_core::{Label, Question};
use serde_json::{json, Value};

use crate::{conflicted, modified, oid, renamed, status, untracked};

const CASES: &str = include_str!("../../../../app/ui/app/menu-cases.json");
const MENUS: &str = include_str!("../../../../app/ui/app/menus.txt");

/// Where the native menus differ from `menus.txt` on purpose.
const DIFFERENT: &[(&str, &str)] = &[
    // The web interface opens an empty menu.
    ("\n(empty)\n", "\n(no menu)\n"),
];

/// What a situation leaves out is empty, 0 or false.
fn text(given: &Value, name: &str) -> String {
    maybe(given, name).unwrap_or_default()
}

fn maybe(given: &Value, name: &str) -> Option<String> {
    given[name].as_str().map(str::to_owned)
}

fn is(given: &Value, name: &str) -> bool {
    given[name].as_bool().unwrap_or(false)
}

fn list<T>(given: &Value, name: &str, read: impl Fn(&Value) -> T) -> Vec<T> {
    given[name].as_array().into_iter().flatten().map(read).collect()
}

fn name_of(given: &Value) -> String {
    given.as_str().unwrap().to_owned()
}

fn read_branch(given: &Value) -> BranchInfo {
    BranchInfo {
        name: text(given, "name"),
        oid: text(given, "oid"),
        upstream: maybe(given, "upstream"),
        ahead: given["ahead"].as_i64().unwrap_or(0) as i32,
        behind: 0,
        is_current: is(given, "is_current"),
        subject: String::new(),
    }
}

fn read_remote_branch(given: &Value) -> RemoteBranchInfo {
    let (remote, name) = given.as_str().unwrap().split_once('/').unwrap();
    RemoteBranchInfo { name: name.into(), remote: remote.into(), oid: String::new(), subject: String::new() }
}

fn read_worktree(given: &Value) -> WorktreeInfo {
    WorktreeInfo {
        path: text(given, "path"),
        head_oid: String::new(),
        branch: maybe(given, "branch"),
        prunable: maybe(given, "prunable"),
        is_main: is(given, "is_main"),
    }
}

fn read_commit(given: &Value) -> GraphRow {
    GraphRow {
        oid: text(given, "oid"),
        lane: 0,
        parents: list(given, "parents", name_of),
        subject: text(given, "subject"),
        author_name: String::new(),
        author_email: String::new(),
        author_time: 0,
        refs: vec![],
        is_head: is(given, "is_head"),
    }
}

fn read_tag(given: &Value) -> TagInfo {
    let nothing = String::new;
    TagInfo { name: name_of(given), annotated: false, oid: nothing(), subject: nothing(), date: nothing() }
}

fn read_stash(given: &Value) -> StashEntry {
    StashEntry { index: text(given, "index"), oid: text(given, "oid"), subject: text(given, "subject") }
}

fn read_change(given: &Value) -> StatusEntry {
    let (kind, fields) = given.as_object().unwrap().iter().next().unwrap();
    let (path, xy) = (text(fields, "path"), text(fields, "xy"));
    match kind.as_str() {
        "Untracked" => untracked(&path),
        "Modified" => modified(&path, &xy),
        "Renamed" => renamed(&text(fields, "orig_path"), &path, &xy),
        "Conflicted" => conflicted(&path),
        other => panic!("{other}"),
    }
}

struct Repo {
    current: Option<String>,
    branches: Vec<BranchInfo>,
    remotes: Vec<RemoteInfo>,
    remote_branches: Vec<RemoteBranchInfo>,
    worktrees: Vec<WorktreeInfo>,
    hidden: Vec<String>,
    texts: Texts,
}

impl Repo {
    fn new(case: &Value) -> Self {
        Repo {
            current: maybe(case, "branch"),
            branches: list(case, "branches", read_branch),
            remotes: list(case, "remotes", |given| RemoteInfo {
                name: text(given, "name"),
                url: text(given, "url"),
            }),
            remote_branches: list(case, "remoteBranches", read_remote_branch),
            worktrees: list(case, "worktrees", read_worktree),
            hidden: list(case, "hidden", name_of),
            texts: Texts::new("en"),
        }
    }

    fn facts(&self) -> Facts<'_> {
        Facts {
            current: self.current.as_deref(),
            branches: &self.branches,
            remotes: &self.remotes,
            remote_branches: &self.remote_branches,
            worktrees: &self.worktrees,
            hidden: &self.hidden,
        }
    }

    fn text(&self, label: &Label) -> String {
        label.text(&self.texts)
    }

    fn asks(&self, question: &Question, warning: Option<&Label>) -> String {
        let mut message = self.text(&question.message);
        if let Some(warning) = warning {
            write!(message, "\n\n{}", self.text(warning)).unwrap();
        }
        let yes = question.yes.as_ref().map(|yes| self.text(yes)).unwrap_or_default();
        says(
            if question.danger { "ask in red" } else { "ask" },
            &[&self.text(&question.title), &message, &yes],
        )
    }

    fn checkout(&self, target: &str) -> String {
        let done = self.texts.with("toasts.checkedOut", &[("target", &target)]);
        call("checkout_branch", json!({ "target": target })) + "; " + &says("say", &[&done])
    }

    fn merge(&self, revision: &str, name: &str, ff_only: bool) -> String {
        let done = self.texts.with("toasts.merged", &[("name", &name)]);
        call("repo_merge", json!({ "oid": revision, "ffOnly": ff_only })) + "; " + &says("say", &[&done])
    }

    fn push(&self, push: Push) -> String {
        call(
            "push_repo",
            json!({ "remote": push.remote, "branch": push.branch, "setUpstream": push.set_upstream }),
        )
    }

    fn form(&self, title: &str, start: &Start, then: String) -> String {
        let message = self.texts.with("modal.startingAt", &[("start", &start.label)]);
        says("form", &[self.texts.get(title), &message]) + "; " + &then
    }

    fn branch(&self, name: &str) -> &BranchInfo {
        self.branches.iter().find(|branch| branch.name == name).unwrap()
    }

    /// What the action does until git has to answer, as `menus.test.ts` writes
    /// it. Checking out and merging work at once there. Every form is filled in with N, U and D.
    fn does(&self, action: &Action) -> String {
        let done = match action {
            Action::None | Action::Menu(_) => panic!("nothing to choose"),
            Action::Copy(text) | Action::CopyLink(Some(text)) => says("copy", &[text]),
            Action::CopyLink(None) => says("say", &[self.texts.get("toasts.noWebPage")]),
            Action::CopyMessage(oid) | Action::EditMessage(oid) => {
                call("commit_message", json!({ "oid": oid }))
            }
            Action::Fetch(remote) => call("fetch_remote", json!({ "remote": remote })),
            Action::EditRemote { name, .. } => {
                let title = self.texts.with("modal.editRemote", &[("name", name)]);
                says("form", &[&title, ""])
                    + "; "
                    + &call("set_remote_url", json!({ "name": name, "url": "U" }))
            }
            Action::RemoveRemote(name) => call("remove_remote", json!({ "name": name })),
            Action::Checkout(target) => self.checkout(target),
            Action::CheckoutRemote { remote, name } => {
                let is_it = |other: &&RemoteBranchInfo| other.remote == *remote && other.name == *name;
                let target = self.remote_branches.iter().find(is_it).unwrap();
                let status = StatusReport { branch: self.current.clone(), ..status(vec![]) };
                match RemoteCheckout::next(target, &self.branches, &status) {
                    RemoteCheckout::Create { name, start } => {
                        call("create_branch", json!({ "name": name, "startPoint": start }))
                    }
                    RemoteCheckout::Switch(name) => self.checkout(&name),
                    RemoteCheckout::Forward(_) | RemoteCheckout::Done => String::new(),
                }
            }
            Action::Pull => "pull_repo".into(),
            Action::PushBranch(name) => self.push(Push::branch(self.branch(name), &self.remotes).unwrap()),
            Action::PushForReview(name) => {
                let review = Review::of(self.branch(name), &self.remotes, &self.remote_branches).unwrap();
                match review.push {
                    Some(push) => self.push(push),
                    None => says("pull request", &[&review.remote, name]),
                }
            }
            Action::PullRequest { remote, branch } => says("pull request", &[remote, branch]),
            Action::SetUpstream { branch, upstream } => {
                call("set_upstream", json!({ "name": branch, "upstream": upstream }))
            }
            Action::Merge { revision, name, ff_only } => self.merge(revision, name, *ff_only),
            Action::Rebase(base) => call("repo_rebase_onto", json!({ "base": base })),
            Action::InteractiveRebase(base) => call("repo_rebase_start", json!({ "base": base })),
            Action::CheckoutAndMerge { branch, source, ff_only } => {
                self.checkout(branch) + "; " + &self.merge(source, source, *ff_only)
            }
            Action::PushTo { remote, branch } => {
                call("repo_push_head_to", json!({ "remote": remote, "branch": branch }))
            }
            Action::SetHidden { branches, hidden } => format!("hide {} {hidden}", json!(branches)),
            Action::RenameBranch(name) => {
                let form = says("form", &[self.texts.get("modal.renameBranch"), ""]);
                form + "; " + &call("rename_branch", json!({ "old": name, "new": "N" }))
            }
            Action::DeleteBranch(name) => call("delete_branch", json!({ "name": name, "force": false })),
            Action::DeleteRemoteBranch { remote, name, local } => {
                let (question, warning) = menus::delete_remote_branch(remote, name, local.as_deref(), 2);
                let count = json!({ "local": local, "remote": format!("{remote}/{name}") });
                let delete = json!({ "remote": remote, "name": name });
                [
                    call("commits_only_on", count),
                    self.asks(&question, warning.as_ref()),
                    call("delete_remote_branch", delete),
                ]
                .join("; ")
            }
            Action::CreateBranch(start) => {
                let create = call("create_branch", json!({ "name": "N", "startPoint": start.revision }));
                self.form("modal.createBranch", start, create)
            }
            Action::CreateTag(start) => {
                let tag = json!({ "name": "N", "target": start.revision, "message": null, "force": false });
                self.form("modal.createTag", start, call("repo_tag_create", tag))
            }
            Action::AddWorktree(start) => {
                let worktree = json!({ "dir": "D", "branch": null, "base": start.revision, "detach": false });
                self.form("modal.addWorktree", start, call("repo_worktree_add", worktree))
            }
            Action::CherryPick(oid) => call("repo_cherry_pick", json!({ "oids": [oid] })),
            Action::Revert { oid, is_merge } => {
                call("repo_revert", json!({ "oid": oid, "mainline": is_merge.then_some(1) }))
            }
            Action::Reset { oid, mode } => {
                let mode = match mode {
                    ResetMode::Soft => "soft",
                    ResetMode::Mixed => "mixed",
                    ResetMode::Hard => "hard",
                };
                call("repo_reset", json!({ "oid": oid, "mode": mode }))
            }
            Action::RecomposeMessage(oid) => {
                let panel = says("panel", &[self.texts.get("modal.recomposeCommit"), ""]);
                panel + "; " + &call("ai_recompose_commit_message", json!({ "oid": oid }))
            }
            Action::Explain { target, subject } => {
                let panel = says("panel", &[self.texts.get("settings.ai.explainTitle"), subject]);
                panel + "; " + &call("ai_explain_changes", json!({ "target": target }))
            }
            Action::PushTag(name) => self.push(Push::tag(name, &self.remotes).unwrap()),
            Action::DeleteTag(name) => call("repo_tag_delete", json!({ "name": name })),
            Action::StashPop(_) => call("repo_stash_pop", json!({ "index": "stash@{0}" })),
            Action::StashApply(_) => call("repo_stash_apply", json!({ "index": "stash@{0}" })),
            Action::StashDrop { .. } => call("repo_stash_drop", json!({ "index": "stash@{0}" })),
            Action::OpenWorktree(path) => says("open", &[path]),
            Action::PruneWorktrees => "repo_worktree_prune".into(),
            Action::RemoveWorktree(dir) => {
                call("repo_worktree_remove", json!({ "dir": dir, "force": false }))
            }
            Action::OpenSubmodule { .. } | Action::UpdateSubmodule { .. } => panic!("in no menu"),
            Action::Stage(paths) => call("stage_files", json!({ "paths": paths })),
            Action::Unstage(paths) => call("unstage_files", json!({ "paths": paths })),
            Action::Discard(discard) => {
                let (tracked, untracked) = discard.clone().into_paths();
                call("discard_files", json!({ "tracked": tracked, "untracked": untracked }))
            }
            Action::OpenInEditor(path) => call("open_file_in_editor", json!({ "file": path })),
            Action::OpenInDiffTool { path, staged } => {
                call("open_in_diff_tool", json!({ "file": path, "staged": staged }))
            }
        };
        match action.question() {
            Some(question) => format!("{}; {done}", self.asks(&question, None)),
            None => done,
        }
    }

    fn write(&self, out: &mut String, entries: &[Entry], indent: &str) {
        assert!(!entries.is_empty());
        for (at, entry) in entries.iter().enumerate() {
            assert!(at > 0 || !entry.separator, "a line above the first entry");
            if entry.separator {
                writeln!(out, "{indent}---").unwrap();
            }
            write!(out, "{indent}{}", self.text(&entry.label)).unwrap();
            for (flag, text) in [(!entry.enabled, " (off)"), (entry.danger, " (red)")] {
                out.push_str(if flag { text } else { "" });
            }
            match &entry.action {
                Action::Menu(entries) => {
                    out.push_str(" >\n");
                    self.write(out, entries, &format!("{indent}    "));
                }
                action if entry.enabled => writeln!(out, " => {}", self.does(action)).unwrap(),
                _ => out.push('\n'),
            }
        }
    }
}

/// The value as `JSON.stringify` writes it.
fn says(what: &str, texts: &[&str]) -> String {
    let mut said = what.to_owned();
    for text in texts {
        write!(said, " {}", json!(text)).unwrap();
    }
    said
}

fn call(command: &str, args: Value) -> String {
    let mut args: Vec<_> = args.as_object().unwrap().clone().into_iter().collect();
    args.sort_by(|a, b| a.0.cmp(&b.0));
    args.iter().fold(command.to_owned(), |line, (name, value)| format!("{line} {name}={value}"))
}

fn end(text: &str) -> End<'_> {
    match text.split_once(' ') {
        None => End::Commit,
        Some(("branch", name)) => End::Branch(name),
        Some((_, name)) => End::RemoteBranch(name),
    }
}

fn written() -> String {
    let cases: Vec<Value> = serde_json::from_str(CASES).unwrap();
    let mut out = String::new();
    for case in &cases {
        let repo = Repo::new(case);
        let facts = repo.facts();
        write!(out, "\n# {}\n", text(case, "name")).unwrap();
        let mut menu = |name: String, entries: Option<Vec<Entry>>| {
            write!(out, "\n## {name}\n").unwrap();
            match entries {
                Some(entries) => repo.write(&mut out, &entries, ""),
                None => out.push_str("(no menu)\n"),
            }
        };
        for remote in &repo.remotes {
            menu(format!("remote {}", remote.name), Some(menus::remote(remote)));
        }
        for branch in &repo.branches {
            menu(format!("branch {}", branch.name), Some(menus::branch(&facts, branch)));
        }
        for branch in &repo.remote_branches {
            let name = format!("remote branch {}/{}", branch.remote, branch.name);
            menu(name, Some(menus::remote_branch(&facts, branch)));
        }
        for row in list(case, "commits", read_commit) {
            menu(format!("commit {}", &row.oid[..7]), Some(menus::commit(&facts, &row)));
        }
        for tag in list(case, "tags", read_tag) {
            menu(format!("tag {}", tag.name), Some(menus::tag(&facts, &tag)));
        }
        for stash in list(case, "stashes", read_stash) {
            menu(format!("stash {}", stash.index), Some(menus::stash(&stash)));
        }
        for worktree in &repo.worktrees {
            menu(format!("worktree {}", worktree.path), Some(menus::worktree(worktree)));
        }
        for entry in list(case, "changes", read_change) {
            let change = Change::of(&entry).unwrap();
            for (side, name) in [(Side::Unstaged, "unstaged"), (Side::Staged, "staged")] {
                // The web interface has those in conflict in both lists.
                if change.is_on(side) || change.kind == Kind::Conflicted {
                    menu(format!("{name} {}", change.path), Some(menus::change(&change, side)));
                }
            }
        }
        for [from, onto] in list(case, "drops", |ends| [0, 1].map(|at| name_of(&ends[at]))) {
            let entries = menus::after_drop(&facts, end(&from), end(&onto), &"b".repeat(40));
            menu(format!("{from} dropped on {onto}"), entries);
        }
    }
    out.trim_start().to_owned()
}

#[test]
fn are_those_of_the_web_interface() {
    let mut web = MENUS.replace("\r\n", "\n");
    for (there, here) in DIFFERENT {
        assert!(web.contains(there), "no difference any more: {there}");
        web = web.replace(there, here);
    }
    let here = written();
    let (here, web): (Vec<&str>, Vec<&str>) = (here.lines().collect(), web.lines().collect());
    if let Some(at) = (0..here.len().max(web.len())).find(|&at| here.get(at) != web.get(at)) {
        let near = |lines: &[&str]| lines[at.saturating_sub(6)..lines.len().min(at + 4)].join("\n");
        panic!("line {}\n\nnative:\n{}\n\nweb:\n{}", at + 1, near(&here), near(&web));
    }
    assert!(here.len() > 900);
}

fn remote(name: &str) -> RemoteInfo {
    RemoteInfo { name: name.into(), url: "https://github.com/o/r".into() }
}

fn branch(name: &str, upstream: Option<&str>) -> BranchInfo {
    read_branch(&json!({ "name": name, "oid": oid(1), "upstream": upstream }))
}

fn find<'a>(entries: &'a [Entry], key: &str) -> &'a Entry {
    let is_it = |entry: &&Entry| matches!(&entry.label, Label::Text { key: other, .. } if *other == key);
    entries.iter().find(is_it).unwrap_or_else(|| panic!("no {key}"))
}

/// The web interface takes what is before the first slash for the remote.
#[test]
fn a_remote_may_have_a_slash_in_its_name() {
    let (remotes, branches) = ([remote("team/api"), remote("origin")], [branch("x", Some("team/api/y"))]);
    let facts = Facts { current: Some("main"), remotes: &remotes, branches: &branches, ..Facts::default() };
    let entries = menus::branch(&facts, &branches[0]);
    let Action::Menu(copy) = &find(&entries, "menu.copy").action else { panic!() };
    let link = Action::CopyLink(Some("https://github.com/o/r/tree/y".into()));
    assert_eq!(find(copy, "menu.copyBranchLink").action, link);
    let entries =
        menus::after_drop(&facts, End::Branch("main"), End::RemoteBranch("team/api/y"), "").unwrap();
    let push = Action::PushTo { remote: "team/api".into(), branch: "y".into() };
    assert_eq!(find(&entries, "menu.pushTo").action, push);
}

#[test]
fn a_branch_that_follows_a_local_one_is_not_published_yet() {
    let (remotes, branches) = ([remote("origin")], [branch("x", Some("main"))]);
    let facts = Facts { remotes: &remotes, branches: &branches, ..Facts::default() };
    let entries = menus::branch(&facts, &branches[0]);
    assert!(find(&entries, "menu.publish").enabled);
    let Action::Menu(copy) = &find(&entries, "menu.copy").action else { panic!() };
    assert!(!find(copy, "menu.copyBranchLink").enabled);
}

#[test]
fn a_renamed_file_is_unstaged_under_both_names() {
    let entry = renamed("old", "new", "R.");
    let entries = menus::change(&Change::of(&entry).unwrap(), Side::Staged);
    assert_eq!(find(&entries, "menu.unstage").action, Action::Unstage(vec!["new".into(), "old".into()]));
}

#[test]
fn a_refusal_of_git_leads_to_a_second_question() {
    let texts = Texts::new("en");
    let ask = |action: &Action, text: &str| {
        let Question { title, message, yes, danger } = action.question_after(&Failure::new(text))?;
        assert!(message.text(&texts).contains('x'));
        Some((title.text(&texts), yes.unwrap().text(&texts), danger))
    };
    let wanted = |title, yes, danger| Some((texts.get(title).to_owned(), texts.get(yes).to_owned(), danger));
    let checkout = Action::Checkout("x".into());
    let stash = wanted("modal.checkoutBlocked", "modal.stashAndCheckout", false);
    assert_eq!(ask(&checkout, "error: a would be overwritten by checkout"), stash);
    assert_eq!(ask(&checkout, "fatal: x"), None);
    let delete = Action::DeleteBranch("x".into());
    let force = wanted("modal.deleteBranchForce", "common.delete", true);
    assert_eq!(ask(&delete, "error: the branch 'x' is not fully merged"), force);
    let remove = Action::RemoveWorktree("C:/x".into());
    let discard = wanted("menu.removeWorktree", "modal.discardAndRemove", true);
    assert_eq!(ask(&remove, "fatal: 'C:/x' contains modified or untracked files"), discard);
    assert_eq!(ask(&remove, "error: the branch 'x' is not fully merged"), None);
}

#[test]
fn deleting_on_a_remote_warns_only_when_commits_are_lost() {
    let warning = |lost| {
        menus::delete_remote_branch("origin", "x", None, lost).1.map(|text| text.text(&Texts::new("en")))
    };
    assert_eq!(warning(0), None);
    assert!(warning(1).unwrap().starts_with("1 commit is"), "{:?}", warning(1));
    assert!(warning(3).unwrap().starts_with("3 commits are"));
}

#[test]
fn several_files_are_discarded_with_one_question() {
    let texts = Texts::new("en");
    let ask = |tracked: &[&str], untracked: &[&str]| {
        let own = |paths: &[&str]| paths.iter().map(|path| path.to_string()).collect();
        let discard = Discard { tracked: own(tracked), untracked: own(untracked), ..Discard::default() };
        Action::Discard(discard).question().unwrap().message.text(&texts)
    };
    assert!(ask(&[], &["new.ts"]).contains("new.ts"));
    assert_eq!(ask(&["a"], &["b", "c"]), texts.with("modal.discardAllHint", &[("n", &3)]));
}

#[test]
fn a_submodule_that_is_not_there_is_downloaded_first() {
    let submodule = |state| SubmoduleInfo { path: "lib".into(), oid: oid(1), state, describe: None };
    let entries = menus::submodule(&submodule(SubmoduleState::Uninitialized));
    let texts = Texts::new("en");
    let question = find(&entries, "menu.openSubmodule").action.question().unwrap();
    assert!(question.message.text(&texts).contains("lib"));
    let download = texts.get("tabs.submodules.download");
    assert_eq!((question.yes.unwrap().text(&texts).as_str(), question.danger), (download, false));
    let entries = menus::submodule(&submodule(SubmoduleState::Modified));
    assert_eq!(find(&entries, "menu.openSubmodule").action.question(), None);
    let lines: Vec<bool> = entries.iter().map(|entry| entry.separator).collect();
    assert_eq!(lines, [false, true, false, true]);
    let newest = Action::UpdateSubmodule { path: "lib".into(), newest: true };
    assert_eq!(find(&entries, "menu.updateSubmoduleRemote").action, newest);
}

#[test]
fn a_folder_of_branches_is_hidden_until_all_of_it_is() {
    let branches = [branch("feat/a", None), branch("feat/b", None)];
    let hidden = ["feat/a".to_owned(), "feat/b".to_owned(), "x".to_owned()];
    let of = |hidden: &[String]| {
        let facts = Facts { branches: &branches, hidden, ..Facts::default() };
        menus::folder(&facts, &[&branches[0], &branches[1]]).remove(0)
    };
    let names = || vec!["feat/a".to_owned(), "feat/b".to_owned()];
    assert_eq!(of(&hidden[..1]).action, Action::SetHidden { branches: names(), hidden: true });
    assert_eq!(of(&hidden).action, Action::SetHidden { branches: names(), hidden: false });
}

/// The web interface has none there.
#[test]
fn a_line_of_the_reflog_brings_its_commit_back() {
    let oid = oid(7);
    let entries = menus::reflog(&oid, "commit: Lost");
    let Action::CreateBranch(start) = &find(&entries, "menu.createBranchHere").action else { panic!() };
    assert_eq!(start.revision, oid);
    assert_eq!(start.label, format!("{} commit: Lost", &oid[..7]));
    assert!(matches!(&find(&entries, "menu.checkoutCommit").action, Action::Checkout(of) if *of == oid));
    assert!(matches!(&find(&entries, "menu.cherryPick").action, Action::CherryPick(of) if *of == oid));
}
