import type { Backend } from './backend';
import type { Notices } from './notices';
import { Store } from './store';
import { uiState } from './ui-state';
import type { Translate } from '../shared/shell';

export type InterfaceName = 'web' | 'native';
/** What `interface_state` answers. */
export type InterfaceState = {
  running: InterfaceName; chosen: InterfaceName;
  /** Whether the native program is there and fits this version. */
  installed: boolean;
  paused: boolean;
  /** Why native does not open although it should. */
  failure: string | null;
  /** Whether to ask the user to try native. */
  offer: boolean;
};

export type InterfacesState = {
  known: InterfaceState | null;
  /** The card that offers native: by itself, or because the user asked for it. */
  card: 'offered' | 'asked' | null;
  /** Why the last try came to nothing, for the card. */
  error: string | null;
  /** From the press of the button until GitGud ends, or stays after all. */
  changing: boolean;
};

/** Set once the bell has the offer: deleting it there is for ever. */
const TOLD_KEY = 'gg.native-offer.told';
/** What `switch_interface` answers while GitGud stays as it is. */
const REFUSED: Record<string, string> = {
  'busy: git': 'interface.busy', 'busy: sign-in': 'interface.signIn', 'busy: request': 'interface.request', 'busy: switch': 'interface.changing', 'interface: unsavedText': 'interface.unsaved',
};
const FAILED = 'interface: failed: ';

/** Everything a keyboard can do to a page. The mouse is stopped by the window. */
const KEYS = ['keydown', 'keypress', 'keyup', 'beforeinput', 'cut', 'paste'];

/** Takes the keyboard away at once: what is typed from now on would be missing
 * in the other interface, or begin something there is no end to. Returns the
 * way back. */
function holdKeys(isHeld: () => boolean): () => void {
  const focused = document.activeElement;
  if (focused instanceof HTMLElement) focused.blur();
  const swallow = (event: Event) => { if (!isHeld()) return; event.preventDefault(); event.stopImmediatePropagation(); };
  for (const name of KEYS) window.addEventListener(name, swallow, true);
  return () => {
    for (const name of KEYS) window.removeEventListener(name, swallow, true);
    if (focused instanceof HTMLElement && focused.isConnected) focused.focus();
  };
}

type Options = {
  backend: Backend; notices: Notices; t: () => Translate;
  notify: (message: string, isError?: boolean) => void;
  confirm: (options: { title: string; message: string; confirmLabel: string }) => Promise<boolean>;
  /** Whether a text is open that only this page has, and whether it may go. */
  hasUnsaved: () => boolean;
  mayLose: () => Promise<boolean>;
  /** Resolves when the backend has everything the user did. Throws what stands
   * in the way, in the words of the backend. */
  leave: () => Promise<void>;
};

/** The two interfaces GitGud has, and the way from this one to the other. */
export class Interfaces {
  readonly store = new Store<InterfacesState>({ known: null, card: null, error: null, changing: false });
  private asking = false;
  constructor(private readonly options: Options) {}

  /** Null without an answer: then there is nothing to choose from. */
  look = async (): Promise<InterfaceState | null> => {
    const known = await this.options.backend.invoke<InterfaceState>('interface_state').catch(() => null);
    this.store.set({ known });
    return known;
  };

  /** Asks whether to try native, unless the user has answered already. */
  offer = async (): Promise<void> => {
    if (!(await this.look())?.offer || this.store.get().card) return;
    this.store.set({ card: 'offered' });
    if (uiState.get(TOLD_KEY)) return;
    uiState.set(TOLD_KEY, true);
    this.options.notices.add({ kind: 'native' });
  };

  /** The offer once more, for whoever asks for it. */
  show = async (): Promise<void> => {
    const known = await this.look();
    if (known?.installed) this.store.set({ card: 'asked', error: null });
    else this.options.notify(this.options.t()('interface.failed', { reason: known?.failure ?? 'gitgud-native.exe' }), true);
  };

  /** For ever, but the bell and the settings still have it. */
  decline = (): void => {
    this.store.set({ card: null, error: null });
    this.options.notices.setRead(true, notice => notice.kind === 'native');
    this.options.backend.invoke('answer_offer', { answer: 'declined' }).catch(error => this.options.notify(String(error), true));
  };

  /** Opens the other interface, which ends this one. When it does not come up,
   * the card says why, or a message. Asks first when that would end a program,
   * or `always`: the card has said the rest already. */
  change = async (to: InterfaceName, always = false): Promise<void> => {
    const { changing, known } = this.store.get();
    if (changing || this.asking) return;
    const { backend, leave, notify } = this.options;
    if (to === known?.running) { // it is only about the next start
      await backend.invoke('switch_interface', { to }).catch(error => notify(this.inWords(error), true));
      await this.look();
      return;
    }
    this.asking = true;
    // From the first moment, also while the backend looks for programs.
    const hold = () => holdKeys(() => this.asking || this.store.get().changing);
    let goOn = hold();
    // Without an answer there may be one.
    const programs = await backend.invoke<boolean>('terminals_at_work').catch(() => true);
    if (programs || always || this.options.hasUnsaved()) {
      goOn();
      const mayEnd = !(programs || always) || await this.mayEnd(programs);
      if (!mayEnd || !await this.options.mayLose()) { this.asking = false; return; }
      goOn = hold();
    }
    this.store.set({ changing: true, error: null });
    this.asking = false;
    try {
      await leave();
      await backend.invoke('switch_interface', { to });
    } catch (error) {
      const text = this.inWords(error);
      const { card } = this.store.get();
      this.store.set({ changing: false, error: card ? text : null });
      if (!card) notify(text, !(String(error) in REFUSED));
      setTimeout(goOn); // once the dialog is gone
      await this.look();
    }
  };

  private mayEnd(programs: boolean): Promise<boolean> {
    const t = this.options.t();
    const message = programs ? `${t('interface.askPrograms')} ${t('interface.askText')}` : t('interface.askText');
    return this.options.confirm({ title: t('interface.askTitle'), message, confirmLabel: t('interface.restart') });
  }

  private inWords(error: unknown): string {
    const text = String(error), t = this.options.t();
    if (REFUSED[text]) return t(REFUSED[text]);
    return text.startsWith(FAILED) ? t('interface.failed', { reason: text.slice(FAILED.length) }) : text;
  }
}
