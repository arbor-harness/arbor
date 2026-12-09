[← Back to the README](../README.md)

# Dictation

Wherever a prompt is typed (a feature's description and brief, the message box, a worker's
instructions, a schedule's question) there is a microphone in the corner of the box. Press it
and talk. Press it again and what you said is written where the caret was. Ctrl+Shift+D (⌘⇧D on
a Mac) does the same from the keyboard, and Esc throws a recording away. Nothing is sent to an
agent until you send it, so you can read it over and fix a word first.

While you talk, the words made out so far appear in a dashed box under the field (above it, for
the message box). They are a quick first reading, made again every second or two, and they
change as more is said: a sentence you are halfway through is often finished off wrongly until
the rest of it arrives. They are there to show that you are being heard, and are never put in
the field. When you press the microphone again the whole recording is read once more, with
care, and that reading is the text you get.

Your speech is turned into text on your own computer, by OpenAI's Whisper model run by
whisper.cpp. No sound and no text leaves the machine, and there is no account, key or charge.
The first time you press a microphone, Arbor offers to download the model: 190 MB, from the
whisper.cpp project's files on Hugging Face, checked against a known fingerprint before it is
used. Recording starts by itself when it has arrived.

*Dictation* at the foot of the sidebar opens the settings: which microphone to use, and which
of two models. *Accurate* is the default. *Fast* is a third of the size and quicker, and gets
technical words wrong noticeably more often; it is there for computers the accurate one is too
slow on. Both understand English only. For another language, get a multilingual model in
whisper.cpp's format and point `ARBOR_SPEECH_MODEL` at it.

Worth knowing:

- **Wait for the button to turn red before you talk.** Opening a microphone takes a moment, and
  what is said before then is not recorded.
- The names of your features and workers are given to the model as words to expect, so they
  come out spelled your way. A file or function name it has never seen, it can only guess at.
- A sentence takes a few seconds to write out. The model runs on the processor, and its threads
  are badly slowed by having to share cores, so Arbor looks at how busy the computer is and
  gives it only as many threads as there are idle cores. While agents are running a build it is
  slower, but not the ten times slower it would otherwise be.
- The words shown while you talk are held to the same rule and to four threads at most, and
  the computer is left alone for a third of the time between readings. Those readings stop
  before the careful one begins, so the two never compete. Whenever you pause for a second and
  a half, the words before the pause are settled and only what follows is read again; if you
  talk on without pausing, the same is done every ten seconds at the nearest thing to a pause.
  That keeps a long dictation from falling behind.
- A recording stops by itself after ten minutes.
- Served to a browser by `arbor-server`, it is the microphone of the machine running the server
  that records, which is the machine the browser is on.
- On macOS the system asks once whether Arbor may use the microphone.
