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

## What leaves your machine

Nothing, until you press one of these buttons. Then the commits or changes concerned go to the provider you
chose, shortened if they are long. A new file that you have not staged is mentioned by name only, because it
may hold secrets. Once staged, its content is sent too.

For code that must stay with you, use a local model.

API keys are kept in the Windows Credential Manager. The
[security notes](https://github.com/WoozChucky/GitGud/blob/main/SECURITY.md) say what else is stored and
where.
