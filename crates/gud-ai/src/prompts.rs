//! Versioned prompt templates.
//!
//! PROMPT_VERSION bumps whenever wording changes, here or in `conflicts`, so
//! that answers can be traced to the prompt behind them. Pure functions: diff
//! in, chat messages out; no I/O.

use std::borrow::Cow;

use crate::client::{AiError, ChatMessage};

pub const PROMPT_VERSION: u32 = 5;

/// Cap the diff fed to the model (~16k tokens) so small local models
/// don't overflow their context window. Truncation is marked in-prompt.
pub const MAX_DIFF_BYTES: usize = 64 * 1024;

/// New files listed by name in the commit-message prompt.
const MAX_NEW_FILES: usize = 100;

/// Shorten `text` to at most `max` bytes, at a line end where possible and
/// never inside a character.
fn cut(text: &str, max: usize) -> &str {
    let mut end = max.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    match text[..end].rfind('\n') {
        Some(newline) if end < text.len() && newline > 0 => &text[..newline],
        _ => &text[..end],
    }
}

/// Fit a diff into [`MAX_DIFF_BYTES`]. Small files are kept whole and the
/// large ones share what is left, so one big lockfile cannot push every other
/// change out of the prompt.
fn cap_diff(diff: &str) -> (Cow<'_, str>, bool) {
    if diff.len() <= MAX_DIFF_BYTES {
        return (Cow::Borrowed(diff), false);
    }
    let mut starts: Vec<usize> = diff.match_indices("\ndiff --git ").map(|(at, _)| at + 1).collect();
    starts.insert(0, 0);
    starts.push(diff.len());
    let files: Vec<&str> = starts.windows(2).map(|pair| &diff[pair[0]..pair[1]]).collect();

    // Smallest first: what a file does not need goes to the larger ones.
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&i| files[i].len());
    let mut room = vec![0; files.len()];
    let mut left = MAX_DIFF_BYTES;
    for (done, &i) in order.iter().enumerate() {
        room[i] = files[i].len().min(left / (files.len() - done));
        left -= room[i];
    }

    let mut capped = String::with_capacity(MAX_DIFF_BYTES);
    for (file, &room) in files.iter().zip(&room) {
        let kept = cut(file, room);
        capped.push_str(kept);
        if kept.len() < file.len() {
            capped.push_str("\n[rest of this file left out]\n");
        }
    }
    (Cow::Owned(capped), true)
}

pub(crate) fn with_instructions(base: &str, user_instructions: &str) -> String {
    let trimmed = user_instructions.trim();
    if trimmed.is_empty() {
        base.to_string()
    } else {
        format!("{base}\n\nAdditional instructions from the user:\n{trimmed}")
    }
}

/// What a commit message is written from.
#[derive(Debug, Clone, Copy, Default)]
pub struct CommitContext<'a> {
    pub branch: &'a str,
    pub diff: &'a str,
    /// Untracked files that will be part of the commit. Only their names are
    /// sent: they were never added to git, so they may hold secrets.
    pub new_files: &'a [String],
    /// Subjects of recent commits, as examples of the project's style.
    pub recent: &'a [String],
    /// What the user already typed: a draft, or notes for the message.
    pub draft: &'a str,
}

/// Commit-message generation → system/user pair. The user instructions
/// string is appended verbatim to the system message.
pub fn commit_message_prompt(context: &CommitContext, user_instructions: &str) -> Vec<ChatMessage> {
    let system = with_instructions(
        "You write git commit messages. Reply with ONLY the commit message \
         text: an imperative-mood subject line of at most 72 characters, a \
         blank line, and a body only when the change genuinely needs one. \
         The body says what changed and why, wrapped at 72 characters. \
         Follow the style of the recent commit subjects if there are any. If \
         the developer wrote a draft, keep its intent and any issue numbers. \
         No markdown fences, no quotes, no commentary before or after.",
        user_instructions,
    );
    let list = |items: &[String]| items.iter().map(|item| format!("- {item}\n")).collect::<String>();
    let mut user = format!("Branch: {}\n\n", context.branch);
    if !context.recent.is_empty() {
        user.push_str(&format!("Recent commit subjects:\n{}\n", list(context.recent)));
    }
    if !context.draft.trim().is_empty() {
        user.push_str(&format!("The developer's draft:\n{}\n\n", context.draft.trim()));
    }
    if !context.new_files.is_empty() {
        let shown = &context.new_files[..context.new_files.len().min(MAX_NEW_FILES)];
        user.push_str(&format!(
            "New files, contents not shown ({}):\n{}\n",
            context.new_files.len(),
            list(shown)
        ));
    }
    let (diff, truncated) = cap_diff(context.diff);
    user.push_str(&format!("Changes:\n{diff}"));
    if truncated {
        user.push_str("\n[diff truncated]");
    }
    vec![ChatMessage::system(system), ChatMessage::user(user)]
}

/// What a pull request is described from.
#[derive(Debug, Clone, Copy, Default)]
pub struct PullRequestContext<'a> {
    pub branch: &'a str,
    pub base: &'a str,
    /// Messages of the branch's commits, newest first.
    pub commits: &'a [String],
    pub diff: &'a str,
    /// What the user already typed: a draft, or notes.
    pub draft: &'a str,
}

/// Title and description of a pull request, in the shape of a commit message:
/// first line, blank line, body.
pub fn pull_request_prompt(context: &PullRequestContext, user_instructions: &str) -> Vec<ChatMessage> {
    let system = with_instructions(
        "You write pull requests for reviewers. Reply with ONLY the title on \
         the first line, a blank line, and the description. The title is \
         plain text of at most 72 characters that says what the pull request \
         does, in the style of the commit messages. The description is \
         Markdown: one to three sentences on what changes and why, then, if \
         there is more than one change, a list of at most six bullets, most \
         important first. Put code names in backticks. If the developer wrote \
         a draft, keep its intent and any issue numbers. Do not claim that \
         anything was tested, and do not invent issue numbers. No code fence \
         around the reply, no commentary before or after.",
        user_instructions,
    );
    let mut user = format!("Branch: {}\nInto: {}\n\n", context.branch, context.base);
    if !context.draft.trim().is_empty() {
        user.push_str(&format!("The developer's draft:\n{}\n\n", context.draft.trim()));
    }
    // Shares the prompt with the diff, so it is kept to a part of it.
    let commits = context
        .commits
        .iter()
        .map(|message| format!("- {}\n", message.trim().replace('\n', "\n  ")))
        .collect::<String>();
    user.push_str(&format!("Commits, newest first:\n{}\n\n", cut(&commits, MAX_DIFF_BYTES / 4).trim_end()));
    let (diff, truncated) = cap_diff(context.diff);
    user.push_str(&format!("Changes:\n{diff}"));
    if truncated {
        user.push_str("\n[diff truncated]");
    }
    vec![ChatMessage::system(system), ChatMessage::user(user)]
}

/// Like [`clean_commit_message`]; models also like to mark the title as one.
pub fn clean_pull_request(reply: &str) -> Result<String, AiError> {
    let text = clean_commit_message(reply)?;
    let (title, body) = text.split_once('\n').unwrap_or((&text, ""));
    let title = title.trim_start_matches('#').trim().trim_matches('*').trim();
    let title = title.strip_prefix("Title:").unwrap_or(title).trim_start_matches('*').trim();
    something(format!("{title}\n{body}").trim_end())
}

/// Remove what models add around a commit message despite being told not to:
/// a code fence, or quotes around a one-line message. An error when nothing is
/// left: it would replace what somebody typed.
pub fn clean_commit_message(reply: &str) -> Result<String, AiError> {
    let mut text = reply.trim();
    if let Some(inner) = text.strip_prefix("```").and_then(|rest| rest.strip_suffix("```")) {
        // The rest of the opening line is a language name.
        text = inner.split_once('\n').map_or(inner, |(_, body)| body).trim();
    }
    if !text.contains('\n') {
        for quote in ['"', '`', '\''] {
            if let Some(inner) = text.strip_prefix(quote).and_then(|rest| rest.strip_suffix(quote)) {
                if !inner.contains(quote) {
                    text = inner.trim();
                }
            }
        }
    }
    something(text)
}

fn something(text: &str) -> Result<String, AiError> {
    match text.trim().is_empty() {
        true => Err(AiError::BadResponse("the AI wrote nothing".into())),
        false => Ok(text.to_string()),
    }
}

/// Commit-message rewrite (the sidebar branch menu's "Recompose commit
/// with AI"): the existing message plus the commit's
/// diff → an improved message, same reply-only-the-text contract as
/// [`commit_message_prompt`].
pub fn recompose_prompt(message: &str, diff: &str, user_instructions: &str) -> Vec<ChatMessage> {
    let system = with_instructions(
        "You rewrite git commit messages. You are given the commit's current \
         message and its diff. Reply with ONLY the improved commit message: \
         an imperative-mood subject line of at most 72 characters, a blank \
         line, and a body only when the change genuinely needs one. Keep what \
         is accurate, fix what is not. No markdown fences, no quotes, no \
         commentary before or after.",
        user_instructions,
    );
    let (diff, truncated) = cap_diff(diff);
    let mut user = format!("Current message:\n{message}\n\nDiff:\n{diff}");
    if truncated {
        user.push_str("\n[diff truncated]");
    }
    vec![ChatMessage::system(system), ChatMessage::user(user)]
}

/// Change explanation: any diff (staged/unstaged/commit) → short Markdown.
pub fn explain_changes_prompt(target: &str, diff: &str, user_instructions: &str) -> Vec<ChatMessage> {
    let system = with_instructions(
        "You explain git changes to a developer who wants to understand them \
         at a glance. Reply in Markdown. Start with one or two sentences, \
         without a heading, that say what the change does and why it likely \
         exists. Then, under the heading '### Key changes', a list of at most \
         five bullets. Then, only if something is risky or surprising, under \
         the heading '### Watch out for', a list of at most four bullets, most \
         important first. Start each bullet with a short bold phrase and add \
         one or two plain sentences. Put code names in backticks. Leave out \
         trivia, and do not wrap the reply in a code fence.",
        user_instructions,
    );
    let (diff, truncated) = cap_diff(diff);
    let mut user = format!("Change: {target}\n\nDiff:\n{diff}");
    if truncated {
        user.push_str("\n[diff truncated]");
    }
    vec![ChatMessage::system(system), ChatMessage::user(user)]
}
