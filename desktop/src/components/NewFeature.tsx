import { FolderOpen, Play } from 'lucide-react';
import { useState } from 'react';
import { useStore } from '../store';
import { emptyTeam, firstProvider, permissionChoices, starterTeam } from '../team';
import type { PermissionMode, ProviderInfo } from '../types';
import { SpeechArea } from './Dictation';
import { Modal } from './Dialogs';
import { Button, Field } from './ui';

export function NewFeatureDialog() {
  const open = useStore((s) => s.newFeatureOpen);
  return open ? <NewFeatureForm /> : null;
}

function NewFeatureForm() {
  const defaultCwd = useStore((s) => s.defaultCwd);
  const providers = useStore((s) => s.providers);
  const backend = useStore((s) => s.backend);
  const send = useStore((s) => s.send);
  const close = () => useStore.getState().setNewFeatureOpen(false);

  const [title, setTitle] = useState('');
  const [description, setDescription] = useState('');
  const [cwd, setCwd] = useState(defaultCwd);
  const [team, setTeam] = useState<'starter' | 'none'>('starter');
  const [mode, setMode] = useState<PermissionMode>('default');
  // Until one is picked, whichever provider is ready, which may only become known in a moment.
  const [picked, setPicked] = useState<string | null>(null);
  const provider = picked ?? firstProvider(providers);
  const chosen = providers.find((p) => p.id === provider);

  const ready = title.trim() !== '' && cwd.trim() !== '';
  const create = (start: boolean) => {
    if (!ready) return;
    send({
      type: 'create_card',
      draft: {
        title: title.trim(),
        description: description.trim(),
        cwd: cwd.trim(),
        team: team === 'starter' ? starterTeam(provider) : emptyTeam(provider),
        permission_mode: mode,
      },
      start,
    });
    close();
  };

  return (
    <Modal
      wide
      title="New feature"
      onClose={close}
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button disabled={!ready} onClick={() => create(false)}>
            Add to backlog
          </Button>
          <Button variant="primary" disabled={!ready} icon={<Play size={13} fill="currentColor" />} onClick={() => create(true)}>
            Create and start
          </Button>
        </>
      }
    >
      <Field label="Title">
        <input autoFocus value={title} onChange={(e) => setTitle(e.target.value)} placeholder="Clear completed to-dos" />
      </Field>
      <Field label="What should be built" hint="This is what the architect is asked to do. Say what done looks like.">
        <SpeechArea
          rows={5}
          value={description}
          onValue={setDescription}
          placeholder="Add a clear_completed() method that removes finished items and returns how many it removed, with a test."
        />
      </Field>
      <Field label="Folder" hint="The agents work inside this folder.">
        <div className="row">
          <input value={cwd} onChange={(e) => setCwd(e.target.value)} spellCheck={false} className="mono" />
          {backend?.pickFolder && (
            <Button
              icon={<FolderOpen size={14} />}
              onClick={async () => {
                const picked = await backend.pickFolder!();
                if (picked) setCwd(picked);
              }}
            >
              Browse
            </Button>
          )}
        </div>
      </Field>

      {providers.length > 1 && (
        <div className="field">
          <span className="field-label">Runs on</span>
          <div className="choices">
            {providers.map((p) => (
              <Choice key={p.id} selected={p.id === provider} onSelect={() => setPicked(p.id)} title={p.label} body={providerLine(p)} dim={p.status === 'unavailable'} />
            ))}
          </div>
          {chosen?.status === 'unavailable' && chosen.problem && (
            <span className="field-problem">
              {chosen.problem}{' '}
              <button type="button" className="link" onClick={() => send({ type: 'check_providers' })}>
                Check again
              </button>
            </span>
          )}
        </div>
      )}

      <div className="field">
        <span className="field-label">Team</span>
        <div className="choices">
          <Choice
            selected={team === 'starter'}
            onSelect={() => setTeam('starter')}
            title="Starter team"
            body={
              provider === 'claude'
                ? 'An architect that delegates to an explorer and a reviewer on Haiku and an implementer on Sonnet. You can reshape it before starting.'
                : 'An architect that delegates to an explorer, an implementer and a reviewer. Open the feature to give the workers cheaper models before starting.'
            }
          />
          <Choice
            selected={team === 'none'}
            onSelect={() => setTeam('none')}
            title="Architect decides"
            body="One agent that brings in whatever helpers it thinks the work needs."
          />
        </div>
      </div>

      <div className="field">
        <span className="field-label">Permissions</span>
        <div className="choices">
          {permissionChoices(provider)
            .filter((choice) => choice.mode !== 'plan')
            .map((choice) => (
              <Choice key={choice.mode} selected={mode === choice.mode} onSelect={() => setMode(choice.mode)} title={choice.title} body={choice.body} />
            ))}
        </div>
      </div>
    </Modal>
  );
}

/** How a provider is set up on this machine, in a line. */
function providerLine(provider: ProviderInfo): string {
  if (provider.status === 'checking') return 'Checking…';
  if (provider.status === 'unavailable') return 'Not set up on this computer.';
  return provider.account ?? 'Ready. Uses the login its CLI already has.';
}

function Choice({ selected, onSelect, title, body, dim }: { selected: boolean; onSelect(): void; title: string; body: string; dim?: boolean }) {
  return (
    <button type="button" className={`choice ${selected ? 'is-selected' : ''} ${dim ? 'is-dim' : ''}`} onClick={onSelect} aria-pressed={selected}>
      <span className="choice-title">{title}</span>
      <span className="choice-body">{body}</span>
    </button>
  );
}
