---
title: Install
---

# Install GitGud

You need 64-bit Windows 10 or 11.

1. Download [GitGud-Setup.exe](https://github.com/WoozChucky/GitGud/releases/latest/download/GitGud-Setup.exe).
   [All releases](https://github.com/WoozChucky/GitGud/releases) are on GitHub, with notes.
2. Run it. It installs for your user only and needs no administrator rights.
3. Start GitGud from the Start menu and press <kbd>Ctrl</kbd> + <kbd>O</kbd> to find, open or clone a
   repository.

If you have no Git yet, let the installer add its own copy. A Git that is already there always comes first.

## If Windows warns you

The installer has no Windows certificate yet, so Windows may show "Windows protected your PC". Choose **More
info**, then **Run anyway**.

To make sure first that you have the original, compare its checksum with `SHA256SUMS.txt` on the
[release page](https://github.com/WoozChucky/GitGud/releases/latest):

```powershell
Get-FileHash GitGud-Setup.exe
```

## Connect your host

Pull requests and issues need access to your account. Open the settings at the top right and choose
**Integrations**. Every host takes an access token; the page says which permissions it needs and links to
where you create one.

An account belongs to the [profile](./features#profiles) that is open, and works for all its repositories.

## Update

GitGud looks for a newer version when it starts, and asks before installing it. It only installs updates
signed with the key of this project. To look yourself, open **Settings > General**.

## Try the native interface

GitGud has a second interface that works without a browser. It is a preview, and you can change back at any
time.

1. Open **Settings > General**.
2. Under **Interface**, choose **Native (preview)**.
3. Choose **Restart**.

GitGud closes and opens again with your tabs, profiles and settings, and with commit messages you had not
finished. Terminals are closed, and comments you had not sent are lost. It does not change while Git works or
something is being sent to a server.

To go back, choose **Standard** in the same place.

If the native interface does not start, the standard one opens and says why. If it opens but you cannot use it,
close it, press <kbd>Win</kbd> + <kbd>R</kbd> and run this, which opens the standard one once. Then choose
**Standard** in the settings:

```
%LOCALAPPDATA%\GitGud\gitgud.exe --interface web
```

[What is different, and what is known not to work yet](https://github.com/WoozChucky/GitGud/blob/main/docs/native-differences.md#known-limits)
is on GitHub. Something else? [Open an issue](https://github.com/WoozChucky/GitGud/issues/new/choose) and say
which interface you use.

## Uninstall

Use **Settings > Apps > Installed apps** in Windows. Your GitGud settings stay in `%APPDATA%\GitGud`, and
tokens in the Windows Credential Manager. Delete them there if you no longer want them.

## Build from source

See [Contributing](https://github.com/WoozChucky/GitGud/blob/main/CONTRIBUTING.md#setting-up).
