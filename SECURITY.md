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
- There is no telemetry. Crashes and freezes are noted in a file on your own disk,
  `%APPDATA%/GitGud/logs`. Only *About → Report a problem* takes its latest lines
  along, to fill in the form on GitHub.
- GitGud contacts the hosts of your repositories and the accounts you connect;
  `github.com`, to look for updates; and `gravatar.com`, for author pictures,
  which can be turned off in Settings → General.
- AI features are off until you add a provider. Using one sends the commits or
  changes concerned to that provider. New files that were never staged are sent
  by name only.
- Updates are only installed when their signature matches the key built into the
  app. The installer itself is not signed with a Windows certificate yet, so
  compare its checksum with `SHA256SUMS.txt` on the release page.
