// A feature's title, worked out from how the feature was described, so that describing it is
// enough. No model is asked: it has to keep up with typing.

/** About as long as a title can be and still fit on a card. */
const LONGEST = 60;
/** A title cut at a clause is only kept if this much of it is left. */
const SHORTEST_CLAUSE = 15;

/**
 * How people begin when they say what they want, which is not part of what they want.
 * Each is tried at the start, over and over, until none fits: "Okay, so I'd like to add…".
 */
const OPENERS = [
  /^(?:ok(?:ay)?|so|well|alright|all right|hey|hi|hello|u+m+|u+h+|basically|also)\b[\s,.!-]*/i,
  /^(?:please|kindly)\b[\s,]*/i,
  /^(?:can|could|would|will) (?:you|we)(?: please)?\b[\s,]*/i,
  /^i (?:think|guess|suppose|believe)(?: that)?\b[\s,]*/i,
  /^(?:i|we)(?: would|'d|’d)? (?:really |just |also )?(?:want|like|need|love)(?: you| us| it)?(?: to)?\b[\s,]*/i,
  /^(?:i|we) (?:should|have to|must|ought to)\b[\s,]*/i,
  /^(?:i am|i'm|i’m|we are|we're|we’re) (?:trying|looking|hoping|going) to\b[\s,]*/i,
  /^let(?:'s|’s| us|s)\b[\s,]*/i,
];

/** Words a title should not stop on: they promise something that was cut off. */
const DANGLING = new Set([
  'a', 'an', 'the', 'and', 'or', 'but', 'nor', 'to', 'of', 'for', 'with', 'without', 'in', 'on', 'at', 'by', 'from',
  'into', 'onto', 'over', 'under', 'that', 'which', 'who', 'whose', 'so', 'as', 'is', 'are', 'was', 'be', 'when',
  'where', 'while', 'if', 'then', 'than', 'its', 'their', 'my', 'our', 'your', 'this', 'these', 'those', 'it',
]);

/** Where one clause ends and the next begins. */
const CLAUSE = /[,;:]\s|\s[-–—]\s|\s(?:that|where|so|and|but|because|when|while)\s/g;

/** A short title for a feature described as `description`; empty if nothing is described yet. */
export function titleFrom(description: string): string {
  let fallback = '';
  for (const sentence of sentences(description)) {
    const said = withoutOpeners(sentence);
    if (!fallback) fallback = said;
    // "Okay." and the like say nothing about the feature; the next sentence will.
    if (said.split(' ').length >= 2) return shortened(capitalised(said));
  }
  return shortened(capitalised(fallback));
}

/** The sentences of `text`, without what ends them, with their spacing tidied. */
function sentences(text: string): string[] {
  return (
    text
      // A full stop ends a sentence only before a space or the end, so `pager.py` stays whole.
      .split(/[.!?]+(?=\s|$)|\n+/)
      .map((sentence) => sentence.replace(/\s+/g, ' ').trim())
      .filter((sentence) => sentence !== '')
  );
}

function withoutOpeners(sentence: string): string {
  let said = sentence;
  for (let changed = true; changed; ) {
    changed = false;
    for (const opener of OPENERS) {
      const rest = said.replace(opener, '');
      // An opener with nothing after it was the whole sentence, and stays.
      if (rest !== said && rest.trim() !== '') {
        said = rest;
        changed = true;
      }
    }
  }
  return said.trim();
}

function capitalised(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

/** `title` within [`LONGEST`], ending where a clause does if it can and at a whole word if not. */
function shortened(title: string): string {
  const neat = (text: string) => text.replace(/[\s.,;:!?–—-]+$/, '');
  if (title.length <= LONGEST) return neat(title);

  let clause = -1;
  for (const boundary of title.matchAll(CLAUSE)) {
    if (boundary.index > LONGEST) break;
    if (boundary.index >= SHORTEST_CLAUSE) clause = boundary.index;
  }
  if (clause !== -1) return neat(title.slice(0, clause));

  // The last whole word that fits. One enormous word is cut where it must be.
  const space = title.lastIndexOf(' ', LONGEST);
  const words = (space > 0 ? title.slice(0, space) : title.slice(0, LONGEST)).split(' ');
  while (words.length > 1 && DANGLING.has(neat(words[words.length - 1]).toLowerCase())) words.pop();
  return neat(words.join(' '));
}
