import { Component, type ErrorInfo, type ReactNode } from 'react';
import type { UseQueryResult } from '@tanstack/react-query';
import { AlertCircle, Construction, Inbox, RotateCw } from 'lucide-react';
import { isNotAvailable } from '@/services/http/notAvailable';
import { ApiError } from '@/services/http/client';
import { Button } from './primitives';

/** What QueryState reads of a query: any TanStack result (plain or infinite) fits, or one built from it. */
export type QueryLike<T> = Pick<UseQueryResult<T>, 'isPending' | 'isError' | 'error'> & { data: T | undefined; refetch: () => unknown };

/** Loading / error / empty handling for any TanStack query. Keeps panels free of boilerplate. */
export function QueryState<T>({ query, empty, isEmpty, children }: {
  query: QueryLike<T>;
  empty?: { title: string; body: string; action?: ReactNode };
  isEmpty?: (d: T) => boolean;
  children: (data: T) => ReactNode;
}) {
  if (query.isPending) return <Skeleton />;
  // A failure with nothing loaded takes the panel; one after data loaded (a refresh, "Load older") is said beside the data.
  if (query.isError && query.data === undefined) {
    if (isNotAvailable(query.error)) return <StateMessage icon={<Construction size={28} color="var(--mu-text-3)" />} title="Not available on this server yet" body="This server doesn't offer this yet, or this client doesn't support it yet." />;
    // A panel saved with an id from mock data, or from a server since removed.
    if (query.error instanceof ApiError && query.error.code === 'invalid_id') return <StateMessage icon={<Inbox size={28} color="var(--mu-text-3)" />} title="Nothing to show here" body="This panel points at something that isn't on a server you're signed in to. Pick a channel from the navigator." />;
    return <StateMessage icon={<AlertCircle size={28} color="var(--mu-err)" />} title="Could not load this" body={query.error?.message ?? ''} action={<Button icon={RotateCw} onClick={() => query.refetch()}>Try again</Button>} />;
  }
  const data = query.data as T;
  const failed = query.isError && (
    <p role="alert" className="mu-error-text" style={{ margin: 8, fontSize: 12, display: 'flex', gap: 8, alignItems: 'center' }}>
      <span style={{ flex: 1 }}>Couldn't load everything: {query.error?.message}</span>
      <Button icon={RotateCw} onClick={() => query.refetch()}>Try again</Button>
    </p>
  );
  if (empty && isEmpty?.(data)) return <>{failed}<StateMessage icon={<Inbox size={28} color="var(--mu-text-3)" />} {...empty} /></>;
  return <>{failed}{children(data)}</>;
}

export function StateMessage({ icon, title, body, action }: { icon?: ReactNode; title: string; body: string; action?: ReactNode }) {
  return <output className="mu-state"><span>{icon}<strong style={{ color: 'var(--mu-text)' }}>{title}</strong><span style={{ fontSize: 12 }}>{body}</span>{action}</span></output>;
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
