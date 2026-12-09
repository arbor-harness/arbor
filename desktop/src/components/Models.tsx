// Choosing a model and an effort level for one agent, from what the provider's CLI offers.

import { useState } from 'react';
import { effortName, effortsFor, findModel, modelLine, namedModels, pinnedVersions, versionName } from '../models';
import { useStore } from '../store';
import { usableLocal } from '../team';
import type { ModelChoice } from '../types';

const OTHER = '\u0000other';

interface ModelPickerProps {
  /** What the feature's provider offers. Any other name its CLI accepts can be typed. */
  models: ModelChoice[];
  value: string | null;
  /** What choosing nothing means here: "Default (Opus 5.5)", "Same as architect". */
  unset: string;
  onChange(model: string | null): void;
  /** Leave out the line under the list that says what the chosen model is good for. */
  bare?: boolean;
  label?: string;
}

/** A list of the provider's models and exact versions, with room to type any other. */
export function ModelPicker({ models, value, unset, onChange, bare, label }: ModelPickerProps) {
  const named = namedModels(models);
  const pinned = pinnedVersions(models);
  const listed = value === null || named.some((model) => model.id === value) || pinned.includes(value);
  // Typing a name by hand: asked for, or the only way to show a name that is not on the list.
  const [typing, setTyping] = useState(false);
  const byHand = typing || !listed;
  const known = findModel(models, value);
  return (
    <>
      <select
        aria-label={label}
        value={byHand ? OTHER : (value ?? '')}
        onChange={(event) => {
          const picked = event.target.value;
          setTyping(picked === OTHER);
          if (picked !== OTHER) onChange(picked || null);
        }}
      >
        <option value="">{unset}</option>
        {named.length > 0 && (
          <optgroup label="Always the newest">
            {named.map((model) => (
              <option key={model.id} value={model.id}>
                {modelLine(model)}
              </option>
            ))}
          </optgroup>
        )}
        {pinned.length > 0 && (
          <optgroup label="Fixed version">
            {pinned.map((version) => (
              <option key={version} value={version}>
                {versionName(version)} ({version})
              </option>
            ))}
          </optgroup>
        )}
        <option value={OTHER}>Another model…</option>
      </select>
      {byHand && (
        <input
          className="mono"
          spellCheck={false}
          autoFocus={typing}
          aria-label="Model name"
          placeholder="The model's exact name"
          value={value ?? ''}
          onChange={(event) => onChange(event.target.value.trim() || null)}
        />
      )}
      {!bare && known?.note && <span className="field-hint">{known.note}</span>}
    </>
  );
}

interface EffortPickerProps {
  models: ModelChoice[];
  /** The agent's model, and the one it runs on when that is not set. */
  model: string | null;
  inherited?: ModelChoice;
  value: string | null;
  /** What choosing nothing means here: "Default", "Same as architect". */
  unset?: string;
  onChange(effort: string | null): void;
  label?: string;
}

/** How hard an agent thinks: the levels its model can be asked for. */
export function EffortPicker({ models, model, inherited, value, unset = 'Default', onChange, label }: EffortPickerProps) {
  const levels = effortsFor(models, model, inherited);
  const chosen = model ? findModel(models, model) : inherited;
  const usual = chosen?.default_effort;
  // A level kept from another model still shows, so that it can be seen and changed.
  const shown = value && !levels.includes(value) ? [...levels, value] : levels;
  if (shown.length === 0) {
    return (
      <select aria-label={label} disabled value="">
        <option value="">Not adjustable on this model</option>
      </select>
    );
  }
  return (
    <select aria-label={label} value={value ?? ''} onChange={(event) => onChange(event.target.value || null)}>
      <option value="">{usual ? `${unset} (${effortName(usual).toLowerCase()})` : unset}</option>
      {shown.map((level) => (
        <option key={level} value={level}>
          {effortName(level)}
        </option>
      ))}
    </select>
  );
}

interface LocalPickerProps {
  value: string | null;
  /** What choosing nothing means here, when it means something. */
  unset?: string;
  onChange(name: string | null): void;
  label?: string;
}

/** The local models that can lead a team. One chosen that cannot any more still shows, so that it can be seen and changed. */
export function LocalPicker({ value, unset, onChange, label }: LocalPickerProps) {
  const local = useStore((s) => s.local.models);
  const usable = usableLocal(local);
  const kept = value === null ? undefined : local.find((model) => model.name === value);
  return (
    <select aria-label={label} value={value ?? ''} onChange={(event) => onChange(event.target.value || null)}>
      {(unset !== undefined || value === null) && <option value="">{unset ?? 'Choose one'}</option>}
      {usable.map((model) => (
        <option key={model.id} value={model.name}>
          {model.name} ({model.model})
        </option>
      ))}
      {value !== null && !usable.some((model) => model.name === value) && (
        <option value={value}>
          {value}
          {kept ? (kept.enabled ? ' (not working)' : ' (switched off)') : ' (no longer set up)'}
        </option>
      )}
    </select>
  );
}

// No "none": some servers answer that by putting a model's thinking into its answer.
const LOCAL_EFFORTS = ['low', 'medium', 'high'];

interface LocalEffortPickerProps {
  /** The local model's name, whose own setting is what choosing nothing means. */
  model: string | null;
  value: string | null;
  onChange(effort: string | null): void;
  label?: string;
}

/** How hard an agent on a local model thinks: a level of its own, or the one the model is set to under Local models. */
export function LocalEffortPicker({ model, value, onChange, label }: LocalEffortPickerProps) {
  const local = useStore((s) => s.local.models);
  const usual = model === null ? undefined : local.find((known) => known.name === model)?.effort;
  const shown = value && !LOCAL_EFFORTS.includes(value) ? [...LOCAL_EFFORTS, value] : LOCAL_EFFORTS;
  return (
    <select aria-label={label} value={value ?? ''} onChange={(event) => onChange(event.target.value || null)}>
      <option value="">{usual ? `As the model is set (${effortName(usual).toLowerCase()})` : 'As the model is set'}</option>
      {shown.map((level) => (
        <option key={level} value={level}>
          {effortName(level)}
        </option>
      ))}
    </select>
  );
}
