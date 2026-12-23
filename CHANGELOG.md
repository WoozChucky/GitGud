# Changelog

Notable changes to GitGud. Versions follow [Semantic Versioning](https://semver.org).

## Unreleased

- The list of repositories in the clone dialog can be refreshed.

## [0.1.3]

- A bell at the top lists what happened: new versions, commits that arrived for
  your branch, new pull requests and issues in the open repositories, and past
  errors. The list survives restarts, and the settings choose what it tells about.
- GitGud looks for new versions every few hours, not only when it starts.
- Azure DevOps repositories are recognised by their short address too, which is
  used when a repository is named like its project.
- The clone dialog lists your repositories at Azure DevOps and Bitbucket too, by
  owner, and the settings of a connected account lead there.

## [0.1.2]

- Azure DevOps can be connected with a token made for one organization, which
  was always refused. The form and `gud azure connect` now ask for the
  organization, and "Create a token…" opens its token page.
- Bitbucket can be connected again, now with an API token. Atlassian has removed
  the app passwords that were needed before.
- GitGud speaks European Portuguese.
- The border between unstaged and staged files can be moved, and stays there.
  Both lists scroll by themselves.

## [0.1.1]

- A branch that is both here and on a remote can be deleted here, on the remote,
  or in both places at once, after a warning about commits that would be lost.
- Deleting a remote branch that the server no longer has works.
- An About window, opened from the version in the status bar or from the
  settings, to report a problem, suggest a feature, or find the website and the
  source code.

## [0.1.0]

First public version, for Windows 10 and 11.

- Commit graph, staging by file or hunk, side-by-side diffs, blame, stashes,
  tags, worktrees, submodules, interactive rebase, cherry-pick, reflog and
  conflict resolution.
- Profiles, each with its own repositories, settings, accounts and commit
  identity.
- Pull requests and issues of GitHub, GitLab, Azure DevOps and Codeberg, pull
  requests of Bitbucket, issues of Jira and cards of Trello.
- Commit messages, pull request texts and explanations written by an AI provider
  of your choice.
- Built-in terminal, and `gud` for the command line.
- Updates itself from GitHub Releases, after asking.

[0.1.3]: https://github.com/WoozChucky/GitGud/releases/tag/v0.1.3
[0.1.2]: https://github.com/WoozChucky/GitGud/releases/tag/v0.1.2
[0.1.1]: https://github.com/WoozChucky/GitGud/releases/tag/v0.1.1
[0.1.0]: https://github.com/WoozChucky/GitGud/releases/tag/v0.1.0
