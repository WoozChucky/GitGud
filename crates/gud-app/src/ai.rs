//! AI providers, and what they are asked to write or explain.

pub use gud_ai::{Answer, Conflict as OpenConflict, AROUND};
use gud_git::ops;
use gud_http::{has_login, is_same_server, without, ADDRESS_WITH_LOGIN};
use gud_merge::{Line, Merge};
use gud_store::{Login, Settings};
use serde::Serialize;

use crate::account::{Account, AI_NAME_TAKEN, AI_SHARED_KEY, KEY_FOR_OTHER_SERVER, OTHER_CONFLICT};
use crate::{Core, ProfileId};

// ---- AI subsystem (Phase 3 part 5) ----
//
// BYOK: config in settings.toml (gud-store), API keys in the OS credential
// store, prompts + HTTP in gud-ai. No account login, no telemetry.

#[derive(Clone, Serialize)]
pub struct AiProviderView {
    pub name: String,
    pub base_url: String,
    pub models: Vec<String>,
    pub default_model: Option<String>,
    /// The key itself is NEVER returned — only whether one is stored.
    pub has_key: bool,
    /// Another provider whose name differs only in capital letters, from before
    /// that was refused. Windows keeps one key for both, so removing one takes
    /// the key of the other as well.
    pub shares_key_with: Option<String>,
}

#[derive(Serialize)]
pub struct AiConfigView {
    pub providers: Vec<AiProviderView>,
    pub active: Option<String>,
    pub user_instructions: String,
    pub commit_message_model: Option<String>,
    pub explain_model: Option<String>,
    pub prompt_version: u32,
}

fn ai_config_view(settings: &Settings) -> AiConfigView {
    let account = Account::of(settings);
    AiConfigView {
        providers: settings
            .ai
            .providers
            .iter()
            .map(|p| AiProviderView {
                has_key: account.has(Login::Ai(&p.name)),
                shares_key_with: settings.ai.twin(&p.name).map(|twin| twin.name.clone()),
                name: p.name.clone(),
                base_url: p.base_url.clone(),
                models: p.models.clone(),
                default_model: p.default_model.clone(),
            })
            .collect(),
        active: settings.ai.active.clone(),
        user_instructions: settings.ai.user_instructions.clone(),
        commit_message_model: settings.ai.commit_message_model.clone(),
        explain_model: settings.ai.explain_model.clone(),
        prompt_version: gud_ai::PROMPT_VERSION,
    }
}

impl Core {
    pub fn ai_get_config(&self, profile: ProfileId) -> Result<AiConfigView, String> {
        Ok(ai_config_view(&*self.settings_now(&profile)?))
    }

    /// Saves a provider with its key, or neither. A new key comes with a new
    /// server: the old one would go to it.
    pub fn ai_save_provider(
        &self,
        profile: ProfileId,
        name: String,
        base_url: String,
        models: Vec<String>,
        default_model: Option<String>,
        // `None` = leave the stored key untouched; `Some("")` = delete the key.
        api_key: Option<String>,
    ) -> Result<AiConfigView, String> {
        let name = name.trim().to_string();
        let base_url = base_url.trim().to_string();
        if name.is_empty() || !(base_url.starts_with("http://") || base_url.starts_with("https://")) {
            return Err("provider needs a name and an http(s) base URL".into());
        }
        if has_login(&base_url) {
            return Err(ADDRESS_WITH_LOGIN.into());
        }
        let mut s = self.settings_of(&profile)?;
        let _turn = self.turn(&mut s, Login::Ai(&name))?;
        if s.ai.twin(&name).is_some() {
            return Err(AI_NAME_TAKEN.into());
        }
        let known = s.ai.provider(&name);
        let has_same_server = known.is_some_and(|known| is_same_server(&known.base_url, &base_url));
        let is_moved = known.is_some() && !has_same_server;
        if api_key.is_none() && is_moved && Account::of(&s).has(Login::Ai(&name)) {
            return Err(KEY_FOR_OTHER_SERVER.into());
        }
        let provider = gud_store::ai::ProviderConfig { name: name.clone(), base_url, models, default_model };
        if api_key.is_none() && has_same_server {
            self.change_settings(&mut s, |s| s.ai.upsert_provider(provider))?;
        } else {
            // A new provider also gets rid of a key that was left behind.
            let key = api_key.as_deref().map(str::trim).filter(|key| !key.is_empty());
            self.change_login(
                &mut s,
                Login::Ai(&name),
                key,
                |s| &mut s.ai,
                |ai| ai.upsert_provider(provider),
            )?;
        }
        Ok(ai_config_view(&s))
    }

    pub fn ai_delete_provider(&self, profile: ProfileId, name: String) -> Result<AiConfigView, String> {
        let mut s = self.settings_of(&profile)?;
        self.change_login(&mut s, Login::Ai(&name), None, |s| &mut s.ai, |ai| ai.remove_provider(&name))?;
        Ok(ai_config_view(&s))
    }

    pub fn ai_set_active(&self, profile: ProfileId, name: Option<String>) -> Result<AiConfigView, String> {
        let mut s = self.settings_of(&profile)?;
        self.change_settings(&mut s, |s| s.ai.active = name)?;
        Ok(ai_config_view(&s))
    }

    pub fn ai_set_instructions(
        &self,
        profile: ProfileId,
        instructions: String,
    ) -> Result<AiConfigView, String> {
        let mut s = self.settings_of(&profile)?;
        self.change_settings(&mut s, |s| s.ai.user_instructions = instructions)?;
        Ok(ai_config_view(&s))
    }

    pub fn ai_set_task_model(
        &self,
        profile: ProfileId,
        task: String,
        model: Option<String>,
    ) -> Result<AiConfigView, String> {
        let mut s = self.settings_of(&profile)?;
        match task.as_str() {
            "commit" => self.change_settings(&mut s, |s| s.ai.commit_message_model = model),
            "explain" => self.change_settings(&mut s, |s| s.ai.explain_model = model),
            other => return Err(format!("unknown AI task: {other}")),
        }?;
        Ok(ai_config_view(&s))
    }
}

/// Everything `gud_ai::complete` needs, all of one profile.
pub(crate) struct ResolvedAi {
    pub(crate) base_url: String,
    pub(crate) api_key: Option<String>,
    pub(crate) model: String,
    pub(crate) user_instructions: String,
}

impl Account {
    /// For what is written: messages of commits and texts of pull requests.
    pub(crate) fn commit_ai(&self) -> Result<ResolvedAi, String> {
        self.ai(&self.settings().ai.commit_message_model)
    }

    /// Active provider + per-task model override → provider default → first
    /// configured model.
    fn ai(&self, task_model: &Option<String>) -> Result<ResolvedAi, String> {
        let ai = &self.settings().ai;
        let name = ai.active.as_deref().ok_or("no active AI provider — configure one under AI settings")?;
        let provider =
            ai.provider(name).ok_or_else(|| format!("active AI provider '{name}' is not configured"))?;
        let model = task_model
            .clone()
            .or_else(|| provider.default_model.clone())
            .or_else(|| provider.models.first().cloned())
            .ok_or_else(|| format!("provider '{name}' has no model configured"))?;
        let api_key = self.secret(Login::Ai(name))?;
        // It could be the key of the other one.
        let is_shared = ai.twin(name).is_some_and(|twin| !is_same_server(&twin.base_url, &provider.base_url));
        if api_key.is_some() && is_shared {
            return Err(AI_SHARED_KEY.into());
        }
        Ok(ResolvedAi {
            base_url: provider.base_url.clone(),
            api_key,
            model,
            user_instructions: ai.user_instructions.clone(),
        })
    }
}

impl Core {
    /// Write a commit message for what the Commit button would commit. `scope` is
    /// `staged`, `all` (nothing staged yet, so every change) or `amend`; `draft`
    /// is what the user typed so far.
    pub async fn ai_generate_commit_message(
        &self,
        profile: ProfileId,
        path: String,
        scope: String,
        draft: String,
    ) -> Result<String, String> {
        let repo = std::path::Path::new(&path);
        let ai = self.account(&profile)?.commit_ai()?;
        let target = match scope.as_str() {
            "staged" => gud_git::DiffTarget::Staged,
            "all" => gud_git::DiffTarget::Unstaged,
            "amend" => gud_git::DiffTarget::Amended,
            other => return Err(format!("bad commit scope: {other}")),
        };
        let (diff, status, recent) = tokio::join!(
            gud_git::diff_text(self.executor(), repo, target, None),
            ops::status::status(self.executor(), repo),
            ops::log::log(self.executor(), repo, Some(12)),
        );
        let diff = diff.map_err(|e| e.to_string())?;
        let status = status.map_err(|e| e.to_string())?;
        let new_files: Vec<String> = status
            .entries
            .into_iter()
            .filter_map(|entry| match entry {
                ops::status::StatusEntry::Untracked { path } if scope == "all" => Some(path),
                _ => None,
            })
            .collect();
        if diff.trim().is_empty() && new_files.is_empty() {
            return Err("there are no changes to describe".into());
        }
        // No history yet is fine: the examples are optional.
        let recent: Vec<String> = recent
            .unwrap_or_default()
            .into_iter()
            .filter(|commit| commit.parents.len() < 2)
            .map(|commit| commit.subject)
            .collect();
        let context = gud_ai::CommitContext {
            branch: status.branch.as_deref().unwrap_or("HEAD"),
            diff: &diff,
            new_files: &new_files,
            recent: &recent,
            draft: &draft,
        };
        let messages = gud_ai::commit_message_prompt(&context, &ai.user_instructions);
        gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
            .await
            .and_then(|reply| gud_ai::clean_commit_message(&reply))
            .map_err(|e| e.to_string())
    }

    pub async fn ai_explain_changes(
        &self,
        profile: ProfileId,
        path: String,
        // `staged` | `unstaged` | `commit:<oid>` (same targets as repo_diff)
        target: String,
    ) -> Result<String, String> {
        let repo = std::path::Path::new(&path);
        let account = self.account(&profile)?;
        let ai = account.ai(&account.settings().ai.explain_model)?;
        let dt = if let Some(oid) = target.strip_prefix("commit:") {
            gud_git::DiffTarget::Commit(oid)
        } else if let Some(range) = target.strip_prefix("range:") {
            // `range:{base}..{head}` — a branch's changes against its base: the
            // merge-base form, what a PR's Files-changed shows.
            let (base, head) = range.split_once("..").ok_or_else(|| format!("bad range target: {target}"))?;
            gud_git::DiffTarget::Range(base, head)
        } else if target == "staged" {
            gud_git::DiffTarget::Staged
        } else if target == "unstaged" {
            gud_git::DiffTarget::Unstaged
        } else {
            return Err(format!("bad diff target: {target}"));
        };
        let diff = gud_git::diff_text(self.executor(), repo, dt, None).await.map_err(|e| e.to_string())?;
        if diff.trim().is_empty() {
            return Err("no changes to explain".into());
        }
        let messages = gud_ai::explain_changes_prompt(&target, &diff, &ai.user_instructions);
        gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
            .await
            .map_err(|e| e.to_string())
    }

    /// Rewrite a commit's message with the AI (sidebar branch menu's
    /// "Recompose commit with AI (Preview)"): the commit's current
    /// message plus its diff go in, an improved message comes out; the
    /// frontend offers it as an amend candidate.
    pub async fn ai_recompose_commit_message(
        &self,
        profile: ProfileId,
        path: String,
        oid: String,
    ) -> Result<String, String> {
        let repo = std::path::Path::new(&path);
        let ai = self.account(&profile)?.commit_ai()?;
        let message =
            gud_git::commit_message(self.executor(), repo, &oid).await.map_err(|e| e.to_string())?;
        let diff = gud_git::diff_text(self.executor(), repo, gud_git::DiffTarget::Commit(&oid), None)
            .await
            .map_err(|e| e.to_string())?;
        if diff.trim().is_empty() {
            return Err("nothing to recompose — the commit carries no diff".into());
        }
        let messages = gud_ai::recompose_prompt(&message, &diff, &ai.user_instructions);
        gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
            .await
            .and_then(|reply| gud_ai::clean_commit_message(&reply))
            .map_err(|e| e.to_string())
    }
}

const KEY_IN_ANSWER: &str = "the answer of the AI had its key in it, so nothing of it was taken";

/// A key that is shorter is none that somebody has to keep.
const SECRET: usize = 12;

/// What the AI suggests for the conflicts of a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Solutions {
    /// By the number of the conflict, for each one that was asked about.
    pub answers: Vec<(u32, Answer)>,
    /// Those that were too long to be asked about.
    pub too_long: Vec<u32>,
}

impl Core {
    /// Asks the AI about conflicts of a file that are `open`, which are given
    /// without their ancestors. `stages` are those of the conflict they are in: for
    /// another one there is no answer, that is [`OTHER_CONFLICT`]. Changes nothing.
    pub async fn ai_solve_conflicts(
        &self,
        profile: ProfileId,
        path: String,
        file: String,
        stages: ops::Stages,
        mut open: Vec<OpenConflict>,
    ) -> Result<Solutions, String> {
        let repo = std::path::Path::new(&path);
        let ai = self.account(&profile)?.ai(&None)?;
        let exec = self.executor().for_reading();
        let versions = || async {
            match ops::to_merge(&exec, repo, &file, true).await.map_err(|e| e.to_string())? {
                ops::MergeText::Text(text) if text.stages == stages => Ok(text),
                _ => Err(OTHER_CONFLICT.to_string()),
            }
        };
        let text = versions().await?;
        if stages.base.is_some() {
            if let Ok(divided) = Merge::read(&text.marked, text.marker) {
                for conflict in &mut open {
                    conflict.ancestor = ancestor(conflict, &divided);
                }
            }
        }
        let (fits, too_long) = gud_ai::what_fits(open);
        if fits.is_empty() {
            return Ok(Solutions { answers: Vec::new(), too_long });
        }
        // Where it is on this computer is nobody's business.
        let name = file.rsplit('/').next().unwrap_or(&file);
        let messages = gud_ai::solve_conflicts_prompt(name, &fits, &ai.user_instructions);
        let reply = gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
            .await
            .map_err(|e| e.to_string())?;
        versions().await?;
        // Local servers want some word for a key, which says nothing.
        let key = ai.api_key.as_deref().map(str::trim).filter(|key| key.len() >= SECRET);
        if key.is_some_and(|key| without(&reply, &[key]) != reply) {
            return Err(KEY_IN_ANSWER.into());
        }
        Ok(Solutions { answers: gud_ai::read_answers(&reply, &fits), too_long })
    }
}

/// What both sides started from. The markers in the folder seldom have it, so Git
/// has divided the versions anew. That can join conflicts that are near each
/// other, and then there are some lines more. `None` when it is not clear which
/// one it is.
fn ancestor(conflict: &OpenConflict, divided: &Merge) -> Option<Vec<String>> {
    let has = |all: &[Line], lines: &[String]| {
        lines.is_empty() || all.windows(lines.len()).any(|some| some.iter().map(|line| &line.text).eq(lines))
    };
    let mut found = divided
        .conflicts()
        .iter()
        .filter(|of| has(&of.ours, &conflict.ours) && has(&of.theirs, &conflict.theirs));
    let (one, None) = (found.next()?, found.next()) else { return None };
    Some(one.base.as_ref()?.iter().map(|line| line.text.clone()).collect())
}
