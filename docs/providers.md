[← Back to the README](../README.md)

# Working across providers

## Workers on another provider

A team runs on one provider, and its workers are normally that provider's own sub-agents. Any
worker can instead be set to run on another provider you are signed in to: open the feature's
**Brief and team**, pick the worker, and change **Runs on**. A Claude architect can have a Codex
reviewer for a second opinion, or a Gemini worker for the cheap, plain jobs.

Arbor runs such a worker as an agent of its own, on that provider's account and limits, in the
feature's folder and under the feature's permissions. The architect hands it a task through one
of Arbor's tools and gets its report back as the result, marked as another agent's word. The
worker shows in the tree like any other, with its provider beside its model, and its approvals
come to you the same way.

An architect that was given no team (**Architect decides**) brings such a worker in by itself.
It is told what there is besides itself and that the point of help is to spend less: a local
model for chores, a helper of its own CLI on a cheaper model, and a worker on each other
provider that is ready, with that provider's models. It names the provider, and a model unless
the usual one will do, when it hands the task over. So a Claude architect working alone can ask
Codex to review what it wrote. An architect with a team uses the workers you gave it.

Such an architect can also lay the rest of the work out for itself, in the middle of the
conversation. It looks first, only far enough to judge the size of the work, and then finishes
it alone (the usual choice), hands a piece to a helper, or, when the work is large and a wrong
result would be costly, sets its own feature a team with stages: one of your workflows by name,
or workers and stages of its own, on cheaper models than its own, for what is still to do. A
notice in its terminal says that it did and why. Its agents are started again as that team once
none of them is in the middle of anything, in the same conversation and the same terminal, and
from there the feature is one with stages like any other: they show in the tree, the review has
to see the final work before the card moves to *Review*, and going back is limited. What it had
found out by then goes to every worker with its instructions. The layout is that feature's
alone, and nothing is added to your workflows. One that cannot be used is refused with the
reason and the architect carries on alone. A feature you gave a team or a workflow is never
changed this way.

What to know before leaning on it:

- The worker starts fresh for every task. It knows only what the architect writes in the task.
- The architect has at most four at work at once, and a task is given up after 45 minutes.
- A worker can bring in helpers of its own. A worker Arbor runs is given the same tool and told
  how to use it. A sub-agent of the architect's own CLI, which that CLI lets start no
  sub-agents itself, calls the tool too, and may name its own provider. Helpers show under
  whoever brought them in. The caps: two helpers at once for each worker or sub-agent, eight
  workers at once for a feature whoever brought them in, and a helper brings in none of its
  own. When a worker finishes or is stopped, helpers it left at work are stopped with it.
- With no model picked, the worker runs on the model its provider lists as the default.
- Tool servers you added in Arbor are not yet passed to these workers.
- "Runs on" is set in the feature's team, not in the New feature dialog: add the feature to the
  backlog, set the worker, then start it.
- A Gemini worker's own steps are not shown, only its report, as with Gemini anywhere.

## Sessions asking each other

Every architect can see the other features that have a conversation and put a question to any of
them, for something only that session knows: an interface it designed, why it chose something,
what it has finished. It does this by itself when its work calls for it. The two need not run on
the same CLI: a Claude session can ask a Codex one, and the other way round. A Gemini session
can ask the others, but cannot be asked yet: Antigravity has no way to copy a conversation.

The question is answered by a read-only copy of the other session's conversation. The copy knows
everything that session knows so far, including a turn still in progress, and can read files but
change nothing. The session being asked is not interrupted and does not learn that it was asked.
Both terminals show the exchange: the asker's as an *Ask session* step with the answer, the
other's as an *Asked by …* block.

An answer is another agent's output, and the asker is told to check it before relying on it. A
copy made to answer a question cannot ask questions itself, so questions never chain or loop.
Each answer reads the other session's whole conversation, which counts against your usage like
any other work.
