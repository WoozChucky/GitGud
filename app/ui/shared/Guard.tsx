import { Component, type ErrorInfo, type ReactNode } from 'react';
import { EmptyState } from './EmptyState';
import { noteProblem } from './problems';
import type { Translate } from './shell';

type Props = {
  t: Translate;
  children: ReactNode;
  /** What is being shown. A change clears the failure. */
  shows?: string | null;
  /** For the outermost guard: start the interface again. */
  onReload?: () => void;
};

/** Keeps a failure inside one part of the window. Without it React removes the
 * whole interface when any component throws. */
export class Guard extends Component<Props, { error: unknown; failed: boolean }> {
  state = { error: null as unknown, failed: false };

  static getDerivedStateFromError(error: unknown) { return { error, failed: true }; }

  componentDidCatch(error: unknown, info: ErrorInfo) {
    console.error('GitGud: a panel failed', error, info.componentStack);
    noteProblem(`a panel failed: ${error}${info.componentStack?.split('\n').slice(0, 6).join('\n') ?? ''}`);
  }

  componentDidUpdate(previous: Props) {
    if (this.state.failed && previous.shows !== this.props.shows) this.setState({ error: null, failed: false });
  }

  render() {
    const { t, onReload, children } = this.props;
    if (!this.state.failed) return children;
    return <div className="guard" role="alert">
      <EmptyState icon="cross" title={t(onReload ? 'empty.appFailed' : 'empty.panelFailed')} hint={String(this.state.error)}
        action={{ label: t(onReload ? 'empty.reload' : 'common.retry'), onClick: onReload ?? (() => this.setState({ error: null, failed: false })) }}/>
    </div>;
  }
}
