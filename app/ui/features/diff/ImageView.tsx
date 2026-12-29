import { useState } from 'react';
import type { Backend } from '../../app/backend';
import type { Translate } from '../../shared/shell';
import { useAsync } from '../../shared/useAsync';

const TYPES: Record<string, string> = {
  png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg', gif: 'image/gif',
  webp: 'image/webp', bmp: 'image/bmp', ico: 'image/x-icon',
};

function extension(file: string) {
  const name = file.slice(file.lastIndexOf('/') + 1);
  const dot = name.lastIndexOf('.');
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : '';
}

/** Whether a file is shown as a picture instead of as text. */
export function isImage(file: string) {
  return extension(file) in TYPES;
}

type Sides = { old: string | null; new: string | null };
export type ImageViewProps = {
  invoke: Backend['invoke'];
  path: string;
  /** `commit:<oid>` | `staged` | `unstaged` | `untracked`. */
  target: string;
  file: string;
  /** `file` shows only how the picture is now. */
  mode: 'diff' | 'file';
  t: Translate;
  /** Changes with every refresh, which reloads the pictures. */
  revision?: unknown;
};

/** A changed picture: before and after, or only one of them. */
export function ImageView({ invoke, path, target, file, mode, t, revision }: ImageViewProps) {
  const { data, error } = useAsync(() => invoke<Sides>('repo_image_sides', { path, target, file }), [path, target, file, revision]);
  if (!data) return <p className="surface-message">{error ?? t('common.loading')}</p>;
  const type = TYPES[extension(file)];
  const shown: Array<[string, string]> = [];
  if (mode === 'file') {
    if (data.new !== null) shown.push([t('diffSurface.fileView'), data.new]);
  } else if (data.old !== null && data.new !== null) {
    shown.push([t('diffSurface.imageBefore'), data.old], [t('diffSurface.imageAfter'), data.new]);
  } else if (data.new !== null) {
    shown.push([t('diffSurface.imageAdded'), data.new]);
  } else if (data.old !== null) {
    shown.push([t('diffSurface.imageDeleted'), data.old]);
  }
  if (shown.length === 0) return <p className="surface-message">{t('diffSurface.imageMissing')}</p>;
  return <div className="image-view">
    {shown.map(([label, base64], index) => <Picture key={index + label} label={label} src={`data:${type};base64,${base64}`} bytes={base64.length * 3 / 4 - (base64.endsWith('==') ? 2 : base64.endsWith('=') ? 1 : 0)} t={t}/>)}
  </div>;
}

function Picture({ label, src, bytes, t }: { label: string; src: string; bytes: number; t: Translate }) {
  const [size, setSize] = useState<string | null>(null);
  const [broken, setBroken] = useState(false);
  const kb = bytes < 1024 ? `${Math.round(bytes)} B` : `${(bytes / 1024).toFixed(1)} KB`;
  return <figure className="image-side">
    <figcaption>{label}<span className="image-facts">{[size, kb].filter(Boolean).join(' · ')}</span></figcaption>
    {broken
      ? <p className="surface-message">{t('diffSurface.imageMissing')}</p>
      : <div className="image-frame"><img src={src} alt={label}
        onLoad={event => setSize(`${event.currentTarget.naturalWidth} × ${event.currentTarget.naturalHeight}`)}
        onError={() => setBroken(true)}/></div>}
  </figure>;
}
