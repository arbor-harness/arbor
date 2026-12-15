//! Seeing the screen and working the mouse and keyboard, for an agent that uses the computer.
//!
//! One tool, [`NAME`], that every agent can be offered whichever model runs it: it is told what
//! to do in [`run`]'s arguments, does it, and is handed a picture of the screen as it is
//! afterwards. The picture is made small enough for a model to read, and the places the model
//! names are places in that picture: they are scaled back to the screen here.
//!
//! On Linux this works in an X11 session, by the X server itself, with nothing to install. On
//! macOS it takes the pictures with `screencapture`, which comes with the system, and the
//! person has to allow the application to record the screen and to control the computer.
//! Nothing here is asynchronous: a call takes as long as the action and the picture do.

use std::thread::sleep;
use std::time::Duration;

use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use serde_json::{Value, json};

mod picture;
mod screen;

/// What the tool is called.
pub const NAME: &str = "computer";

/// What an agent is told the tool is for.
pub const DESCRIPTION: &str = "See and use the person's computer: its screen, mouse and keyboard. \
    Every call answers with a picture of the screen as it is afterwards. `x` and `y` are places \
    in that picture, in its own pixels, from the top left. Begin with `screenshot` to see where \
    things are, and look at the picture you get back before the next step: a click can miss. \
    For anything a command or a file can do, use those instead; this is for what only a window \
    can do.";

/// The longest side of a picture handed to a model. A larger one costs more to read and is
/// made smaller by most models anyway, which would put the places it names off.
const LONGEST: u32 = 1280;
/// How long the screen is given to change after an action, before its picture is taken.
const SETTLE: Duration = Duration::from_millis(600);
/// The longest `wait` waits, in seconds.
const MOST_WAIT: f64 = 10.0;

/// The JSON Schema of the tool's arguments.
pub fn schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {
                "type": "string",
                "enum": ["screenshot", "click", "double_click", "right_click", "middle_click",
                         "move", "drag", "scroll", "type", "key", "wait"],
                "description": "screenshot: only look. click, double_click, right_click, \
                    middle_click, move: at x, y. drag: from x, y to to_x, to_y with the left \
                    button held. scroll: at x, y, in `direction` by `amount` notches. type: \
                    write `text` where the cursor is. key: press `keys`. wait: let `seconds` pass.",
            },
            "x": { "type": "integer", "description": "Across the picture, from its left edge." },
            "y": { "type": "integer", "description": "Down the picture, from its top edge." },
            "to_x": { "type": "integer", "description": "Where a drag ends, across." },
            "to_y": { "type": "integer", "description": "Where a drag ends, down." },
            "text": { "type": "string", "description": "What to type." },
            "keys": { "type": "string", "description": "One key, or keys held together joined by +: `enter`, `ctrl+c`, `cmd+shift+t`, `alt+tab`, `f5`, `pagedown`." },
            "direction": { "type": "string", "enum": ["up", "down", "left", "right"] },
            "amount": { "type": "integer", "description": "How many notches to scroll. 3 when left out." },
            "seconds": { "type": "number", "description": "How long to wait. 1 when left out, 10 at most." },
        },
        "required": ["action"],
        "additionalProperties": false,
    })
}

/// A picture of the screen, as a model is handed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shot {
    /// The picture, as a PNG file.
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

impl Shot {
    /// What is said with the picture: how large it is, so the places named in it can be right.
    pub fn told(&self) -> String {
        format!(
            "The screen, {} by {} pixels. x and y are places in this picture.",
            self.width, self.height
        )
    }
}

/// Do what `arguments` ask and take a picture of the screen afterwards. `Err` says what went
/// wrong in words for the agent, and for the person where it is theirs to put right.
pub fn run(arguments: &Value) -> Result<Shot, String> {
    // There is one mouse: two agents at it together would each undo the other.
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _only = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let action = arguments["action"]
        .as_str()
        .ok_or("`action` is missing: say what to do.")?;
    if action != "screenshot" {
        let (width, height) = screen::size()?;
        act(action, arguments, shown(width, height))?;
        sleep(SETTLE);
    }
    let whole = screen::capture()?;
    let (width, height) = shown(whole.width, whole.height);
    picture::small(&whole, width, height)
}

/// How large the picture of a screen of this size is made.
fn shown(width: u32, height: u32) -> (u32, u32) {
    let longest = width.max(height);
    if longest <= LONGEST {
        return (width.max(1), height.max(1));
    }
    let scaled = |side: u32| ((u64::from(side) * u64::from(LONGEST)) / u64::from(longest)) as u32;
    (scaled(width).max(1), scaled(height).max(1))
}

fn act(action: &str, arguments: &Value, picture: (u32, u32)) -> Result<(), String> {
    if action == "wait" {
        let seconds = arguments["seconds"].as_f64().unwrap_or(1.0);
        sleep(Duration::from_secs_f64(seconds.clamp(0.0, MOST_WAIT)));
        return Ok(());
    }
    let mut hands = hands()?;
    let failed = |error: enigo::InputError| format!("The computer did not take that: {error}.");
    // Where on the screen a place in the picture is. The mouse is moved in the screen's own
    // measure, which on a Mac is not its pixels.
    let (wide, high) = hands.main_display().map_err(failed)?;
    let place = |x: &str, y: &str| -> Result<(i32, i32), String> {
        let at = |name: &str, shown: u32, real: i32| -> Result<i32, String> {
            let given = arguments[name].as_i64().ok_or(format!(
                "`{name}` is missing: say where, in the picture's pixels."
            ))?;
            if given < 0 || given >= i64::from(shown) {
                return Err(format!(
                    "`{name}` is {given}, which is outside the picture: it is {} by {} pixels.",
                    picture.0, picture.1
                ));
            }
            // The middle of the pixel named, not its corner.
            Ok(((2 * given + 1) * i64::from(real) / (2 * i64::from(shown))) as i32)
        };
        Ok((at(x, picture.0, wide)?, at(y, picture.1, high)?))
    };
    let pause = || sleep(Duration::from_millis(60));
    let go = |hands: &mut Enigo, (x, y): (i32, i32)| -> Result<(), String> {
        hands.move_mouse(x, y, Coordinate::Abs).map_err(failed)?;
        pause();
        Ok(())
    };
    match action {
        "move" => go(&mut hands, place("x", "y")?),
        "click" | "double_click" | "right_click" | "middle_click" => {
            go(&mut hands, place("x", "y")?)?;
            let button = match action {
                "right_click" => Button::Right,
                "middle_click" => Button::Middle,
                _ => Button::Left,
            };
            for _ in 0..if action == "double_click" { 2 } else { 1 } {
                hands.button(button, Direction::Click).map_err(failed)?;
                pause();
            }
            Ok(())
        }
        "drag" => {
            let (from, to) = (place("x", "y")?, place("to_x", "to_y")?);
            go(&mut hands, from)?;
            hands
                .button(Button::Left, Direction::Press)
                .map_err(failed)?;
            pause();
            // By way of the middle: what is dragged often does not follow a single jump.
            let moved = go(&mut hands, ((from.0 + to.0) / 2, (from.1 + to.1) / 2))
                .and_then(|()| go(&mut hands, to));
            hands
                .button(Button::Left, Direction::Release)
                .map_err(failed)?;
            moved
        }
        "scroll" => {
            go(&mut hands, place("x", "y")?)?;
            let amount = arguments["amount"].as_i64().unwrap_or(3).clamp(1, 50) as i32;
            let (length, axis) = match arguments["direction"].as_str() {
                Some("up") => (-amount, Axis::Vertical),
                Some("down") | None => (amount, Axis::Vertical),
                Some("left") => (-amount, Axis::Horizontal),
                Some("right") => (amount, Axis::Horizontal),
                Some(other) => {
                    return Err(format!(
                        "`direction` is {other}: it is up, down, left or right."
                    ));
                }
            };
            hands.scroll(length, axis).map_err(failed)
        }
        "type" => {
            let text = arguments["text"]
                .as_str()
                .ok_or("`text` is missing: say what to type.")?;
            hands.text(text).map_err(failed)
        }
        "key" => {
            let keys = arguments["keys"]
                .as_str()
                .ok_or("`keys` is missing: say which.")?;
            let keys = chord(keys)?;
            if cfg!(target_os = "macos") {
                // A character on its own is typed, which is right on any keyboard.
                if let [Key::Unicode(letter)] = keys[..] {
                    return hands.text(&letter.to_string()).map_err(failed);
                }
            }
            let keys = keys
                .into_iter()
                .map(|key| pressable(key, cfg!(target_os = "macos")))
                .collect::<Result<Vec<_>, _>>()?;
            let Some((last, held)) = keys.split_last() else {
                return Err("`keys` is empty: say which.".to_owned());
            };
            for key in held {
                hands.key(*key, Direction::Press).map_err(failed)?;
            }
            let pressed = hands.key(*last, Direction::Click).map_err(failed);
            for key in held.iter().rev() {
                hands.key(*key, Direction::Release).map_err(failed)?;
            }
            pressed
        }
        other => Err(format!("There is no action called {other}.")),
    }
}

/// The mouse and keyboard, or why they cannot be worked.
fn hands() -> Result<Enigo, String> {
    screen::usable()?;
    Enigo::new(&Settings::default()).map_err(|error| {
        if cfg!(target_os = "macos") {
            format!(
                "Arbor may not control this Mac yet ({error}). The person has to allow it: \
                 System Settings, Privacy & Security, Accessibility, switch Arbor on, then try again."
            )
        } else {
            format!("The mouse and keyboard could not be reached: {error}.")
        }
    })
}

/// The keys of `ctrl+shift+t`, in the order given.
fn chord(keys: &str) -> Result<Vec<Key>, String> {
    keys.split('+')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| key(name).ok_or(format!("There is no key called {name}.")))
        .collect::<Result<Vec<_>, _>>()
        // A lone `+` is the key itself.
        .map(|found| {
            if found.is_empty() && keys.contains('+') {
                vec![Key::Unicode('+')]
            } else {
                found
            }
        })
}

/// The key as it can be pressed. On a Mac a character is looked up in the keyboard's layout,
/// which macOS allows on the main thread alone and ends the whole application anywhere else,
/// so there a character is pressed by where its key is on an American keyboard.
fn pressable(key: Key, mac: bool) -> Result<Key, String> {
    match key {
        Key::Unicode(letter) if mac => mac_key(letter).map(Key::Other).ok_or(format!(
            "{letter} cannot be held with other keys here: only a letter, a digit or one of \
             `-=[];',./\\ can."
        )),
        other => Ok(other),
    }
}

/// The number macOS gives the key that carries this character on an American keyboard.
fn mac_key(letter: char) -> Option<u32> {
    const KEYS: &str = "asdfhgzxcv\0bqweryt123465=97-80]ou[ip\0lj'k;\\,/nm.\0\0`";
    KEYS.chars()
        .position(|key| key == letter && key != '\0')
        .map(|at| at as u32)
}

fn key(name: &str) -> Option<Key> {
    let lower = name.to_ascii_lowercase();
    Some(match lower.as_str() {
        "ctrl" | "control" => Key::Control,
        "alt" | "option" | "opt" => Key::Alt,
        "shift" => Key::Shift,
        "cmd" | "command" | "super" | "meta" | "win" | "windows" => Key::Meta,
        "enter" | "return" => Key::Return,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "space" => Key::Space,
        "up" => Key::UpArrow,
        "down" => Key::DownArrow,
        "left" => Key::LeftArrow,
        "right" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "page_up" | "pgup" => Key::PageUp,
        "pagedown" | "page_down" | "pgdn" => Key::PageDown,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => {
            let mut letters = lower.chars();
            match (letters.next(), letters.next()) {
                (Some(letter), None) => Key::Unicode(letter),
                _ => return None,
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_screen_is_shown_whole_and_a_large_one_made_smaller() {
        assert_eq!(shown(1024, 768), (1024, 768));
        assert_eq!(shown(2560, 1440), (1280, 720));
        assert_eq!(shown(1080, 1920), (720, 1280));
        // Two screens side by side.
        assert_eq!(shown(5120, 1440), (1280, 360));
    }

    #[test]
    fn keys_are_read_by_name_and_held_in_order() {
        assert_eq!(chord("enter").unwrap(), [Key::Return]);
        assert_eq!(
            chord("Ctrl + Shift+T").unwrap(),
            [Key::Control, Key::Shift, Key::Unicode('t')]
        );
        assert_eq!(chord("cmd+space").unwrap(), [Key::Meta, Key::Space]);
        assert_eq!(chord("+").unwrap(), [Key::Unicode('+')]);
        assert_eq!(
            chord("ctrl+nothing").unwrap_err(),
            "There is no key called nothing."
        );
    }

    #[test]
    fn on_a_mac_a_character_is_pressed_by_its_key_and_never_looked_up() {
        for (letter, code) in [
            ('a', 0),
            ('v', 9),
            ('b', 11),
            ('t', 17),
            ('0', 29),
            ('p', 35),
            ('l', 37),
            ('.', 47),
            ('`', 50),
        ] {
            assert_eq!(pressable(Key::Unicode(letter), true), Ok(Key::Other(code)));
        }
        assert_eq!(pressable(Key::Meta, true), Ok(Key::Meta));
        assert!(pressable(Key::Unicode('é'), true).is_err());
        assert!(pressable(Key::Unicode('\0'), true).is_err());
        assert_eq!(pressable(Key::Unicode('t'), false), Ok(Key::Unicode('t')));
    }

    #[test]
    fn what_is_asked_wrongly_is_said_before_anything_is_touched() {
        assert!(run(&json!({})).unwrap_err().contains("`action` is missing"));
    }
}
