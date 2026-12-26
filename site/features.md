---
title: Features
---

# Features

## Repositories

- Repositories open in tabs, which come back when you restart.
- Find one on your disk, open a folder, or clone. With an account connected, pick from your own
  repositories.
- The left panel has the branches, remotes, stashes, tags, worktrees, submodules, pull requests and issues
  of the open repository, with one filter for all of them.
- New commits, pull requests and issues are looked up in the background. How often is up to you.

## Commit graph

- The branch you are on is the leftmost line. Every other line has its own colour.
- Click a commit for its files, side by side or inline, with syntax colours and blame.
- Double-click a branch to check it out. A remote branch takes your local one with it.
- Drag one branch onto another to merge or rebase.
- Search commits with <kbd>Ctrl</kbd> + <kbd>F</kbd>.

## Changes

- Stage, unstage or discard files and single hunks.
- Commit, amend and sign off. GitGud asks before risky steps, and you choose which.
- Stash, and get it back.

## History

- Interactive rebase: reorder, squash, reword and drop commits.
- Cherry-pick, revert and reset.
- The reflog, for commits that seem to be gone.
- Conflicts: edit the file in GitGud, or open it in your own merge tool. The
  [native interface](#native-interface-preview) also lets you choose line by line from both sides,
  keeps the solved files in sight, and puts one back into conflict when you change your mind.
- Abort a merge, rebase, cherry-pick or revert. GitGud says which of your work would go, keeps a copy of it
  for 30 days, and **Bring back** puts it into a new folder. What is too large for the copy is named first.

## Pull requests and issues

| | Pull requests | Reviews | Issues |
|---|---|---|---|
| GitHub | Yes | Yes | Yes |
| Codeberg | Yes | Yes | Yes |
| GitLab | Yes | | Yes |
| Azure DevOps | Yes | | Work items |
| Bitbucket | Yes | | |
| Jira, Trello | | | Yes |

- Create a pull request, comment on it and merge it.
- Read an issue, comment on it, and create a branch from it.
- The Focus view collects the pull requests of all open repositories.

Missing something for your host? [Open an issue](https://github.com/WoozChucky/GitGud/issues/new/choose).

## Profiles

A profile has its own repositories, tabs, settings, accounts and commit name and email. Switch at the top
left. A token of one profile is never used by another.

## Submodules and worktrees

- Double-click a submodule: it opens in a tab beside its repository, with a button back.
- Add a worktree to work on two branches at once.

## Terminal

Your own shell, opened in the repository with <kbd>Ctrl</kbd> + <kbd>`</kbd>. What you do there shows up in
GitGud by itself.

## Native interface (preview)

GitGud has a second interface that works without a browser, with the same features, profiles and settings.
It is new, so it is a preview; the standard one stays the default.
[Try it, and change back](./install#try-the-native-interface) in the settings.

Only there:

- Conflicts line by line, with the result below, and [suggestions of an AI](./ai) if you want them.
- Conflicted and resolved files in lists of their own, and one button for all that are ready.
- The whole history to scroll and search, up to a million commits.

## Also

- [AI](./ai) for commit messages, pull request texts and explanations, if you want it.
- The [`gud` command](./command-line).
- English, Spanish and European Portuguese.
