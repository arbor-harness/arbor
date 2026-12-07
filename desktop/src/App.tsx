import { Menu, TriangleAlert } from 'lucide-react';
import { AccountsDialog } from './components/Accounts';
import { Archive } from './components/Archive';
import { Spend } from './components/Spend';
import { Agents } from './components/Agents';
import { WorkflowEditor, Workflows } from './components/Workflows';
import { Board } from './components/Board';
import { Chat } from './components/Chat';
import { ConfirmDialog, Toasts } from './components/Dialogs';
import { DocumentViewer } from './components/Document';
import { DictationKeys, DictationSettings, DictationSetup } from './components/Dictation';
import { Feature } from './components/Feature';
import { LocalModelsDialog } from './components/LocalModels';
import { NewFeatureDialog } from './components/NewFeature';
import { PhoneDialog } from './components/Phone';
import { Schedules } from './components/Schedules';
import { ServersDialog } from './components/Servers';
import { Sidebar } from './components/Sidebar';
import { SessionPromptDialog } from './components/SystemPrompt';
import { Button, Spinner } from './components/ui';
import { onThisMachine } from './api';
import { useStore } from './store';

export function App() {
  const ready = useStore((s) => s.ready);
  const problem = useStore((s) => s.problem);
  const view = useStore((s) => s.view);
  const disk = useStore((s) => s.disk);
  const offline = useStore((s) => s.offline);
  const sideOpen = useStore((s) => s.sideOpen);
  const computer = useStore((s) => s.computers?.name);
  const setSideOpen = useStore((s) => s.setSideOpen);
  const card = useStore((s) => (s.view.kind === 'feature' ? [...s.cards, ...s.runCards].find((c) => c.id === (s.view as { card: number }).card) : undefined));

  if (problem) {
    return (
      <div className="splash">
        <TriangleAlert size={28} className="tone-red" />
        <h1>{onThisMachine() ? 'Arbor could not start' : 'Not connected'}</h1>
        <p>{problem}</p>
        {/* A phone that came here from another computer's menu can go back to it. */}
        {!onThisMachine() && history.length > 1 && <Button onClick={() => history.back()}>Back</Button>}
      </div>
    );
  }
  if (!ready) {
    return (
      <div className="splash">
        <Spinner size={22} />
      </div>
    );
  }
  return (
    <div className={`app ${sideOpen ? 'is-side-open' : ''}`}>
      <Sidebar />
      {/* On a phone the sidebar is a drawer, and this is what is behind it while it is out. */}
      <div className="side-scrim" onClick={() => setSideOpen(false)} />
      <main className="main">
        {/* Only a narrow screen shows this bar: it is the way to the sidebar there. */}
        <header className="topbar">
          <button type="button" className="icon-btn" aria-label="Menu" onClick={() => setSideOpen(true)}>
            <Menu size={18} />
          </button>
          <span>Arbor</span>
          {computer && <span className="topbar-where">{computer}</span>}
        </header>
        {offline && (
          <div className="disk-low" role="status">
            <Spinner size={13} />
            <span>The connection to Arbor was lost. Trying again…</span>
          </div>
        )}
        {disk.low && (
          <div className="disk-low" role="alert">
            <TriangleAlert size={14} />
            <span>
              The disk is almost full{disk.free_bytes !== null && `: ${(disk.free_bytes / 1024 ** 3).toFixed(1)} GB left`}. Agents and Arbor itself fail in odd ways without room to write. Free some space before starting more work.
            </span>
          </div>
        )}
        {view.kind === 'feature' && card ? <Feature key={card.id} card={card} /> : view.kind === 'chat' ? <Chat card={view.card} /> : view.kind === 'schedules' ? <Schedules /> : view.kind === 'archive' ? <Archive card={view.card} /> : view.kind === 'spend' ? <Spend /> : view.kind === 'agents' ? <Agents /> : view.kind === 'workflows' ? <Workflows /> : view.kind === 'workflow' ? <WorkflowEditor key={view.id ?? 'new'} id={view.id} from={view.from} /> : <Board />}
      </main>
      <NewFeatureDialog />
      <AccountsDialog />
      <SessionPromptDialog />
      <ServersDialog />
      <LocalModelsDialog />
      <PhoneDialog />
      <DictationSetup />
      <DictationSettings />
      <DictationKeys />
      <DocumentViewer />
      <ConfirmDialog />
      <Toasts />
    </div>
  );
}
