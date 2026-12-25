import { act } from 'react';
import { afterEach, beforeEach, expect, it } from 'vitest';
import { mount } from '../mount';
import { $, click, createHost, deferred, type } from '../test-utils';
import { CommentBox } from './Comments';
import { aboutTicket, forgetUnsent, useUnsent } from './unsent';

const account = (site: string | null) => ({ profile: 'work', tracker: 'jira', site, login: 'x' });
const GG7 = aboutTicket(account('https://one.test'), 'GG-7');
let host: ReturnType<typeof createHost>;
let sends: Array<ReturnType<typeof deferred<boolean>>>;
const render = (about = GG7) => act(() => mount(host.host, <CommentBox rowId="row" inputId="input" buttonId="send" placeholder="Say it" label="Comment" about={about}
  onSubmit={() => { const answer = deferred<boolean>(); sends.push(answer); return answer.promise; }}/>));
const field = () => $<HTMLTextAreaElement>('#input');
beforeEach(() => { host = createHost(); sends = []; });
afterEach(() => { host.dispose(); forgetUnsent('work'); });

it('can be sent again when sending broke off', async () => {
  let shown!: ReturnType<typeof useUnsent>;
  function Draft() { shown = useUnsent(GG7); return null; }
  act(() => mount(host.host, <Draft/>));
  act(() => shown.write('mine'));
  // The problem log hears of it.
  await act(async () => { await expect(shown.send(async () => { throw 'broken'; })).rejects.toBe('broken'); });
  expect([shown.text, shown.sending]).toEqual(['mine', false]);
  await act(() => shown.send(async () => true));
  expect(shown.text).toBe('');
});

it('does not come back under the next profile with the same id', async () => {
  render();
  for (const arrived of [false, true]) {
    await type(field(), 'of the one before');
    await click($('#send'));
    act(() => forgetUnsent('work'));
    render();
    await type(field(), 'mine');
    await act(async () => sends.at(-1)!.resolve(arrived));
    expect([field().value, field().readOnly]).toEqual(['mine', false]);
  }
});

it('belongs to one site', async () => {
  render();
  await type(field(), 'for the first');
  render(aboutTicket(account('https://two.test'), 'GG-7'));
  expect(field().value).toBe('');
  render();
  expect(field().value).toBe('for the first');
});
