//! Output history is independent of the single input lease.
pub use lumo_ports::{TerminalInput as Event, TerminalIo};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, watch};
#[derive(Default)]
struct History {
    first: u64,
    frames: VecDeque<Arc<Event>>,
    bytes: usize,
    owner: u64,
    next_owner: u64,
    size: (u16, u16),
}
impl History {
    fn next(&self) -> u64 {
        self.first + self.frames.len() as u64
    }
    fn cost(event: &Event) -> usize {
        match event {
            Event::Bytes(data) => data.len(),
            Event::Resize(..) => 4,
        }
    }
    fn push(&mut self, event: Event) {
        if let Event::Resize(rows, cols) = event {
            self.size = (rows, cols)
        }
        self.bytes += Self::cost(&event);
        self.frames.push_back(Arc::new(event));
        while self.frames.len() > 4096 || self.bytes > 1024 * 1024 {
            if let Some(old) = self.frames.pop_front() {
                self.bytes -= Self::cost(&old);
                self.first += 1;
            }
        }
    }
}
pub struct Terminal {
    history: Mutex<History>,
    changed: watch::Sender<()>,
    control: watch::Sender<u64>,
    input: mpsc::Sender<(u64, Event)>,
    stop: watch::Sender<bool>,
}
#[derive(Debug)]
pub enum AttachError {
    Busy,
    Gap,
    Closed,
}
pub struct Attachment {
    term: Arc<Terminal>,
    owner: u64,
    pub start: u64,
    pub replay_end: u64,
    pub size: (u16, u16),
    pub updates: watch::Receiver<()>,
}
impl Terminal {
    pub fn channel() -> (Arc<Self>, TerminalIo, tokio::task::JoinHandle<()>) {
        let (tx, input) = mpsc::channel(16);
        let (output, mut rx) = mpsc::channel(16);
        let (control_tx, control) = watch::channel(0);
        let (stop_tx, stop) = watch::channel(false);
        let term = Arc::new(Self {
            history: Mutex::new(History {
                size: (24, 80),
                ..Default::default()
            }),
            changed: watch::channel(()).0,
            input: tx,
            control: control_tx,
            stop: stop_tx,
        });
        let sink = term.clone();
        let pump = tokio::spawn(async move {
            while let Some(event) = rx.recv().await {
                let Ok(mut h) = sink.history.lock() else {
                    break;
                };
                h.push(event);
                sink.changed.send_replace(());
            }
            sink.close()
        });
        (
            term,
            TerminalIo {
                input,
                output,
                control,
                stop,
            },
            pump,
        )
    }
    pub fn close(&self) {
        self.stop.send_replace(true);
        self.changed.send_replace(());
    }
    pub fn attach(
        self: &Arc<Self>,
        seq: u64,
        takeover: bool,
        reset: bool,
    ) -> Result<Attachment, AttachError> {
        let mut h = self.history.lock().map_err(|_| AttachError::Closed)?;
        if *self.stop.borrow() {
            return Err(AttachError::Closed);
        }
        if h.owner != 0 && !takeover {
            return Err(AttachError::Busy);
        }
        if !reset && (seq < h.first || seq > h.next()) {
            return Err(AttachError::Gap);
        }
        h.next_owner += 1;
        h.owner = h.next_owner;
        self.control.send_replace(h.owner);
        self.changed.send_replace(());
        Ok(Attachment {
            term: self.clone(),
            owner: h.owner,
            start: if reset { h.next() } else { seq },
            replay_end: h.next(),
            size: h.size,
            updates: self.changed.subscribe(),
        })
    }
}
impl Attachment {
    pub fn frame(&self, seq: u64) -> Result<Option<Arc<Event>>, AttachError> {
        let h = self.term.history.lock().map_err(|_| AttachError::Closed)?;
        if h.owner != self.owner {
            return Err(AttachError::Busy);
        }
        if seq < h.first || seq > h.next() {
            return Err(AttachError::Gap);
        }
        let frame = h.frames.get((seq - h.first) as usize).cloned();
        if frame.is_none() && *self.term.stop.borrow() {
            return Err(AttachError::Closed);
        }
        Ok(frame)
    }
    pub fn send(&self, event: Event) -> bool {
        let Ok(h) = self.term.history.lock() else {
            return false;
        };
        h.owner == self.owner
            && !*self.term.stop.borrow()
            && self.term.input.try_send((self.owner, event)).is_ok()
    }
}
impl Drop for Attachment {
    fn drop(&mut self) {
        if let Ok(mut h) = self.term.history.lock()
            && h.owner == self.owner
        {
            h.owner = 0;
            self.term.control.send_replace(0);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn bounded_history_and_control() {
        let (t, mut io, pump) = Terminal::channel();
        let first = t.attach(0, false, false).unwrap();
        assert!(matches!(t.attach(0, false, false), Err(AttachError::Busy)));
        let mut second = t.attach(0, true, false).unwrap();
        assert!(!first.send(Event::Bytes(vec![42])));
        drop(first);
        assert!(second.send(Event::Resize(32, 100)));
        assert!(io.input.recv().await.is_some());
        for _ in 0..129 {
            io.output.send(Event::Bytes(vec![1; 8192])).await.unwrap();
        }
        while !matches!(second.frame(0), Err(AttachError::Gap)) {
            second.updates.changed().await.unwrap();
        }
        drop(second);
        assert!(matches!(t.attach(0, false, false), Err(AttachError::Gap)));
        assert_eq!(t.attach(0, false, true).unwrap().start, 129);
        drop(io);
        pump.await.unwrap();
    }
}
