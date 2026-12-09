// Who is signed in to each provider's CLI, and signing in without leaving the app: the CLI's
// own sign-in is run for you, your browser opens, and this follows it until it is done.

import { ExternalLink, LogIn, Plus, RefreshCw, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { openExternal } from '../api';
import { isShown, limitsOf } from '../limits';
import { useStore } from '../store';
import type { ProviderInfo } from '../types';
import { Modal } from './Dialogs';
import { Button, Spinner } from './ui';

export function AccountsDialog() {
  const open = useStore((s) => s.accountsOpen);
  const providers = useStore((s) => s.providers);
  const send = useStore((s) => s.send);
  const close = () => useStore.getState().setAccountsOpen(false);
  if (!open) return null;
  return (
    <Modal
      title="Accounts"
      onClose={close}
      footer={
        <>
          <Button icon={<RefreshCw size={13} />} onClick={() => send({ type: 'check_providers' })}>
            Check again
          </Button>
          <Button variant="primary" onClick={close}>
            Done
          </Button>
        </>
      }
    >
      <p className="modal-text">
        Agents run on the subscriptions you already have, through each provider’s own app on this computer. Arbor finds whoever is signed in there; it never sees or keeps a
        password or a key. With more than one account, each feature says which one it runs on.
      </p>
      <div className="accounts">
        {providers
          .filter((provider) => !provider.added)
          .map((usual) => (
            <div key={usual.id} className="account-group">
              <Account provider={usual} />
              {providers
                .filter((other) => other.added && other.kind === usual.id)
                .map((other) => (
                  <Account key={other.id} provider={other} />
                ))}
              {usual.can_add && (usual.status === 'ready' || usual.needs_sign_in) && (
                <span>
                  <Button small variant="ghost" icon={<Plus size={13} />} onClick={() => send({ type: 'add_account', kind: usual.id })}>
                    Add another {usual.label} account
                  </Button>
                </span>
              )}
            </div>
          ))}
      </div>
    </Modal>
  );
}

function Account({ provider }: { provider: ProviderInfo }) {
  const send = useStore((s) => s.send);
  const ask = useStore((s) => s.ask);
  const remove = () =>
    ask({
      title: `Remove ${provider.label}?`,
      body: `${provider.account ? `${provider.account} is signed out of ${provider.label}` : `${provider.label} is taken off the list`}, and what it kept on this computer is deleted, including the conversations of features that ran on it. Your other accounts are not touched.`,
      action: 'Remove account',
      danger: true,
      run: () => send({ type: 'remove_account', provider: provider.id }),
    });
  const signingIn = provider.sign_in;
  const checking = provider.status === 'checking';
  const ready = provider.status === 'ready';
  return (
    <section className={`account ${ready ? 'is-ready' : ''}`}>
      <header className="account-head">
        <span className={`dot ${ready ? 'dot-waiting' : 'dot-none'}`} />
        <span className="account-name">{provider.label}</span>
        {provider.version && <span className="account-version">version {provider.version}</span>}
        {provider.added && (
          <button type="button" className="icon-btn" onClick={remove} aria-label={`Remove ${provider.label}`} title="Remove this account">
            <Trash2 size={14} />
          </button>
        )}
      </header>
      {signingIn ? (
        <SigningIn provider={provider} />
      ) : checking ? (
        <p className="account-line">
          <Spinner size={12} /> Checking who is signed in…
        </p>
      ) : ready ? (
        <div className="account-row">
          <p className="account-line">{provider.account ? `Signed in: ${provider.account}` : 'Ready. Uses the sign-in its own app already has.'}</p>
          <Button small onClick={() => send({ type: 'sign_in', provider: provider.id })}>
            Switch account
          </Button>
        </div>
      ) : (
        <div className="account-row">
          <p className="account-line account-problem">{provider.problem ?? 'Not set up on this computer.'}</p>
          {provider.needs_sign_in && (
            <Button small variant="primary" icon={<LogIn size={13} />} onClick={() => send({ type: 'sign_in', provider: provider.id })}>
              Sign in
            </Button>
          )}
        </div>
      )}
      {ready && !signingIn && <LimitsShown provider={provider.id} />}
    </section>
  );
}

/** When a limit starts over, as how long away and the date: " · resets in 3 days, December 11th". */
function startsOver(at: number | null): string {
  if (at === null) return '';
  const minutes = Math.round((at * 1000 - Date.now()) / 60_000);
  if (minutes <= 0) return '';
  const count = (n: number, unit: string) => `${n} ${unit}${n === 1 ? '' : 's'}`;
  const away = minutes < 60 ? count(minutes, 'minute') : minutes < 48 * 60 ? count(Math.round(minutes / 60), 'hour') : count(Math.round(minutes / (24 * 60)), 'day');
  const date = new Date(at * 1000);
  const day = date.getDate();
  const ordinal = day % 100 >= 11 && day % 100 <= 13 ? 'th' : (['th', 'st', 'nd', 'rd'][day % 10] ?? 'th');
  const time = date.toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' });
  return ` · resets in ${away}, ${date.toLocaleDateString(undefined, { month: 'long' })} ${day}${ordinal} at ${time}`;
}

/** Which of an account's usage limits the sidebar shows. */
function LimitsShown({ provider }: { provider: string }) {
  const limits = limitsOf(useStore((s) => s.usage[provider]));
  const choices = useStore((s) => s.limitsShown);
  const showLimit = useStore((s) => s.showLimit);
  if (limits.length === 0) return null;
  return (
    <div className="account-limits">
      <span className="account-limits-title">Limits shown at the foot of the sidebar</span>
      {limits.map((limit) => (
        <label key={limit.name} className="check">
          <input type="checkbox" checked={isShown(choices, provider, limit)} onChange={(event) => showLimit(provider, limit.name, event.target.checked)} />
          <span>
            {limit.group ? `${limit.group}: ` : ''}
            {limit.label}
          </span>
          <span className="check-note">
            {limit.used}% used
            {startsOver(limit.resets_at)}
          </span>
        </label>
      ))}
    </div>
  );
}

/** A sign-in under way: the browser has it now, and this waits. */
function SigningIn({ provider }: { provider: ProviderInfo }) {
  const send = useStore((s) => s.send);
  const [code, setCode] = useState('');
  const signIn = provider.sign_in;
  if (!signIn) return null;
  const submit = () => {
    if (!code.trim()) return;
    send({ type: 'sign_in_code', provider: provider.id, code: code.trim() });
    setCode('');
  };
  return (
    <div className="signing-in">
      <p className="account-line">
        <Spinner size={12} /> Finish signing in in your browser. This updates by itself when you are done.
      </p>
      <div className="account-row">
        <Button small icon={<ExternalLink size={13} />} disabled={!signIn.url} onClick={() => signIn.url && openExternal(signIn.url)}>
          Browser did not open? Open the sign-in page
        </Button>
        <Button small variant="ghost" onClick={() => send({ type: 'cancel_sign_in', provider: provider.id })}>
          Cancel
        </Button>
      </div>
      {signIn.accepts_code && (
        <label className="field">
          <span className="field-hint">If the page shows you a code instead of returning here, paste it:</span>
          <div className="row">
            <input
              className="mono"
              spellCheck={false}
              value={code}
              placeholder="Code from the sign-in page"
              onChange={(event) => setCode(event.target.value)}
              onKeyDown={(event) => {
                if (event.key === 'Enter') submit();
              }}
            />
            <Button disabled={!code.trim()} onClick={submit}>
              Submit
            </Button>
          </div>
        </label>
      )}
    </div>
  );
}

/** Why a provider cannot be used, with the way to put it right beside it. */
export function ProviderProblem({ provider }: { provider: ProviderInfo | undefined }) {
  const send = useStore((s) => s.send);
  const account = useStore((s) => s.account);
  if (!provider || provider.status !== 'unavailable' || !provider.problem) return null;
  return (
    <span className="field-problem">
      {provider.problem}{' '}
      {provider.needs_sign_in ? (
        <button type="button" className="link" onClick={() => account(provider.id)}>
          {provider.sign_in ? 'Signing in…' : 'Sign in'}
        </button>
      ) : (
        <button type="button" className="link" onClick={() => send({ type: 'check_providers' })}>
          Check again
        </button>
      )}
    </span>
  );
}
