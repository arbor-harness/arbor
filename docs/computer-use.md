[← Back to the README](../README.md)

# Using the computer

Every agent Arbor runs can see the screen and work the mouse and keyboard, whichever model it
runs on: Claude Code, Codex, Gemini, or a model on your own computer. It is one more of Arbor's
own tools, `computer`, and nothing has to be installed for it. It is off until you switch it
on: *Settings → Computer use*. Then ask for what you want done in a window ("open the app and
check the sign-in page looks right") and the agent does it. Switched off again, the next call of
the tool is refused, and the agent is told why.

Each call does one thing and answers with a picture of the screen as it is afterwards:

| Action | What it does |
| --- | --- |
| `screenshot` | Only looks |
| `click`, `double_click`, `right_click`, `middle_click`, `move` | At a place in the picture |
| `drag` | From one place to another with the left button held |
| `scroll` | Up, down, left or right at a place |
| `type` | Writes text where the cursor is |
| `key` | Presses a key, or keys together: `enter`, `ctrl+c`, `cmd+shift+t` |
| `wait` | Lets up to ten seconds pass |

The picture is made at most 1,280 pixels on its longest side, so that a model can read it and
does not pay for more. The places an agent names are places in that picture, and Arbor scales
them back to the screen. There is one mouse, so agents take turns: a call waits for the one
before it.

This is your own desktop, with everything you are signed in to. An agent using it can do
whatever a click or a key can, and no feature's permissions stand in between.

## Linux

It works in an X11 session, by way of the X server itself. In a Wayland session no program is
let see the screen or work the mouse for another, and the tool says so: choose the X11 session
("Xorg") where you sign in. With several screens, the picture is of all of them side by side.

## macOS

macOS asks before it lets an application see the screen or control the computer. The first time
an agent uses the tool, the tool tells it what is missing and the agent tells you. Both are
under *System Settings → Privacy & Security*:

- **Screen & System Audio Recording**: switch Arbor on, then open Arbor again.
- **Accessibility**: switch Arbor on.

The picture is of the main screen.

## Models on your own computer

A local model is given the tool when it can read pictures, which Arbor finds out when the model
is tried under *Settings → Local models*. Only the two newest pictures are kept in what the
model is sent, since each takes room a small model has little of. See
[Local models](local-models.md).
