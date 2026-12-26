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
} & Services;
/** What Monaco knows of a language beyond its colours, each part on or off. */
type Service = { readonly modeConfiguration: Record<string, boolean>; setModeConfiguration: (parts: Record<string, boolean>) => void };
export type Services = {
  typescript: { typescriptDefaults: Service; javascriptDefaults: Service };
  json: { jsonDefaults: Service };
  css: { cssDefaults: Service; scssDefaults: Service; lessDefaults: Service };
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
        withoutChecks(monaco);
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

/** Nobody corrects a file here, and Monaco only has this one file: every import
 * would count as an error. For a long file the check of TypeScript alone took
 * several hundred megabytes. Has to run before the first file is shown. */
export function withoutChecks({ typescript, json, css }: Services): void {
  const { typescriptDefaults, javascriptDefaults } = typescript;
  for (const service of [typescriptDefaults, javascriptDefaults, json.jsonDefaults, css.cssDefaults, css.scssDefaults, css.lessDefaults]) {
    service.setModeConfiguration({ ...service.modeConfiguration, diagnostics: false });
  }
  // By default these show nothing, but asking for them checks the whole file.
  for (const service of [typescriptDefaults, javascriptDefaults]) {
    service.setModeConfiguration({ ...service.modeConfiguration, inlayHints: false });
  }
}

export function languageFor(monaco: Monaco, file: string): string {
  const dot = file.lastIndexOf('.');
  if (dot <= file.lastIndexOf('/')) return 'plaintext';
  const extension = file.slice(dot).toLowerCase();
  return monaco.languages.getLanguages().find(language => language.extensions?.includes(extension))?.id ?? 'plaintext';
}
