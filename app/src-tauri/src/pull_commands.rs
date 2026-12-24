//! Tauri commands behind the "Create pull request" dialog.

use std::path::Path;

use gud_app::Core;
use tauri::State;

use crate::resolve_ai;

/// More commits than this are not worth reading for a description.
const MAX_COMMITS: usize = 100;

/// Writes title and description from the commits and changes between two
/// revisions. `into` is the target branch as the user knows it.
#[tauri::command]
pub(crate) async fn ai_generate_pull_request(
    state: State<'_, Core>,
    path: String,
    base: String,
    head: String,
    branch: String,
    into: String,
    draft: String,
) -> Result<String, String> {
    let repo = Path::new(&path);
    let ai = {
        let settings = state.settings.lock().map_err(|e| e.to_string())?;
        resolve_ai(&settings, settings.ai.commit_message_model.clone())?
    };
    let (commits, diff) = tokio::join!(
        gud_git::ops::log::commits_between(&state.executor, repo, &base, &head, MAX_COMMITS),
        gud_git::diff_text(&state.executor, repo, gud_git::DiffTarget::Range(&base, &head), None),
    );
    let commits: Vec<String> = commits
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|commit| format!("{}\n\n{}", commit.subject, commit.body))
        .collect();
    let diff = diff.map_err(|e| e.to_string())?;
    if diff.trim().is_empty() {
        return Err("there are no changes to describe".into());
    }
    let context = gud_ai::PullRequestContext {
        branch: &branch,
        base: &into,
        commits: &commits,
        diff: &diff,
        draft: &draft,
    };
    let messages = gud_ai::pull_request_prompt(&context, &ai.user_instructions);
    gud_ai::complete(&ai.base_url, ai.api_key.as_deref(), &ai.model, &messages)
        .await
        .map(|reply| gud_ai::clean_pull_request(&reply))
        .map_err(|e| e.to_string())
}
