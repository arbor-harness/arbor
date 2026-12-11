//! Links to parts of Arbor itself, in what an agent says to the person.
//!
//! The application makes a link of an address that begins `arbor:` wherever it shows an agent's
//! words, and opens that part of itself when it is clicked. An agent can only write such a link
//! if it is told the addresses, so every session is. The addresses are read in the interface,
//! by `placeOf` in `desktop/src/markdown.ts`: the two lists are to be kept the same.

/// What every session is told about pointing the person at a part of Arbor.
pub const BRIEF: &str = "To point the person at a part of Arbor, write a Markdown link to its \
    address, which opens it when clicked: `arbor:feature/12` for a feature, a chat or an \
    archived feature by its number, `arbor:workflow/3` for a workflow by its id, and \
    `arbor:board`, `arbor:chats`, `arbor:schedules`, `arbor:watches`, `arbor:agents`, \
    `arbor:workflows`, `arbor:spend`, `arbor:archive` and `arbor:settings` for those pages. As in \
    `[Schedules](arbor:schedules)`. A feature named in passing as \"feature 12\" is made a \
    link without one. Link only to what is there.";
