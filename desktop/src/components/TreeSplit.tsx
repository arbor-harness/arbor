// The line between a feature's tree and what is under it, dragged to give one of them more of
// the page and the other less.

import { useRef, useState, type CSSProperties, type KeyboardEvent as ReactKeyboardEvent, type PointerEvent as ReactPointerEvent, type RefObject } from 'react';

/** The least the tree is ever given, in pixels: enough to see that it is there and pick an agent. */
const TREE_MIN = 72;
/** The least left under the tree, so the message box never goes off the page. */
const BELOW_MIN = 180;

function remembered(key: string): number | null {
  try {
    const kept = Number(localStorage.getItem(key));
    return Number.isFinite(kept) && kept > 0 && kept < 1 ? kept : null;
  } catch {
    return null;
  }
}

function remember(key: string, share: number | null): void {
  try {
    if (share === null) localStorage.removeItem(key);
    else localStorage.setItem(key, share.toFixed(4));
  } catch {
    // Nowhere to keep it: the tree is its usual height again next time.
  }
}

export interface TreeSplit {
  /** Goes on the box that holds the tree, the splitter and what is under them. */
  body: RefObject<HTMLDivElement | null>;
  /** That box's rows, once the line has been dragged. */
  style: CSSProperties | undefined;
  /** The tree's part of the height, from 0 to 1. */
  share: number;
  start: (event: ReactPointerEvent<HTMLDivElement>) => void;
  reset: () => void;
  key: (event: ReactKeyboardEvent<HTMLDivElement>) => void;
}

/**
 * How much of a feature's page its tree takes, set by dragging the line under it and kept from
 * one start of Arbor to the next under `key`. It is kept as a part of the height and not as
 * pixels, so it still suits the window after the window changes size. Until the line is dragged
 * the tree has its usual part, `usual`, which the stylesheet gives it.
 */
export function useTreeSplit(key: string, usual: number): TreeSplit {
  const body = useRef<HTMLDivElement>(null);
  const [share, setShare] = useState<number | null>(() => remembered(key));

  /** The nearest part to `wanted` that leaves both the tree and what is under it their least. */
  const fit = (wanted: number): number => {
    const height = body.current?.getBoundingClientRect().height ?? 0;
    if (height <= 0) return Math.min(0.9, Math.max(0.05, wanted));
    const least = Math.min(TREE_MIN / height, 0.5);
    const most = Math.max(least, (height - BELOW_MIN) / height);
    return Math.min(most, Math.max(least, wanted));
  };

  const start = (event: ReactPointerEvent<HTMLDivElement>) => {
    const box = body.current;
    if (!box || event.button !== 0) return;
    event.preventDefault();
    const handle = event.currentTarget;
    handle.setPointerCapture(event.pointerId);
    // The line is where the pointer is, less how far from the line the pointer took hold.
    const grip = event.clientY - handle.getBoundingClientRect().top;
    let now = share;
    const move = (e: PointerEvent) => {
      const rect = box.getBoundingClientRect();
      if (rect.height <= 0) return;
      now = fit((e.clientY - grip - rect.top) / rect.height);
      setShare(now);
    };
    const end = () => {
      handle.removeEventListener('pointermove', move);
      handle.removeEventListener('pointerup', end);
      handle.removeEventListener('pointercancel', end);
      document.body.classList.remove('is-resizing-rows');
      if (now !== null) remember(key, now);
    };
    handle.addEventListener('pointermove', move);
    handle.addEventListener('pointerup', end);
    handle.addEventListener('pointercancel', end);
    document.body.classList.add('is-resizing-rows');
  };

  const reset = () => {
    setShare(null);
    remember(key, null);
  };

  const onKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    const next = fit((share ?? usual) + (event.key === 'ArrowUp' ? -0.03 : 0.03));
    setShare(next);
    remember(key, next);
  };

  return {
    body,
    // The tree keeps its least even when the window has since been made much shorter.
    style: share === null ? undefined : { gridTemplateRows: `minmax(${TREE_MIN}px, ${(share * 100).toFixed(2)}%) 0 minmax(0, 1fr)` },
    share: share ?? usual,
    start,
    reset,
    key: onKey,
  };
}

/** The line itself. It goes between the tree and what is under it. */
export function TreeSplitter({ split }: { split: TreeSplit }) {
  return (
    <div
      className="tree-splitter"
      role="separator"
      aria-orientation="horizontal"
      aria-label="Height of the tree"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(split.share * 100)}
      tabIndex={0}
      title="Drag to make the tree shorter or taller. Double-click to set it back."
      onPointerDown={split.start}
      onDoubleClick={split.reset}
      onKeyDown={split.key}
    />
  );
}
