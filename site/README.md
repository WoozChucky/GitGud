# The GitGud website

The source of https://woozchucky.github.io/GitGud/, built with
[VitePress](https://vitepress.dev/). The front page is `.vitepress/theme/Home.vue`;
the others are the Markdown files here.

To preview it, with Node.js 22.12 or newer, from this directory:

```sh
npm ci
npm run docs:dev
```

`npm run docs:build` fails on a broken link between pages. The
[site workflow](../.github/workflows/site.yml) builds the site for pull requests
that touch it, and publishes it to GitHub Pages from `main`.

Take screenshots of an invented repository, never of a real one.
