//! Work that takes several steps: ask, run Git, read the repository again, say
//! how it went. It is written from top to bottom:
//!
//! ```ignore
//! flow::start(&repo, window, cx, async move |flow| {
//!     if flow.ask(question).await {
//!         let ended = flow.run(Operation::Merge, |core, path| core.repo_merge(path, oid, None)).await;
//!         flow.say(ended, t("toasts.merged").with("name", name));
//!     }
//! });
//! ```
//!
//! A command that has begun runs to its end, also when its tab is closed. When
//! another profile was chosen meanwhile, it is the last step: no other command
//! starts, nothing is asked and nothing is said. The steps go on as after a no.

use std::future::Future;
use std::pin::pin;

use futures::future::{select, Either};
use gpui::{App, AsyncWindowContext, Entity, Task, Window};
use gud_app::account::OTHER_PROFILE;
use gud_app::operations::EndedOutput;
use gud_app::remotes::RemoteOpOutput;
use gud_app::Core;
use gud_ui_core::repo::{judge, titles, Failure, Operation, Scope};
use gud_ui_core::{Label, Question};
use tokio::sync::OwnedMutexGuard;

use super::{tell, tell_error, AppModel, CommandLog, RepoState};
use crate::bridge::Ticket;
use crate::overlay::{ConfirmDialog, FormDialog, FormField, FormValues};
use crate::texts::{texts, Translate as _};

/// What a command of the core gives back when it worked.
pub trait Output: Send + 'static {
    /// The exit code of Git, and what it said on both of its channels.
    fn parts(&self) -> (Option<i32>, &str, &str);
}

impl Output for () {
    fn parts(&self) -> (Option<i32>, &str, &str) {
        (Some(0), "", "")
    }
}

impl Output for EndedOutput {
    fn parts(&self) -> (Option<i32>, &str, &str) {
        (self.code, &self.stdout, &self.stderr)
    }
}

impl Output for RemoteOpOutput {
    fn parts(&self) -> (Option<i32>, &str, &str) {
        (self.code, &self.stdout, &self.stderr)
    }
}

/// The commands that are over quickly, change the index, and that the user can
/// ask for faster than Git does them. Others wait for the network or for an
/// answer of the user, and nobody should have to wait for those.
pub fn takes_turns(operation: &Operation) -> bool {
    matches!(
        operation,
        Operation::Stage
            | Operation::Unstage
            | Operation::StageHunk
            | Operation::UnstageHunk
            | Operation::Discard
            | Operation::Commit
            | Operation::EditMessage
            | Operation::ResolveConflict
    )
}

/// How a command ended.
#[derive(Debug)]
#[must_use = "a failure has to be told: give it to `Flow::say`"]
pub enum Ended {
    Worked,
    Failed(Failure),
    /// Another profile was chosen before anything was done.
    Dropped,
    /// Nothing is left to say: it stopped on conflicts, which was told, or it
    /// belongs to another profile.
    Told,
}

/// The repository that something is done to, and the window to ask in.
#[derive(Clone)]
pub struct Flow {
    repo: Entity<RepoState>,
    /// The profile it was started in.
    profile: Ticket,
    /// Something was done already, so nobody may say that nothing was.
    has_run: bool,
    cx: AsyncWindowContext,
}

/// Begins, and goes on by itself.
pub fn start(
    repo: &Entity<RepoState>,
    window: &mut Window,
    cx: &mut App,
    steps: impl AsyncFnOnce(&mut Flow) + 'static,
) {
    begin(repo, window, cx, steps).detach();
}

/// The same with an answer, such as for a form that waits for it.
pub fn begin<R: 'static>(
    repo: &Entity<RepoState>,
    window: &mut Window,
    cx: &mut App,
    steps: impl AsyncFnOnce(&mut Flow) -> R + 'static,
) -> Task<R> {
    let profile = AppModel::get(cx).read(cx).ticket();
    begin_in(profile, repo, window, cx, steps)
}

fn begin_in<R: 'static>(
    profile: Ticket,
    repo: &Entity<RepoState>,
    window: &mut Window,
    cx: &mut App,
    steps: impl AsyncFnOnce(&mut Flow) -> R + 'static,
) -> Task<R> {
    let repo = repo.clone();
    window.spawn(cx, async move |cx| steps(&mut Flow { repo, profile, has_run: false, cx: cx.clone() }).await)
}

impl Flow {
    /// Runs a command, reads the repository again and waits for both. While it
    /// runs, `RepoState::operations` has it. It waits while another profile
    /// comes, and does not begin when that one is there: the core would do it
    /// under the next name and with the next logins.
    pub async fn run<T: Output, Fut>(
        &mut self,
        operation: Operation,
        work: impl FnOnce(Core, String) -> Fut,
    ) -> Ended
    where
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        self.run_steps(None, operation, async |flow| Some(flow.ask_core(work).await)).await
    }

    /// The same for a command of several steps, all in one
    /// [turn](RepoState::index_turn), so that nothing comes in between: a new
    /// one, or the one in which the user was not kept waiting. What the steps
    /// answer is how the command went; None when it was given up and there is
    /// nothing to say about it.
    pub async fn run_steps<T: Output>(
        &mut self,
        turn: Option<OwnedMutexGuard<()>>,
        operation: Operation,
        steps: impl AsyncFnOnce(&mut Flow) -> Option<Result<T, String>>,
    ) -> Ended {
        if !self.profile.holds() {
            return Ended::Told;
        }
        let (repo, profile) = (self.repo.clone(), self.profile.clone());
        let (path, number) = self.with(|cx| {
            repo.update(cx, |repo, cx| (repo.path().to_owned(), repo.start(operation.clone(), cx)))
        });
        let turn = match turn {
            None if takes_turns(&operation) => self.wait_for_turn().await,
            turn => turn,
        };
        if !self.settled().await {
            self.with(|cx| repo.update(cx, |repo, cx| repo.end(number, cx)));
            return self.dropped();
        }
        let result = steps(self).await;
        let dropped = self.dropped();
        self.has_run |= result.is_some();
        // Whoever has the next turn may have counted on this.
        let failure = turn.as_ref().zip(result.as_ref()).and_then(|(_, result)| {
            let result = result.as_ref().map(Output::parts).map_err(String::as_str);
            self.with(|cx| judge(&operation, result, 0, &texts(cx)).failure)
        });
        let has_failed = failure.is_some();
        if let Some(failure) = failure {
            self.with(|cx| repo.update(cx, |repo, _| repo.failed(failure)));
        }
        drop(turn);
        // Given up before it did anything, or because the profile is gone.
        if result.is_some() || !profile.holds() {
            self.refresh(operation.changes()).await;
        }
        self.with(|cx| {
            repo.update(cx, |repo, cx| {
                repo.end(number, cx);
                if has_failed {
                    repo.knows_failure();
                }
            });
            let Some(result) = result else {
                return if profile.holds() { Ended::Told } else { dropped };
            };
            if !profile.holds() {
                return Ended::Told;
            }
            let texts = texts(cx);
            let conflicts = repo.read(cx).data().conflicts.len();
            let result = result.as_ref().map(Output::parts).map_err(String::as_str);
            let outcome = judge(&operation, result, conflicts, &texts);
            if let Some(output) = outcome.log {
                let model = AppModel::get(cx);
                model.update(cx, |model, cx| {
                    let title = format!("{} — {}", model.label(&path), operation.title().text(&texts));
                    let failed = outcome.failure.is_some();
                    model.set_log(CommandLog { title: title.into(), output: output.into(), failed }, cx);
                });
            }
            match (outcome.failure, outcome.conflict) {
                (None, _) => Ended::Worked,
                (Some(_), Some(conflict)) => {
                    tell_error(conflict.text(&texts), cx);
                    // There the files are.
                    repo.update(cx, |repo, cx| repo.select(None, cx));
                    Ended::Told
                }
                (Some(failure), None) => Ended::Failed(failure),
            }
        })
    }

    fn dropped(&self) -> Ended {
        if self.has_run {
            Ended::Told
        } else {
            Ended::Dropped
        }
    }

    /// None when another profile was chosen before it came. Git may still need
    /// long for what it does, and nobody should have to wait for that to know.
    async fn wait_for_turn(&mut self) -> Option<OwnedMutexGuard<()>> {
        let left = self.with(|cx| AppModel::get(cx).update(cx, |model, _| model.left()));
        let turn = self.read(RepoState::index_turn);
        match select(pin!(turn), pin!(left)).await {
            Either::Left((turn, _)) => Some(turn),
            Either::Right(_) => None,
        }
    }

    /// Asks the core within a command, whose answer tells of a failure.
    pub async fn ask_core<T: Send + 'static, Fut>(
        &mut self,
        work: impl FnOnce(Core, String) -> Fut,
    ) -> Result<T, String>
    where
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        let (core, path) = self.read(|repo| (repo.bridge().core().clone(), repo.path().to_owned()));
        core.run(|core| work(core, path)).await
    }

    /// Says how it ended, and whether it worked.
    pub fn say(&mut self, ended: Ended, done: impl Into<Option<Label>>) -> bool {
        match ended {
            Ended::Worked => {
                if let Some(done) = done.into() {
                    self.tell(done);
                }
                true
            }
            Ended::Failed(failure) => {
                self.fail(failure.reason());
                false
            }
            Ended::Dropped => {
                self.with(|cx| tell_error(OTHER_PROFILE, cx));
                false
            }
            Ended::Told => false,
        }
    }

    /// Asks the core for something that changes nothing. A failure is told.
    /// None then, and when another profile was chosen meanwhile.
    pub async fn get<T: Send + 'static, Fut>(&mut self, work: impl FnOnce(Core, String) -> Fut) -> Option<T>
    where
        Fut: Future<Output = Result<T, String>> + Send + 'static,
    {
        if !self.profile.holds() {
            return None;
        }
        match self.ask_core(work).await {
            Ok(answer) => self.profile.holds().then_some(answer),
            Err(error) => {
                self.fail(&error);
                None
            }
        }
    }

    pub fn tell(&mut self, text: Label) {
        if self.profile.holds() {
            self.with(|cx| tell(text.text(&texts(cx)), cx));
        }
    }

    pub fn fail(&mut self, text: &str) {
        if self.profile.holds() {
            self.with(|cx| tell_error(text.to_owned(), cx));
        }
    }

    /// The repository as it is now.
    pub fn read<R>(&mut self, look: impl FnOnce(&RepoState) -> R) -> R {
        let repo = self.repo.clone();
        self.with(|cx| look(repo.read(cx)))
    }

    /// For what must not wait for its turn: when something else has it, this
    /// says so in this text, with the names of what is not finished.
    pub(crate) fn turn_now(&mut self, refusal: &str) -> Option<OwnedMutexGuard<()>> {
        let runs = match self.read(RepoState::index_turn_now) {
            Ok(turn) => return Some(turn),
            Err(runs) => runs,
        };
        let text = self.with(|cx| texts(cx).with(refusal, &[("titles", &titles(&runs, &texts(cx)))]));
        self.fail(&text);
        None
    }

    /// Whatever else has to be done on the way. After waiting for something
    /// else than a command look first whether it still [`holds`](Self::holds).
    pub fn with<R>(&mut self, act: impl FnOnce(&mut App) -> R) -> R {
        // Not through the window, which may be gone while Git still runs.
        let app: &mut gpui::AsyncApp = &mut self.cx;
        app.update(act)
    }

    /// Opens something that goes on by itself, such as a dialog of its own. Not
    /// in the next profile, and not when the window is gone.
    pub fn show(&mut self, open: impl FnOnce(&Entity<RepoState>, &mut Window, &mut App)) {
        if self.profile.holds() {
            let repo = self.repo.clone();
            let _ = self.cx.update(|window, cx| open(&repo, window, cx));
        }
    }

    /// The same once it is known: the core may be about to take another one, but
    /// that can fail.
    pub async fn settled(&mut self) -> bool {
        self.with(|cx| AppModel::get(cx).update(cx, |model, _| model.switched())).await;
        self.profile.holds()
    }

    /// Whether its profile is still the one that is shown.
    pub fn holds(&self) -> bool {
        self.profile.holds()
    }

    pub fn repo(&self) -> &Entity<RepoState> {
        &self.repo
    }

    /// The same for another repository.
    pub fn on(&self, repo: Entity<RepoState>) -> Self {
        Self { repo, ..self.clone() }
    }

    pub async fn ask(&mut self, question: Question) -> bool {
        self.ask_with(question, None).await
    }

    /// With other paragraphs below, such as what would be lost.
    pub async fn ask_with(&mut self, question: Question, warnings: impl IntoIterator<Item = Label>) -> bool {
        if !self.profile.holds() {
            return false;
        }
        let answer = self.cx.update(|window, cx| {
            let texts = texts(cx);
            let Question { title, message, yes, danger } = question;
            let mut message = message.text(&texts);
            for warning in warnings {
                message = format!("{message}\n\n{}", warning.text(&texts));
            }
            let mut dialog = ConfirmDialog::new(title.text(&texts)).message(message);
            if let Some(yes) = yes {
                dialog = dialog.confirm_label(yes.text(&texts));
            }
            if danger {
                dialog = dialog.danger();
            }
            dialog.ask(window, cx)
        });
        match answer {
            Ok(answer) => answer.await && self.profile.holds(),
            Err(_) => false, // the window is gone
        }
    }

    /// Asks with a form. `submit` runs when it is sent; what [`Flow::form_error`]
    /// makes of a failure is shown in the form, which then stays open.
    pub fn form(
        &mut self,
        title: Label,
        message: Option<Label>,
        confirm: &'static str,
        fields: impl FnOnce(&App) -> Vec<FormField>,
        submit: impl AsyncFn(&mut Flow, FormValues) -> Result<(), String> + Clone + 'static,
    ) {
        if !self.profile.holds() {
            return;
        }
        let (repo, profile) = (self.repo.clone(), self.profile.clone());
        let _ = self.cx.update(|window, cx| {
            let texts = texts(cx);
            let submit = move |values, window: &mut Window, cx: &mut App| {
                let submit = submit.clone();
                begin_in(profile.clone(), &repo, window, cx, async move |flow| submit(flow, values).await)
            };
            let mut form = FormDialog::new(title.text(&texts), cx.t(confirm), fields(cx), submit);
            if let Some(message) = message {
                form = form.message(message.text(&texts));
            }
            drop(form.ask(window, cx)); // `submit` does what there is to do
        });
    }

    /// The answer of a form to a command. A form of another profile closes.
    pub fn form_error(&mut self, ended: Ended, done: impl Into<Option<Label>>) -> Result<(), String> {
        match ended {
            Ended::Failed(failure) => Err(failure.text),
            ended => {
                self.say(ended, done);
                Ok(())
            }
        }
    }

    /// Reads the repository again and waits for it.
    pub async fn refresh(&mut self, scope: Scope) {
        let repo = self.repo.clone();
        self.with(|cx| repo.update(cx, |repo, cx| repo.refresh(scope, cx))).await;
    }
}
