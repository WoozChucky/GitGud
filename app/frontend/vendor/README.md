# Vendored frontend assets

Third-party browser assets, vendored verbatim (no modifications). Loaded as
plain `<script>`/`<link>` tags from `index.html`; `frontendDist: "../frontend"`
serves this directory.

| File | Package | Version | License | Source |
| --- | --- | --- | --- | --- |
| `xterm.js` + `xterm.css` (+ `.map`) | `@xterm/xterm` | 6.0.0 | MIT (`LICENSE-xterm.txt`) | `https://registry.npmjs.org/@xterm/xterm/-/xterm-6.0.0.tgz` → `lib/xterm.js`, `css/xterm.css` |
| `addon-fit.js` (+ `.map`) | `@xterm/addon-fit` | 0.11.0 | MIT (`LICENSE-addon-fit.txt`) | `https://registry.npmjs.org/@xterm/addon-fit/-/addon-fit-0.11.0.tgz` → `lib/addon-fit.js` |
| `monaco/min/vs/` (full tree) | `monaco-editor` | 0.58.0 | MIT (`monaco/LICENSE`) + `monaco/ThirdPartyNotices.txt` | `https://registry.npmjs.org/monaco-editor/-/monaco-editor-0.58.0.tgz` → `min/vs/` |

Notes:

- The two packages are a version-matched pair (same upstream release commit);
  upgrade them together.
- UMD globals (verified from the shipped bundles, 2026-12-21):
  - `window.Terminal` — xterm.js copies every module export onto `globalThis`.
  - `window.FitAddon` is the addon's *exports object*, so the class is
    `new window.FitAddon.FitAddon()` — not `new window.FitAddon()`.
- Vendored for GitGud Phase 4 part 2 (embedded terminal).
  Refresh procedure: download both tarballs from the npm registry above,
  extract, copy `lib/*.js` (+ `.js.map`) and `css/xterm.css` + `LICENSE`
  here; re-verify the UMD global names.
- Monaco is vendored for GitGud Phase 7 part 7e (built-in diff editor): the complete `min/vs` tree, **unmodified**, loaded lazily via
  its own AMD loader (`vendor/monaco/min/vs/loader.js`) injected at first
  diff open — not a `<script>` tag in `index.html`. Language workers resolve
  under `min/vs/assets/` (hashed filenames). A worker-trimmed copy (~9 MB:
  dropping the ts/css/html/json workers) is a documented follow-up (DevE);
  refresh procedure: download the tarball, extract, copy `min/vs`
  + `LICENSE` + `ThirdPartyNotices.txt` here.