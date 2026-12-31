//! File handling belongs to the example. The core adapter works entirely in memory.

use std::ffi::OsString;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

use jilva::{App, Error, InputEvent, KeyEvent, MessageCodec, Recorder, Recording, RecordingLimits};

use super::{Chat, Script, screen};

const BUILD: &str = "jilva-agent-chat/1";

fn factory(fixture: &[u8]) -> jilva::Result<App<Chat>> {
    let inline = match fixture {
        [0] => false,
        [1] => true,
        _ => return Err(Error::Callback("invalid chat fixture".into())),
    };
    Ok(App::new(Chat::new(inline)).with_theme(screen::theme(false)))
}

fn recorder(inline: bool) -> jilva::Result<Recorder<Chat>> {
    let fixture = vec![u8::from(inline)];
    Recorder::new(
        factory(&fixture)?,
        BUILD,
        fixture,
        MessageCodec::unit(),
        RecordingLimits::default(),
    )
    .map_err(|error| Error::Callback(error.to_string()))
}

fn scripted(inline: bool) -> jilva::Result<Recorder<Chat>> {
    let size = if inline { (64, super::ROWS) } else { (112, 28) };
    let mut script = Script::start(recorder(inline)?, inline, size)?;
    script.submit()?;
    script.input(InputEvent::Key(
        KeyEvent::decode_legacy_byte(27).expect("Escape"),
    ))?;
    script.input(InputEvent::Resize {
        cols: 56,
        rows: if inline { super::ROWS } else { 18 },
    })?;
    script.play(true)?;
    script.input(InputEvent::Key(
        KeyEvent::decode_legacy_byte(3).expect("Ctrl+C"),
    ))?;
    Ok(script.app)
}

fn load(path: &Path) -> jilva::Result<Recording> {
    let limits = RecordingLimits::default();
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limits.max_bytes as u64 + 1)
        .read_to_end(&mut bytes)?;
    Recording::from_bytes(bytes, limits).map_err(|error| Error::Callback(error.to_string()))
}

pub(super) fn command(args: &[OsString], headless: bool, inline: bool) -> jilva::Result<bool> {
    let mut modes = args
        .iter()
        .enumerate()
        .filter(|(_, arg)| *arg == "--record" || *arg == "--replay");
    let Some((index, mode)) = modes.next() else {
        return Ok(false);
    };
    if modes.next().is_some() {
        return Err(Error::Callback("choose one recording operation".into()));
    }
    let path = args
        .get(index + 1)
        .filter(|arg| !arg.is_empty() && !arg.to_string_lossy().starts_with("--"))
        .map(Path::new)
        .ok_or_else(|| Error::Callback("expected a session file path".into()))?;
    if mode == "--replay" {
        let saved = load(path)?;
        saved
            .replay(BUILD, factory, MessageCodec::unit())
            .map_err(|error| Error::Callback(error.to_string()))?;
        println!("Replay matched {} batches.", saved.steps());
        return Ok(true);
    }

    #[cfg(feature = "crossterm")]
    let live = !headless && std::io::IsTerminal::is_terminal(&std::io::stdout());
    #[cfg(not(feature = "crossterm"))]
    let live = false;
    if !headless && !live {
        return Err(Error::Callback(
            "use --headless --record PATH for a scripted session".into(),
        ));
    }
    let captured = if live {
        #[cfg(feature = "crossterm")]
        {
            super::interactive(recorder(inline)?, inline)?
        }
        #[cfg(not(feature = "crossterm"))]
        {
            return Err(Error::Callback(
                "interactive recording requires Crossterm".into(),
            ));
        }
    } else {
        scripted(inline)?
    };
    let saved = captured
        .finish()
        .map_err(|error| Error::Callback(error.to_string()))?;
    File::create_new(path)?.write_all(saved.as_bytes())?;
    println!("Recorded {} batches to {}.", saved.steps(), path.display());
    Ok(true)
}

#[test]
fn chat_fixture_replays_twice_in_both_layouts() {
    for inline in [false, true] {
        let saved = scripted(inline).unwrap().finish().unwrap();
        let loaded =
            Recording::from_bytes(saved.as_bytes().to_vec(), RecordingLimits::default()).unwrap();
        for _ in 0..2 {
            let app = loaded.replay(BUILD, factory, MessageCodec::unit()).unwrap();
            assert_eq!(app.model().file, "Hello, Ada!");
            assert_eq!(app.state(), jilva::LifecycleState::Shutdown);
        }
    }
}
