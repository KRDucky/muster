import { useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Globe, Plus, Server, Trash2 } from 'lucide-react';
import type { DirectoryListing, DirectoryQuery, ProbeResult } from '@/services/types';
import { services } from '@/services/container';
import { qk, useIndexers, useServers } from '@/hooks/queries';
import { useServerConnections } from '@/stores/serverStore';
import { useUi } from '@/stores/uiStore';
import { Button, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';
import { ListingBadges } from '@/components/ui/ServerGates';

const REG_LABEL = { open: 'Open registration', invite: 'Invite only', application: 'Application', closed: 'Closed' } as const;

/** Indexers filter by language code; names come from the browser, in English like the rest of the UI. */
const LANGUAGES = ['en', 'de', 'fr', 'es', 'pt', 'ru', 'pl', 'ja', 'ko', 'zh'];
let languageNames: Intl.DisplayNames | null | undefined;
/** Built on first use, so a browser without Intl.DisplayNames still loads this module and shows codes. */
function languageName(code: string): string {
  if (!code) return 'Language not stated';
  try {
    languageNames ??= typeof Intl.DisplayNames === 'function' ? new Intl.DisplayNames(['en'], { type: 'language' }) : null;
    return languageNames?.of(code) ?? code;
  } catch { return code; }
}

/**
 * Server discovery. Listings come from optional, independent indexers the user chooses.
 * Connecting by hostname or invite never goes through an indexer. No central infrastructure.
 */
export function DiscoverPanel() {
  const [tab, setTab] = useState<'directory' | 'connect' | 'indexers'>('directory');
  return (
    <div className="mu-panel">
      <div style={{ display: 'flex', gap: 10, alignItems: 'center', padding: '10px 14px', borderBottom: '1px solid var(--mu-line)', flexWrap: 'wrap' }}>
        <Segmented label="Discover" value={tab} onChange={setTab} options={[{ value: 'directory', label: 'Directory' }, { value: 'connect', label: 'Connect by address' }, { value: 'indexers', label: 'Indexers' }]} />
        <span style={{ fontSize: 12, color: 'var(--mu-text-3)' }}>Every server is independent and has its own accounts.</span>
      </div>
      {tab === 'directory' && <Directory />}
      {tab === 'connect' && <Connect />}
      {tab === 'indexers' && <Indexers />}
    </div>
  );
}

/** Remember a server and open its sign-in dialog. Shared by the directory and direct connect. */
function useAddServer() {
  const qc = useQueryClient();
  return async (host: string) => {
    const inst = await services().servers.remember(host);
    await qc.invalidateQueries({ queryKey: qk.servers });
    useServerConnections.getState().openSignIn(inst.id);
  };
}

function Directory() {
  const [q, setQ] = useState<DirectoryQuery>({ text: '', recruitingOnly: false });
  const [selected, setSelected] = useState<DirectoryListing | null>(null);
  const known = useServers().data ?? [];
  const indexers = useIndexers();
  // Only claim none is enabled once the list has loaded.
  const noIndexers = indexers.isSuccess && !indexers.data.some((i) => i.enabled);
  const query = useQuery({ queryKey: qk.listings(q), queryFn: () => services().discovery.search({ ...q, text: q.text?.trim() || undefined, game: q.game?.trim() || undefined }) });
  const add = useAddServer();
  const trusted = (host: string) => known.find((k) => k.host === host)?.trustedByUser ?? false;
  return (
    <>
      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', padding: '8px 14px', borderBottom: '1px solid var(--mu-line)' }}>
        <input className="mu-input" style={{ flex: 1, minWidth: 200 }} aria-label="Search the directory" placeholder="Search servers by name or description" value={q.text ?? ''} onChange={(e) => setQ({ ...q, text: e.target.value })} />
        <input className="mu-input" style={{ width: 150 }} aria-label="Game" placeholder="Game" value={q.game ?? ''} onChange={(e) => setQ({ ...q, game: e.target.value || undefined })} />
        <select className="mu-input" aria-label="Language" value={q.language ?? ''} onChange={(e) => setQ({ ...q, language: e.target.value || undefined })}><option value="">Any language</option>{LANGUAGES.map((code) => <option key={code} value={code}>{languageName(code)}</option>)}</select>
        <select className="mu-input" aria-label="Registration" value={q.registration ?? ''} onChange={(e) => setQ({ ...q, registration: (e.target.value || undefined) as DirectoryQuery['registration'] })}><option value="">Any registration</option>{Object.entries(REG_LABEL).map(([v, l]) => <option key={v} value={v}>{l}</option>)}</select>
        <label style={{ display: 'flex', gap: 5, alignItems: 'center', fontSize: 12 }}><input type="checkbox" checked={q.recruitingOnly ?? false} onChange={(e) => setQ({ ...q, recruitingOnly: e.target.checked })} />Recruiting</label>
      </div>
      <div style={{ flex: 1, minHeight: 0, display: 'flex' }}>
        <div className="mu-panel-scroll">
          <QueryState query={query} isEmpty={(l) => !l.length} empty={noIndexers
            ? { title: 'No indexers enabled', body: 'Indexers are optional directories run by anyone. Add one under Indexers, or connect directly by address.' }
            : { title: 'No servers match', body: 'Remove a filter, enable another indexer, or connect directly by address.' }}>
            {(list) => <>{list.map((l) => (
              <Row key={l.id} selected={selected?.id === l.id} onClick={() => setSelected(l)} leading={<Server size={20} aria-hidden color={l.status === 'online' ? 'var(--mu-ok)' : 'var(--mu-text-3)'} />}
                title={<>{l.name} <ListingBadges verified={l.verifiedListing} indexer={l.indexer} trustedByUser={trusted(l.host)} /></>}
                sub={<><span className="mu-mono">{l.host}</span>{l.games.length ? ` · ${l.games.join(', ')}` : ''} · {languageName(l.language)} · {REG_LABEL[l.registration]}{l.memberCount !== null ? ` · ${l.memberCount.toLocaleString()} members` : ''}{l.status === 'offline' ? ' · offline' : ''}</>}
                meta={l.latencyMs !== null ? `${l.latencyMs} ms` : '—'} />
            ))}</>}
          </QueryState>
        </div>
        {selected && (
          <aside aria-label={selected.name} style={{ width: 'clamp(260px, 34%, 360px)', borderLeft: '1px solid var(--mu-line)', padding: 14, display: 'grid', gap: 10, alignContent: 'start', overflow: 'auto' }}>
            <h3 style={{ margin: 0 }}>{selected.name}</h3>
            <p style={{ margin: 0, color: 'var(--mu-text-2)' }}>{selected.description}</p>
            <p style={{ margin: 0, fontSize: 12 }}>Listed by <span className="mu-mono">{selected.indexer}</span>. A verified listing means the indexer confirmed the operator controls <span className="mu-mono">{selected.host}</span>. It is not a security review.</p>
            <p style={{ margin: 0, fontSize: 12, color: 'var(--mu-text-3)' }}>Server version {selected.serverVersion}. You will create or use an account on this server only.</p>
            <Button variant="primary" disabled={selected.status === 'offline' || selected.registration === 'closed'} onClick={() => void add(selected.host)}>
              {selected.status === 'offline' ? 'Server offline' : selected.registration === 'closed' ? 'Not accepting accounts' : `Connect to ${selected.host}`}
            </Button>
          </aside>
        )}
      </div>
    </>
  );
}

const PROBE_COPY = (r: Exclude<ProbeResult, { kind: 'ok' }>) =>
  r.kind === 'invalid' ? `“${r.input}” is not a hostname, URL or invite link.`
    : r.kind === 'unreachable' ? `${r.host} did not respond, or is not running Muster.`
      : `${r.host} runs version ${r.version}, which this client does not support.`;

function Connect() {
  const [value, setValue] = useState('');
  const [result, setResult] = useState<ProbeResult | null>(null);
  const [busy, setBusy] = useState(false);
  const add = useAddServer();
  const lookup = async () => { setBusy(true); try { setResult(await services().discovery.probe(value)); } finally { setBusy(false); } };
  return (
    <div style={{ padding: 18, maxWidth: 620, display: 'grid', gap: 10 }}>
      <p style={{ margin: 0, color: 'var(--mu-text-2)' }}>Enter a hostname, a URL or an invite link. The client contacts the server directly; no indexer is involved.</p>
      <form style={{ display: 'flex', gap: 6 }} onSubmit={(e) => { e.preventDefault(); void lookup(); }}>
        <input className="mu-input mu-mono" style={{ flex: 1 }} aria-label="Server address or invite" aria-invalid={result !== null && result.kind !== 'ok'} placeholder="opsnet.eu or https://opsnet.eu/invite/…" value={value} onChange={(e) => { setValue(e.target.value); setResult(null); }} />
        <Button variant="primary" type="submit" disabled={busy || !value.trim()}>{busy ? 'Checking…' : 'Check'}</Button>
      </form>
      {result && (result.kind === 'ok'
        ? <StateMessage icon={<Globe size={26} color="var(--mu-ok)" aria-hidden />} title={`${result.name} · ${result.host}`} body={`Version ${result.version} · ${REG_LABEL[result.registration]}`} action={<Button variant="primary" onClick={() => void add(result.host)}>Connect and sign in</Button>} />
        : <p role="alert" style={{ margin: 0, color: 'var(--mu-err)' }}>{PROBE_COPY(result)}</p>)}
    </div>
  );
}

function Indexers() {
  const query = useIndexers();
  const qc = useQueryClient();
  const toast = useUi((s) => s.toast);
  const [host, setHost] = useState('');
  const refresh = () => Promise.all([qc.invalidateQueries({ queryKey: qk.indexers }), qc.invalidateQueries({ queryKey: ['listings'] })]);
  return (
    <div className="mu-panel-scroll" style={{ padding: '4px 0' }}>
      <QueryState query={query}>
        {(list) => (
          <Section label="Indexers" note="optional · run by anyone">
            {!list.length && <p style={{ margin: '4px 14px', color: 'var(--mu-text-2)' }}>No indexers yet. None is built in: add the address of one you trust. It only lists servers; you always connect to a server directly.</p>}
            {list.map((i) => (
              <Row key={i.id} title={i.name} sub={<span className="mu-mono">{i.host}</span>}
                trailing={<span style={{ display: 'flex', gap: 4, alignItems: 'center' }}>
                  <label style={{ display: 'flex', gap: 4, alignItems: 'center', fontSize: 12 }}><input type="checkbox" checked={i.enabled} onChange={async (e) => { await services().discovery.setIndexerEnabled(i.id, e.target.checked); await refresh(); }} />Enabled</label>
                  <IconButton icon={Trash2} label={`Remove ${i.name}`} onClick={async () => { await services().discovery.removeIndexer(i.id); await refresh(); }} />
                </span>} />
            ))}
          </Section>
        )}
      </QueryState>
      <form style={{ display: 'flex', gap: 6, padding: '8px 14px' }} onSubmit={async (e) => { e.preventDefault(); try { await services().discovery.addIndexer(host); setHost(''); await refresh(); } catch (err) { toast((err as Error).message); } }}>
        <input className="mu-input mu-mono" style={{ flex: 1 }} aria-label="Indexer hostname" placeholder="index.example.org" value={host} onChange={(e) => setHost(e.target.value)} />
        <Button icon={Plus} type="submit" disabled={!host.trim()}>Add indexer</Button>
      </form>
    </div>
  );
}
