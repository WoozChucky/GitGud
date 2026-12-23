import { act } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { closeMenu, confirmDialog, openExplanation, openMenu, openShortcuts, overlayOpen, promptDialog, showToast } from './overlays';
import { $, click, press, settle, t, texts, type } from '../../test-utils';

afterEach(async () => {
  await act(async () => closeMenu());
  vi.useRealTimers();
});

describe('toast', () => {
  it('replaces the previous message and keeps errors longer', async () => {
    vi.useFakeTimers();
    await act(async () => showToast('first', false, t));
    await act(async () => { vi.advanceTimersByTime(3000); });
    await act(async () => showToast('second', true, t));
    expect(texts('.toast-msg')).toEqual(['second']);
    await act(async () => { vi.advanceTimersByTime(7900); });
    expect($('#toast').className).toContain('error');
    await act(async () => { vi.advanceTimersByTime(200); });
    expect($('#toast')).toBeNull();
  });
});

describe('context menu', () => {
  it('picks with the keyboard, skipping disabled items and hints', async () => {
    const onPick = vi.fn(), onClose = vi.fn();
    await act(async () => { openMenu(0, 0, [{ label: 'off', disabled: true }, { hint: true, label: 'note' }, { label: 'on', onPick }], { onClose }); });
    await press($('.gg-menu'), 'ArrowDown');
    expect($('.gg-menu-item.active').textContent).toBe('on');
    await press($('.gg-menu'), 'Enter');
    expect(onPick).toHaveBeenCalledOnce();
    expect(onClose).toHaveBeenCalledOnce();
    expect(overlayOpen()).toBe(false);
  });
  it('opens a submenu, returns from it, and picks from it', async () => {
    const onPick = vi.fn();
    await act(async () => { openMenu(0, 0, [{ label: 'reset', children: [{ label: 'soft', onPick }, { label: 'hard', danger: true }] }]); });
    await press($('.gg-menu'), 'ArrowDown');
    await press($('.gg-menu'), 'ArrowRight');
    expect(document.activeElement!.textContent).toBe('soft');
    await press(document.activeElement!, 'ArrowLeft');
    expect($('.gg-menu-flyout')).toBeNull();
    await click($('.gg-menu-item'));
    await click($('.gg-menu-flyout .gg-menu-item'));
    expect(onPick).toHaveBeenCalledOnce();
    expect($('.gg-menu')).toBeNull();
  });
  it('closes on an outside press, but not on its anchor', async () => {
    const anchor = document.createElement('button');
    document.body.appendChild(anchor);
    await act(async () => { openMenu(0, 0, [{ label: 'a' }], { anchor }); });
    await settle();
    await act(async () => { anchor.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })); });
    expect($('.gg-menu')).not.toBeNull();
    await act(async () => { document.body.dispatchEvent(new MouseEvent('mousedown', { bubbles: true })); });
    expect($('.gg-menu')).toBeNull();
    anchor.remove();
  });
  it('ignores updates that arrive after closing', async () => {
    let menu!: ReturnType<typeof openMenu>;
    await act(async () => { menu = openMenu(0, 0, [{ label: 'a', disabled: true }]); });
    await act(async () => menu.update([{ label: 'b' }]));
    expect(texts('.gg-menu-item')).toEqual(['b']);
    await act(async () => { menu.close(); menu.update([{ label: 'c' }]); });
    expect($('.gg-menu')).toBeNull();
  });
});

describe('dialogs', () => {
  it('confirms, cancels, and restores focus', async () => {
    const opener = document.createElement('button');
    document.body.appendChild(opener);
    opener.focus();
    let answer!: Promise<boolean>;
    await act(async () => { answer = confirmDialog({ title: 'Delete?', danger: true, confirmLabel: 'Delete' }, t); });
    expect(document.activeElement).toBe($('.btn-danger'));
    // Focus on plain dialog text must not strand Escape.
    $('.gg-modal-overlay').focus();
    await press($('.gg-modal-overlay'), 'Escape');
    expect(await answer).toBe(false);
    expect(document.activeElement).toBe(opener);
    await act(async () => { answer = confirmDialog({ title: 'Delete?' }, t); });
    await click($('.btn-primary'));
    expect(await answer).toBe(true);
    opener.remove();
  });
  it('keeps Tab inside the dialog', async () => {
    let answer!: Promise<boolean>;
    await act(async () => { answer = confirmDialog({ title: 'Sure?' }, t); });
    await press(document.activeElement!, 'Tab');
    expect(document.activeElement!.className).toBe('btn-ghost');
    await press(document.activeElement!, 'Tab', { shiftKey: true });
    expect(document.activeElement!.className).toBe('btn-primary');
    await press($('.gg-modal-overlay'), 'Escape');
    await answer;
  });
  it('tells an empty prompt answer from a cancelled one', async () => {
    let answer!: Promise<string | null>;
    await act(async () => { answer = promptDialog({ title: 'Alias', value: 'old' }, t); });
    await type($<HTMLInputElement>('.gg-modal-input'), '');
    await press($('.gg-modal-input'), 'Enter');
    expect(await answer).toBe('');
    await act(async () => { answer = promptDialog({ title: 'Alias' }, t); });
    await act(async () => { $('.gg-modal-overlay').dispatchEvent(new MouseEvent('mousedown', { bubbles: true })); });
    expect(await answer).toBeNull();
  });
  it('lists shortcuts and closes on Escape', async () => {
    await act(async () => openShortcuts(t));
    expect(document.querySelectorAll('.gg-shortcut-row')).toHaveLength(11);
    await press(document.activeElement!, 'Escape');
    expect(overlayOpen()).toBe(false);
  });
});

describe('AI explanation', () => {
  it('never shows a late answer in a newer or dismissed panel', async () => {
    let first!: ReturnType<typeof openExplanation>, second!: ReturnType<typeof openExplanation>;
    const options = { title: 'Explain', onCopy: vi.fn(), onLink: vi.fn() };
    await act(async () => { first = openExplanation(options, t); });
    await act(async () => { second = openExplanation(options, t); });
    await act(async () => { first.answer('stale'); second.answer('fresh'); });
    expect(texts('#ai-explain-text')).toEqual(['fresh']);
    await click($('#ai-explain-close'));
    expect(second.open).toBe(false);
    await act(async () => second.answer('late'));
    expect($('#ai-explain-text')).toBeNull();
  });

  it('shows what it is about, copies the answer as written and sets errors apart', async () => {
    const options = { title: 'Explain', subject: 'abc1234 Fix it', onCopy: vi.fn(), onLink: vi.fn() };
    let panel!: ReturnType<typeof openExplanation>;
    await act(async () => { panel = openExplanation(options, t); });
    expect($('#ai-explain-subject').textContent).toBe('abc1234 Fix it');
    expect($('#ai-explain-text').getAttribute('aria-busy')).toBe('true');
    expect(texts('.gg-modal-actions button')).toEqual(['common.close']);
    await act(async () => panel.answer('It is **bold**'));
    await click($('.gg-modal-actions button'));
    expect(options.onCopy).toHaveBeenCalledWith('It is **bold**');
    await act(async () => panel.fail('no *key*'));
    expect($('[role="alert"]').textContent).toBe('no *key*');
    await act(async () => panel.close());
  });
});
