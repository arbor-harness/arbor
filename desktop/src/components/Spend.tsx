// What a feature's agents used: how much, on which model, and how much of it was the cache.
//
// Read from the logs Claude Code and Antigravity (Gemini) keep of every request, where there
// are any: the architect's and each worker's apart, with what was read fresh, written to the
// cache, read back from it and written out. Where there is no log, only a total is known, and
// it is shown as one.

import { useCallback, useEffect, useMemo, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import { count, shortModel } from '../format';
import { useStore } from '../store';
import type { Card, FeatureSpend, SpendLine } from '../types';
import { Button, Spinner } from './ui';

/** How often what is on show is read again, while it is on show. */
const EVERY = 20_000;

const NOT_SPLIT = 'Only a total is known for this one: its provider keeps no log that tells fresh from cached.';
const AT_LIST = 'At Anthropic’s API list prices. On a subscription nothing is billed per token: this is how fast the work uses the limits up. A dash where a model’s prices are not known, as for Gemini’s own models.';

function tokens(line: SpendLine): number {
  return line.input + line.cache_write + line.cache_read + line.output + line.unsplit;
}

function dollars(cost: number | null): string {
  if (cost === null) return '–';
  return cost > 0 && cost < 0.01 ? '<$0.01' : `$${cost.toFixed(2)}`;
}

function share(part: number, whole: number): string {
  return whole > 0 ? `${Math.round((part / whole) * 100)}%` : '–';
}

interface Sum {
  requests: number;
  input: number;
  cache_write: number;
  cache_read: number;
  output: number;
  unsplit: number;
  cost: number | null;
}

function sum(lines: SpendLine[]): Sum {
  const all: Sum = { requests: 0, input: 0, cache_write: 0, cache_read: 0, output: 0, unsplit: 0, cost: null };
  for (const line of lines) {
    all.requests += line.requests;
    all.input += line.input;
    all.cache_write += line.cache_write;
    all.cache_read += line.cache_read;
    all.output += line.output;
    all.unsplit += line.unsplit;
    if (line.cost_usd !== null) all.cost = (all.cost ?? 0) + line.cost_usd;
  }
  return all;
}

function all(of: Sum): number {
  return of.input + of.cache_write + of.cache_read + of.output + of.unsplit;
}

/** What was used, read now and again every little while, and at once when asked. */
function useSpend(card: number | null): { spend: FeatureSpend[] | null; failed: string | null; reading: boolean; again: () => void } {
  const backend = useStore((s) => s.backend);
  const [spend, setSpend] = useState<FeatureSpend[] | null>(null);
  const [failed, setFailed] = useState<string | null>(null);
  const [reading, setReading] = useState(false);
  const [asked, setAsked] = useState(0);
  useEffect(() => {
    if (!backend) return;
    let live = true;
    const read = () => {
      setReading(true);
      backend
        .readSpend(card)
        .then((read) => {
          if (!live) return;
          setSpend(read);
          setFailed(null);
        })
        .catch((error) => live && setFailed(String(error)))
        .finally(() => live && setReading(false));
    };
    read();
    const timer = setInterval(read, EVERY);
    return () => {
      live = false;
      clearInterval(timer);
    };
  }, [backend, card, asked]);
  const again = useCallback(() => setAsked((n) => n + 1), []);
  return { spend, failed, reading, again };
}

/** The four kinds of token as one bar, each its share of the whole. */
function Bar({ of, whole }: { of: Sum; whole: number }) {
  const parts: [string, number, string][] = [
    ['read back from the cache', of.cache_read, 'spend-read'],
    ['written to the cache', of.cache_write, 'spend-write'],
    ['read fresh', of.input, 'spend-fresh'],
    ['written out', of.output, 'spend-out'],
    ['not split', of.unsplit, 'spend-unsplit'],
  ];
  return (
    <div className="spend-bar" style={{ width: `${whole > 0 ? Math.max((all(of) / whole) * 100, 1) : 0}%` }}>
      {parts
        .filter(([, n]) => n > 0)
        .map(([name, n, kind]) => (
          <span key={kind} className={kind} style={{ flexGrow: n }} title={`${count(n)} ${name}`} />
        ))}
    </div>
  );
}

function Numbers({ of }: { of: Sum }) {
  // A line that is only a total has nothing to put under the four headings.
  const split = of.input + of.cache_write + of.cache_read > 0 || of.unsplit === 0;
  return (
    <>
      <td className="num">{of.requests > 0 ? of.requests.toLocaleString() : '–'}</td>
      {split ? (
        <>
          <td className="num">{count(of.input)}</td>
          <td className="num">{count(of.cache_write)}</td>
          <td className="num">{count(of.cache_read)}</td>
        </>
      ) : (
        <td className="num spend-total" colSpan={3} title={NOT_SPLIT}>
          {count(of.unsplit)} in all, not split
        </td>
      )}
      <td className="num">{split || of.output > 0 ? count(of.output) : '–'}</td>
      <td className="num" title={AT_LIST}>
        {dollars(of.cost)}
      </td>
    </>
  );
}

function Heads({ first }: { first: string }) {
  return (
    <thead>
      <tr>
        <th>{first}</th>
        <th>Model</th>
        <th className="num">Requests</th>
        <th className="num" title="Tokens read that were not in the cache">
          Fresh input
        </th>
        <th className="num" title="Tokens read and written to the cache, which costs more than reading fresh">
          Cache write
        </th>
        <th className="num" title="Tokens read back from the cache, at a fraction of the price of fresh ones. The whole conversation is read again on every request, so this is most of a long session.">
          Cache read
        </th>
        <th className="num">Output</th>
        <th className="num" title={AT_LIST}>
          Cost
        </th>
      </tr>
    </thead>
  );
}

function Legend() {
  return (
    <p className="spend-legend">
      <span className="spend-key spend-read" /> Cache read
      <span className="spend-key spend-write" /> Cache write
      <span className="spend-key spend-fresh" /> Fresh input
      <span className="spend-key spend-out" /> Output
    </p>
  );
}

/** One feature's lines: by model, architect against workers, then every agent. */
function Lines({ lines }: { lines: SpendLine[] }) {
  const total = sum(lines);
  const models = useMemo(() => {
    const by = new Map<string, SpendLine[]>();
    for (const line of lines) by.set(line.model ?? '', [...(by.get(line.model ?? '') ?? []), line]);
    return [...by.entries()].map(([model, of]) => ({ model, of: sum(of) })).sort((a, b) => (b.of.cost ?? 0) - (a.of.cost ?? 0) || all(b.of) - all(a.of));
  }, [lines]);
  const architect = sum(lines.filter((line) => line.agent === null));
  const workers = sum(lines.filter((line) => line.agent !== null));
  const workerCount = new Set(lines.filter((line) => line.agent !== null).map((line) => line.agent)).size;
  const sorted = [...lines].sort((a, b) => Number(a.agent !== null) - Number(b.agent !== null) || (b.cost_usd ?? 0) - (a.cost_usd ?? 0) || tokens(b) - tokens(a));
  const whole = Math.max(...models.map(({ of }) => all(of)), 0);
  const sides = Math.max(all(architect), all(workers));
  return (
    <>
      <div className="spend-figures">
        <div>
          <span className="spend-figure" title={AT_LIST}>
            {dollars(total.cost)}
          </span>
          <span className="spend-label">at API list prices</span>
        </div>
        <div>
          <span className="spend-figure">{count(all(total))}</span>
          <span className="spend-label">tokens in all</span>
        </div>
        <div>
          <span className="spend-figure">{share(total.cache_read, all(total))}</span>
          <span className="spend-label">of them read back from the cache</span>
        </div>
        <div>
          <span className="spend-figure">{share(workers.cost ?? 0, total.cost ?? 0)}</span>
          <span className="spend-label">
            of the cost was {workerCount === 1 ? 'the one worker' : `the ${workerCount} workers`}
          </span>
        </div>
      </div>

      <h3 className="spend-head">By model</h3>
      <table className="spend-table">
        <Heads first="" />
        <tbody>
          {models.map(({ model, of }) => (
            <tr key={model}>
              <td className="spend-bar-cell">
                <Bar of={of} whole={whole} />
              </td>
              <td className="mono">{shortModel(model) ?? 'not known'}</td>
              <Numbers of={of} />
            </tr>
          ))}
        </tbody>
      </table>
      <Legend />

      <h3 className="spend-head">Architect and workers</h3>
      <table className="spend-table">
        <Heads first="" />
        <tbody>
          {(
            [
              ['Architect', architect],
              [workerCount === 1 ? '1 worker' : `${workerCount} workers`, workers],
            ] as const
          ).map(([name, of]) => (
            <tr key={name}>
              <td className="spend-bar-cell">
                <Bar of={of} whole={sides} />
              </td>
              <td>{name}</td>
              <Numbers of={of} />
            </tr>
          ))}
        </tbody>
      </table>

      <h3 className="spend-head">Every agent</h3>
      <table className="spend-table">
        <Heads first="Agent" />
        <tbody>
          {sorted.map((line, at) => (
            <tr key={`${line.agent ?? ''}-${line.model ?? ''}-${at}`}>
              <td className="spend-name" title={line.name}>
                {line.name || 'Worker'}
              </td>
              <td className="mono">{shortModel(line.model) ?? 'not known'}</td>
              <Numbers of={sum([line])} />
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

/** A feature's spend, in a tab of its page. */
export function SpendTab({ card }: { card: Card }) {
  const { spend, failed, reading, again } = useSpend(card.id);
  const lines = spend?.[0]?.lines;
  return (
    <div className="spend-tab">
      <div className="spend-column">
        <div className="spend-top">
          <p className="spend-about">What this feature’s agents have used so far: on which model, by whom, and how much of it was the cache.</p>
          <Button icon={reading ? <Spinner size={13} /> : <RefreshCw size={13} />} onClick={again} disabled={reading}>
            Read again
          </Button>
        </div>
        {failed && <p className="spend-empty">This could not be read: {failed}</p>}
        {!failed && !lines && <Spinner size={16} />}
        {lines && lines.length === 0 && <p className="spend-empty">Nothing yet. What the agents use shows here once they have answered.</p>}
        {lines && lines.length > 0 && <Lines lines={lines} />}
      </div>
    </div>
  );
}

/** Every feature's spend, the costliest first. */
export function Spend() {
  const { spend, failed, reading, again } = useSpend(null);
  const cards = useStore((s) => s.cards);
  const archived = useStore((s) => s.archived);
  const chats = useStore((s) => s.chats);
  const runCards = useStore((s) => s.runCards);
  const open = useStore((s) => s.open);
  const rows = useMemo(() => {
    const known = new Map<number, { card: Card; where: 'board' | 'archive' | 'chat' | 'run' }>();
    for (const card of cards) known.set(card.id, { card, where: 'board' });
    for (const card of archived) known.set(card.id, { card, where: 'archive' });
    for (const card of chats) known.set(card.id, { card, where: 'chat' });
    for (const card of runCards) known.set(card.id, { card, where: 'run' });
    return (spend ?? [])
      .filter((feature) => feature.lines.length > 0)
      .map((feature) => {
        const workers = feature.lines.filter((line) => line.agent !== null);
        return {
          id: feature.card,
          of: known.get(feature.card),
          total: sum(feature.lines),
          workers: sum(workers),
          workerCount: new Set(workers.map((line) => line.agent)).size,
          models: [...new Set(feature.lines.map((line) => shortModel(line.model)).filter((model): model is string => model !== null))],
        };
      })
      .sort((a, b) => (b.total.cost ?? 0) - (a.total.cost ?? 0) || all(b.total) - all(a.total));
  }, [spend, cards, archived, chats, runCards]);
  const total = useMemo(() => sum((spend ?? []).flatMap((feature) => feature.lines)), [spend]);
  const workers = useMemo(() => sum((spend ?? []).flatMap((feature) => feature.lines).filter((line) => line.agent !== null)), [spend]);
  const whole = Math.max(...rows.map((row) => all(row.total)), 0);
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Spend</h1>
          <p className="page-sub">What every feature’s agents used, the costliest first: how much, on which models, how much of it was the cache, and how much the workers took off the architect.</p>
        </div>
        <Button icon={reading ? <Spinner size={13} /> : <RefreshCw size={13} />} onClick={again} disabled={reading}>
          Read again
        </Button>
      </header>
      <div className="spend-all">
        {failed && <p className="spend-empty">This could not be read: {failed}</p>}
        {!failed && !spend && <Spinner size={16} />}
        {spend && rows.length === 0 && <p className="spend-empty">Nothing yet. What agents use shows here once they have answered.</p>}
        {rows.length > 0 && (
          <>
            <div className="spend-figures">
              <div>
                <span className="spend-figure" title={AT_LIST}>
                  {dollars(total.cost)}
                </span>
                <span className="spend-label">at API list prices, over {rows.length} features</span>
              </div>
              <div>
                <span className="spend-figure">{count(all(total))}</span>
                <span className="spend-label">tokens in all</span>
              </div>
              <div>
                <span className="spend-figure">{share(total.cache_read, all(total))}</span>
                <span className="spend-label">of them read back from the cache</span>
              </div>
              <div>
                <span className="spend-figure">{share(workers.cost ?? 0, total.cost ?? 0)}</span>
                <span className="spend-label">of the cost was workers</span>
              </div>
            </div>
            <table className="spend-table spend-features">
              <thead>
                <tr>
                  <th>Feature</th>
                  <th />
                  <th>Models</th>
                  <th className="num" title="How many workers the architect handed work to, and their share of the cost">
                    Workers
                  </th>
                  <th className="num">Fresh input</th>
                  <th className="num">Cache write</th>
                  <th className="num">Cache read</th>
                  <th className="num">Output</th>
                  <th className="num" title={AT_LIST}>
                    Cost
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => {
                  const where = row.of?.where;
                  const go = where === 'board' ? () => open({ kind: 'feature', card: row.id }) : where === 'archive' ? () => open({ kind: 'archive', card: row.id }) : where === 'chat' ? () => open({ kind: 'chat', card: row.id }) : undefined;
                  const split = row.total.unsplit === 0 || row.total.cache_read > 0;
                  return (
                    <tr key={row.id} className={go ? 'is-link' : ''} onClick={go}>
                      <td title={row.of?.card.title}>
                        <span className="spend-title">
                          <span>{row.of?.card.title ?? `Feature ${row.id}, since removed`}</span>
                          {where && where !== 'board' && <span className="spend-where">{where === 'archive' ? 'archived' : where === 'chat' ? 'chat' : 'schedule'}</span>}
                        </span>
                      </td>
                      <td className="spend-bar-cell">
                        <Bar of={row.total} whole={whole} />
                      </td>
                      <td className="mono spend-models">{row.models.join(', ') || 'not known'}</td>
                      <td className="num">{row.workerCount > 0 ? `${row.workerCount} · ${share(row.workers.cost ?? 0, row.total.cost ?? 0)}` : '–'}</td>
                      {split ? (
                        <>
                          <td className="num">{count(row.total.input)}</td>
                          <td className="num">{count(row.total.cache_write)}</td>
                          <td className="num">{count(row.total.cache_read)}</td>
                        </>
                      ) : (
                        <td className="num spend-total" colSpan={3} title={NOT_SPLIT}>
                          {count(row.total.unsplit)} in all, not split
                        </td>
                      )}
                      <td className="num">{count(row.total.output)}</td>
                      <td className="num">{dollars(row.total.cost)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            <Legend />
          </>
        )}
      </div>
    </div>
  );
}
