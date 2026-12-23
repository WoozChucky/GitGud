/** Crashes and freezes go to a log on this computer, for bug reports. */
type Script = { sourceFunctionName?: string; invoker?: string; duration: number };
type Frame = PerformanceEntry & { blockingDuration: number; scripts: Script[] };

/** Shorter hangs are hardly noticed. */
const FROZEN = 400;
/** Browsers report this one for layouts that simply take a second pass. */
const HARMLESS = /ResizeObserver loop/;

let write: (text: string) => void = () => {};
export const noteProblem = (text: string): void => write(text);

const describe = (error: unknown) => error instanceof Error ? error.stack ?? String(error) : String(error);

export function watchProblems(sink: (text: string) => void): void {
  write = sink;
  window.addEventListener('error', event => {
    if (!HARMLESS.test(event.message)) noteProblem('error in the page: ' + describe(event.error ?? event.message));
  });
  // Texts are answers of the backend, such as git refusing something.
  window.addEventListener('unhandledrejection', event => { if (event.reason instanceof Error) noteProblem('error in the page: ' + describe(event.reason)); });
  if (typeof PerformanceObserver === 'undefined' || !PerformanceObserver.supportedEntryTypes?.includes('long-animation-frame')) return;
  new PerformanceObserver(list => {
    for (const frame of list.getEntries() as Frame[]) {
      if (frame.blockingDuration < FROZEN) continue;
      const [longest] = [...frame.scripts].sort((a, b) => b.duration - a.duration);
      noteProblem(`the page was frozen for ${Math.round(frame.blockingDuration)} ms` + (longest ? ` (${longest.sourceFunctionName || longest.invoker})` : ''));
    }
  }).observe({ type: 'long-animation-frame' });
}
