import { Fragment, useState } from 'react';
import { useQuery, useQueryClient } from '@tanstack/react-query';
import { Plus, Trash2 } from 'lucide-react';
import type { Channel, FormDefinition, FormField, FormStatus } from '@/types/models';
import { services } from '@/services/container';
import { ApiError } from '@/services/http/client';
import { qk, useCommunities, useForm, useUsers } from '@/hooks/queries';
import { canManageStructure } from '@/features/communities/StructureDialogs';
import { Button, IconButton } from '@/components/ui/primitives';
import { QueryState } from '@/components/ui/QueryState';

const label = { display: 'grid', gap: 5, fontWeight: 600, fontSize: 12.5 } as const;
const STATUS_LINE: Record<FormStatus, string> = {
  submitted: 'Response recorded. You can change it and submit again.',
  pending: 'Your application is waiting for review. You can still change it.',
  approved: 'Your application was approved.',
  denied: 'Your application was denied.',
};

/** Form and application channels: members answer; the owner also edits the form and reviews responses. */
export function FormView({ channel }: { channel: Channel }) {
  const query = useForm(channel.id);
  const owner = canManageStructure(useCommunities().data?.find((c) => c.id === channel.communityId));
  const [tab, setTab] = useState<'answer' | 'edit' | 'responses'>('answer');
  const form = query.data ?? null;
  const tabs = owner && (form || tab === 'edit');
  return (
    <div className="mu-panel mu-panel-scroll" style={{ padding: '14px 22px' }}>
      {tabs && (
        <div role="tablist" aria-label="Form" style={{ display: 'flex', gap: 4, marginBottom: 12 }}>
          {([['answer', 'Form'], ['edit', 'Edit form'], ['responses', `Responses${form ? ` (${form.responseCount})` : ''}`]] as const).map(([k, text]) => (
            (k !== 'answer' && k !== 'responses') || form ? <button key={k} type="button" role="tab" className="mu-chip" aria-selected={tab === k} aria-pressed={tab === k} onClick={() => setTab(k)}>{text}</button> : null
          ))}
        </div>
      )}
      {tab === 'edit' && owner
        ? <FormBuilder channel={channel} form={form} onDone={() => setTab('answer')} />
        : tab === 'responses' && owner && form
          ? <FormResponses form={form} />
          : <QueryState query={query} isEmpty={(f) => f === null} empty={{ title: 'No form yet', body: owner ? 'Create the form members will answer here.' : 'Moderators have not set up this form.' }}>
            {(f) => <AnswerForm form={f!} />}
          </QueryState>}
      {owner && !form && query.isSuccess && tab !== 'edit' && <div style={{ display: 'flex', justifyContent: 'center' }}><Button variant="primary" icon={Plus} onClick={() => setTab('edit')}>Create form</Button></div>}
    </div>
  );
}

function AnswerForm({ form: f }: { form: FormDefinition }) {
  const qc = useQueryClient();
  const [answers, setAnswers] = useState<Record<string, string>>(() => ({ ...(f.myResponse ?? {}) }));
  const [problem, setProblem] = useState<string | null>(null);
  const [fieldErrors, setFieldErrors] = useState<Record<string, string>>({});
  const decided = f.myStatus === 'approved' || f.myStatus === 'denied';
  const submit = async () => {
    try {
      // Only the fields the form has now: an answer to a removed field would be refused.
      const current = Object.fromEntries(f.fields.flatMap((x) => (answers[x.id] !== undefined ? [[x.id, answers[x.id]!]] : [])));
      await services().collaboration.submitForm(f.channelId, current);
      setProblem(null); setFieldErrors({});
      await qc.invalidateQueries({ queryKey: qk.form(f.channelId) });
    } catch (e) {
      const byField: Record<string, string> = {};
      for (const [k, v] of Object.entries(e instanceof ApiError ? e.fields ?? {} : {})) if (k.startsWith('answers.')) byField[k.slice(8)] = v;
      setFieldErrors(byField);
      setProblem((e as Error).message);
    }
  };
  const set = (id: string, v: string) => setAnswers((a) => ({ ...a, [id]: v }));
  return (
    <form style={{ maxWidth: 620, display: 'grid', gap: 14 }} noValidate onSubmit={(e) => { e.preventDefault(); void submit(); }}>
      <div><h2 style={{ margin: 0, fontSize: 19 }}>{f.title}</h2>{f.description && <p style={{ margin: '4px 0 0', color: 'var(--mu-text-2)' }}>{f.description}</p>}</div>
      {f.myStatus && <output style={{ margin: 0, color: f.myStatus === 'denied' ? 'var(--mu-err)' : 'var(--mu-ok)' }}>{STATUS_LINE[f.myStatus]}</output>}
      {f.fields.map((field) => {
        const err = fieldErrors[field.id];
        const errLine = err ? <span className="mu-error-text" style={{ fontWeight: 400 }}>{err}</span> : null;
        const name = <span>{field.label}{field.required && <span aria-hidden style={{ color: 'var(--mu-err)' }}> *</span>}</span>;
        const help = field.help ? <span style={{ fontWeight: 400, color: 'var(--mu-text-3)' }}>{field.help}</span> : null;
        if (field.kind === 'choice') return (
          <fieldset key={field.id} aria-invalid={!!err} style={{ ...label, border: 0, padding: 0, margin: 0 }}>
            <legend style={{ padding: 0, marginBottom: 5 }}>{name}</legend>{help}
            <div style={{ display: 'flex', flexWrap: 'wrap', gap: 10, fontWeight: 400 }}>
              {(field.options ?? []).map((o) => <label key={o} style={{ display: 'flex', gap: 5, alignItems: 'center' }}><input type="radio" name={field.id} value={o} disabled={decided} checked={answers[field.id] === o} onChange={() => set(field.id, o)} />{o}</label>)}
            </div>
            {errLine}
          </fieldset>
        );
        const common = { disabled: decided, 'aria-invalid': !!err, required: field.required, value: answers[field.id] ?? '', onChange: (e: { target: { value: string } }) => set(field.id, e.target.value) };
        return (
          <label key={field.id} style={label}>{name}{help}
            {field.kind === 'textarea' ? <textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={3} {...common} /> : <input className="mu-input" {...common} />}
            {errLine}
          </label>
        );
      })}
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      {!decided && <div><Button variant="primary" type="submit">{f.myResponse ? 'Update response' : f.kind === 'application' ? 'Submit application' : 'Submit response'}</Button></div>}
    </form>
  );
}

/** `key` is a client-only row key: rows keep their state when another is removed. */
interface DraftField { key: number; id: string | null; label: string; kind: FormField['kind']; required: boolean; help: string; choices: string; minLength?: number }

let nextDraftKey = 0;

/**
 * A field id the server accepts (`[a-z0-9_-]{1,40}`, unique in the form), from its label. Ids the form already had
 * (`taken`) are never given to a new field: answers given to a removed field would show up under it.
 */
function fieldIds(fields: DraftField[], taken: string[] = []): string[] {
  const used = new Set([...taken, ...fields.flatMap((f) => (f.id ? [f.id] : []))]);
  return fields.map((f, i) => {
    if (f.id) return f.id;
    const base = f.label.toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 36) || `field-${i + 1}`;
    let id = base;
    for (let n = 2; used.has(id); n++) id = `${base}-${n}`;
    used.add(id);
    return id;
  });
}

/** A server field path in the builder's words: `fields[0].label` is "Field 1", `title` is "Form title". */
function fieldName(path: string): string {
  const at = /^fields\[(\d+)\]/.exec(path);
  if (at) return `Field ${Number(at[1]) + 1}`;
  return path === 'title' ? 'Form title' : path === 'description' ? 'Description' : path === 'fields' ? 'Fields' : path;
}

/** Creates or replaces the channel's form. Responses already given keep the fields they answered. */
function FormBuilder({ channel, form, onDone }: { channel: Channel; form: FormDefinition | null; onDone: () => void }) {
  const qc = useQueryClient();
  const [title, setTitle] = useState(form?.title ?? '');
  const [description, setDescription] = useState(form?.description ?? '');
  const [fields, setFields] = useState<DraftField[]>(() => (form?.fields ?? []).map((f) => ({ key: nextDraftKey++, id: f.id, label: f.label, kind: f.kind, required: f.required, help: f.help ?? '', choices: (f.options ?? []).join('\n'), ...(f.minLength !== undefined ? { minLength: f.minLength } : {}) })));
  const [problem, setProblem] = useState<string | null>(null);
  const change = (i: number, patch: Partial<DraftField>) => setFields((fs) => fs.map((f, j) => (j === i ? { ...f, ...patch } : f)));
  const save = async () => {
    const ids = fieldIds(fields, form?.fields.map((f) => f.id));
    const out: FormField[] = fields.map((f, i) => {
      const options = f.choices.split('\n').map((c) => c.trim()).filter(Boolean);
      return { id: ids[i]!, label: f.label.trim(), kind: f.kind, required: f.required, ...(f.help.trim() ? { help: f.help.trim() } : {}), ...(f.kind === 'choice' ? { options } : {}), ...(f.minLength !== undefined && f.kind !== 'choice' ? { minLength: f.minLength } : {}) };
    });
    try {
      await services().collaboration.saveForm(channel.id, { title: title.trim(), description: description.trim(), fields: out });
      await qc.invalidateQueries({ queryKey: qk.form(channel.id) });
      onDone();
    } catch (e) {
      const named = e instanceof ApiError && e.fields ? Object.entries(e.fields).map(([k, v]) => `${fieldName(k)}: ${v}`) : [];
      setProblem([(e as Error).message, ...named].join(' '));
    }
  };
  return (
    <form style={{ maxWidth: 620, display: 'grid', gap: 12 }} onSubmit={(e) => { e.preventDefault(); void save(); }}>
      <label style={label}>Form title<input className="mu-input" required maxLength={200} value={title} onChange={(e) => setTitle(e.target.value)} /></label>
      <label style={label}>Description<textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={2} value={description} onChange={(e) => setDescription(e.target.value)} /></label>
      {fields.map((f, i) => {
        const n = i + 1;
        return (
          <fieldset key={f.key} style={{ display: 'grid', gap: 8, border: '1px solid var(--mu-line)', borderRadius: 5, padding: 10 }}>
            <legend style={{ fontSize: 12, fontWeight: 600 }}>Field {n}</legend>
            <div style={{ display: 'flex', gap: 6, alignItems: 'center' }}>
              <input className="mu-input" style={{ flex: 1 }} aria-label={`Field ${n} label`} placeholder="Question" maxLength={200} value={f.label} onChange={(e) => change(i, { label: e.target.value })} />
              <select className="mu-input" aria-label={`Field ${n} kind`} value={f.kind} onChange={(e) => change(i, { kind: e.target.value as FormField['kind'] })}>
                <option value="text">Short answer</option><option value="textarea">Long answer</option><option value="choice">Choice</option>
              </select>
              <label style={{ display: 'flex', gap: 4, alignItems: 'center', fontSize: 12 }}><input type="checkbox" aria-label={`Field ${n} required`} checked={f.required} onChange={(e) => change(i, { required: e.target.checked })} />Required</label>
              <IconButton icon={Trash2} label={`Remove field ${n}`} onClick={() => setFields((fs) => fs.filter((_, j) => j !== i))} />
            </div>
            <input className="mu-input" aria-label={`Field ${n} help`} placeholder="Help text (optional)" value={f.help} onChange={(e) => change(i, { help: e.target.value })} />
            {f.kind === 'choice' && <textarea className="mu-input" style={{ height: 'auto', padding: 8 }} rows={3} aria-label={`Field ${n} choices, one per line`} placeholder="Choices, one per line" value={f.choices} onChange={(e) => change(i, { choices: e.target.value })} />}
          </fieldset>
        );
      })}
      <div><Button icon={Plus} disabled={fields.length >= 20} onClick={() => setFields((fs) => [...fs, { key: nextDraftKey++, id: null, label: '', kind: 'text', required: false, help: '', choices: '' }])}>Add field</Button></div>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <div style={{ display: 'flex', gap: 8 }}><Button variant="primary" type="submit">Save form</Button><Button variant="ghost" onClick={onDone}>Cancel</Button></div>
    </form>
  );
}

/** Responses, oldest first; pending applications can be approved or denied. */
function FormResponses({ form }: { form: FormDefinition }) {
  const qc = useQueryClient();
  const key = ['form-responses', form.channelId] as const;
  // The count on the Responses tab comes with the form: refresh it with the list.
  const query = useQuery({ queryKey: key, queryFn: async () => {
    const list = await services().collaboration.listResponses(form.channelId);
    void qc.invalidateQueries({ queryKey: qk.form(form.channelId) });
    return list;
  } });
  const users = useUsers([...new Set((query.data ?? []).map((r) => r.userId))]).data ?? [];
  const [problem, setProblem] = useState<string | null>(null);
  const decide = async (id: string, d: 'approve' | 'deny') => {
    try { await services().collaboration.decideResponse(id, d); setProblem(null); } catch (e) { setProblem((e as Error).message); }
    await Promise.all([qc.invalidateQueries({ queryKey: key }), qc.invalidateQueries({ queryKey: qk.form(form.channelId) })]);
  };
  return (
    <div style={{ display: 'grid', gap: 10, maxWidth: 720 }}>
      {problem && <p role="alert" className="mu-error-text">{problem}</p>}
      <QueryState query={query} isEmpty={(r) => !r.length} empty={{ title: 'No responses yet', body: 'Answers appear here as members respond.' }}>
        {(responses) => <>{responses.map((r) => {
          const who = users.find((u) => u.id === r.userId)?.displayName ?? 'A member';
          return (
            <article key={r.id} aria-label={`Response from ${who}`} style={{ border: '1px solid var(--mu-line)', borderRadius: 5, padding: 10 }}>
              <header style={{ display: 'flex', gap: 8, alignItems: 'center', marginBottom: 6 }}>
                <strong style={{ flex: 1 }}>{who}</strong>
                <span className="mu-tag">{r.status}</span>
                {form.kind === 'application' && r.status === 'pending' && <><Button variant="primary" onClick={() => void decide(r.id, 'approve')}>Approve</Button><Button variant="danger" onClick={() => void decide(r.id, 'deny')}>Deny</Button></>}
              </header>
              <dl style={{ display: 'grid', gridTemplateColumns: 'minmax(120px, auto) 1fr', gap: '3px 12px', margin: 0, fontSize: 12.5 }}>
                {r.fields.map((f) => <Fragment key={f.id}><dt style={{ color: 'var(--mu-text-3)' }}>{f.label}</dt><dd style={{ margin: 0, whiteSpace: 'pre-wrap' }}>{r.answers[f.id] ?? '—'}</dd></Fragment>)}
              </dl>
            </article>
          );
        })}</>}
      </QueryState>
    </div>
  );
}
