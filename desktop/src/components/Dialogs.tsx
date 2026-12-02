import { X } from 'lucide-react';
import { type ReactNode, useEffect, useRef, useState } from 'react';
import { skipFromNowOn, useStore } from '../store';
import { Button } from './ui';

/** The dialogs on screen, the newest last. Esc closes only that one. */
const onScreen: symbol[] = [];

export function Modal({ title, onClose, children, footer, wide, className = '' }: { title: string; onClose: () => void; children: ReactNode; footer: ReactNode; wide?: boolean; className?: string }) {
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    const me = Symbol(title);
    onScreen.push(me);
    const onKey = (event: KeyboardEvent) => {
      if (event.key !== 'Escape' || onScreen[onScreen.length - 1] !== me) return;
      // One press closes one dialog: the one beneath must not hear it too.
      event.stopImmediatePropagation();
      close.current();
    };
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('keydown', onKey);
      onScreen.splice(onScreen.indexOf(me), 1);
    };
  }, [title]);
  return (
    <div className="scrim" onMouseDown={(event) => event.target === event.currentTarget && onClose()}>
      <div className={`modal ${wide ? 'modal-wide' : ''} ${className}`} role="dialog" aria-modal="true" aria-label={title}>
        <header className="modal-head">
          <h2>{title}</h2>
          <button type="button" className="icon-btn" onClick={onClose} aria-label="Close">
            <X size={16} />
          </button>
        </header>
        <div className="modal-body">{children}</div>
        <footer className="modal-foot">{footer}</footer>
      </div>
    </div>
  );
}

/** "Are you sure?", for the few things that stop agents or cannot be undone. */
export function ConfirmDialog() {
  const confirm = useStore((s) => s.confirm);
  const ask = useStore((s) => s.ask);
  const [dontAsk, setDontAsk] = useState(false);
  // Each question starts unticked.
  useEffect(() => setDontAsk(false), [confirm]);
  if (!confirm) return null;
  const close = () => ask(null);
  return (
    <Modal
      title={confirm.title}
      onClose={close}
      footer={
        <>
          <Button onClick={close}>Cancel</Button>
          <Button
            variant={confirm.danger ? 'danger' : 'primary'}
            autoFocus
            onClick={() => {
              if (confirm.skippable && dontAsk) skipFromNowOn(confirm.skippable);
              confirm.run();
              close();
            }}
          >
            {confirm.action}
          </Button>
        </>
      }
    >
      <p className="modal-text">{confirm.body}</p>
      {confirm.skippable && (
        <label className="check">
          <input type="checkbox" checked={dontAsk} onChange={(e) => setDontAsk(e.target.checked)} />
          <span>Don't ask again</span>
        </label>
      )}
    </Modal>
  );
}

export function Toasts() {
  const toasts = useStore((s) => s.toasts);
  const dismiss = useStore((s) => s.dismissToast);
  return (
    <div className="toasts">
      {toasts.map((toast) => (
        <div key={toast.id} className={`toast toast-${toast.level}`} role="status">
          <span>{toast.text}</span>
          <button type="button" className="icon-btn" onClick={() => dismiss(toast.id)} aria-label="Dismiss">
            <X size={14} />
          </button>
        </div>
      ))}
    </div>
  );
}
