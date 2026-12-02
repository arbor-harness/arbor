// What one agent has said and done, in the order it happened: the "terminal" of that agent.

import { ArrowDown, CalendarClock, Check, ChevronDown, ChevronRight, CircleDashed, MessageCircleQuestion, X } from 'lucide-react';
import { memo, useLayoutEffect, useRef, useState } from 'react';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { openExternal } from '../api';
import { count, duration } from '../format';
import type { Entry, ToolState } from '../types';
import { Spinner } from './ui';

/** Lines of a tool's output shown before the rest is folded away. */
const PREVIEW_LINES = 6;

export function Terminal({ entries, empty }: { entries: Entry[]; empty: string }) {
  const scroller = useRef<HTMLDivElement>(null);
  // Follow new output, until the reader scrolls up to look at something.
  const [following, setFollowing] = useState(true);

  useLayoutEffect(() => {
    const element = scroller.current;
    if (element && following) element.scrollTop = element.scrollHeight;
  }, [entries, following]);

  const onScroll = () => {
    const element = scroller.current;
    if (element) setFollowing(element.scrollHeight - element.scrollTop - element.clientHeight < 48);
  };

  return (
    <div className="terminal-wrap">
      <div className="terminal" ref={scroller} onScroll={onScroll}>
        {entries.length === 0 && <p className="terminal-empty">{empty}</p>}
        {entries.map((entry, index) => (
          // Entries are only ever appended or replaced in place, so the index is a stable key.
          <EntryView key={index} entry={entry} />
        ))}
      </div>
      {!following && (
        <button type="button" className="jump" onClick={() => setFollowing(true)}>
          <ArrowDown size={13} />
          Latest
        </button>
      )}
    </div>
  );
}

const EntryView = memo(function EntryView({ entry }: { entry: Entry }) {
  switch (entry.type) {
    case 'user':
      return (
        <div className="t-user">
          <span className="t-prompt">❯</span>
          <span>
            {entry.from === 'schedule' && (
              <span className="t-scheduled" title="Asked by a schedule, not typed by you">
                <CalendarClock size={11} />
                Scheduled
              </span>
            )}
            {entry.text}
          </span>
        </div>
      );
    case 'asked':
      return (
        <div className="t-asked">
          <div className="t-asked-head">
            <MessageCircleQuestion size={13} />
            <span>
              Asked by <strong>{entry.by}</strong>
            </span>
            <span className="t-asked-note">answered from a copy of this conversation, without interrupting it</span>
          </div>
          <div className="t-asked-question">{entry.question}</div>
          {entry.answer.status === 'pending' && (
            <div className="t-asked-pending">
              <Spinner size={11} />
              Answering…
            </div>
          )}
          {entry.answer.status === 'given' && (
            <div className="t-text t-asked-answer">
              <Markdown remarkPlugins={[remarkGfm]}>{entry.answer.text}</Markdown>
            </div>
          )}
          {entry.answer.status === 'failed' && <div className="t-notice t-error">No answer: {entry.answer.reason}</div>}
        </div>
      );
    case 'text':
      if (!entry.text.trim()) return null;
      if (entry.kind === 'reasoning') return <div className="t-reasoning">{entry.text}</div>;
      return (
        <div className={`t-text ${entry.streaming ? 'is-streaming' : ''}`}>
          <Markdown
            remarkPlugins={[remarkGfm]}
            components={{
              // A link must never navigate the app's own window away.
              a: ({ href, children }) => (
                <a
                  href={href}
                  onClick={(event) => {
                    event.preventDefault();
                    if (href) openExternal(href);
                  }}
                >
                  {children}
                </a>
              ),
            }}
          >
            {entry.text}
          </Markdown>
        </div>
      );
    case 'tool':
      return <ToolView name={entry.name} summary={entry.summary} state={entry.state} />;
    case 'notice':
      return <div className={`t-notice t-${entry.level}`}>{entry.text}</div>;
    case 'turn_end': {
      const { outcome } = entry;
      const parts = [
        outcome.status === 'completed' ? 'Done' : outcome.status === 'interrupted' ? 'Interrupted' : 'Failed',
        entry.duration_ms !== null ? duration(entry.duration_ms) : null,
        entry.input_tokens + entry.output_tokens > 0 ? `${count(entry.input_tokens)} tokens in, ${count(entry.output_tokens)} out` : null,
      ].filter(Boolean);
      return (
        <div className={`t-end t-end-${outcome.status}`}>
          <span>{parts.join(' · ')}</span>
        </div>
      );
    }
  }
});

function ToolView({ name, summary, state }: { name: string; summary: string; state: ToolState }) {
  const [open, setOpen] = useState(false);
  const output = state.status === 'done' ? state.output.replace(/\n+$/, '') : '';
  const lines = output ? output.split('\n') : [];
  const folded = lines.length > PREVIEW_LINES;
  const shown = open || !folded ? lines : lines.slice(0, PREVIEW_LINES);
  const failed = state.status === 'done' && state.is_error;

  return (
    <div className={`t-tool t-tool-${failed ? 'failed' : state.status}`}>
      <div className="t-tool-head">
        <span className="t-tool-mark">
          {state.status === 'running' && <Spinner size={11} />}
          {state.status === 'awaiting_approval' && <span className="dot dot-approval">!</span>}
          {state.status === 'done' && !failed && <Check size={12} strokeWidth={2.8} />}
          {failed && <X size={12} strokeWidth={2.8} />}
          {state.status === 'abandoned' && <CircleDashed size={12} />}
        </span>
        <span className="t-tool-name">{name}</span>
        <span className="t-tool-summary">{summary}</span>
      </div>
      {state.status === 'awaiting_approval' && <div className="t-tool-note">Waiting for your approval</div>}
      {state.status === 'abandoned' && <div className="t-tool-note">Stopped before it finished</div>}
      {lines.length > 0 && (
        <pre className="t-tool-output">
          {shown.join('\n')}
        </pre>
      )}
      {folded && (
        <button type="button" className="t-more" onClick={() => setOpen(!open)}>
          {open ? <ChevronDown size={12} /> : <ChevronRight size={12} />}
          {open ? 'Show less' : `Show ${lines.length - PREVIEW_LINES} more lines`}
        </button>
      )}
    </div>
  );
}
