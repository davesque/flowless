use crate::{
    clipboard,
    input::Document,
    pager::Pager,
};
use crossterm::event::{
    self,
    Event,
    KeyEventKind,
};
use std::{
    io,
    thread,
    time::Duration,
};

// A pipe and the controlling terminal can both block indefinitely. Keep
// exactly one terminal reader, including after the pipe reaches EOF.
pub struct Events {
    keys: Option<crossbeam_channel::Receiver<io::Result<Event>>>,
}

impl Events {
    pub fn new(doc: &Document) -> Self {
        let keys = doc.chunks().map(|_| {
            let (tx, rx) = crossbeam_channel::bounded(1);
            thread::spawn(move || {
                loop {
                    let event = event::read();
                    let failed = event.is_err();
                    if tx.send(event).is_err() || failed {
                        break;
                    }
                }
            });
            rx
        });
        Self { keys }
    }

    fn wait(&self, doc: &Document, following: bool) -> io::Result<Option<Event>> {
        if let Some(keys) = &self.keys {
            if let Some(chunks) = doc.chunks() {
                // Readiness leaves the chunk queued for the bounded batch drain.
                let mut pending = crossbeam_channel::Select::new();
                pending.recv(keys);
                pending.recv(chunks);
                pending.ready();
                // Always check keys first. The next loop drains input even
                // when a key and a chunk arrive together.
                return match keys.try_recv() {
                    Ok(event) => event.map(Some),
                    Err(crossbeam_channel::TryRecvError::Empty) => Ok(None),
                    Err(e) => Err(io::Error::other(e)),
                };
            }
            return keys.recv().map_err(io::Error::other)?.map(Some);
        }

        // Regular files have no readable edge on append.
        if doc.active(following) && !event::poll(Duration::from_millis(100))? {
            return Ok(None);
        }
        event::read().map(Some)
    }

    pub fn dispatch(&self, document: &Document, pager: &mut Pager) -> io::Result<Action> {
        let Some(event) = self.wait(document, pager.following)? else {
            return Ok(Action::Idle);
        };
        match event {
            Event::Key(key)
                if key.kind != KeyEventKind::Release && !pager.key(key, clipboard::copy) =>
            {
                return Ok(Action::Quit);
            }
            Event::Mouse(mouse) if mouse.kind == event::MouseEventKind::Moved => {
                return Ok(Action::Idle);
            }
            Event::Mouse(mouse) => pager.mouse(mouse, clipboard::copy),
            _ => {}
        }
        Ok(Action::Redraw)
    }
}

pub enum Action {
    Redraw,
    Idle,
    Quit,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        decoder::ColorMode,
        input::Input,
        pretty::Settings,
        syntax::Syntax,
    };
    #[test]
    fn dispatch_distinguishes_pending_input_redraw_and_quit() {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let doc = Document::open(
            Input::Stream(rx),
            ColorMode::Auto,
            Syntax::Off,
            Settings::default(),
        )
        .unwrap();
        let (keys, events) = crossbeam_channel::bounded(1);
        let events = Events { keys: Some(events) };
        let mut pager = Pager::new(Default::default(), None);
        tx.send(Ok(vec![b'a'])).unwrap();
        assert!(matches!(
            events.dispatch(&doc, &mut pager).unwrap(),
            Action::Idle
        ));
        keys.send(Ok(Event::Resize(40, 10))).unwrap();
        assert!(matches!(
            events.dispatch(&doc, &mut pager).unwrap(),
            Action::Redraw
        ));
        keys.send(Ok(Event::Key(event::KeyCode::Char('q').into())))
            .unwrap();
        assert!(matches!(
            events.dispatch(&doc, &mut pager).unwrap(),
            Action::Quit
        ));
    }

    #[test]
    fn pipe_readiness_prioritizes_keys_without_consuming_data() {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let mut doc = Document::open(
            Input::Stream(rx),
            ColorMode::Auto,
            Syntax::Off,
            Settings::default(),
        )
        .unwrap();
        let (keys, events) = crossbeam_channel::bounded(1);
        let events = Events { keys: Some(events) };
        tx.send(Ok(b"one".to_vec())).unwrap();
        let key = Event::Resize(120, 40);
        keys.send(Ok(key.clone())).unwrap();
        assert_eq!(events.wait(&doc, false).unwrap(), Some(key));
        assert_eq!(events.wait(&doc, false).unwrap(), None);
        drop(tx);
        doc.poll(false).unwrap();
        assert!(!doc.empty_pipe());
        assert!(doc.chunks().is_none());
        keys.send(Ok(Event::FocusGained)).unwrap();
        assert_eq!(events.wait(&doc, false).unwrap(), Some(Event::FocusGained));
        let (_tx, rx) = crossbeam_channel::bounded(1);
        let doc = Document::open(
            Input::Stream(rx),
            ColorMode::Auto,
            Syntax::Off,
            Settings::default(),
        )
        .unwrap();
        drop(keys);
        assert!(events.wait(&doc, false).is_err());
    }
}
