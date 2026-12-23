import { defineConfig } from 'vitepress'

const repo = 'https://github.com/WoozChucky/GitGud'
// The path GitHub Pages serves the site under: the name of the repository.
const base = '/GitGud/'

export default defineConfig({
  title: 'GitGud',
  description: 'A free, open-source Git client for Windows, with the pull requests and issues of your repository built in.',
  lang: 'en-GB',
  base,
  cleanUrls: true,
  lastUpdated: true,
  // The site's own README is for the repository, not a page.
  srcExclude: ['README.md'],
  head: [
    ['link', { rel: 'icon', type: 'image/svg+xml', href: `${base}logo.svg` }],
    ['meta', { property: 'og:title', content: 'GitGud: from issue to merge, in one window' }],
    ['meta', { property: 'og:description', content: 'A free, open-source Git client for Windows.' }],
    ['meta', { property: 'og:image', content: `https://woozchucky.github.io${base}img/social.png` }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }]
  ],

  themeConfig: {
    logo: { src: '/logo.svg', alt: '' },
    nav: [
      { text: 'Install', link: '/install' },
      { text: 'Features', link: '/features' },
      { text: 'AI', link: '/ai' },
      { text: 'Command line', link: '/command-line' }
    ],
    outline: { level: [2, 3] },
    search: { provider: 'local' },
    editLink: {
      pattern: `${repo}/edit/main/site/:path`,
      text: 'Edit this page on GitHub'
    },
    socialLinks: [{ icon: 'github', link: repo }],
    footer: { message: 'Released under the MIT License.' }
  }
})
