// Local models: models running on this computer, which take a feature's small tasks so that
// they cost none of a subscription. Arbor finds the servers that are running, and each model is
// set up here once: every feature's architect is then told of it, and hands it tasks itself.

import { Cpu, Pencil, Plus, RefreshCw, Trash2 } from 'lucide-react';
import { useEffect, useState } from 'react';
import { useStore } from '../store';
import type { FoundModel, FoundServer, LocalDraft, LocalModel, Strength } from '../types';
import { SpeechArea, useAfterSpeech, useKept } from './Dictation';
import { Modal } from './Dialogs';
import { Button, Field, Spinner } from './ui';

export function LocalModelsDialog() {
  const open = useStore((s) => s.localOpen);
  // Mounted only while open, so that each opening looks at what is running afresh.
  return open ? <LocalModels /> : null;
}

/** What is being set up: a model that was found, one being changed, or one typed from nothing. */
type Editing = { model: LocalModel } | { found: FoundServer; id: string } | 'new';

function LocalModels() {
  const local = useStore((s) => s.local);
  const send = useStore((s) => s.send);
  const [editing, setEditing] = useState<Editing | null>(null);
  const close = () => useStore.getState().setLocalOpen(false);

  // What is running now, and whether the models set up are still there.
  useEffect(() => {
    send({ type: 'find_local_models' });
    send({ type: 'check_local_models' });
  }, [send]);

  const isSetUp = (server: FoundServer, model: FoundModel) => local.models.some((known) => sameServer(known.url, server.url) && known.model === model.id);
  // The servers that have something still to offer.
  const found = local.found.filter((server) => server.models.length > 0);

  return (
    <>
      <Modal
        title="Local models"
        wide
        onClose={close}
        footer={
          <>
            <Button variant="ghost" icon={<RefreshCw size={13} />} disabled={local.finding} onClick={() => send({ type: 'find_local_models' })} title="Look again for model servers running on this computer">
              Look again
            </Button>
            <span className="modal-foot-gap" />
            <Button icon={<Plus size={14} />} onClick={() => setEditing('new')}>
              Add by address
            </Button>
            <Button variant="primary" onClick={close}>
              Done
            </Button>
          </>
        }
      >
        <p className="modal-text">
          A model running on this computer can take a feature’s small tasks: git chores, running the tests and saying what failed, finding things, mechanical edits. Those then
          cost none of your subscription. Set one up here once, and the architect of every feature is told of it and hands it such tasks itself, whichever provider the feature
          runs on. A local model can also lead a team or a workflow, which then costs nothing but electricity. Anything that serves the OpenAI chat API works: Ollama, LM Studio, llama.cpp, vLLM, SGLang, Jan.
        </p>

        {local.models.length > 0 && (
          <div className="local-all">
            <button
              type="button"
              role="switch"
              aria-checked={!local.off}
              aria-label={local.off ? 'Switch local models back on' : 'Switch all local models off for now'}
              className={`switch ${local.off ? '' : 'is-on'}`}
              onClick={() => send({ type: 'set_local_models_off', off: !local.off })}
            />
            {local.off ? (
              <span>
                <strong>Local models are off for now.</strong> None is given work, so they leave this computer alone: architects do those tasks themselves. Each stays set up as
                it is. Switch them back on whenever you like.
              </span>
            ) : (
              <span>
                <strong>Local models are on.</strong> Switch them all off for a while when you need this computer to stay quick, in a meeting say: what they are doing stops, and
                none is given work until you switch them back on.
              </span>
            )}
          </div>
        )}

        <div className="accounts">
          {local.models.length === 0 && (
            <div className="servers-empty">
              <Cpu size={22} />
              <p>
                No local model is set up yet.{' '}
                {found.length > 0 ? 'Arbor found the ones below running on this computer: add one, and it is ready.' : 'Start your model’s server, and Arbor will find it here.'}
              </p>
            </div>
          )}
          {local.models.map((model) => (
            <ModelRow key={model.id} model={model} onEdit={() => setEditing({ model })} />
          ))}
        </div>

        <div className="field local-found">
          <span className="field-label">Running on this computer</span>
          {local.finding && found.length === 0 && (
            <p className="account-line">
              <Spinner size={12} /> Looking for model servers…
            </p>
          )}
          {!local.finding && found.length === 0 && (
            <p className="account-line">
              None found in the usual places. Start your model’s server and look again, or add it by its address if it listens somewhere of its own or on another computer.
            </p>
          )}
          {found.map((server) => (
            <section key={server.url} className="account server">
              <header className="account-head">
                <span className="account-name">{server.label}</span>
                <span className="server-where mono" title={server.url}>
                  {siteOf(server.url)}
                </span>
              </header>
              {server.models.map((model) => (
                <p key={model.id} className="account-line local-model">
                  <span className="mono local-model-id">{model.id}</span>
                  {model.note && <span className="server-note">{model.note}</span>}
                  <span className="modal-foot-gap" />
                  {model.elsewhere ? (
                    <span className="server-note" title="Its server passes what it is sent on to a service elsewhere: it is not a model on this computer, and may be charged for.">
                      runs in the cloud, not here
                    </span>
                  ) : isSetUp(server, model) ? (
                    <span className="server-note">set up</span>
                  ) : (
                    <Button small icon={<Plus size={13} />} onClick={() => setEditing({ found: server, id: model.id })}>
                      Add
                    </Button>
                  )}
                </p>
              ))}
            </section>
          ))}
        </div>

        {local.brief && (
          <details className="local-brief">
            <summary>What every architect is told about them</summary>
            <pre className="prompt-told">{local.brief}</pre>
          </details>
        )}
        <p className="modal-text prompt-note">
          Architects are told of a model, or a change to one, the next time they are started or continued. A local model’s work shows in the feature’s tree like any worker’s,
          and it asks before changing anything unless the feature is set not to ask. Small models make mistakes a large one would not: Arbor limits how long one may work, and
          hands its report to the architect with its own record of what was actually run.
        </p>
      </Modal>
      {editing && <ModelForm editing={editing} onClose={() => setEditing(null)} />}
    </>
  );
}

/** The site an address is at, and nothing after it. */
function siteOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url.replace(/^[a-z]+:\/\//i, '').split(/[/?#]/)[0];
  }
}

/** Whether two addresses are the same server: this computer goes by more than one name. */
function sameServer(a: string, b: string): boolean {
  const plain = (url: string) => url.replace(/\/+$/, '').replace(/^(https?:\/\/)(localhost|\[::1\]|0\.0\.0\.0)(?=[:/]|$)/i, '$1127.0.0.1').toLowerCase();
  return plain(a) === plain(b);
}

const STRENGTHS: Record<Strength, string> = {
  small: 'Given small tasks: chores that are spelled out and easy to check.',
  capable: 'Given small tasks, and self-contained pieces of code from a clear brief.',
};

function ModelRow({ model, onEdit }: { model: LocalModel; onEdit(): void }) {
  const send = useStore((s) => s.send);
  const allOff = useStore((s) => s.local.off === true);
  const ask = useStore((s) => s.ask);
  const remove = () =>
    ask({
      title: `Remove ${model.name}?`,
      body: 'Architects started from now on are no longer told of it. The model itself, and its server, are left as they are.',
      action: 'Remove',
      danger: true,
      run: () => send({ type: 'delete_local_model', id: model.id }),
    });
  const tried = model.tried;
  return (
    <section className={`account server ${model.enabled ? '' : 'is-off'}`}>
      <header className="account-head">
        <button
          type="button"
          role="switch"
          aria-checked={model.enabled}
          aria-label={model.enabled ? `Switch ${model.name} off` : `Switch ${model.name} on`}
          title={model.enabled ? 'Architects are told of it. Click to switch it off.' : 'No architect is told of it. Click to switch it on.'}
          className={`switch ${model.enabled ? 'is-on' : ''}`}
          onClick={() => send({ type: 'set_local_model_enabled', id: model.id, enabled: !model.enabled })}
        />
        <span className="account-name mono">{model.name}</span>
        <span className="server-where mono" title={`${model.model} at ${model.url}`}>
          {model.model} · {siteOf(model.url)}
        </span>
        <button
          type="button"
          className="icon-btn"
          aria-label={`Try ${model.name}`}
          title="Try it: have it use a tool, and time it. Its server loads it for this, which can take a while."
          disabled={model.trying || allOff}
          onClick={() => send({ type: 'try_local_model', id: model.id })}
        >
          <RefreshCw size={14} />
        </button>
        <button type="button" className="icon-btn" aria-label={`Change ${model.name}`} title="Change it" onClick={onEdit}>
          <Pencil size={14} />
        </button>
        <button type="button" className="icon-btn" aria-label={`Remove ${model.name}`} title="Remove it" onClick={remove}>
          <Trash2 size={14} />
        </button>
      </header>
      {model.trying ? (
        <p className="account-line">
          <Spinner size={12} /> Trying it: asking it to use a tool. Its server may have to load it first, which takes a while for a large model.
        </p>
      ) : model.problem ? (
        <p className="account-line account-problem">
          <span className="dot dot-failed" />
          <span>Architects are not told of it. {model.problem}</span>
        </p>
      ) : allOff && model.enabled ? (
        <p className="account-line">Off with the rest for now: no architect is told of it, and it is given no work.</p>
      ) : model.checking ? (
        <p className="account-line">
          <Spinner size={12} /> Looking for it…
        </p>
      ) : tried ? (
        <p className="account-line">
          <span className="dot dot-waiting" />
          <span>
            <b>It works.</b> It used the tool it was offered{tried.tokens_per_second ? `, and writes about ${tried.tokens_per_second} tokens a second` : ''}.
            {tried.sees ? ' It reads pictures, so it can use the computer.' : tried.sees === false ? ' It did not read the picture it was shown, so it cannot use the computer.' : ''}
          </span>
        </p>
      ) : (
        <p className="account-line">
          <span className="dot dot-waiting" />
          <span>
            It is there.{' '}
            {model.tools ? 'It used tools when it was last tried.' : 'It has not been tried yet.'}{' '}
            {model.sees ? 'It reads pictures, so it can use the computer. ' : ''}
            <button type="button" className="link" onClick={() => send({ type: 'try_local_model', id: model.id })}>
              Try it now
            </button>
          </span>
        </p>
      )}
      {!model.trying &&
        tried?.notes.map((note) => (
          <p key={note} className="account-line account-problem">
            <span>{note}</span>
          </p>
        ))}
      <p className="account-line server-note">
        <span>
          {!model.enabled ? 'Switched off: no architect is told of it.' : STRENGTHS[model.strength]}
          {model.at_once > 1 ? ` Up to ${model.at_once} tasks at once.` : ' One task at a time.'}
          {model.tasks && ` You said of it: ${model.tasks}`}
          {!model.on_this_computer && ` It is not on this computer: what it is given, files included, is sent to ${siteOf(model.url)}.`}
        </span>
      </p>
    </section>
  );
}

/** A name for a model, from what its server calls it: "inkling-2-mini" for "hf.co/x/Inkling-2-Mini:latest". */
function nameFrom(model: string, taken: string[]): string {
  const last = model.split('/').pop() ?? model;
  const [plain, tag] = last.split(':');
  const tidy = (text: string) =>
    text
      .toLowerCase()
      .replace(/\.gguf$/, '')
      .replace(/[^a-z0-9_-]+/g, '-')
      .replace(/^[-_]+|[-_]+$/g, '');
  const base = tidy(plain).slice(0, 28) || 'local';
  if (!taken.includes(base)) return base;
  // Two sizes of one model are told apart by what follows the colon.
  const tagged = tidy(`${plain}-${tag ?? ''}`).slice(0, 32);
  if (tag && tag !== 'latest' && !taken.includes(tagged)) return tagged;
  for (let n = 2; ; n++) if (!taken.includes(`${base}-${n}`)) return `${base}-${n}`;
}

// No "none": some servers answer that by putting a model's thinking into its answer.
const EFFORTS = [
  ['', 'As the model does by itself'],
  ['low', 'Low'],
  ['medium', 'Medium'],
  ['high', 'High'],
];

/** The most tasks a server may be set to take at once. */
const MOST_AT_ONCE = 16;

function ModelForm({ editing, onClose }: { editing: Editing; onClose(): void }) {
  const send = useStore((s) => s.send);
  const models = useStore((s) => s.local.models);
  const known = editing !== 'new' && 'model' in editing ? editing.model : null;
  const found = editing !== 'new' && 'found' in editing ? editing : null;
  const taken = models.filter((other) => other.id !== known?.id).map((other) => other.name.toLowerCase());

  const [url, setUrl] = useState(known?.url ?? found?.found.url ?? '');
  const [model, setModel] = useState(known?.model ?? found?.id ?? '');
  const [name, setName] = useState(known?.name ?? (found ? nameFrom(found.id, taken) : ''));
  // A name nobody typed follows the model that is chosen.
  const [named, setNamed] = useState(known !== null);
  const [strength, setStrength] = useState<Strength>(known?.strength ?? 'small');
  // Kept, so that words arriving after the form has gone still reach what it saves.
  const [tasks, setTasks, tasksNow] = useKept(known?.tasks ?? '');
  const [effort, setEffort] = useState(known?.effort ?? '');
  // Kept as typed, so that the box can be emptied on the way to another number.
  const [atOnce, setAtOnce] = useState(String(known?.at_once ?? 1));
  const [key, setKey] = useState('');
  const [keepKey, setKeepKey] = useState(known?.has_key ?? false);

  // The models the server at the address has, once it has been asked.
  const [listing, setListing] = useState<number | null>(null);
  const listed = useStore((s) => (listing === null ? undefined : s.localListed[listing]));
  const [offered, setOffered] = useState<FoundModel[]>(found?.found.models ?? []);
  const [listProblem, setListProblem] = useState<string | null>(null);
  useEffect(() => {
    if (listing === null || listed === undefined) return;
    setListing(null);
    setListProblem(listed.problem);
    setOffered(listed.server?.models ?? []);
  }, [listing, listed]);
  const list = () => {
    if (url.trim() === '' || listing !== null) return;
    const request = 1 + Math.floor(Math.random() * 2 ** 31);
    setListProblem(null);
    setListing(request);
    send({ type: 'list_local_models', request, url: url.trim(), key: key.trim() || null, id: keepKey ? (known?.id ?? null) : null });
  };
  // A model being changed shows what else its server has, without being asked to.
  useEffect(() => {
    if (known) list();
    // Only as the form opens.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const choose = (id: string) => {
    setModel(id);
    if (!named) setName(id.trim() === '' ? '' : nameFrom(id, taken));
  };

  // The form stays open on what was typed until Arbor says whether it was saved.
  const [saving, setSaving] = useState<number | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const verdict = useStore((s) => (saving === null ? undefined : s.localSaved[saving]));
  useEffect(() => {
    if (saving === null || verdict === undefined) return;
    if (verdict === null) return onClose();
    setRefused(verdict);
    setSaving(null);
  }, [saving, verdict, onClose]);
  useEffect(() => {
    if (saving === null) return;
    const giveUp = setTimeout(() => {
      setSaving(null);
      setRefused('Arbor did not say whether it was saved. Try again.');
    }, 8000);
    return () => clearTimeout(giveUp);
  }, [saving]);

  const incomplete = url.trim() === '' || model.trim() === '' || name.trim() === '';
  const problem =
    name.trim() !== '' && !/^[A-Za-z0-9_-]+$/.test(name.trim())
      ? 'The name may only use letters, digits, - and _.'
      : taken.includes(name.trim().toLowerCase())
        ? `There is already a local model named ${name.trim()}.`
        : /\s/.test(url.trim())
          ? 'An address has no spaces in it.'
          : !/^\d+$/.test(atOnce.trim()) || Number(atOnce) < 1 || Number(atOnce) > MOST_AT_ONCE
            ? `It can be given from 1 to ${MOST_AT_ONCE} tasks at once.`
            : null;
  const elsewhere = offered.find((one) => one.id === model.trim())?.elsewhere ?? false;

  // Pressed while still talking, it goes ahead once the last words are in: also when the form
  // was closed meanwhile, unless by Cancel.
  const [save, waiting, speech] = useAfterSpeech(() => {
    if (incomplete || problem || saving !== null) return;
    const draft: LocalDraft = {
      name: name.trim(),
      url: url.trim(),
      model: model.trim(),
      enabled: known?.enabled ?? true,
      strength,
      tasks: tasksNow.current.trim(),
      effort: effort || null,
      at_once: Number(atOnce),
      // Typed: that one. Left alone: the saved one stays. Removed: none.
      key: key.trim() !== '' ? key.trim() : known?.has_key && keepKey ? null : '',
    };
    const request = 1 + Math.floor(Math.random() * 2 ** 31);
    setRefused(null);
    setSaving(request);
    send({ type: 'save_local_model', id: known?.id ?? null, draft, request });
  });
  const cancel = () => {
    speech.drop();
    onClose();
  };

  return (
    <Modal
      wide
      title={known ? `Change ${known.name}` : 'Add a local model'}
      onClose={onClose}
      footer={
        <>
          <Button onClick={cancel}>Cancel</Button>
          <Button variant="primary" disabled={incomplete || problem !== null || saving !== null || waiting !== null} onClick={save}>
            {known ? 'Save' : 'Add and try it'}
          </Button>
        </>
      }
    >
      <Field
        label="Its server’s address"
        hint="Where the model is served. Ollama is at localhost:11434, LM Studio at localhost:1234, llama.cpp at localhost:8080, vLLM at localhost:8000, unless you told them otherwise."
      >
        <div className="row">
          <input className="mono" autoFocus={editing === 'new'} spellCheck={false} value={url} placeholder="http://localhost:11434" onChange={(event) => setUrl(event.target.value)} onBlur={() => offered.length === 0 && list()} />
          <Button disabled={url.trim() === '' || listing !== null} onClick={list}>
            {listing !== null ? 'Asking…' : 'List its models'}
          </Button>
        </div>
      </Field>
      {listProblem && <p className="field-problem">{listProblem}</p>}

      <Field label="Model" hint={offered.length > 0 ? 'One of the models its server has, or the name of another it can serve.' : 'The name its server knows the model by.'}>
        <input className="mono" spellCheck={false} list="local-models-offered" value={model} placeholder="inkling-2-mini" onChange={(event) => choose(event.target.value)} />
        <datalist id="local-models-offered">
          {offered.map((one) => (
            <option key={one.id} value={one.id}>
              {one.note ?? ''}
            </option>
          ))}
        </datalist>
      </Field>
      {elsewhere && (
        <p className="field-problem">
          This one does not run on this computer: its server passes what it is sent on to a service elsewhere. What it is given leaves the machine, and may be charged for.
        </p>
      )}

      <Field label="Name" hint="What architects call it. Letters, digits, - and _.">
        <input
          className="mono"
          spellCheck={false}
          value={name}
          placeholder="inkling"
          onChange={(event) => {
            setName(event.target.value);
            setNamed(true);
          }}
        />
      </Field>

      <div className="field">
        <span className="field-label">What it is given</span>
        <div className="choices">
          <button type="button" className={`choice ${strength === 'small' ? 'is-selected' : ''}`} aria-pressed={strength === 'small'} onClick={() => setStrength('small')}>
            <span className="choice-title">Small tasks</span>
            <span className="choice-body">Git, running a check and saying what failed, finding things, edits that are spelled out. Right for most models that fit on a computer.</span>
          </button>
          <button type="button" className={`choice ${strength === 'capable' ? 'is-selected' : ''}`} aria-pressed={strength === 'capable'} onClick={() => setStrength('capable')}>
            <span className="choice-title">A worker’s tasks too</span>
            <span className="choice-body">Besides those: one function, the tests for one module, a fix whose cause is known. For a model you trust to write code. It gets more steps and more time.</span>
          </button>
        </div>
      </div>

      <Field label="Anything to tell the architect about it" hint="In your own words, and not needed: what you want it used for, or kept away from. The architect reads this when it decides what to hand over.">
        <SpeechArea rows={3} value={tasks} onValue={setTasks} placeholder="Use it for every commit and push. Do not have it touch the database migrations." />
      </Field>

      <Field label="How hard it thinks" hint="For a model that reasons before it answers. Less is quicker, and enough for small tasks. A model without it takes no notice.">
        <select value={effort} onChange={(event) => setEffort(event.target.value)}>
          {EFFORTS.map(([value, label]) => (
            <option key={value} value={value}>
              {label}
            </option>
          ))}
          {effort !== '' && !EFFORTS.some(([value]) => value === effort) && <option value={effort}>{effort}</option>}
        </select>
      </Field>

      <Field
        label="Tasks at once"
        hint="How many tasks its server works on at the same time. Most serve one request at a time, and a second only slows both or fails: leave it at 1 unless yours is set up for more. A task handed over beyond this waits its turn. Models at the same server share it."
      >
        <input className="local-at-once" type="number" inputMode="numeric" min={1} max={MOST_AT_ONCE} step={1} value={atOnce} onChange={(event) => setAtOnce(event.target.value)} />
      </Field>

      <Field label="Key" hint={known?.has_key && !keepKey && key === '' ? 'The key that was saved is removed when you save.' : 'Only if its server wants one, which most on this computer do not. It is kept like a tool server’s key, and not shown again.'}>
        <div className="row">
          <input className="mono" type="password" autoComplete="off" spellCheck={false} value={key} placeholder={known?.has_key && keepKey ? 'Saved. Type a new one to replace it.' : 'Leave empty if it needs none'} onChange={(event) => setKey(event.target.value)} />
          {known?.has_key && key === '' && <Button onClick={() => setKeepKey(!keepKey)}>{keepKey ? 'Remove it' : 'Keep it'}</Button>}
        </div>
      </Field>

      {(problem ?? refused) && <p className="field-problem server-problem">{problem ?? refused}</p>}
    </Modal>
  );
}
