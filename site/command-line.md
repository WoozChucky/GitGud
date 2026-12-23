---
title: Command line
---

# Command line

`gud` brings the graph, pull requests and issues to the terminal. It shares profiles and accounts with the
app, but works without it running.

## Install

It is a separate download: `gud_…_x64.zip` on the
[release page](https://github.com/WoozChucky/GitGud/releases/latest). Unpack it into a folder on your `PATH`.

## Use

```powershell
gud                          # open this repository in the app
gud status                   # branch and changes
gud graph -n 20              # the latest 20 commits, as a graph
gud pr list                  # open pull requests
gud pr view 48
gud pr merge 48 --method squash
gud issue list --state closed
```

`gud --help` lists every command, with those for Jira and Trello.

## In scripts

`--json` prints JSON instead of text:

```powershell
(gud status --json | ConvertFrom-Json).branch
```

## Completion

For PowerShell, add this to your `$PROFILE`:

```powershell
gud completion powershell | Out-String | Invoke-Expression
```

`bash`, `zsh` and `fish` work the same way in their own files.
