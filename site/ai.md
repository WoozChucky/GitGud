---
title: AI
---

# AI

GitGud can draft commit messages and pull request texts, and explain a commit or a branch. It is off until
you add a provider.

## Set it up

Open **Settings > AI** and add a provider. Any service with an OpenAI-compatible interface works. There are
presets for OpenAI, and for Ollama and LM Studio, which run on your own machine and need no key.

You can add instructions of your own, for example to always mention the issue number.

## What it does

- **Write with AI**, above the commit message, describes what you are about to commit. It looks at your last
  commits to match their style. Whatever you typed goes along as notes, and **Undo** brings it back.
- **Write with AI** in a new pull request fills in the title and description.
- **Explain**, on a commit, says in a few lines what changed and what to watch out for.

It only ever writes text. You commit, and you create the pull request.

All of this is also in the [native interface](./install#try-the-native-interface), with the same providers and
keys. If you go on typing there while a message is written, yours stays, and one press uses that of the AI.

### Conflicts, in the native interface

**Auto-resolve with AI**, above a file whose conflicts you are solving, suggests a text for every conflict
that is still open. What you ticked or typed stays as it is, also while the AI works, and **Cancel** ends it.

- Each suggestion is marked as one, with the reason that the AI gives for it, until you change it or press
  **Keep**. Ctrl+Z takes all of them back at once.
- A conflict stays open when the AI cannot decide, when its answer cannot be used, or when the conflict is too
  long to be sent. The editor says which of these it was.
- Nothing is saved or staged. "Save and mark resolved" asks first while there are suggestions that you have
  not looked at.

## What leaves your machine

Nothing, until you press one of these buttons. Then the commits or changes concerned go to the provider you
chose, shortened if they are long. A new file that you have not staged is mentioned by name only, because it
may hold secrets. Once staged, its content is sent too.

For conflicts, the provider gets your instructions, the name of the file without its folder, and of each
conflict that is still open what both sides and their common ancestor have there, with up to 10 lines before
and after it. In a small file that can be all of it. The rest of the file, other files, commits and the names
of branches are not sent.

For code that must stay with you, use a local model.

API keys are kept in the Windows Credential Manager. The
[security notes](https://github.com/WoozChucky/GitGud/blob/main/SECURITY.md) say what else is stored and
where.
