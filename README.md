<div align="center">

<img src="docs/images/logo.png" width="96" alt="">

# GitGud

**A fast, native Git client for Windows.**<br>
Free and open source, with your pull requests, issues and AI provider built in.

[![CI](https://github.com/WoozChucky/GitGud/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/WoozChucky/GitGud/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/WoozChucky/GitGud)](https://github.com/WoozChucky/GitGud/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/WoozChucky/GitGud/total)](https://github.com/WoozChucky/GitGud/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-45c4b0)](LICENSE)

[Website](https://woozchucky.github.io/GitGud/) · [Download](#download) · [Features](#features) · [Command line](#command-line) · [Build it](#build-it) · [Contributing](CONTRIBUTING.md)

![Looking at a commit, staging a hunk, letting AI write the message, and opening a pull request](docs/images/demo.gif)

</div>

## Download

**[Download GitGud-Setup.exe](https://github.com/WoozChucky/GitGud/releases/latest/download/GitGud-Setup.exe)**,
for 64-bit Windows 10 and 11.

- It installs for your user only and needs no administrator rights.
- If you have no Git yet, let it install its own copy. A Git that is already
  there always comes first.
- **Windows may warn about an unknown publisher**, because the installer has no
  Windows certificate yet. Choose *More info → Run anyway*. To make sure that you
  have the original, compare `Get-FileHash` of the file with `SHA256SUMS.txt` on
  the release page.
- Updates come by themselves: GitGud looks for them when it starts, checks their
  signature, and asks before installing one.

## Features

**See what happened.** Every branch in one graph, with diffs, blame, tags,
stashes, worktrees, submodules and the reflog at hand.

![The commit graph with a commit selected](docs/images/overview.png)

**Commit what you mean.** Stage files or single hunks. Rebase interactively,
cherry-pick, amend, and resolve conflicts in the app or in your own merge tool.

![Staging single hunks of a file](docs/images/changes.png)

**Stay in one window.** Create, review and merge pull requests, and start a
branch from an issue.

| Pull requests | Issues |
|---|---|
| ![A pull request with its description and reviews](docs/images/pull-request.png) | ![An issue with its description](docs/images/issues.png) |

**And also**

- **Profiles** keep work and private life apart: each has its own repositories,
  accounts, settings and commit identity.
- **AI, if you want it**: commit messages, pull request texts and explanations
  of a commit, by any provider with an OpenAI-compatible API, or by a local model
  through Ollama or LM Studio.
- **News without asking**: remotes, pull requests and issues are looked up in the
  background, and a bell lists what is new.
- **A terminal** in every repository.
- English, Spanish and European Portuguese.

### The native interface (preview)

GitGud can also show itself without a browser. This second interface has the same
features, profiles and settings. It is new, so it is a preview, and the usual one
stays the default.

Choose it under **Settings → General → Interface**, and change back in the same
place. [How to try it](https://woozchucky.github.io/GitGud/install#try-the-native-interface)
says what to do if it does not open.

### Supported hosts

| | Pull requests | Reviews | Issues |
|---|:---:|:---:|:---:|
| GitHub | ✓ | ✓ | ✓ |
| Codeberg | ✓ | ✓ | ✓ |
| GitLab | ✓ | | ✓ |
| Azure DevOps | ✓ | | ✓ work items |
| Bitbucket | ✓ | | |
| Jira, Trello | | | ✓ |

Every other Git server works too, without pull requests and issues.

## Privacy

No telemetry and no account. Tokens stay in the Windows Credential Manager. Code
only goes to an AI provider that you set up, and only when you press the button.
[SECURITY.md](SECURITY.md) lists everything GitGud connects to.

## Command line

`gud` shares profiles and accounts with the app. It is a separate download on the
release page, `gud_…_x64.zip`; unpack it into a folder on your `PATH`.

```powershell
gud status               # of the current repository
gud graph                # the commit graph, in the terminal
gud pr list              # its pull requests; add --json for scripts
gud completion powershell
```

`gud --help` lists everything.

## Build it

With Windows, [Rust](https://rustup.rs), Node.js 22.12 or newer, and Git:

```powershell
git clone https://github.com/WoozChucky/GitGud
cd GitGud
./tools/build.ps1 -Run
```

[CONTRIBUTING.md](CONTRIBUTING.md) explains the code layout, the tests and how to
build the installer. GitGud is written in Rust with [Tauri](https://tauri.app),
and in TypeScript with React. The native interface is drawn with
[GPUI](https://gpui.rs).

## Feedback

Found a bug, or missing something?
[Open an issue](https://github.com/WoozChucky/GitGud/issues/new/choose).

## License

[MIT](LICENSE). The licenses of everything GitGud contains are installed next to
the app, in `THIRD_PARTY_LICENSES.txt`. Git for Windows, which the installer
offers, is a separate program under the GPL.
