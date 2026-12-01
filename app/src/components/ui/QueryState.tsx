import { Component, type ErrorInfo, type ReactNode } from 'react';
import type { UseQueryResult } from '@tanstack/react-query';
import { AlertCircle, Inbox, RotateCw } from 'lucide-react';
import { Button } from './primitives';

/** Loading / error / empty handling for any TanStack query. Keeps panels free of boilerplate. */
export function QueryState<T>({ query, empty, isEmpty, children }: {
  query: UseQueryResult<T>;
  empty?: { title: string; body: string; action?: ReactNode };
  isEmpty?: (d: T) => boolean;
  children: (data: T) => ReactNode;
}) {
  if (query.isPending) return <Skeleton />;
  if (query.isError) return <StateMessage icon={<AlertCircle size={28} color="var(--mu-err)" />} title="Could not load this" body={query.error.message} action={<Button icon={RotateCw} onClick={() => query.refetch()}>Try again</Button>} />;
  if (empty && isEmpty?.(query.data)) return <StateMessage icon={<Inbox size={28} color="var(--mu-text-3)" />} {...empty} />;
  return <>{children(query.data)}</>;
}

export function StateMessage({ icon, title, body, action }: { icon?: ReactNode; title: string; body: string; action?: ReactNode }) {
  return <div className="mu-state" role="status"><div>{icon}<strong style={{ color: 'var(--mu-text)' }}>{title}</strong><span style={{ fontSize: 12 }}>{body}</span>{action}</div></div>;
}

export function Skeleton({ rows = 4 }: { rows?: number }) {
  return (
    <div aria-busy="true" aria-label="Loading" style={{ padding: 14, display: 'flex', flexDirection: 'column', gap: 12 }}>
      {Array.from({ length: rows }, (_, i) => (
        <div key={i} style={{ display: 'flex', gap: 10 }}>
          <span className="mu-skeleton" style={{ width: 28, height: 28, borderRadius: 4 }} />
          <span style={{ flex: 1, display: 'flex', flexDirection: 'column', gap: 6, paddingTop: 3 }}><span className="mu-skeleton" style={{ width: `${25 + i * 7}%` }} /><span className="mu-skeleton" style={{ width: `${55 + i * 6}%` }} /></span>
        </div>
      ))}
    </div>
  );
}

/** Contains a crashing panel so the rest of the workspace (and any voice session) keeps running. */
export class PanelErrorBoundary extends Component<{ children: ReactNode }, { error: Error | null }> {
  override state = { error: null as Error | null };
  static getDerivedStateFromError(error: Error) { return { error }; }
  override componentDidCatch(error: Error, info: ErrorInfo) { console.error('Panel crashed', error, info.componentStack); }
  override render() {
    if (this.state.error) return <StateMessage icon={<AlertCircle size={28} color="var(--mu-err)" />} title="This panel hit an error" body={`${this.state.error.message}. Other panels are unaffected.`} action={<Button icon={RotateCw} onClick={() => this.setState({ error: null })}>Reload panel</Button>} />;
    return this.props.children;
  }
}
