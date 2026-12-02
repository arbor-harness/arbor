import { TriangleAlert } from 'lucide-react';
import { AccountsDialog } from './components/Accounts';
import { Agents } from './components/Agents';
import { Board } from './components/Board';
import { ConfirmDialog, Toasts } from './components/Dialogs';
import { DocumentViewer } from './components/Document';
import { DictationKeys, DictationSettings, DictationSetup } from './components/Dictation';
import { Feature } from './components/Feature';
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
  const card = useStore((s) => (s.view.kind === 'feature' ? s.cards.find((c) => c.id === (s.view as { card: number }).card) : undefined));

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
        {view.kind === 'feature' && card ? <Feature key={card.id} card={card} /> : view.kind === 'schedules' ? <Schedules /> : view.kind === 'agents' ? <Agents /> : <Board />}
      </main>
      <NewFeatureDialog />
      <AccountsDialog />
      <SessionPromptDialog />
      <ServersDialog />
      <DictationSetup />
      <DictationSettings />
      <DictationKeys />
      <DocumentViewer />
      <ConfirmDialog />
      <Toasts />
    </div>
  );
}
