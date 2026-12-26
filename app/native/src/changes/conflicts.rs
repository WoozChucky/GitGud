//! What can be done with files in conflict, and with those that are solved.
//! `crate::merge` solves one line by line.

use gpui::{App, Entity, SharedString, Window};
use gud_app::account::OTHER_CONFLICT;
use gud_git::ops::conflicts::{ConflictFile, Stages};
use gud_git::ops::Undone;
use gud_ui_core::repo::Operation;
use gud_ui_core::{stopped, t};

use super::says;
use crate::app::{actions, flow, RepoState};
use crate::merge;
use crate::texts::{texts, Translate as _};

/// Why this file cannot be marked as solved the way it is. Its markers would be
/// committed, and what is in the editor would not.
pub(super) fn not_markable(file: &ConflictFile, repo: &RepoState, cx: &App) -> Option<SharedString> {
    let is_there = file.binary || file.worktree.is_some();
    // Theirs would be gone without a word.
    let is_untouched = file.is_still_ours && file.has_theirs;
    if merge::is_unsaved(repo, &file.path, cx) {
        Some(cx.t("conflicts.unsaved"))
    } else if let Some(error) = &file.error {
        Some(error.clone().into())
    } else if file.has_markers {
        Some(cx.t("conflicts.hasMarkers"))
    } else {
        (!is_there || is_untouched).then(|| cx.t("conflicts.mustChoose"))
    }
}

/// Stages the file as it is. Another program can have written into it since it was
/// looked at, so that is done once more.
pub(super) async fn mark(flow: &mut flow::Flow, seen: ConflictFile) {
    let repo = flow.repo().clone();
    let unseen = flow.with(|cx| merge::unseen(repo.read(cx), &seen, cx));
    let question = merge::is_unseen(&seen.path, unseen, t("tabs.changes.stageResolved"));
    if unseen > 0 && !flow.ask(question).await {
        return;
    }
    let steps = async |flow: &mut flow::Flow| {
        let read = |core: gud_app::Core, repo| async move { core.repo_conflicts(repo).await };
        let now = match flow.ask_core(read).await {
            Ok(files) => files.into_iter().find(|file| file.path == seen.path),
            Err(error) => return Some(Err(error)),
        };
        let Some(now) = now.filter(|now| now.stages == seen.stages) else {
            return Some(Err(OTHER_CONFLICT.to_owned()));
        };
        if let Some(why) = flow.with(|cx| not_markable(&now, repo.read(cx), cx)) {
            return Some(Err(why.to_string()));
        }
        if !flow.settled().await {
            return None;
        }
        let work = |core: gud_app::Core, repo| async move {
            core.repo_resolve_conflict(repo, now.path, "accept".into(), None, Some(now.stages)).await
        };
        Some(flow.ask_core(work).await)
    };
    let ended = flow.run_steps(None, Operation::ResolveConflict, steps).await;
    flow.say(ended, None);
}

/// Stages all of these that somebody has solved, and says what was left out.
pub(super) fn mark_all(repo: &Entity<RepoState>, window: &mut Window, cx: &mut App) {
    let of = repo.read(cx);
    let (unsaved, files): (Vec<_>, Vec<_>) =
        of.data().conflicts.iter().partition(|file| merge::is_unsaved(of, &file.path, cx));
    let (unseen, files): (Vec<_>, Vec<_>) =
        files.into_iter().partition(|file| merge::unseen(of, file, cx) > 0);
    let [unsaved, unseen] =
        [unsaved, unseen].map(|files| files.into_iter().map(|file| file.path.clone()).collect::<Vec<_>>());
    let files: Vec<_> = files.into_iter().map(|file| (file.path.clone(), file.stages.clone())).collect();
    flow::start(repo, window, cx, async move |flow| {
        let mut marked = None;
        let steps = async |flow: &mut flow::Flow| {
            if !flow.settled().await {
                return None;
            }
            let work = |core: gud_app::Core, repo| async move { core.repo_mark_solved(repo, files).await };
            Some(flow.ask_core(work).await.map(|done| marked = Some(done)))
        };
        let ended = flow.run_steps(None, Operation::ResolveConflict, steps).await;
        flow.say(ended, None);
        if let Some(marked) = marked {
            let said = stopped::marked(&marked, &unsaved, &unseen);
            let lines =
                flow.with(|cx| said.iter().map(|line| line.text(&texts(cx))).collect::<Vec<_>>().join("\n"));
            flow.tell(gud_ui_core::Label::Plain(lines));
        }
    });
}

/// Makes the conflict of a solved file again. What it has now can be brought back.
pub(crate) fn undo(
    repo: &Entity<RepoState>,
    path: &str,
    window: &mut Window,
    cx: &mut App,
    done: impl FnOnce(&mut App) + 'static,
) {
    let solved = repo.read(cx).data().solved.iter().find(|file| file.path == path);
    let Some(stages) = solved.map(|file| file.stages.clone()) else { return };
    let path = path.to_owned();
    flow::start(repo, window, cx, async move |flow| {
        undo_it(flow, path, stages).await;
        flow.with(done);
    });
}

async fn undo_it(flow: &mut flow::Flow, path: String, stages: Stages) {
    let mut even_if_lost = false;
    loop {
        let mut undone = None;
        let steps = async |flow: &mut flow::Flow| {
            if !flow.settled().await {
                return None;
            }
            let (file, stages) = (path.clone(), stages.clone());
            let work = |core: gud_app::Core, repo| async move {
                core.repo_undo_solved(repo, file, stages, even_if_lost).await
            };
            Some(flow.ask_core(work).await.map(|how| undone = Some(how)))
        };
        let ended = flow.run_steps(None, Operation::ResolveConflict, steps).await;
        flow.say(ended, None);
        match undone {
            Some(Undone::WouldLose) if !even_if_lost => {
                if !flow.ask(stopped::before_undo(&path)).await {
                    return;
                }
                even_if_lost = true;
            }
            Some(Undone::Done { kept: Some(copy) }) if flow.holds() => {
                let repo = flow.read(|repo| repo.path().to_owned());
                return flow.with(|cx| actions::tell_kept(repo, copy, true, cx));
            }
            _ => return,
        }
    }
}

/// What happened to the file on each side, from Git's two letters.
pub(super) fn kind(xy: &str, cx: &App) -> SharedString {
    match xy {
        "UU" => cx.t("tabs.changes.conflictKinds.UU"),
        "AA" => cx.t("tabs.changes.conflictKinds.AA"),
        "DD" => cx.t("tabs.changes.conflictKinds.DD"),
        "DU" => cx.t("tabs.changes.conflictKinds.DU"),
        "UD" => cx.t("tabs.changes.conflictKinds.UD"),
        "AU" => cx.t("tabs.changes.conflictKinds.AU"),
        "UA" => cx.t("tabs.changes.conflictKinds.UA"),
        other => other.to_owned().into(),
    }
}

/// Starts the program from the settings of Git that solves conflicts.
pub(crate) fn open_tool(repo: &Entity<RepoState>, path: &str, window: &mut Window, cx: &mut App) {
    let path = path.to_owned();
    flow::start(repo, window, cx, async move |flow| {
        let open = |core: gud_app::Core, repo| async move { core.open_in_merge_tool(repo, path).await };
        if let Some(tool) = flow.get(open).await {
            flow.tell(t("tabs.changes.toolLaunched").with("tool", tool));
        }
    });
}

/// Puts a text, one of the sides or nothing in the place of the file, and asks
/// before when another program has changed or solved it since. A text for `keep`
/// has conflicts in it, so it never goes into a file that has none any more.
/// With `of`, the versions of a conflict, nothing is written into another one.
/// It does not wait for its turn: what was written until then would be lost.
/// The answer is whether it worked, or None when it was not to be done. The
/// reason was told.
pub(crate) async fn replace(
    flow: &mut flow::Flow,
    path: &str,
    of: Option<&Stages>,
    known: &[Option<String>],
    strategy: &'static str,
    content: Option<String>,
) -> Option<bool> {
    let has_text = matches!(strategy, "manual" | "keep");
    let mut agreed = None;
    loop {
        let turn = flow.turn_now("toasts.resolveBusy")?;
        let mut other = None;
        let mut is_next = false;
        let steps = async |flow: &mut flow::Flow| {
            let read = |core: gud_app::Core, repo| async move { core.repo_conflicts(repo).await };
            let mut conflicts = match flow.ask_core(read).await {
                Ok(conflicts) => conflicts.into_iter(),
                Err(error) => return Some(Err(error)),
            };
            let now = conflicts.find(|file| file.path == path);
            if now.as_ref().is_some_and(|now| of.is_some_and(|of| *of != now.stages)) {
                is_next = true;
                return None;
            }
            let stages = now.as_ref().map(|now| now.stages.clone()).unwrap_or_default();
            // None once it is solved, and in it None when it is no text or gone.
            let now = now.map(|file| file.worktree);
            let is_known = match &now {
                // There was a text, and there is none now.
                Some(None) if has_text => false,
                Some(text) => known.contains(text),
                // Git has no sides any more, and says so.
                None => matches!(strategy, "ours" | "theirs"),
            };
            if !is_known && agreed.as_ref() != Some(&now) {
                other = Some(now);
                return None; // the others do not wait for the answer
            }
            if !flow.settled().await {
                return None;
            }
            let (file, content) = (path.to_owned(), content.clone());
            let solve = |core: gud_app::Core, repo| async move {
                core.repo_resolve_conflict(repo, file, strategy.to_owned(), content, Some(stages)).await
            };
            Some(flow.ask_core(solve).await)
        };
        let ended = flow.run_steps(Some(turn), Operation::ResolveConflict, steps).await;
        if is_next {
            let text = flow.with(|cx| t("merge.nextHint").with("path", path).text(&texts(cx)));
            flow.fail(&text);
            return None;
        }
        let Some(now) = other else { return Some(flow.say(ended, None)) };
        if now.is_none() && strategy == "keep" {
            let text = flow.with(|cx| t("merge.goneHint").with("path", path).text(&texts(cx)));
            flow.fail(&text);
            return None;
        }
        let question = flow.with(|cx| says(cx).replace(path, now.is_none(), has_text));
        if !flow.ask(question).await {
            return None;
        }
        agreed = Some(now);
    }
}
