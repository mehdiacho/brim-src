//! Brim's add-on protocol, shared by Brim and every add-on. The spec is
//! `docs/notes/addons-protocol.md`: one JSON object per line over a local named pipe.

pub mod base64;
pub mod json;
pub mod pipe;

use std::sync::{Arc, Mutex};

pub use json::{Value, obj, parse};
use pipe::{Lines, Pipe};

/// The protocol version; both sides say it in `hello` and `welcome`.
pub const VERSION: i64 = 1;

/// The argument Brim starts an add-on with: `--brim-pipe \\.\pipe\...`.
pub const PIPE_ARG: &str = "--brim-pipe";

/// A message's kind, from its `type` field.
pub fn kind(v: &Value) -> &str {
    v.str("type").unwrap_or("")
}

/// An add-on's connection to Brim.
pub struct Client {
    pipe: Arc<Pipe>,
    write: Mutex<()>,
    /// What Brim said in `welcome`: its version and the add-on's own data folder.
    pub welcome: Value,
}

impl Client {
    /// Opens the pipe Brim named on the command line, says hello, and waits for the welcome.
    /// None if the add-on wasn't started by Brim or Brim turned it away.
    pub fn connect(id: &str, version: &str) -> Option<Client> {
        let mut args = std::env::args().skip_while(|a| a != PIPE_ARG).skip(1);
        let name = args.next()?;
        let pipe = Pipe::open(&name).ok()?;
        let hello = obj(&[("v", VERSION.into()), ("type", "hello".into()), ("id", id.into()), ("version", version.into())]);
        pipe.write_all(format!("{}\n", hello.to_json()).as_bytes()).ok()?;
        let welcome = parse(&Lines::new(pipe.clone()).next_line()?)?;
        if kind(&welcome) != "welcome" || welcome.bool("ok") == Some(false) {
            return None;
        }
        Some(Client { pipe, write: Mutex::new(()), welcome })
    }

    /// The add-on's own folder for settings, from the welcome.
    pub fn data_dir(&self) -> Option<std::path::PathBuf> {
        self.welcome.str("dir").map(Into::into)
    }

    pub fn send(&self, msg: &Value) -> bool {
        let line = format!("{}\n", msg.to_json());
        if line.len() > pipe::MAX_LINE {
            return false;
        }
        let _held = self.write.lock();
        self.pipe.write_all(line.as_bytes()).is_ok()
    }

    /// A line on the Add-ons page under the add-on's name.
    pub fn status(&self, text: &str) -> bool {
        self.send(&obj(&[("type", "status".into()), ("text", text.into())]))
    }

    /// A short notice in the notch. `icon` is a Segoe Fluent Icons glyph.
    pub fn show(&self, icon: &str, text: &str, detail: &str) -> bool {
        self.send(&obj(&[("type", "show".into()), ("icon", icon.into()), ("text", text.into()), ("detail", detail.into())]))
    }

    /// Calls `f` with each message from Brim on a thread of its own. When the pipe closes
    /// (Brim quit or switched the add-on off) `f` gets a `quit` message, then the thread ends.
    pub fn listen(&self, mut f: impl FnMut(Value) + Send + 'static) {
        let mut lines = Lines::new(self.pipe.clone());
        std::thread::spawn(move || {
            while let Some(line) = lines.next_line() {
                let Some(v) = parse(&line) else { continue };
                let quit = kind(&v) == "quit";
                f(v);
                if quit {
                    return;
                }
            }
            f(obj(&[("type", "quit".into())]));
        });
    }
}

/// One of an add-on's settings, as it declares them in `options`.
pub enum Opt<'a> {
    Toggle { id: &'a str, label: &'a str, on: bool },
    Choice { id: &'a str, label: &'a str, choices: &'a [&'a str], index: usize },
    Slider { id: &'a str, label: &'a str, min: i32, max: i32, step: i32, value: i32 },
    Action { id: &'a str, label: &'a str },
}

impl Opt<'_> {
    pub fn to_value(&self, icon: &str) -> Value {
        let mut v = match self {
            Opt::Toggle { id, label, on } => obj(&[("id", (*id).into()), ("kind", "toggle".into()), ("label", (*label).into()), ("value", (*on).into())]),
            Opt::Choice { id, label, choices, index } => obj(&[
                ("id", (*id).into()),
                ("kind", "choice".into()),
                ("label", (*label).into()),
                ("choices", choices.iter().map(|c| Value::from(*c)).collect::<Vec<_>>().into()),
                ("value", (*index as i64).into()),
            ]),
            Opt::Slider { id, label, min, max, step, value } => obj(&[
                ("id", (*id).into()),
                ("kind", "slider".into()),
                ("label", (*label).into()),
                ("min", (*min).into()),
                ("max", (*max).into()),
                ("step", (*step).into()),
                ("value", (*value).into()),
            ]),
            Opt::Action { id, label } => obj(&[("id", (*id).into()), ("kind", "action".into()), ("label", (*label).into())]),
        };
        if !icon.is_empty() {
            v.set("icon", icon);
        }
        v
    }
}
