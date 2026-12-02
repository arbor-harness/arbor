// When a card got where it is: its trail across the board's columns.

import { useEffect, useState } from 'react';
import { ago, when } from './format';
import { COLUMNS, type Move } from './types';

/** What a card arriving in a column did, in words: "Made", "Started", "Ready for review", "Done". */
export function moveVerb(move: Move, first: boolean): string {
  if (first && move.column === 'backlog') return 'Made';
  switch (move.column) {
    case 'backlog':
      return 'Back to backlog';
    case 'in_progress':
      return 'In progress';
    case 'review':
      return 'Ready for review';
    case 'done':
      return 'Done';
  }
}

/** Every move, newest first, one per line, for a tooltip. */
export function movesTitle(moves: Move[]): string {
  return moves
    .map((move, i) => `${moveVerb(move, i === 0)}: ${ago(move.at_ms)} (${when(move.at_ms)})`)
    .reverse()
    .join('\n');
}

export function columnLabel(move: Move): string {
  return COLUMNS.find((c) => c.id === move.column)?.label ?? move.column;
}

/** The current time, refreshed every `everyMs`, so that "5 min ago" keeps up. */
export function useNow(everyMs = 30_000): number {
  const [now, setNow] = useState(Date.now());
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), everyMs);
    return () => clearInterval(timer);
  }, [everyMs]);
  return now;
}
