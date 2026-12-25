# Security

## Reporting a vulnerability

Please do not open a public issue. Use **Report a vulnerability** on the
[Security tab](https://github.com/WoozChucky/GitGud/security/advisories/new);
only the maintainers can read it. Say which version you use, what an attacker
could do, and how to reproduce it.

Fixes go into the newest release only. GitGud updates itself, so please check
that you are on it.

## What GitGud does with your data

- Access tokens, API keys and remembered passwords are kept in the Windows
  Credential Manager, separately for each profile, never in settings files.
- Settings, tabs, and commit messages and pull requests that are not finished are in
  files under `%APPDATA%/GitGud`, not encrypted.
- When you abort a merge, a rebase or a similar operation, GitGud names the work that
  would be lost with it, and keeps a copy of it in that repository for 30 days or
  longer. **Files that Git ignores can be in it**, for example one with passwords,
  when Git would replace them; the question names them, and also what is too large
  for the copy and gets lost. A clone, a fetch or an
  ordinary push does not take the copy along, but `git clone --mirror`,
  `git push --mirror` and `git bundle --all` do.
- There is no telemetry. Crashes and freezes are noted in a file on your own disk,
  `%APPDATA%/GitGud/logs`. Only *About → Report a problem* takes its latest lines
  along, to fill in the form on GitHub.
- GitGud contacts the hosts of your repositories and the accounts you connect;
  `github.com`, to look for updates; and `gravatar.com`, for author pictures,
  which can be turned off in Settings → General.
- All of this is the same in the web and in the native interface, which use the same
  files, secrets and accounts.
- AI features are off until you add a provider. Using one sends the commits or
  changes concerned to that provider. New files that were never staged are sent
  by name only.
- Updates are only installed when their signature matches the key built into the
  app. The installer itself is not signed with a Windows certificate yet, so
  compare its checksum with `SHA256SUMS.txt` on the release page.
