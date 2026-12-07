// What a feature's agents used: how much, on which model, and how much of it was the cache.
//
// Read from the logs Claude Code and Antigravity (Gemini) keep of every request, where there
// are any: the architect's and each worker's apart, with what was read fresh, written to the
// cache, read back from it and written out. Where there is no log, only a total is known, and
// it is shown as one.

import { Fragment, useCallback, useEffect, useMemo, useState } from 'react';
import { RefreshCw } from 'lucide-react';
import { count, shortModel } from '../format';
import { useStore } from '../store';
import type { Card, FeatureSpend, SpendCosts, SpendLine } from '../types';
import { Button, Spinner } from './ui';

/** How often what is on show is read again, while it is on show. */
const EVERY = 20_000;

const NOT_SPLIT = 'Only a total is known for this one: its provider keeps no log that tells fresh from cached.';
const SAVED = 'What reading back from the cache saved over reading the same tokens fresh, less what writing them to the cache added. At API list prices, for the requests whose logs were read.';
const AT_LIST = 'At Anthropic’s API list prices. On a subscription nothing is billed per token: this is how fast the work uses the limits up. A dash where a model’s prices are not known, as for Gemini’s own models.';

function tokens(line: SpendLine): number {
  return line.input + line.cache_write + line.cache_read + line.output + line.unsplit;
}

function dollars(cost: number | null): string {
  if (cost === null) return '–';
  return cost > 0 && cost < 0.01 ? '<$0.01' : `$${cost.toLocaleString('en-US', { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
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
  /** The cost by its kinds and what the cache did to it, of the lines that say. */
  costs: SpendCosts | null;
}

function sum(lines: SpendLine[]): Sum {
  const all: Sum = { requests: 0, input: 0, cache_write: 0, cache_read: 0, output: 0, unsplit: 0, cost: null, costs: null };
  for (const line of lines) {
    all.requests += line.requests;
    all.input += line.input;
    all.cache_write += line.cache_write;
    all.cache_read += line.cache_read;
    all.output += line.output;
    all.unsplit += line.unsplit;
    if (line.cost_usd !== null) all.cost = (all.cost ?? 0) + line.cost_usd;
    if (line.costs) {
      const to = (all.costs ??= { input: 0, cache_write: 0, cache_read: 0, output: 0, saved_reading: 0, extra_writing: 0 });
      for (const kind of Object.keys(to) as (keyof SpendCosts)[]) to[kind] += line.costs[kind];
    }
  }
  return all;
}

function all(of: Sum): number {
  return of.input + of.cache_write + of.cache_read + of.output + of.unsplit;
}

/** How much of what was read came back from the cache, and not fresh or to be written to it. */
function fromCache(of: Sum): string {
  return share(of.cache_read, of.input + of.cache_write + of.cache_read);
}

/** What the cache saved in all: what reading from it saved, less what writing to it added. */
function saved(of: Sum): number | null {
  return of.costs ? of.costs.saved_reading - of.costs.extra_writing : null;
}

/** A saving, which is a loss where writing to the cache cost more than reading from it saved. */
function signed(amount: number | null): string {
  if (amount === null) return '–';
  return amount < 0 ? `−${dollars(-amount)}` : dollars(amount);
}

/** Lines added up by model, the costliest first. */
function byModel(lines: SpendLine[]): { model: string; of: Sum }[] {
  const by = new Map<string, SpendLine[]>();
  for (const line of lines) by.set(line.model ?? '', [...(by.get(line.model ?? '') ?? []), line]);
  return [...by.entries()].map(([model, of]) => ({ model, of: sum(of) })).sort((a, b) => (b.of.cost ?? 0) - (a.of.cost ?? 0) || all(b.of) - all(a.of));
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

/** The figure for what the cache saved, beside the others at the top. */
function SavedFigure({ of }: { of: Sum }) {
  const net = saved(of);
  if (net === null) return null;
  return (
    <div>
      <span className="spend-figure" title={SAVED}>
        {signed(net)}
      </span>
      <span className="spend-label">{net < 0 ? 'lost to the cache' : `saved by the cache, of ${dollars((of.cost ?? 0) + net)} without it`}</span>
    </div>
  );
}

function ByModel({ models }: { models: { model: string; of: Sum }[] }) {
  const whole = Math.max(...models.map(({ of }) => all(of)), 0);
  return (
    <>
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
    </>
  );
}

function CacheCells({ of }: { of: Sum }) {
  const net = saved(of);
  const costs = of.costs;
  const read = of.input + of.cache_write + of.cache_read;
  return (
    <>
      <td className="num">{read > 0 ? fromCache(of) : '–'}</td>
      <td className="num">{read > 0 ? count(of.cache_read) : '–'}</td>
      <td className="num">{dollars(costs ? costs.cache_read : null)}</td>
      <td className="num">{dollars(costs ? costs.saved_reading : null)}</td>
      <td className="num">{read > 0 ? count(of.cache_write) : '–'}</td>
      <td className="num">{dollars(costs ? costs.cache_write : null)}</td>
      <td className="num">{dollars(costs ? costs.extra_writing : null)}</td>
      <td className={`num ${net !== null && net < 0 ? 'spend-lost' : 'spend-saved'}`}>{signed(net)}</td>
      <td className="num">{costs ? dollars((of.cost ?? 0) + (net ?? 0)) : '–'}</td>
    </>
  );
}

/** What the cache did, model by model: how much came from it, what that cost and saved. */
function Cache({ models, total }: { models: { model: string; of: Sum }[]; total: Sum }) {
  if (total.cache_read + total.cache_write === 0) return null;
  // A model whose provider says nothing of its cache has nothing to show here.
  models = models.filter(({ of }) => of.cache_read + of.cache_write > 0);
  return (
    <>
      <h3 className="spend-head">The cache</h3>
      <table className="spend-table">
        <thead>
          <tr>
            <th>Model</th>
            <th className="num" title="Of everything read, how much was read back from the cache. The rest was read fresh or written to the cache at full price or more.">
              From the cache
            </th>
            <th className="num">Read back</th>
            <th className="num" title="What reading those tokens back from the cache cost">
              Reading cost
            </th>
            <th className="num" title="How much less that was than reading the same tokens fresh">
              Reading saved
            </th>
            <th className="num">Written</th>
            <th className="num" title="What writing those tokens to the cache cost">
              Writing cost
            </th>
            <th className="num" title="How much more that was than reading the same tokens fresh: a quarter more to keep them five minutes, twice as much to keep them an hour">
              Writing added
            </th>
            <th className="num" title={SAVED}>
              Saved in all
            </th>
            <th className="num" title="What the same work would have cost with everything read fresh">
              Without the cache
            </th>
          </tr>
        </thead>
        <tbody>
          {models.map(({ model, of }) => (
            <tr key={model}>
              <td className="mono">{shortModel(model) ?? 'not known'}</td>
              <CacheCells of={of} />
            </tr>
          ))}
        </tbody>
        {models.length > 1 && (
          <tfoot>
            <tr>
              <td>All</td>
              <CacheCells of={total} />
            </tr>
          </tfoot>
        )}
      </table>
    </>
  );
}

/** One feature's lines: by model, architect against workers, then every agent. */
function Lines({ lines }: { lines: SpendLine[] }) {
  const total = sum(lines);
  const models = useMemo(() => byModel(lines), [lines]);
  const architect = sum(lines.filter((line) => line.agent === null));
  const workers = sum(lines.filter((line) => line.agent !== null));
  const workerCount = new Set(lines.filter((line) => line.agent !== null).map((line) => line.agent)).size;
  const sorted = [...lines].sort((a, b) => Number(a.agent !== null) - Number(b.agent !== null) || (b.cost_usd ?? 0) - (a.cost_usd ?? 0) || tokens(b) - tokens(a));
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
          <span className="spend-figure">{fromCache(total)}</span>
          <span className="spend-label">of what was read came from the cache</span>
        </div>
        <SavedFigure of={total} />
        <div>
          <span className="spend-figure">{share(workers.cost ?? 0, total.cost ?? 0)}</span>
          <span className="spend-label">
            of the cost was {workerCount === 1 ? 'the one worker' : `the ${workerCount} workers`}
          </span>
        </div>
      </div>

      <ByModel models={models} />
      <Cache models={models} total={total} />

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
          <p className="spend-about">What this feature’s agents have used so far: on which model and at what cost, by whom, how much of it came from the cache and what the cache saved.</p>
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
          models: byModel(feature.lines),
        };
      })
      .sort((a, b) => (b.total.cost ?? 0) - (a.total.cost ?? 0) || all(b.total) - all(a.total));
  }, [spend, cards, archived, chats, runCards]);
  const total = useMemo(() => sum((spend ?? []).flatMap((feature) => feature.lines)), [spend]);
  const models = useMemo(() => byModel((spend ?? []).flatMap((feature) => feature.lines)), [spend]);
  const workers = useMemo(() => sum((spend ?? []).flatMap((feature) => feature.lines).filter((line) => line.agent !== null)), [spend]);
  const whole = Math.max(...rows.map((row) => all(row.total)), 0);
  return (
    <div className="page">
      <header className="page-head">
        <div>
          <h1>Spend</h1>
          <p className="page-sub">What every feature’s agents used, the costliest first: how much on each model and what that would cost at API prices, how much of it came from the cache and what the cache saved, and how much the workers took off the architect.</p>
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
                <span className="spend-figure">{fromCache(total)}</span>
                <span className="spend-label">of what was read came from the cache</span>
              </div>
              <SavedFigure of={total} />
              <div>
                <span className="spend-figure">{share(workers.cost ?? 0, total.cost ?? 0)}</span>
                <span className="spend-label">of the cost was workers</span>
              </div>
            </div>
            <ByModel models={models} />
            <Cache models={models} total={total} />
            <h3 className="spend-head">By feature</h3>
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
                  <th className="num" title="Of everything read, how much was read back from the cache">
                    From the cache
                  </th>
                  <th className="num" title={SAVED}>
                    Cache saved
                  </th>
                  <th className="num" title={AT_LIST}>
                    Cost
                  </th>
                </tr>
              </thead>
              <tbody>
                {rows.map((row) => {
                  const where = row.of?.where;
                  const go = where === 'board' ? () => open({ kind: 'feature', card: row.id }) : where === 'archive' ? () => open({ kind: 'archive', card: row.id }) : where === 'chat' ? () => open({ kind: 'chat', card: row.id }) : undefined;
                  // A line for the feature, and under it one for each model where it used several.
                  const cells = (of: Sum) => {
                    const split = of.unsplit === 0 || of.cache_read > 0;
                    const net = saved(of);
                    return (
                      <>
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
                        <td className="num">{count(of.output)}</td>
                        <td className="num">{split ? fromCache(of) : '–'}</td>
                        <td className={`num ${net !== null && net < 0 ? 'spend-lost' : 'spend-saved'}`}>{signed(net)}</td>
                        <td className="num">{dollars(of.cost)}</td>
                      </>
                    );
                  };
                  const several = row.models.length > 1;
                  return (
                    <Fragment key={row.id}>
                      <tr className={`${go ? 'is-link' : ''} ${several ? 'has-models' : ''}`} onClick={go}>
                        <td title={row.of?.card.title}>
                          <span className="spend-title">
                            <span>{row.of?.card.title ?? `Feature ${row.id}, since removed`}</span>
                            {where && where !== 'board' && <span className="spend-where">{where === 'archive' ? 'archived' : where === 'chat' ? 'chat' : 'schedule'}</span>}
                          </span>
                        </td>
                        <td className="spend-bar-cell">
                          <Bar of={row.total} whole={whole} />
                        </td>
                        <td className="mono spend-models">{several ? `${row.models.length} models` : (shortModel(row.models[0]?.model) ?? 'not known')}</td>
                        <td className="num">{row.workerCount > 0 ? `${row.workerCount} · ${share(row.workers.cost ?? 0, row.total.cost ?? 0)}` : '–'}</td>
                        {cells(row.total)}
                      </tr>
                      {several &&
                        row.models.map(({ model, of }, at) => (
                          <tr key={model} className={`spend-of-model ${at === row.models.length - 1 ? 'is-last' : ''}`}>
                            <td />
                            <td className="spend-bar-cell">
                              <Bar of={of} whole={whole} />
                            </td>
                            <td className="mono spend-models">{shortModel(model) ?? 'not known'}</td>
                            <td className="num">{of.requests > 0 ? `${of.requests.toLocaleString()} requests` : ''}</td>
                            {cells(of)}
                          </tr>
                        ))}
                    </Fragment>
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
