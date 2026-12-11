// Tool servers (MCP): tools from outside Arbor that every agent is given, whichever provider
// runs it. Each is set up here once: what it is called, how it is reached, and what it has to
// present there. Arbor keeps what is typed as a key and never shows it again. A server with no
// key to give is signed in to in the browser instead, from here.

import { Check, Copy, KeyRound, LogIn, Pencil, Plug, Plus, RefreshCw, Trash2, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { openExternal } from '../api';
import { useStore } from '../store';
import type { ProviderInfo, Secret, Server, ServerCheck, ServerDraft, SignInDraft } from '../types';
import { Modal } from './Dialogs';
import { Button, Field, Spinner } from './ui';

export function ServersDialog() {
  const open = useStore((s) => s.serversOpen);
  // Mounted only while open, so that each opening looks at the servers afresh.
  return open ? <ServersList /> : null;
}

function ServersList() {
  const servers = useStore((s) => s.servers);
  const providers = useStore((s) => s.providers);
  const anyLocal = useStore((s) => s.local.models.length > 0);
  const send = useStore((s) => s.send);
  // The server being changed, or 'new' for one being added.
  const [editing, setEditing] = useState<Server | 'new' | null>(null);
  const close = () => useStore.getState().setServersOpen(false);

  // Whatever has not been tried since Arbor started is tried now, so that what shows is true.
  useEffect(() => {
    const untried = useStore.getState().servers.some((server) => !server.problem && !server.checking && server.checks.length === 0 && !(server.kind === 'url' && server.sign_in && !server.signed_in));
    if (untried) send({ type: 'check_servers', id: null });
  }, [send]);

  return (
    <>
      <Modal
        title="MCP servers"
        wide
        onClose={close}
        footer={
          <>
            <Button
              variant="ghost"
              icon={<RefreshCw size={13} />}
              disabled={servers.length === 0 || servers.some((server) => server.checking)}
              onClick={() => send({ type: 'check_servers', id: null })}
              title="Have each provider’s app try every server again"
            >
              Try them again
            </Button>
            <span className="modal-foot-gap" />
            <Button icon={<Plus size={14} />} onClick={() => setEditing('new')}>
              Add a server
            </Button>
            <Button variant="primary" onClick={close}>
              Done
            </Button>
          </>
        }
      >
        <p className="modal-text">
          Tools from outside Arbor that your agents can use: an issue tracker, a database, a script of your own. Each comes from a server that speaks MCP, the Model Context
          Protocol. Set one up here once and every agent gets it, whichever provider runs it. {whoGetsThem(providers, anyLocal)}
        </p>
        <div className="accounts">
          {servers.length === 0 && (
            <div className="servers-empty">
              <Plug size={22} />
              <p>
                No servers yet. One is either a web address, such as Linear’s <span className="mono">https://mcp.linear.app/mcp</span>, with an API key from its settings or a
                sign-in in your browser, or a command that runs on this computer.
              </p>
            </div>
          )}
          {servers.map((server) => (
            <ServerRow key={server.id} server={server} onEdit={() => setEditing(server)} />
          ))}
        </div>
        <OwnServerRow />
        <p className="modal-text prompt-note">
          Agents are given a server, or a change to one, the next time they are started or continued. The keys and values you enter are kept on this computer, in a file only you
          can read, and are handed to a provider’s app only when it starts an agent. Arbor does not show them again. A server you sign in to in your browser is signed in to once,
          for every provider’s agents: Arbor keeps the sign-in, renews it, and hands it to no app.
        </p>
      </Modal>
      {editing && <ServerForm server={editing === 'new' ? null : editing} onClose={() => setEditing(null)} />}
    </>
  );
}

/**
 * Arbor as a server itself. Its own agents always have its tools; this is the same board
 * offered to a program that is not one of them, at an address and with a key to copy there.
 */
function OwnServerRow() {
  const own = useStore((s) => s.ownServer);
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const open = own.enabled && own.url !== null && own.token !== null;
  // What most programs that take MCP servers want pasted into their settings.
  const settings = open ? JSON.stringify({ mcpServers: { arbor: { type: 'http', url: own.url, headers: { Authorization: `Bearer ${own.token}` } } } }, null, 2) : '';
  const renew = () =>
    ask({
      title: 'Make a new key?',
      body: 'The key there is now stops working at once, and every program that was given it has to be given the new one.',
      action: 'Make a new key',
      danger: true,
      run: () => send({ type: 'renew_own_server_key' }),
    });
  return (
    <div className="accounts own-server">
      <h3 className="own-server-title">Arbor itself, for other programs</h3>
      <section className={`account server ${own.enabled ? '' : 'is-off'}`}>
        <header className="account-head">
          <button
            type="button"
            role="switch"
            aria-checked={own.enabled}
            aria-label={own.enabled ? 'Stop letting other programs use Arbor’s tools' : 'Let other programs use Arbor’s tools'}
            title={own.enabled ? 'Programs with the key can use Arbor’s tools. Click to switch it off.' : 'Nothing outside Arbor can use its tools. Click to switch it on.'}
            className={`switch ${own.enabled ? 'is-on' : ''}`}
            onClick={() => send({ type: 'set_own_server', enabled: !own.enabled })}
          />
          <span className="account-name mono">arbor</span>
          <span className="server-where">{open ? 'reached from this computer only' : 'not offered to anything outside Arbor'}</span>
          {open && (
            <button type="button" className="icon-btn" aria-label="Make a new key" title="Make a new key. The one there is now stops working." onClick={renew}>
              <KeyRound size={14} />
            </button>
          )}
        </header>
        {own.problem && (
          <p className="account-line account-problem">
            <span>{own.problem}</span>
          </p>
        )}
        {open && (
          <>
            <Copied label="Address" value={own.url!} />
            <Copied label="Key" value={own.token!} hidden />
            <Copied label="Both, as settings" value={settings} shown="for a program that takes its MCP servers as JSON" />
          </>
        )}
        <p className="account-line server-note">
          {own.enabled
            ? 'A program on this computer that has the key can read the board, add and change features, move them, which can start agents, and talk to their sessions. Give it only to a program you would let do that.'
            : 'Your agents in Arbor already have these tools: they can read the board, add features, tie them to tickets, move them and talk to each other’s sessions. Switch this on to give the same tools to a program outside Arbor, such as Claude Code in a terminal, on this computer only.'}
        </p>
      </section>
    </div>
  );
}

/** One thing to copy into another program. A `hidden` one is not spelled out on the screen. */
function Copied({ label, value, shown, hidden }: { label: string; value: string; shown?: string; hidden?: boolean }) {
  const [done, setDone] = useState(false);
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(value);
    } catch {
      // Where a window may not write to the clipboard directly, copying a selection still works.
      const area = document.createElement('textarea');
      area.value = value;
      area.style.position = 'fixed';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      document.execCommand('copy');
      area.remove();
    }
    setDone(true);
    window.setTimeout(() => setDone(false), 1500);
  };
  return (
    <p className="account-line own-server-line">
      <b>{label}</b>
      <span className="server-where mono" title={hidden ? undefined : value}>
        {shown ?? (hidden ? `${value.slice(0, 4)}${'•'.repeat(12)}` : value)}
      </span>
      <Button small icon={done ? <Check size={13} /> : <Copy size={13} />} onClick={copy}>
        {done ? 'Copied' : 'Copy'}
      </Button>
    </p>
  );
}

/** Which providers' agents are given the servers, in a sentence or two. Local models, when
 * there are any, are given them too: Arbor reaches the servers on their behalf. */
function whoGetsThem(providers: ProviderInfo[], anyLocal: boolean): string {
  // An account added beyond a provider's usual one runs the same app.
  const apps = providers.filter((provider) => !provider.added);
  const given = apps.filter((provider) => provider.tool_servers).map((provider) => provider.label);
  if (anyLocal) given.push('local model');
  const not = apps.filter((provider) => !provider.tool_servers).map((provider) => provider.label);
  const are = given.length > 0 ? `${listed(given)} agents are given them.` : '';
  const areNot = not.length > 0 ? `${listed(not)} agents are not yet.` : '';
  return `${are} ${areNot}`.trim();
}

function listed(names: string[]): string {
  return names.length < 2 ? names.join('') : `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`;
}

/** The site a web address is at, and nothing after it: an address can have a key in it. */
function siteOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return url.replace(/^[a-z]+:\/\//i, '').split(/[/?#]/)[0];
  }
}

/** The sign-in pages already opened, so that looking at the servers again does not open one twice. */
const pagesOpened = new Set<string>();

function ServerRow({ server, onEdit }: { server: Server; onEdit(): void }) {
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const where = server.kind === 'url' ? siteOf(server.url) : server.command;
  const signsIn = server.kind === 'url' && !!server.sign_in;
  // The page to sign in on is opened in the person's browser as soon as it is known.
  const page = server.sign_in_url;
  useEffect(() => {
    if (!page || pagesOpened.has(page)) return;
    pagesOpened.add(page);
    openExternal(page);
  }, [page]);
  const signOut = () =>
    ask({
      title: `Sign out of ${server.name}?`,
      body: 'Arbor forgets the sign-in, and agents go without its tools until somebody signs in again.',
      action: 'Sign out',
      danger: true,
      run: () => send({ type: 'sign_out_server', id: server.id }),
    });
  const remove = () =>
    ask({
      title: `Remove ${server.name}?`,
      body: 'Agents started from now on are no longer given its tools, and what it was given to present is deleted from this computer.',
      action: 'Remove server',
      danger: true,
      run: () => send({ type: 'delete_server', id: server.id }),
    });
  return (
    <section className={`account server ${server.enabled ? '' : 'is-off'}`}>
      <header className="account-head">
        <button
          type="button"
          role="switch"
          aria-checked={server.enabled}
          aria-label={server.enabled ? `Switch ${server.name} off` : `Switch ${server.name} on`}
          title={server.enabled ? 'Agents are given it. Click to switch it off.' : 'No agent is given it. Click to switch it on.'}
          className={`switch ${server.enabled ? 'is-on' : ''}`}
          onClick={() => send({ type: 'set_server_enabled', id: server.id, enabled: !server.enabled })}
        />
        <span className="account-name mono">{server.name}</span>
        <span className="server-where mono" title={where}>
          {where}
        </span>
        <button type="button" className="icon-btn" aria-label={`Try ${server.name} again`} title="Try it again" disabled={server.checking || !!server.problem || (signsIn && !server.signed_in)} onClick={() => send({ type: 'check_servers', id: server.id })}>
          <RefreshCw size={14} />
        </button>
        <button type="button" className="icon-btn" aria-label={`Change ${server.name}`} title="Change it" onClick={onEdit}>
          <Pencil size={14} />
        </button>
        <button type="button" className="icon-btn" aria-label={`Remove ${server.name}`} title="Remove it" onClick={remove}>
          <Trash2 size={14} />
        </button>
      </header>
      {signsIn && server.signing_in ? (
        <p className="account-line">
          <Spinner size={12} />
          <span>
            {page ? 'Waiting for you to sign in, in your browser. ' : 'Finding where to sign in… '}
            {page && (
              <button type="button" className="link" onClick={() => openExternal(page)}>
                Open the page again
              </button>
            )}{' '}
            <button type="button" className="link" onClick={() => send({ type: 'cancel_server_sign_in', id: server.id })}>
              Cancel
            </button>
          </span>
        </p>
      ) : signsIn && !server.signed_in ? (
        <>
          <p className={`account-line ${server.sign_in_problem ? 'account-problem' : ''}`}>
            <span>{server.sign_in_problem ?? 'Nobody is signed in to it, so agents go without it.'}</span>
          </p>
          <p className="account-line">
            <Button small variant="primary" icon={<LogIn size={13} />} onClick={() => send({ type: 'sign_in_server', id: server.id })}>
              Sign in
            </Button>
          </p>
        </>
      ) : server.problem ? (
        <p className="account-line account-problem">
          <span>
            Agents go without it. {server.problem}{' '}
            <button type="button" className="link" onClick={onEdit}>
              Open it
            </button>
          </span>
        </p>
      ) : (
        <>
          {server.checks.map((check) => (
            <CheckLine key={check.provider} check={check} />
          ))}
          {server.checking && (
            <p className="account-line">
              <Spinner size={12} /> {server.checks.every((check) => check.untried) ? 'Trying it with each provider’s app…' : 'Still trying it with the others…'}
            </p>
          )}
        </>
      )}
      <p className="account-line server-note">
        {!server.enabled ? 'Switched off: no agent is given it.' : server.trusted ? 'Agents use its tools without asking.' : 'Agents ask before using a tool that changes something.'}
        {signsIn && server.signed_in && (
          <>
            {' '}
            Signed in.{' '}
            <button type="button" className="link" onClick={signOut}>
              Sign out
            </button>
          </>
        )}
      </p>
    </section>
  );
}

/** What one provider's app made of a server: the tools it found, or why it found none. */
function CheckLine({ check }: { check: ServerCheck }) {
  if (check.untried) {
    return (
      <p className="account-line">
        <span className="dot dot-none" />
        <span>
          <b>{check.label}</b> agents are given it too. Its app cannot try a server ahead of time, so how it gets on shows when an agent uses it.
        </span>
      </p>
    );
  }
  const few = check.tools.slice(0, 4).join(', ');
  const more = check.tools.length > 4 ? `, and ${check.tools.length - 4} more` : '';
  return (
    <p className="account-line" title={check.tools.length > 4 ? check.tools.join(', ') : undefined}>
      <span className={`dot ${check.problem ? 'dot-failed' : 'dot-waiting'}`} />
      <span className={check.problem ? 'account-problem' : ''}>
        <b>{check.label}</b>{' '}
        {check.problem
          ? `could not reach it. ${check.problem}`
          : check.tools.length === 0
            ? 'reached it, and it offers no tools.'
            : `reached it: ${check.tools.length} ${check.tools.length === 1 ? 'tool' : 'tools'} (${few}${more}).`}
      </span>
    </p>
  );
}

/** A header or an environment variable in the form. */
export interface Row {
  name: string;
  value: string;
  /** The name it is already saved under: with that name unchanged, an empty value keeps what is saved. */
  savedAs?: string;
}

export const isSaved = (row: Row) => row.savedAs !== undefined && row.savedAs === row.name.trim();
/** A row somebody began; one left wholly empty is as if it were not there. */
export const begun = (rows: Row[]) => rows.filter((row) => row.name.trim() !== '' || row.value !== '');
const toSecret = (row: Row): Secret => ({ name: row.name.trim(), value: row.value !== '' ? row.value : null });

/** A name for a server at `url`, from its site: "linear" for mcp.linear.app. */
function nameFrom(url: string): string {
  const parts = siteOf(url)
    .replace(/:\d+$/, '')
    .split('.')
    .filter((part) => !['www', 'mcp', 'api', 'app'].includes(part));
  // What is left of "mcp.linear.app" is "linear"; of "example.com", "example".
  const word = parts.length > 1 ? parts[parts.length - 2] : (parts[0] ?? '');
  return /^[a-z0-9]([a-z0-9_-]*[a-z0-9])?$/i.test(word) && !/^\d+$/.test(word) ? word.toLowerCase() : '';
}

/** Why the name will not do, in the words Arbor itself would use. Null when it will. */
function nameProblem(name: string, taken: string[]): string | null {
  if (!/^[A-Za-z0-9_-]+$/.test(name)) return 'The name may only use letters, digits, - and _.';
  if (name.includes('__') || /^[-_]|[-_]$/.test(name)) return 'The name has to begin and end with a letter or a digit, and may not have two underscores in a row.';
  if (name.length > 32) return 'The name is too long: 32 characters at most.';
  if (name.toLowerCase() === 'arbor') return '“arbor” is what Arbor’s own tools are called. Choose another name.';
  if (taken.includes(name.toLowerCase())) return `There is already a server named ${name}.`;
  return null;
}

/** Whether a command line has a quote that is never closed, read the way Arbor itself reads it. */
function quoteLeftOpen(line: string): boolean {
  let within: string | null = null;
  for (let at = 0; at < line.length; at++) {
    const c = line[at];
    if (within === null) {
      if (c === '\\') at++;
      else if (c === '"' || c === "'") within = c;
    } else if (within === '"' && c === '\\' && (line[at + 1] === '"' || line[at + 1] === '\\')) at++;
    else if (c === within) within = null;
  }
  return within !== null;
}

export function rowsProblem(rows: Row[], what: 'header' | 'variable'): string | null {
  const names = what === 'header' ? /^[A-Za-z0-9_-]+$/ : /^[A-Za-z_][A-Za-z0-9_]*$/;
  const seen = new Set<string>();
  for (const row of begun(rows)) {
    const name = row.name.trim();
    if (!names.test(name)) {
      return what === 'header' ? `“${name}” is not a name a header can have: letters, digits, - and _.` : `“${name}” is not a name a variable can have: letters, digits and _, not starting with a digit.`;
    }
    // Headers are the same header however they are capitalised; variables are not.
    const key = what === 'header' ? name.toLowerCase() : name;
    if (seen.has(key)) return `The ${what} ${name} is given twice.`;
    seen.add(key);
    if (row.value === '' && !isSaved(row)) return `Give the ${what} ${name} a value.`;
    if (what === 'header' && row.value.includes('${')) return rewritten(`the header ${name}`);
  }
  return null;
}

/** Why a header's value with "${" in it is not taken: one provider's app would change it. */
function rewritten(what: string): string {
  return `The value of ${what} has “\${” in it, which Claude Code would take for the name of a variable and replace. A key that really has that in it cannot be used here.`;
}

function ServerForm({ server, onClose }: { server: Server | null; onClose(): void }) {
  const send = useStore((s) => s.send);
  const servers = useStore((s) => s.servers);
  // What it was given is no longer on this computer: nothing is saved to be kept, and each
  // value has to be entered again.
  const lost = !!server?.problem;
  const saved = (name: string): Row => ({ name, value: '', savedAs: lost ? undefined : name });
  // The key is a header like the others, shown by itself because nearly every server wants one.
  const keyName = server?.kind === 'url' ? server.headers.find((header) => header.toLowerCase() === 'authorization') : undefined;

  const [name, setName] = useState(server?.name ?? '');
  const [kind, setKind] = useState<'url' | 'command'>(server?.kind ?? 'url');
  const [url, setUrl] = useState(server?.kind === 'url' ? server.url : '');
  const [key, setKey] = useState('');
  const [keepKey, setKeepKey] = useState(keyName !== undefined);
  const [headers, setHeaders] = useState<Row[]>(server?.kind === 'url' ? server.headers.filter((header) => header !== keyName).map(saved) : []);
  const [command, setCommand] = useState(server?.kind === 'command' ? server.command : '');
  const [env, setEnv] = useState<Row[]>(server?.kind === 'command' ? server.env.map(saved) : []);
  const [trusted, setTrusted] = useState(server?.trusted ?? false);
  // A server with no key to give is signed in to in the browser. A few services want Arbor
  // registered with them by hand first, and then what they gave is entered too.
  const signIn = server?.kind === 'url' ? server.sign_in : undefined;
  const [byKey, setByKey] = useState(!signIn);
  const [clientId, setClientId] = useState(signIn?.client_id ?? '');
  const [clientSecret, setClientSecret] = useState('');
  const [port, setPort] = useState(signIn?.port ? String(signIn.port) : '');
  const [scopes, setScopes] = useState(signIn?.scopes ?? '');
  const [appOpen, setAppOpen] = useState(!!(signIn?.client_id || signIn?.port || signIn?.scopes));
  const secretSaved = !!signIn?.secret && !lost;

  // The form stays open on what was typed until Arbor says whether it was saved.
  const [saving, setSaving] = useState<number | null>(null);
  const [refused, setRefused] = useState<string | null>(null);
  const verdict = useStore((s) => (saving === null ? undefined : s.serverSaved[saving]));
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

  const taken = servers.filter((other) => other.id !== server?.id).map((other) => other.name.toLowerCase());
  const address = url.trim();
  const incomplete = name.trim() === '' || (kind === 'url' ? address === '' : command.trim() === '');
  // A key is being sent: one typed now, or the saved one kept.
  const keyKept = keyName !== undefined && keepKey && key === '';
  const keyTwice = (key.trim() !== '' || keyKept) && begun(headers).some((row) => row.name.trim().toLowerCase() === 'authorization');
  const portNumber = port.trim() === '' ? null : Number(port.trim());
  const signInProblem = (): string | null => {
    if (address !== '' && !/^(https:\/\/|http:\/\/(localhost|127\.0\.0\.1|\[::1\])([:/?#]|$))/i.test(address)) return 'Signing in is only done with a server at an https:// address, or one on this computer.';
    if (begun(headers).some((row) => row.name.trim().toLowerCase() === 'authorization')) return 'A server you sign in to is not given a key as well: remove the Authorization header.';
    if (/\s/.test(clientId.trim())) return 'The client ID may not have spaces in it.';
    if (clientId.trim() === '' && clientSecret.trim() !== '') return 'A client secret goes with a client ID: enter that too.';
    if (portNumber !== null && (!/^\d+$/.test(port.trim()) || portNumber < 1024 || portNumber > 65535)) return 'The port the browser comes back to has to be between 1024 and 65535.';
    return null;
  };
  const problem =
    (name.trim() === '' ? null : nameProblem(name.trim(), taken)) ??
    (kind === 'url'
      ? ((address !== '' && !/^https?:\/\/[^\s/?#]+[^\s]*$/i.test(address) ? 'A server’s address starts with https:// (or http:// for one on this computer) and has no spaces in it.' : null) ??
        (byKey
          ? ((keyKept && lost ? 'Enter the key again: the one that was saved is no longer on this computer. Or remove it, if the server needs none.' : null) ??
            (keyTwice ? 'The header Authorization is given twice: once as the key, and once under Other headers.' : null) ??
            (key.includes('${') ? rewritten('the key') : null))
          : signInProblem()) ??
        rowsProblem(headers, 'header'))
      : ((quoteLeftOpen(command) ? 'The command has a quote that is never closed.' : null) ?? rowsProblem(env, 'variable')));

  const save = () => {
    if (incomplete || problem || saving !== null) return;
    const typed = key.trim();
    // "Bearer" is how nearly every server wants a key presented; one typed with its own word in front is sent as typed.
    const presented = /^[A-Za-z][\w-]* \S/.test(typed) ? typed : `Bearer ${typed}`;
    const authorization: Secret[] = !byKey ? [] : typed ? [{ name: keyName ?? 'Authorization', value: presented }] : keyKept ? [{ name: keyName, value: null }] : [];
    const basics = { name: name.trim(), enabled: server?.enabled ?? true, trusted };
    const said = (text: string) => (text.trim() === '' ? null : text.trim());
    // The secret left empty keeps the one that is saved, while it still goes with the same client ID.
    const sign_in: SignInDraft | null = byKey
      ? null
      : { client_id: said(clientId), client_secret: said(clientSecret), keep_secret: said(clientSecret) === null && secretSaved && said(clientId) !== null, port: portNumber, scopes: said(scopes) };
    const draft: ServerDraft =
      kind === 'url'
        ? { ...basics, kind, url: address, headers: [...authorization, ...begun(headers).map(toSecret)], sign_in }
        : { ...basics, kind, command: command.trim(), env: begun(env).map(toSecret) };
    // A number of this form's own, for the answer to come back under.
    const request = 1 + Math.floor(Math.random() * 2 ** 31);
    setRefused(null);
    setSaving(request);
    send({ type: 'save_server', id: server?.id ?? null, draft, request });
  };

  return (
    <Modal
      wide
      title={server ? `Change ${server.name}` : 'Add an MCP server'}
      onClose={onClose}
      footer={
        <>
          <Button onClick={onClose}>Cancel</Button>
          <Button variant="primary" disabled={incomplete || problem !== null || saving !== null} onClick={save}>
            {server ? 'Save' : 'Add server'}
          </Button>
        </>
      }
    >
      <div className="field">
        <span className="field-label">Where it is</span>
        <div className="choices">
          <button type="button" className={`choice ${kind === 'url' ? 'is-selected' : ''}`} aria-pressed={kind === 'url'} onClick={() => setKind('url')}>
            <span className="choice-title">At a web address</span>
            <span className="choice-body">A service’s own server, such as Linear’s. It wants an API key, or for you to sign in.</span>
          </button>
          <button type="button" className={`choice ${kind === 'command' ? 'is-selected' : ''}`} aria-pressed={kind === 'command'} onClick={() => setKind('command')}>
            <span className="choice-title">A command on this computer</span>
            <span className="choice-body">A program each agent’s app starts and talks to: one you installed, or one you wrote.</span>
          </button>
        </div>
      </div>

      {kind === 'url' ? (
        <>
          <Field label="Address">
            <input
              className="mono"
              autoFocus={!server}
              spellCheck={false}
              value={url}
              placeholder="https://mcp.linear.app/mcp"
              onChange={(event) => setUrl(event.target.value)}
              // A name nobody has typed yet is taken from the site.
              onBlur={() => name.trim() === '' && setName(nameFrom(address))}
            />
          </Field>
          <div className="field">
            <span className="field-label">How it knows it is you</span>
            <div className="choices">
              <button type="button" className={`choice ${byKey ? 'is-selected' : ''}`} aria-pressed={byKey} onClick={() => setByKey(true)}>
                <span className="choice-title">An API key, or nothing</span>
                <span className="choice-body">A key or token from the service’s settings, pasted here. Or a server that asks for none.</span>
              </button>
              <button type="button" className={`choice ${!byKey ? 'is-selected' : ''}`} aria-pressed={!byKey} onClick={() => setByKey(false)}>
                <span className="choice-title">Sign in in your browser</span>
                <span className="choice-body">For a server with no key to give, such as Notion’s or Slack’s. You sign in once, for every provider’s agents.</span>
              </button>
            </div>
          </div>
          {!byKey && (
            <div className="field">
              <span className="field-hint">
                When you save, your browser opens the service’s sign-in page, and Arbor waits for you there. Most services need nothing more.{' '}
                {!appOpen && (
                  <button type="button" className="link" onClick={() => setAppOpen(true)}>
                    The service gave me a client ID
                  </button>
                )}
              </span>
            </div>
          )}
          {!byKey && appOpen && (
            <>
              <Field
                label="Client ID"
                hint="Only for a service that wants each app registered with it by hand, as Slack does: you create an app in the service’s settings, and it gives you this."
              >
                <input className="mono" spellCheck={false} autoComplete="off" value={clientId} placeholder="Leave empty unless the service gave you one" onChange={(event) => setClientId(event.target.value)} />
              </Field>
              <Field label="Client secret" hint="If the service gave one with the client ID. It is kept like a key.">
                <input
                  className="mono"
                  type="password"
                  autoComplete="off"
                  spellCheck={false}
                  value={clientSecret}
                  placeholder={secretSaved ? 'Saved. Type a new one to replace it.' : 'Paste it here'}
                  onChange={(event) => setClientSecret(event.target.value)}
                />
              </Field>
              <Field
                label="Port the browser comes back to"
                hint={`For a service that has to be told the whole return address ahead of time. Give the service http://localhost:${/^\d+$/.test(port.trim()) ? port.trim() : 'PORT'}/callback as the redirect address of your app. Left empty, any free port is used.`}
              >
                <input className="mono" inputMode="numeric" spellCheck={false} value={port} placeholder="3118" onChange={(event) => setPort(event.target.value)} />
              </Field>
              <Field label="What to ask to be allowed" hint="Scopes, with spaces between them, for a service whose app is allowed fewer than the server suggests. Left empty, what the server suggests is asked for.">
                <input className="mono" spellCheck={false} value={scopes} placeholder="search:read.public chat:write" onChange={(event) => setScopes(event.target.value)} />
              </Field>
            </>
          )}
          {byKey && <Field
            label="API key or token"
            hint={
              keyName && !keepKey && key === ''
                ? 'The key that was saved is removed when you save.'
                : 'Sent with every call as “Authorization: Bearer …”. Leave it empty if the server needs none.'
            }
          >
            <div className="row">
              <input
                className="mono"
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={key}
                placeholder={keyName && keepKey && !lost ? 'Saved. Type a new one to replace it.' : 'Paste it here'}
                onChange={(event) => setKey(event.target.value)}
              />
              {keyName && key === '' && (
                <Button onClick={() => setKeepKey(!keepKey)}>{keepKey ? 'Remove it' : 'Keep it'}</Button>
              )}
            </div>
          </Field>}
          <div className="field">
            <span className="field-label">Other headers</span>
            <Rows rows={headers} onRows={setHeaders} what="header" namePlaceholder="X-Api-Key" />
            <span className="field-hint">Only for a server that says it wants them. Their values are kept like a key.</span>
          </div>
        </>
      ) : (
        <>
          <Field label="Command" hint="As you would type it in a terminal, with its arguments. It is started in the folder the agents work in; ~ is your home folder.">
            <input className="mono" autoFocus={!server} spellCheck={false} value={command} placeholder="npx -y @modelcontextprotocol/server-filesystem ~/notes" onChange={(event) => setCommand(event.target.value)} />
          </Field>
          <div className="field">
            <span className="field-label">Environment variables</span>
            <Rows rows={env} onRows={setEnv} what="variable" namePlaceholder="API_KEY" />
            <span className="field-hint">What the program reads its keys and settings from. Their values are kept like a key.</span>
          </div>
        </>
      )}

      <Field label="Name" hint="Agents see its tools under this name. Letters, digits, - and _.">
        <input className="mono" spellCheck={false} value={name} placeholder={kind === 'url' ? 'linear' : 'notes'} onChange={(event) => setName(event.target.value)} />
      </Field>

      <div className="field">
        <span className="field-label">Permissions</span>
        <label className="check">
          <input type="checkbox" checked={trusted} onChange={(event) => setTrusted(event.target.checked)} />
          <span>Let agents use its tools without asking</span>
        </label>
        <span className="field-hint">
          Otherwise an agent asks you before using a tool that changes something; a tool the server marks as only reading goes ahead. A feature set to Never ask is not asked either
          way.
        </span>
      </div>

      {(problem ?? refused) && <p className="field-problem server-problem">{problem ?? refused}</p>}
    </Modal>
  );
}

/** The headers or the variables of a server: a name and a value each, added and removed. */
export function Rows({ rows, onRows, what, namePlaceholder }: { rows: Row[]; onRows(rows: Row[]): void; what: 'header' | 'variable'; namePlaceholder: string }) {
  const change = (at: number, changed: Partial<Row>) => onRows(rows.map((row, index) => (index === at ? { ...row, ...changed } : row)));
  return (
    <div className="secrets">
      {rows.map((row, at) => (
        <div className="secret" key={at}>
          <input className="mono" spellCheck={false} value={row.name} placeholder={namePlaceholder} aria-label={`Name of the ${what}`} onChange={(event) => change(at, { name: event.target.value })} />
          <input
            className="mono"
            type="password"
            autoComplete="off"
            spellCheck={false}
            value={row.value}
            placeholder={isSaved(row) ? 'Saved. Type to replace it.' : 'Value'}
            aria-label={`Value of the ${what}`}
            onChange={(event) => change(at, { value: event.target.value })}
          />
          <button type="button" className="icon-btn" aria-label={`Remove this ${what}`} title="Remove it" onClick={() => onRows(rows.filter((_, index) => index !== at))}>
            <X size={14} />
          </button>
        </div>
      ))}
      <span>
        <Button small variant="ghost" icon={<Plus size={13} />} onClick={() => onRows([...rows, { name: '', value: '' }])}>
          Add a {what}
        </Button>
      </span>
    </div>
  );
}
