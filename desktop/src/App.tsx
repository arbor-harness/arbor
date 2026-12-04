import { TriangleAlert } from 'lucide-react';
import { AccountsDialog } from './components/Accounts';
import { Agents } from './components/Agents';
import { WorkflowEditor, Workflows } from './components/Workflows';
import { Board } from './components/Board';
import { ConfirmDialog, Toasts } from './components/Dialogs';
import { DocumentViewer } from './components/Document';
import { DictationKeys, DictationSettings, DictationSetup } from './components/Dictation';
import { Feature } from './components/Feature';
import { LocalModelsDialog } from './components/LocalModels';
import { NewFeatureDialog } from './components/NewFeature';
import { Schedules } from './components/Schedules';
import { ServersDialog } from './components/Servers';
import { Sidebar } from './components/Sidebar';
import { SessionPromptDialog } from './components/SystemPrompt';
import { Spinner } from './components/ui';
import { useStore } from './store';

export function App() {
  const ready = useStore((s) => s.ready);
  const problem = useStore((s) => s.problem);
  const view = useStore((s) => s.view);
  const disk = useStore((s) => s.disk);
  const card = useStore((s) => (s.view.kind === 'feature' ? [...s.cards, ...s.runCards].find((c) => c.id === (s.view as { card: number }).card) : undefined));

  if (problem) {
    return (
      <div className="splash">
        <TriangleAlert size={28} className="tone-red" />
        <h1>Arbor could not start</h1>
        <p>{problem}</p>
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
    <div className="app">
      <Sidebar />
      <main className="main">
        {disk.low && (
          <div className="disk-low" role="alert">
            <TriangleAlert size={14} />
            <span>
              The disk is almost full{disk.free_bytes !== null && `: ${(disk.free_bytes / 1024 ** 3).toFixed(1)} GB left`}. Agents and Arbor itself fail in odd ways without room to write. Free some space before starting more work.
            </span>
          </div>
        )}
        {view.kind === 'feature' && card ? <Feature key={card.id} card={card} /> : view.kind === 'schedules' ? <Schedules /> : view.kind === 'agents' ? <Agents /> : view.kind === 'workflows' ? <Workflows /> : view.kind === 'workflow' ? <WorkflowEditor key={view.id ?? 'new'} id={view.id} from={view.from} /> : <Board />}
      </main>
      <NewFeatureDialog />
      <AccountsDialog />
      <SessionPromptDialog />
      <ServersDialog />
      <LocalModelsDialog />
      <DictationSetup />
      <DictationSettings />
      <DictationKeys />
      <DocumentViewer />
      <ConfirmDialog />
      <Toasts />
    </div>
  );
}
