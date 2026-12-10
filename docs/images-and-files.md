[← Back to the README](../README.md)

# Images and files

A prompt can carry images and any other file: a screenshot of what is wrong, a drawing of what
is wanted, a log, a spreadsheet, a PDF. The box a feature is described in (when it is made, and
in its brief afterwards), the box a new chat is started in and the message box each take them
three ways: the button beside the microphone, pasting one into the text, or dropping a file onto
the box. They show above the text, small, each with a cross to take it out again, and up to
twelve go with one prompt, images and files together. One with no words is still a message.

The architect is shown the images themselves, along with the words: Claude Code and Gemini are
handed them inside the message, Codex is pointed at the files. Any other file is not shown: the
architect is told where it is kept, beside the name it had, and reads it from there as it would
any file. A feature's images and files go with its description when it starts. Workers are not
shown what the architect is shown, so the architect is told where each image is as a file too,
and can point a worker at one, or at any of the files. An agent reading one of them is never
asked about, whatever the feature lets its agents do, since the person handed it over; anything
else it does there is asked about as ever. In the architect's terminal they sit under what was
said with them; press an image to see it in full.

A file that has pictures in it is not left as words alone. When a PDF is attached, Arbor draws
each of its pages as an image, itself, with nothing else needed on the machine; from a Word,
PowerPoint, Excel, OpenDocument, Keynote, Pages, Numbers or EPUB file it takes out the pictures
placed in it (the pages of those are not drawn). These are kept beside the file, up to forty
for each, and the architect is shown them with the message as it is any image, up to twenty
images in one message with the ones sent as images; it is told where every one is kept, the
ones it was not shown included, to look at and to point a worker at. So a PDF of designs is
seen as designs by Claude Code, Codex and Gemini alike, not read as a file with no words in
it. A file whose pictures cannot be made, such as a PDF that needs a password, is still handed
over as the file it is.

A spreadsheet is not left for the agent to take apart with a program of its own. When an Excel
file (`.xlsx`, `.xlsm`, `.xlsb`, `.xls`) or an OpenDocument one (`.ods`) is attached, Arbor
writes each sheet out as a CSV file beside it, up to thirty sheets and 2 MB of text for each,
and tells the agent where each one is, to read as it reads any text. The text has what the
cells show, not the formulas behind them, and dates as dates.

Whether something is an image goes by what is in it, not by what it is called. PNG, JPEG, GIF
and WebP are taken as they are. Anything else the window can draw is redrawn as a PNG, and one
larger than providers take (over about 2,400 pixels on its longer side, or 4.5 MB) is made
smaller first. Any other file is kept as it is, up to 10 MB, under the ending its name had; one
whose name only claims it is an image is kept as a plain file. Both are kept in a folder called
`images` beside the board, readable by you alone, each once however often it is used, and one
that no feature and no conversation refers to any more is deleted the next time Arbor starts.
Nothing but the provider you send it to ever receives one.
