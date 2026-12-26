//! What the AI is asked for: a message for a commit, another one for the last
//! commit, an explanation of changes, and what to make of conflicts. Nothing is
//! sent to a provider before somebody presses the button for it.

mod explanation;
mod write;

use std::future::Future;

use futures::channel::oneshot;
use futures::future::{select, Either};
use gpui::App;
use gud_app::ai::{OpenConflict, Solutions};
use gud_app::{Core, ProfileId};
use gud_git::ops::Stages;
use gud_ui_core::history::SettingsTab;

pub use explanation::{explain, recompose};
pub use write::write_button;

use crate::app::{AppModel, RepoState};
use crate::settings;

/// Whether the buttons and menu entries for it can be used.
pub const IS_THERE: bool = true;

/// What is sent to the provider, each with what the core wants to know.
enum Question {
    Message { scope: &'static str, draft: String },
    Explain { target: String },
    Reword { oid: String },
}

/// The answer of the provider that is chosen in the profile of the repository. When it is
/// dropped nobody waits any more, and the request ends.
fn ask(repo: &RepoState, question: Question) -> impl Future<Output = Result<String, String>> + 'static {
    request(repo, |core, profile, path| async move {
        match question {
            Question::Message { scope, draft } => {
                core.ai_generate_commit_message(profile, path, scope.to_owned(), draft).await
            }
            Question::Explain { target } => core.ai_explain_changes(profile, path, target).await,
            Question::Reword { oid } => core.ai_recompose_commit_message(profile, path, oid).await,
        }
    })
}

/// The same about conflicts of a file: only about those that are `open`.
pub(crate) fn solve(
    repo: &RepoState,
    file: String,
    stages: Stages,
    open: Vec<OpenConflict>,
) -> impl Future<Output = Result<Solutions, String>> + 'static {
    request(repo, |core, profile, path| async move {
        core.ai_solve_conflicts(profile, path, file, stages, open).await
    })
}

fn request<T: Send + 'static, F: Future<Output = Result<T, String>> + Send + 'static>(
    repo: &RepoState,
    work: impl FnOnce(Core, ProfileId, String) -> F + Send + 'static,
) -> impl Future<Output = Result<T, String>> + 'static {
    let (path, profile) = (repo.path().to_owned(), repo.profile().clone());
    let (waits, is_gone) = oneshot::channel::<()>();
    let work = |core: Core| async move {
        match select(Box::pin(work(core, profile, path)), is_gone).await {
            Either::Left((answer, _)) => answer,
            Either::Right(_) => Err(String::new()), // which nobody reads
        }
    };
    let answer = repo.bridge().core().run(work);
    async move {
        let _waits = waits;
        answer.await
    }
}

/// Whether the AI can be asked now. Without a provider the settings open, where
/// one is chosen; while another profile is on its way it is not known whose
/// provider that would be.
pub(crate) fn can_ask(cx: &mut App) -> bool {
    let model = AppModel::get(cx);
    if model.read(cx).is_switching() {
        return false;
    }
    let has_provider = model.read(cx).ai().is_some();
    if !has_provider {
        cx.defer(|cx| settings::open(SettingsTab::Ai, cx));
    }
    has_provider
}
