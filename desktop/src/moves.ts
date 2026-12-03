// When a card got where it is: its trail across the board's columns.

import { useEffect, useState } from 'react';
import { ago, span, when } from './format';
import { COLUMNS, type Card, type Move } from './types';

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

/** When a card arrived in the column it is in. Zero for a card made before moves were kept. */
export function arrivedAt(card: Card): number {
  return card.moves[card.moves.length - 1]?.at_ms ?? 0;
}

/** Cards in the order a column shows them: the one that arrived last on top, the oldest at the
 * bottom. Cards with no moves kept go last, in the order they were in. */
export function newestFirst(cards: Card[]): Card[] {
  return [...cards].sort((a, b) => arrivedAt(b) - arrivedAt(a));
}

/** How long a card's work took, from when it first left the backlog: until now for one still in
 * progress, until it got where it is for one in review or done. Null for a card in the backlog,
 * and for one that was never worked on before it got where it is. */
export function timeTaken(card: Card, now: number): number | null {
  if (card.column === 'backlog') return null;
  const started = card.moves.find((move) => move.column !== 'backlog');
  const last = card.moves[card.moves.length - 1];
  if (!started) return null;
  if (card.column === 'in_progress') return Math.max(now - started.at_ms, 0);
  return started === last ? null : last.at_ms - started.at_ms;
}

/** A card's time taken in words: "Took 2h 15m", or "45m so far" while it is in progress. */
export function takenLabel(card: Card, ms: number): string {
  return card.column === 'in_progress' ? `${span(ms)} so far` : `Took ${span(ms)}`;
}

/** What a card's time taken measures, for a tooltip. */
export function takenTitle(card: Card, ms: number): string {
  const from = 'from when it was started';
  if (card.column === 'in_progress') return `In progress for ${span(ms)}, ${from}`;
  return `Took ${span(ms)}, ${from} to when it was ${card.column === 'done' ? 'done' : 'ready for review'}`;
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
