import { useState } from 'react';
import { useQuery } from '@tanstack/react-query';
import { Server, Star } from 'lucide-react';
import type { Community, Instance, TrustLevel } from '@/types/models';
import { services } from '@/services/container';
import { qk, useInstances } from '@/hooks/queries';
import { useUi } from '@/stores/uiStore';
import { Avatar, Button, IconButton, Row, Section, Segmented } from '@/components/ui/primitives';
import { QueryState, StateMessage } from '@/components/ui/QueryState';

const TRUST_COLOR: Record<TrustLevel, string> = { trusted: 'var(--mu-ok)', unverified: 'var(--mu-warn)', limited: 'var(--mu-err)', 'self-hosted': 'var(--mu-text-2)', blocked: 'var(--mu-err)' };

/** Federated directory. Instances (servers) and communities (groups of people) are always shown separately. */
export function DiscoverPanel() {
  const [tab, setTab] = useState<'communities' | 'instances' | 'connect'>('communities');
  return (
    <div className="mu-panel">
      <div style={{ display: 'flex', gap: 10, alignItems: 'center', padding: '10px 14px', borderBottom: '1px solid var(--mu-line)', flexWrap: 'wrap' }}>
        <Segmented label="Discover" value={tab} onChange={setTab} options={[{ value: 'communities', label: 'Communities' }, { value: 'instances', label: 'Instances' }, { value: 'connect', label: 'Connect by hostname' }]} />
        <span style={{ fontSize: 12, color: 'var(--mu-text-3)' }}>Communities are hosted on independent instances. No central operator.</span>
      </div>
      {tab === 'communities' && <Directory />}
      {tab === 'instances' && <Instances />}
      {tab === 'connect' && <Connect />}
    </div>
  );
}

function Directory() {
  const [filters, setFilters] = useState({ text: '', game: '', language: '', region: '', recruitingOnly: false });
  const [selected, setSelected] = useState<Community | null>(null);
  const [favs, setFavs] = useState<Set<string>>(new Set(['vgc']));
  const instances = useInstances().data ?? [];
  const query = useQuery({ queryKey: qk.directory(filters), queryFn: () => services().federation.searchDirectory({ ...filters, game: filters.game || undefined, language: filters.language || undefined, region: filters.region || undefined }) });
  const host = (c: Community) => instances.find((i) => i.id === c.instanceId);
  const toast = useUi((s) => s.toast);
  return (
    <>
      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', padding: '8px 14px', borderBottom: '1px solid var(--mu-line)' }}>
        <input className="mu-input" style={{ flex: 1, minWidth: 200 }} aria-label="Search the directory" placeholder="Search communities across instances" value={filters.text} onChange={(e) => setFilters({ ...filters, text: e.target.value })} />
        <select className="mu-input" aria-label="Game" value={filters.game} onChange={(e) => setFilters({ ...filters, game: e.target.value })}><option value="">All games</option>{['Star Citizen', 'Arma Reforger', 'Minecraft', 'Helldivers 2'].map((g) => <option key={g}>{g}</option>)}</select>
        <select className="mu-input" aria-label="Language" value={filters.language} onChange={(e) => setFilters({ ...filters, language: e.target.value })}><option value="">Any language</option>{['English', 'German', 'Spanish', 'Japanese'].map((g) => <option key={g}>{g}</option>)}</select>
        <select className="mu-input" aria-label="Region" value={filters.region} onChange={(e) => setFilters({ ...filters, region: e.target.value })}><option value="">Any region</option>{['EU', 'NA', 'LATAM', 'APAC'].map((g) => <option key={g}>{g}</option>)}</select>
        <label style={{ display: 'flex', gap: 5, alignItems: 'center', fontSize: 12 }}><input type="checkbox" checked={filters.recruitingOnly} onChange={(e) => setFilters({ ...filters, recruitingOnly: e.target.checked })} />Recruiting</label>
      </div>
      <div style={{ flex: 1, minHeight: 0, display: 'flex' }}>
        <div className="mu-panel-scroll">
          <QueryState query={query} isEmpty={(l) => !l.length} empty={{ title: 'No communities match', body: 'Remove a filter, or connect directly by hostname.' }}>
            {(list) => <>{[...list].sort((a, b) => Number(b.featured) - Number(a.featured)).map((c) => (
              <Row key={c.id} selected={selected?.id === c.id} onClick={() => setSelected(c)} leading={<Avatar name={c.name} size={36} />} title={<>{c.name}{c.featured && <span className="mu-tag" style={{ color: 'var(--mu-accent)', marginLeft: 6 }}>Featured</span>}</>}
                sub={<><span className="mu-mono">{host(c)?.host}</span> · <span style={{ color: host(c) ? TRUST_COLOR[host(c)!.trust] : undefined }}>{host(c)?.trust}</span> · {c.games.join(', ')} · {c.memberCount.toLocaleString()} members · {c.onlineCount} online · {c.language} · {c.recruitment}</>}
                trailing={<IconButton icon={Star} label={favs.has(c.id) ? 'Remove favorite' : 'Add to favorites'} pressed={favs.has(c.id)} onClick={() => { const n = new Set(favs); n.has(c.id) ? n.delete(c.id) : n.add(c.id); setFavs(n); }} />} />
            ))}</>}
          </QueryState>
        </div>
        {selected && (
          <aside aria-label={selected.name} style={{ width: 'clamp(260px, 34%, 360px)', borderLeft: '1px solid var(--mu-line)', padding: 14, display: 'grid', gap: 10, alignContent: 'start', overflow: 'auto' }}>
            <div className="mu-placeholder" style={{ height: 84 }}>community banner</div>
            <h3 style={{ margin: 0 }}>{selected.name}</h3><p style={{ margin: 0, color: 'var(--mu-text-2)' }}>{selected.description}</p>
            <p style={{ margin: 0, fontSize: 12 }}><Server size={13} aria-hidden /> Hosted independently on <span className="mu-mono">{host(selected)?.host}</span>. Joining federates your home account; no new account needed.</p>
            <Button variant="primary" disabled={selected.recruitment === 'closed' || selected.myRole !== null} onClick={async () => { await (selected.recruitment === 'application' ? services().federation.apply(selected.id, {}) : services().federation.join(selected.id)); toast(selected.recruitment === 'application' ? 'Application sent.' : `Joined ${selected.name}.`); }}>
              {selected.myRole ? 'Joined' : selected.recruitment === 'application' ? 'Apply to join' : selected.recruitment === 'closed' ? 'Not recruiting' : 'Join community'}
            </Button>
          </aside>
        )}
      </div>
    </>
  );
}

function Instances() {
  const query = useInstances();
  return <div className="mu-panel-scroll"><QueryState query={query}>{(list) => <Section label="Known instances">{list.map((i) => <Row key={i.id} leading={<Server size={18} color={TRUST_COLOR[i.trust]} aria-hidden />} title={<span className="mu-mono">{i.host}{i.isHome && ' (home)'}</span>} sub={`${i.communityCount} communities · ${i.userCount.toLocaleString()} users · ${i.region}`} trailing={<span className="mu-tag" style={{ color: TRUST_COLOR[i.trust] }}>{i.trust} · {i.federation}</span>} />)}</Section>}</QueryState></div>;
}

function Connect() {
  const [value, setValue] = useState('');
  const [result, setResult] = useState<{ ok: true; instance: Instance } | { ok: false; message: string } | null>(null);
  const lookup = async () => {
    const host = value.trim().replace(/^https?:\/\//, '').split('/')[0] ?? '';
    if (!/^[a-z0-9-]+(\.[a-z0-9-]+)+$/i.test(host)) { setResult({ ok: false, message: `“${host || value}” is not a valid hostname. Hostnames look like frontier.zone.` }); return; }
    try { setResult({ ok: true, instance: await services().federation.lookupInstance(host) }); }
    catch { setResult({ ok: false, message: `${host} was not found or is not running a compatible server.` }); }
  };
  return (
    <div style={{ padding: 18, maxWidth: 620, display: 'grid', gap: 10 }}>
      <p style={{ margin: 0, color: 'var(--mu-text-2)' }}>Enter an instance hostname or paste an invitation link. Your account stays on your home instance.</p>
      <form style={{ display: 'flex', gap: 6 }} onSubmit={(e) => { e.preventDefault(); void lookup(); }}>
        <input className="mu-input mu-mono" style={{ flex: 1 }} aria-label="Hostname or invitation" aria-invalid={result?.ok === false} placeholder="hostname or https://…/invite/…" value={value} onChange={(e) => { setValue(e.target.value); setResult(null); }} />
        <Button variant="primary" type="submit">Look up</Button>
      </form>
      {result && (result.ok
        ? <StateMessage title={result.instance.host} body={`${result.instance.communityCount} public communities · ${result.instance.trust} · ${result.instance.federation}`} />
        : <p role="alert" style={{ margin: 0, color: 'var(--mu-err)' }}>{result.message}</p>)}
    </div>
  );
}
