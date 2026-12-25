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
    collections::VecDeque,
    io,
    thread,
    time::Duration,
};

// A pipe and the controlling terminal can both block indefinitely. Keep
// exactly one terminal reader, including after the pipe reaches EOF.
pub struct Events {
    pending: VecDeque<Event>,
    keys: Option<crossbeam_channel::Receiver<io::Result<Event>>>,
}

impl Events {
    pub fn new(doc: &Document) -> Self {
        let keys = doc.chunks().map(|_| {
            let (tx, rx) = crossbeam_channel::bounded(128);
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
        Self {
            keys,
            pending: VecDeque::new(),
        }
    }

    fn wait(&mut self, doc: &Document, following: bool) -> io::Result<Option<Event>> {
        if let Some(event) = self.pending.pop_front() {
            return Ok(Some(event));
        }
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

    fn ready(&self) -> io::Result<Option<Event>> {
        if let Some(keys) = &self.keys {
            return keys.try_recv().ok().transpose();
        }
        // Crossterm's Unix TTY reader skips buffered input for a zero timeout.
        if event::poll(Duration::from_micros(100))? {
            return event::read().map(Some);
        }
        Ok(None)
    }

    pub fn interrupt_search(&mut self) -> io::Result<bool> {
        // A pending resize or mouse move must not mask a later interrupt.
        for _ in 0..32 {
            if self.pending.len() >= 128 {
                return Ok(true);
            }
            let Some(event) = self.ready()? else { break };
            if let Event::Key(key) = &event
                && key.kind != KeyEventKind::Release
            {
                if Pager::clears_highlights(*key) {
                    continue;
                }
                if key.code == event::KeyCode::Esc
                    || key.modifiers.contains(event::KeyModifiers::CONTROL)
                        && key.code == event::KeyCode::Char('c')
                {
                    return Ok(true);
                }
            }
            self.pending.push_back(event);
        }
        Ok(false)
    }

    pub fn dispatch(&mut self, document: &Document, pager: &mut Pager) -> io::Result<Action> {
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
            Event::Mouse(mouse)
                if matches!(
                    mouse.kind,
                    event::MouseEventKind::ScrollUp | event::MouseEventKind::ScrollDown
                ) =>
            {
                // Redraw before hit-testing a click or handling another command.
                let limit = pager.wheel_batch_limit();
                pager.mouse(mouse, clipboard::copy);
                for _ in 1..limit {
                    match if self.pending.is_empty() {
                        self.ready()?
                    } else {
                        self.pending.pop_front()
                    } {
                        Some(Event::Mouse(next)) if next.kind == mouse.kind => {
                            pager.mouse(next, clipboard::copy)
                        }
                        other => {
                            if let Some(event) = other {
                                self.pending.push_front(event);
                            }
                            break;
                        }
                    }
                }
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
        let mut events = Events {
            keys: Some(events),
            pending: VecDeque::new(),
        };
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
    fn wheel_bursts_share_a_redraw_and_preserve_direction_changes_and_keys() {
        use event::{
            MouseEvent,
            MouseEventKind::*,
        };
        use ratatui::{
            layout::Rect,
            text::Text,
        };
        let doc = Document::open(
            Input::Closed,
            ColorMode::Auto,
            Syntax::Off,
            Settings::default(),
        )
        .unwrap();
        let (tx, rx) = crossbeam_channel::bounded(16);
        let mut events = Events {
            keys: Some(rx),
            pending: VecDeque::new(),
        };
        let mut pager = Pager::new(Text::from("row\n".repeat(30)), Some(1));
        let area = Rect::new(0, 0, 60, 5);
        assert_eq!(pager.visible_lines(area), 4);
        for kind in [
            ScrollDown, ScrollDown, ScrollDown, ScrollDown, ScrollDown, ScrollDown, ScrollUp,
            ScrollUp,
        ] {
            tx.send(Ok(Event::Mouse(MouseEvent {
                kind,
                column: 0,
                row: 0,
                modifiers: event::KeyModifiers::NONE,
            })))
            .unwrap();
        }
        tx.send(Ok(Event::Key(event::KeyCode::Char('q').into())))
            .unwrap();
        tx.send(Ok(Event::Key(event::KeyEvent::new(
            event::KeyCode::Char('h'),
            event::KeyModifiers::CONTROL,
        ))))
        .unwrap();
        assert!(!events.interrupt_search().unwrap());
        assert_eq!(events.pending.len(), 9);
        tx.send(Ok(Event::Key(event::KeyEvent::new(
            event::KeyCode::Char('c'),
            event::KeyModifiers::CONTROL,
        ))))
        .unwrap();
        assert!(events.interrupt_search().unwrap());
        for last in [8, 10, 8] {
            assert!(matches!(
                events.dispatch(&doc, &mut pager).unwrap(),
                Action::Redraw
            ));
            assert_eq!(pager.visible_lines(area), last);
        }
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
        let mut events = Events {
            keys: Some(events),
            pending: VecDeque::new(),
        };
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
