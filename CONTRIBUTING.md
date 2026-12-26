# Contributing

Bug reports, ideas, translations and pull requests are all welcome. For anything
bigger than a fix, please open an issue first, so that nobody works in vain.

## Setting up

You need Windows, [Rust](https://rustup.rs), Node.js 22.12 or newer, and Git.

```powershell
git clone https://github.com/WoozChucky/GitGud
cd GitGud
./tools/build.ps1 -Run
```

The script installs npm packages if needed, then builds the frontend, the helper
programs Tauri bundles, the app at `target/debug/gitgud.exe`, and beside it the
native interface, `gitgud-native.exe`.

**The app embeds the frontend when it is compiled.** If you build with Cargo
directly, run `npm run build:frontend` first and again after every change to
`app/ui`, or the app shows the old interface.

GitGud has two interfaces: the web one, which is the default, and the native one, a
preview. With both programs in one folder, change between them under **Settings >
General > Interface**, or set `GUD_INTERFACE` to `web` or `native` for one start.

To keep your own settings and layout out of it, set `GUD_CONFIG_DIR` to an empty
folder; WebView2 then keeps its data there too.
Tokens and passwords are kept apart as well: in the Windows Credential Manager
their names then start with `test-` and a part that stands for the folder.
Such a copy runs next to your own GitGud instead of handing over to it. The
variable is only for tests and trials, not for a portable GitGud.

## Before you open a pull request

```powershell
npm run test:frontend                                  # types, bundle, component tests
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

Run all of these yourself: CI only checks types, style and licenses, and runs about
100 of the tests, because all of them take half an hour there. Keep it at that.
`cargo test --workspace` needs the bundle and the helper programs that
`tools/build.ps1` makes. Please also try the change in the real app, and add a
test for what you fixed or added.

- Texts live in `app/ui/i18n`, one file per language. Each needs every key; if
  you do not speak one of the languages, say so in the pull request.
- Tests must not use real accounts or tokens. The hosts are simulated in
  `crates/gud-integrations/tests`, the backend in `app/ui/app/fake-backend.ts`.
- What a user can do belongs into both interfaces, unless there is a reason that the
  pull request names.
- `app/ui` has its tests beside the code. Those of the native interface are in
  `app/native/tests`; they use a real core and real repositories, without a window on
  the screen: `cargo test -p gitgud-native --test shell` runs those of one file.
- To see whether both look alike, `tools/native-shots.ps1` puts pictures of the same
  state side by side. It opens windows for that.
- What the native interface does gets an id in `docs/native-parity.md`, and what it
  does differently on purpose a line in `docs/native-differences.md`.
- One topic per pull request, with a commit message that says why. Its first line
  ends up in the release notes, so let it say what changes for users.

## Where things are

| Path | Contents |
|---|---|
| `app/ui` | React frontend: `app` is the shell, `features` the screens |
| `app/frontend` | Page the bundle loads into, and vendored Monaco and xterm.js |
| `app/src-tauri` | Desktop app and the commands the frontend calls |
| `app/native` | The same interface drawn with GPUI, without a browser. The installer brings it along as `gitgud-native.exe`: see `app/native/README.md`, and try it with `cargo run -p gitgud-native -- --interface native` |
| `crates/gud-app` | What GitGud does, whichever interface shows it: no Tauri, no window |
| `crates/gud-ui-core` | What the native interface decides, without drawing: menus, tabs, drafts, notices |
| `crates/gud-merge` | Reads the conflicts Git marked in a file, and what is taken from each side; no window |
| `crates/gud-screen` | What a terminal shows, for the native interface; no window |
| `crates/gud-update` | Finds, verifies and starts updates |
| `crates/gud-git`, `gud-graph` | Git operations; commit graph layout |
| `crates/gud-store`, `gud-repos` | Profiles and settings; finding repositories |
| `crates/gud-integrations` | GitHub, GitLab, Bitbucket, Azure DevOps, Codeberg, Jira, Trello |
| `crates/gud-http` | HTTP clients that send no secret on to another server |
| `crates/gud-ai`, `gud-terminal`, `gud-watch` | AI client; terminal; file watcher |
| `crates/gud-ipc`, `gud-askpass`, `gud-seqeditor`, `gud-editor` | How Git asks the app for passwords, rebase steps and messages |
| `crates/gud-cli` | The `gud` command |
| `site` | The [website](https://woozchucky.github.io/GitGud/) |
| `crates/gud-unzip` | Unpacks the bundled Git during installation |
| `tools` | Scripts, see below |

[docs/design.md](docs/design.md) explains the decisions behind it.

## Tools

Each says at its top how to call it.

| In `tools` | What it does |
|---|---|
| `build.ps1` | Builds everything for trying it |
| `run-frontend-tests.mjs`, `test-*.cjs` | The tests of the web interface; `npm run test:frontend` runs them |
| `native-shots.ps1` | Takes pictures of both interfaces in the same states |
| `test-switch.ps1` | Changes between both interfaces with the real programs, and lets the native one fail |
| `gate` | Measures both interfaces from outside: time, memory, processor, pictures. See its README |
| `export-grammars.mjs` | Takes the languages and colours for the native interface from Monaco, after each update of Monaco |
| `licenses.mjs` | Checks the licenses of everything that is shipped, and writes their texts |
| `fetch-bundled-git.ps1` | Fetches the Git that the installer offers |
| `test-installer.ps1` | Installs, updates and uninstalls; it refuses where GitGud is installed |
| `check-imports.mjs` | Checks that programs start without the Visual C++ runtime |
| `release.mjs` | Release notes and files of a release |

## Building the installer

```powershell
./tools/build.ps1
./tools/fetch-bundled-git.ps1   # once: the Git copy the installer offers
npm run tauri build
```

The result is in `target/release/bundle/nsis`. It has no native interface, which
GitGud then does not offer. Releases do, and the licenses of everything in them;
for one like that, see the steps in `.github/workflows/release.yml`.

## Releasing (maintainers)

1. Run all the tests above on your computer; neither CI nor the release does.
2. Set the version in `Cargo.toml` under `[workspace.package]` and run
   `cargo check` to update `Cargo.lock`.
3. Commit, then push the tag: `git tag v1.2.3` and `git push origin v1.2.3`.
4. The release workflow builds, signs and tests the installer and makes a
   **draft** release, with the commits since the last one as its notes
   (`node tools/release.mjs notes` shows them beforehand). Try its installer,
   edit the notes if needed, then publish the draft. Installed copies
   offer the update from that moment on.

Updates are signed with the key in the repository secrets
`TAURI_SIGNING_PRIVATE_KEY` and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. **Without
that key, installed copies can never be updated again**, so keep a backup
outside GitHub.
