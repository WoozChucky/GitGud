Signatures for `tests/feed.rs`, made with a key that was thrown away. A new
one needs a new key, and then all of them:

    npx tauri signer generate --ci -p test-only -w key
    npx tauri signer sign -f key -p test-only --app-version 2.0.0 new.bin

| File | Signs | Made with |
|---|---|---|
| `new.sig`, `page.sig` | `new.bin`, `page.bin` | `--app-version 2.0.0` |
| `old.sig` | `old.bin` | `--app-version 1.0.0` |
| `unversioned.sig` | `new.bin` | no version |
| `other-key.sig` | `new.bin` | another key, `--app-version 2.0.0` |

`unhashed.sig` signs `new.bin` as version 2.0.0 too, but the file itself and not
a hash of it, as minisign did before 0.8. Tauri's tool cannot do that, so it has
a key of its own, `unhashed.pub`. Both were made with `node:crypto`.
