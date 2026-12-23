// Monaco ships as plain AMD files next to index.html and loads on first use:
// it is far larger than everything else, and many sessions never open a diff.
type Disposable = { dispose: () => void };
type Model = Disposable;
type Editor = Disposable & { updateOptions: (options: object) => void };
type DiffEditor = Editor & { setModel: (models: { original: Model; modified: Model }) => void };
export type Monaco = {
  editor: {
    create: (host: HTMLElement, options: object) => Editor;
    createDiffEditor: (host: HTMLElement, options: object) => DiffEditor;
    createModel: (text: string, language: string) => Model;
    defineTheme: (name: string, theme: object) => void;
    setTheme: (name: string) => void;
    /** HTML of coloured spans, one `<br/>` per line end. */
    colorize: (text: string, language: string, options: object) => Promise<string>;
  };
  languages: { getLanguages: () => Array<{ id: string; extensions?: string[] }> };
};
type AmdRequire = ((modules: string[], done: () => void, failed: (reason: unknown) => void) => void) & { config: (options: object) => void };

const BASE = 'vendor/monaco/min/vs';
let loading: Promise<Monaco> | null = null;

export function loadMonaco(): Promise<Monaco> {
  loading ??= new Promise<Monaco>((resolve, reject) => {
    const script = document.createElement('script');
    script.src = BASE + '/loader.js';
    script.onerror = () => reject(new Error('The diff editor could not be loaded'));
    script.onload = () => {
      const { require } = window as unknown as { require: AmdRequire };
      require.config({ paths: { vs: BASE } });
      require(['vs/editor/editor.main'], () => {
        const { monaco } = window as unknown as { monaco: Monaco };
        const background = getComputedStyle(document.documentElement).getPropertyValue('--bg').trim() || '#1c1e23';
        monaco.editor.defineTheme('gud-dark', {
          base: 'vs-dark', inherit: true, rules: [],
          colors: { 'editor.background': background, 'editorGutter.background': background, 'diffEditor.background': background },
        });
        monaco.editor.setTheme('gud-dark'); // colorize() uses the current theme
        resolve(monaco);
      }, reject);
    };
    document.head.appendChild(script);
  });
  loading.catch(() => { loading = null; }); // the next diff tries again
  return loading;
}

export function languageFor(monaco: Monaco, file: string): string {
  const dot = file.lastIndexOf('.');
  if (dot <= file.lastIndexOf('/')) return 'plaintext';
  const extension = file.slice(dot).toLowerCase();
  return monaco.languages.getLanguages().find(language => language.extensions?.includes(extension))?.id ?? 'plaintext';
}
