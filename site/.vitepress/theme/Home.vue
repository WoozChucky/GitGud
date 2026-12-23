<script setup lang="ts">
import { withBase } from 'vitepress'

const repo = 'https://github.com/WoozChucky/GitGud'
const download = `${repo}/releases/latest/download/GitGud-Setup.exe`
const img = (name: string) => withBase(`/img/${name}.webp`)

// One change, drawn as the branch it lives on: it leaves main at the first
// step and is merged back at the last.
const steps = [
  {
    image: 'step-issue', width: 1520, height: 1200,
    title: 'Start from the issue',
    text: 'Read it, answer it, and create the branch from it. GitGud suggests a name with its number.',
    alt: 'Issue 45, Warn about heat, not only frost, with a Create branch button'
  },
  {
    image: 'step-stage', width: 1500, height: 780,
    title: 'Stage what belongs together',
    text: 'A whole file, or one hunk of it. The rest waits for the next commit.',
    alt: 'Two hunks of a file, each with its own Stage this hunk button'
  },
  {
    image: 'step-message', width: 840, height: 464, narrow: true,
    title: 'Say why',
    text: 'Write the message yourself, or have your AI provider draft one from the staged changes. Nothing is committed until you press the button.',
    alt: 'The commit message Warn about hot hours, with a Write with AI button above it'
  },
  {
    image: 'step-pull', width: 1280, height: 1084,
    title: 'Open the pull request',
    text: 'Right-click the branch. It is pushed under its own name, and you choose where it goes.',
    alt: 'Create pull request: from feature/heat-alerts into main, with a title and a description'
  },
  {
    image: 'step-merge', width: 520, height: 810, narrow: true,
    title: 'Merge it',
    text: 'Reviews and comments are next to the branch, and so is the button. Merge, squash or rebase.',
    alt: 'Pull request 48, Heat alerts, in the sidebar, with a Merge button'
  }
]

const more = [
  ['Rebase and repair', 'Reorder, squash and reword commits. Cherry-pick, amend, revert, and find lost ones in the reflog.'],
  ['Conflicts', 'Edit the file right there, or open it in your own merge tool.'],
  ['Worktrees and submodules', 'A submodule opens as a tab beside the repository it belongs to.'],
  ['Profiles', 'Work and private life apart: each has its own repositories, accounts, settings and commit identity.'],
  ['Jira and Trello', 'Your issues and cards in the sidebar, whatever host the code is on.'],
  ['Terminal', 'Your own shell, already in the repository. The gud command brings GitGud to scripts.']
]
</script>

<template>
  <div class="home">
    <header class="hero">
      <h1>From issue to merge, in one window.</h1>
      <p class="lead">
        GitGud is a Git client for Windows. It draws your branches in one graph, and keeps the pull requests
        and issues of the repository right beside them.
      </p>
      <div class="actions">
        <a class="button main" :href="download">Download for Windows</a>
        <a class="button" :href="withBase('/features')">See all features</a>
      </div>
      <p class="fine">Free and open source. Windows 10 and 11, 64-bit. No account needed.</p>
      <img class="frame shot" :src="img('overview')" width="2000" height="1250"
        alt="A repository in GitGud: branches, pull requests and issues on the left, the commit graph in the middle, the selected commit on the right" />
    </header>

    <section>
      <h2>The life of a branch</h2>
      <ol class="branch">
        <li v-for="step in steps" :key="step.image">
          <div class="text">
            <h3>{{ step.title }}</h3>
            <p>{{ step.text }}</p>
          </div>
          <img class="frame" :class="{ narrow: step.narrow }" :src="img(step.image)" :width="step.width"
            :height="step.height" loading="lazy" :alt="step.alt" />
        </li>
      </ol>
    </section>

    <section class="split">
      <div>
        <h2>A graph you can follow</h2>
        <p>
          The branch you are on is always the leftmost line. Every other branch has a line and a colour of its
          own, from where it left to where it was merged.
        </p>
        <p>
          Busy history gets narrower lines instead of being cut off. New commits on the remote show up by
          themselves.
        </p>
      </div>
      <img class="frame" :src="img('graph')" width="1504" height="1220" loading="lazy"
        alt="A commit graph with four branches, two of them merged, and labels for branches and tags" />
    </section>

    <section>
      <h2>And the rest of Git</h2>
      <dl class="more">
        <div v-for="[name, text] in more" :key="name">
          <dt>{{ name }}</dt>
          <dd>{{ text }}</dd>
        </div>
      </dl>
    </section>

    <section class="split hosts">
      <div>
        <h2>Works with your host</h2>
        <p>Any other Git server works too, without pull requests and issues.</p>
      </div>
      <table>
        <thead>
          <tr><th scope="col">Host</th><th scope="col">Pull requests</th><th scope="col">Issues</th></tr>
        </thead>
        <tbody>
          <tr><th scope="row">GitHub</th><td>Yes, with reviews</td><td>Yes</td></tr>
          <tr><th scope="row">Codeberg</th><td>Yes, with reviews</td><td>Yes</td></tr>
          <tr><th scope="row">GitLab</th><td>Yes</td><td>Yes</td></tr>
          <tr><th scope="row">Azure DevOps</th><td>Yes</td><td>Work items</td></tr>
          <tr><th scope="row">Bitbucket</th><td>Yes</td><td>No</td></tr>
        </tbody>
      </table>
    </section>

    <section class="split">
      <h2>It keeps to itself</h2>
      <ul>
        <li>No account and no telemetry.</li>
        <li>Tokens stay in the Windows Credential Manager.</li>
        <li>
          <a :href="withBase('/ai')">AI</a> is off until you add a provider, a local model if you like. It gets
          your changes only when you press the button.
        </li>
        <li>Updates are checked against a signature, and installed when you say so.</li>
      </ul>
    </section>

    <section>
      <h2>Open one of your repositories</h2>
      <div class="actions">
        <a class="button main" :href="download">Download for Windows</a>
        <a class="button" :href="repo">Read the source</a>
      </div>
      <p class="fine">
        It installs for your user only, without administrator rights. The installer has no Windows certificate
        yet, so Windows may ask first: <a :href="withBase('/install#if-windows-warns-you')">what to do then</a>.
      </p>
    </section>
  </div>
</template>

<style scoped>
.home {
  max-width: 1160px;
  margin: 0 auto;
  padding: 0 24px 96px;
  color: var(--vp-c-text-1);
}

h1,
h2,
h3 {
  color: var(--vp-c-text-1);
  text-wrap: balance;
}

h1 {
  max-width: 11em;
  font-size: clamp(2.5rem, 6.6vw, 5.1rem);
  font-weight: 640;
  font-stretch: 88%;
  line-height: 1;
  letter-spacing: -0.035em;
}

h2 {
  font-size: clamp(1.7rem, 3.4vw, 2.6rem);
  font-weight: 620;
  font-stretch: 90%;
  line-height: 1.1;
  letter-spacing: -0.025em;
}

h3 {
  font-size: 1.25rem;
  font-weight: 620;
  line-height: 1.3;
}

p,
li,
dd,
td {
  line-height: 1.6;
  color: var(--vp-c-text-2);
}

section {
  margin-top: clamp(80px, 11vw, 144px);
}

.hero {
  padding-top: clamp(48px, 8vw, 96px);
}

.lead {
  max-width: 36em;
  margin-top: 22px;
  font-size: 1.18rem;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: 12px;
  margin-top: 28px;
}

.button {
  padding: 11px 20px;
  border: 1px solid var(--vp-c-divider);
  border-radius: 6px;
  font-weight: 600;
  color: var(--vp-c-text-1);
  transition: border-color 0.15s, background-color 0.15s;
}

.button:hover {
  border-color: var(--vp-c-brand-1);
}

.button.main {
  border-color: var(--vp-c-brand-1);
  background: var(--vp-c-brand-1);
  color: var(--vp-c-bg);
}

.button.main:hover {
  border-color: var(--vp-c-brand-2);
  background: var(--vp-c-brand-2);
}

a:focus-visible {
  outline: 2px solid var(--vp-c-brand-1);
  outline-offset: 3px;
}

.fine {
  max-width: 44em;
  margin-top: 16px;
  font-size: 0.93rem;
}

.fine a,
li a {
  color: var(--vp-c-brand-1);
  text-decoration: underline;
  text-underline-offset: 3px;
}

.frame {
  display: block;
  width: 100%;
  height: auto;
  border: 1px solid var(--vp-c-divider);
  border-radius: 8px;
}

.shot {
  margin-top: clamp(36px, 6vw, 64px);
}

/* The branch. Main runs down the left; the first step leaves it, the last
   one comes back. */
.branch {
  --lane: 30px;
  --line: 3px;
  --node: 34px;
  margin: 36px 0 0;
  padding: 0;
  list-style: none;
}

.branch li {
  position: relative;
  display: grid;
  grid-template-columns: 4fr 7fr;
  gap: clamp(24px, 4vw, 56px);
  align-items: start;
  padding: 20px 0 clamp(44px, 6vw, 72px) 76px;
}

.branch li:last-child {
  padding-bottom: 0;
}

/* Main. */
.branch::before {
  content: '';
  position: absolute;
  top: 0;
  bottom: 0;
  left: 9px;
  width: var(--line);
  border-radius: 2px;
  background: var(--lane-main);
}

.branch {
  position: relative;
}

/* The branch's own line. */
.branch li::before {
  content: '';
  position: absolute;
  top: 0;
  bottom: 0;
  left: 10px;
  width: var(--lane);
  border: 0 solid var(--lane-branch);
  border-right-width: var(--line);
}

.branch li:first-child::before {
  top: var(--node);
  border-top-width: var(--line);
  border-top-right-radius: 26px;
}

.branch li:last-child::before {
  bottom: auto;
  height: var(--node);
  border-bottom-width: var(--line);
  border-bottom-right-radius: 26px;
}

/* Commits. */
.branch li::after {
  content: '';
  position: absolute;
  top: calc(var(--node) - 8px);
  left: 29px;
  width: 19px;
  height: 19px;
  border: 4px solid var(--vp-c-bg);
  border-radius: 50%;
  background: var(--lane-branch);
}

.branch li:first-child::after,
.branch li:last-child::after {
  left: 1px;
  background: var(--lane-main);
}

.branch .text p {
  margin-top: 8px;
}

.branch .narrow {
  width: auto;
  max-width: 100%;
  max-height: 440px;
}

.split {
  display: grid;
  grid-template-columns: 4fr 7fr;
  gap: clamp(28px, 5vw, 64px);
  align-items: start;
}

.split p {
  margin-top: 16px;
}

.split ul {
  margin: 0;
  padding: 0;
  list-style: none;
}

.split li + li {
  margin-top: 14px;
}

.more {
  display: grid;
  grid-template-columns: repeat(3, 1fr);
  gap: 32px;
  margin-top: 32px;
}

dt {
  font-weight: 620;
}

dd {
  margin: 6px 0 0;
}

table {
  width: 100%;
  border-collapse: collapse;
}

th,
td {
  padding: 11px 16px 11px 0;
  border-bottom: 1px solid var(--vp-c-divider);
  text-align: left;
}

thead th {
  font-size: 0.93rem;
  font-weight: 500;
  color: var(--vp-c-text-2);
}

tbody th {
  font-weight: 620;
}

@media (max-width: 860px) {
  .branch li,
  .split,
  .more {
    grid-template-columns: 1fr;
  }

  .branch li {
    gap: 18px;
    padding-left: 60px;
  }

  .more {
    gap: 24px;
  }
}
</style>
