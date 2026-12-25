// A host of repositories on this computer, for the pictures: it answers as
// GitHub does, and as Jira and a provider of an AI, and always has the same.
// ../native-shots.ps1 starts it with a port.
import { createServer } from 'node:http';

const person = login => ({ login, avatar_url: '' });
const day = at => `2026-01-${String(at).padStart(2, '0')}T09:30:00Z`;
const label = (name, color) => ({ name, color });

const text = `The cart lost what was in it when the page was read again.

- It is kept in the **session** now
- An old cart is thrown away after \`30\` days

See https://example.com/cart for how it was before.`;

const pull = (number, title, more = {}) => ({
  number, title, state: 'open', draft: false, body: '', user: person('ada'), labels: [],
  head: { ref: `topic-${number}`, user: person('example') }, base: { ref: 'main' },
  html_url: `http://127.0.0.1/example/shop/pull/${number}`,
  created_at: day(number % 28 + 1), updated_at: day(28 - number % 28), ...more,
});

const pulls = [
  pull(24, 'Keep the cart when the page is read again', {
    body: text, labels: [label('bug', 'd73a4a'), label('cart', '0e8a16')], head: { ref: 'keep-cart', user: person('example') },
  }),
  pull(23, 'Say which part of the address is missing', { user: person('grace') }),
  pull(21, 'Let customers pay with a voucher that covers only a part of what is in the cart', { draft: true, user: person('linus') }),
  pull(18, 'Count parts only once'),
  pull(9, 'Update what the shop is built with', { user: person('renovate[bot]') }),
];
const below = pull(20, 'Read the session in one place', { state: 'closed', merged_at: day(9), head: { ref: 'session', user: person('example') } });
const above = pull(25, 'Show how old a cart is', { base: { ref: 'keep-cart' } });

const reviews = [
  { id: 1, state: 'CHANGES_REQUESTED', body: 'What happens to a cart from **before** this?', user: person('grace'), submitted_at: day(5) },
  { id: 2, state: 'APPROVED', body: '', user: person('linus'), submitted_at: day(6) },
];
const comments = [
  { id: 1, body: 'Tried it with a cart of `200` parts, and it is quick.', user: person('linus'), created_at: day(4) },
];

const issue = (number, title, more = {}) => ({
  number, title, state: 'OPEN', body: '', user: person('ada'), labels: { nodes: [] }, assignees: { nodes: [] },
  html_url: `http://127.0.0.1/example/shop/issues/${number}`, created_at: day(3), updated_at: day(number % 28 + 1), ...more,
});
const issues = [
  issue(31, 'A voucher is taken twice', {
    body: 'It happens **every second time**:\n\n1. Put something in the cart\n2. Pay with the voucher `TEN`',
    labels: { nodes: [label('bug', 'd73a4a'), label('payment', '0e8a16')] }, assignees: { nodes: [person('grace'), person('linus')] },
  }),
  issue(29, 'Say when a part is there again, so that nobody has to look at the page every day'),
  issue(12, 'Dark colours', { labels: { nodes: [label('wish', 'a2eeef')] } }),
];

const state = (name, key) => ({ name, statusCategory: { key } });
const ticket = (number, title, status, more = {}) => ({
  key: `SHOP-${number}`,
  fields: {
    summary: title, status, issuetype: { name: 'Task' }, project: { key: 'SHOP', name: 'Shop' }, labels: ['mail'],
    creator: { displayName: 'Ada Example' }, assignee: null, description: null,
    created: '2026-01-02T09:30:00.000+0000', updated: '2026-01-05T09:30:00.000+0000', ...more,
  },
  transitions: [
    { id: '1', name: 'Finish', to: state('Done', 'done') },
    { id: '2', name: 'Put back', to: state('To do', 'new') },
  ],
});
const tickets = [
  ticket(7, 'Send a mail when it is sent', state('In progress', 'indeterminate'), {
    description: 'Customers ask where their order is.\nOne mail is enough.', assignee: { displayName: 'Grace' },
  }),
  ticket(5, 'Count what is left of each part and order it in time', state('To do', 'new')),
  ticket(2, 'Print the bill', state('Done', 'done')),
];

const written = `Take what each part costs from one place

The price stood in two files, and **only one of them** was changed.`;

const repo = '/api/v3/repos/example/shop';
const answers = {
  [`GET ${repo}`]: () => ({ default_branch: 'main', parent: { full_name: 'market/shop' } }),
  [`GET ${repo}/branches`]: () => ['main', 'theirs', 'keep-cart'].map(name => ({ name })),
  'GET /api/v3/repos/market/shop': () => ({ default_branch: 'main' }),
  'GET /api/v3/repos/market/shop/branches': () => ['main', 'next'].map(name => ({ name })),
  [`GET ${repo}/pulls`]: query =>
    query.get('state') !== 'all' ? pulls
      : query.has('head') ? (query.get('head').endsWith(':main') ? [below] : [])
      : query.get('base') === 'keep-cart' ? [above] : [],
  [`GET ${repo}/pulls/24/reviews`]: () => reviews,
  [`GET ${repo}/issues/24/comments`]: () => comments,
  'POST /api/graphql': () => ({ data: { repository: { list: { nodes: issues } } } }),
  [`GET ${repo}/issues/31/comments`]: () => comments,
  'GET /rest/api/2/search': () => ({ issues: tickets }),
  'GET /rest/api/2/issue/SHOP-7': () => tickets[0],
  'GET /rest/api/2/issue/SHOP-7/comment': () => ({
    total: 1,
    comments: [{ id: '1', body: 'Tried with two carts, *both* came.', author: { displayName: 'Linus' }, created: '2026-01-05T09:30:00.000+0000' }],
  }),
  'POST /ai/chat/completions': () => ({ choices: [{ message: { role: 'assistant', content: written } }] }),
};
for (const one of pulls) answers[`GET ${repo}/pulls/${one.number}`] = () => one;

createServer((request, response) => {
  const url = new URL(request.url, 'http://127.0.0.1');
  // What is not above has nothing in it.
  const none = /\/(reviews|comments|issues)$/.test(url.pathname) ? () => [] : null;
  const answer = answers[`${request.method} ${url.pathname}`] ?? none;
  response.writeHead(answer ? 200 : 404, { 'content-type': 'application/json' });
  response.end(JSON.stringify(answer ? answer(url.searchParams) : { message: 'Not Found' }));
}).listen(Number(process.argv[2]), '127.0.0.1');
