import { Menu, TriangleAlert } from 'lucide-react';
import { useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent } from 'react';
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
import { Watches } from './components/Watches';
import { ServersDialog } from './components/Servers';
import { Settings } from './components/Settings';
import { Sidebar } from './components/Sidebar';
import { SessionPromptDialog } from './components/SystemPrompt';
import { Button, Spinner } from './components/ui';
import { onThisMachine } from './api';
import { useStore } from './store';

/** Where the sidebar's width is kept from one start of Arbor to the next. */
const SIDE_WIDTH = 'arbor.sideWidth';
/** How wide the sidebar is until it is dragged. The same number is in styles.css. */
const SIDE_DEFAULT = 244;
const SIDE_MIN = 190;
const SIDE_MAX = 560;

function rememberedSideWidth(): number | null {
  try {
    const kept = Number(localStorage.getItem(SIDE_WIDTH));
    return Number.isFinite(kept) && kept > 0 ? Math.min(SIDE_MAX, Math.max(SIDE_MIN, kept)) : null;
  } catch {
    return null;
  }
}

function rememberSideWidth(width: number | null): void {
  try {
    if (width === null) localStorage.removeItem(SIDE_WIDTH);
    else localStorage.setItem(SIDE_WIDTH, String(Math.round(width)));
  } catch {
    // Nowhere to keep it: the sidebar is its usual width again next time.
  }
}

/** The sidebar's width, set by dragging its right edge and kept. Null until it is dragged. */
function useSideWidth() {
  const [width, setWidth] = useState<number | null>(rememberedSideWidth);
  /** No wider than half the window, so the page beside it always has room. */
  const fit = (wanted: number) => Math.round(Math.min(SIDE_MAX, Math.max(SIDE_MIN, Math.min(wanted, window.innerWidth / 2))));
  const start = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.button !== 0) return;
    event.preventDefault();
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    // The sidebar starts at the window's left edge, so its width is where the pointer is, less
    // how far into the handle the pointer took hold.
    const grip = event.clientX - handle.getBoundingClientRect().left - handle.offsetWidth / 2;
    let now = width;
    const move = (e: PointerEvent) => {
      now = fit(e.clientX - grip);
      setWidth(now);
    };
    const end = () => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', end);
      handle.removeEventListener('pointercancel', end);
      document.body.classList.remove('is-resizing-side');
      if (now !== null) rememberSideWidth(now);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
    document.body.classList.add('is-resizing-side');
  };
  const reset = () => {
    setWidth(null);
    rememberSideWidth(null);
  };
  const key = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowLeft' && event.key !== 'ArrowRight') return;
    event.preventDefault();
    const next = fit((width ?? SIDE_DEFAULT) + (event.key === 'ArrowLeft' ? -16 : 16));
    setWidth(next);
    rememberSideWidth(next);
  };
  return { width, start, reset, key };
}

export function App() {
  const side = useSideWidth();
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
    <div className={`app ${sideOpen ? 'is-side-open' : ''}`} style={side.width === null ? undefined : ({ '--side-width': `${side.width}px` } as CSSProperties)}>
      <Sidebar />
      {/* The sidebar's right edge, dragged to make it wider or narrower. */}
      <div
        className="side-resizer"
        role="separator"
        aria-orientation="vertical"
        aria-label="Sidebar width"
        aria-valuemin={SIDE_MIN}
        aria-valuemax={SIDE_MAX}
        aria-valuenow={side.width ?? SIDE_DEFAULT}
        tabIndex={0}
        title="Drag to change the sidebar's width. Double-click to set it back."
        onPointerDown={side.start}
        onDoubleClick={side.reset}
        onKeyDown={side.key}
      />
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
        {view.kind === 'feature' && card ? <Feature key={card.id} card={card} /> : view.kind === 'chat' ? <Chat card={view.card} /> : view.kind === 'schedules' ? <Schedules /> : view.kind === 'watches' ? <Watches /> : view.kind === 'archive' ? <Archive card={view.card} /> : view.kind === 'spend' ? <Spend /> : view.kind === 'settings' ? <Settings /> : view.kind === 'agents' ? <Agents /> : view.kind === 'workflows' ? <Workflows /> : view.kind === 'workflow' ? <WorkflowEditor key={view.id ?? 'new'} id={view.id} from={view.from} /> : <Board />}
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
