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

## Uninstall

Use **Settings > Apps > Installed apps** in Windows. Your GitGud settings stay in `%APPDATA%\GitGud`, and
tokens in the Windows Credential Manager. Delete them there if you no longer want them.

## Build from source

See [Contributing](https://github.com/WoozChucky/GitGud/blob/main/CONTRIBUTING.md#setting-up).
