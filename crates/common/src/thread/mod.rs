use std::collections::HashMap;
use std::iter::FusedIterator;
use std::sync::mpsc;
use std::thread::{Scope, ScopedJoinHandle, ThreadId, current};

///////////////////////////////////////////////////////////////////////////////

#[derive(Debug)]
pub struct ScopedJoinSet<'scope, T> {
    handles: HashMap<ThreadId, ScopedJoinHandle<'scope, T>>,
    finished: (mpsc::Sender<ThreadId>, mpsc::Receiver<ThreadId>),
}

impl<'scope, T> ScopedJoinSet<'scope, T> {
    #[must_use]
    pub fn new() -> Self {
        Self {
            handles: HashMap::new(),
            finished: mpsc::channel(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.handles.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.handles.is_empty()
    }

    pub fn spawn<'env, F>(&mut self, scope: &'scope Scope<'scope, 'env>, f: F)
    where
        F: FnOnce() -> T + Send + 'scope,
        T: Send + 'scope,
    {
        let finished = self.finished.0.clone();

        let handle = scope.spawn(move || {
            let output = f();
            let _ = finished.send(current().id());
            output
        });

        self.handles.insert(handle.thread().id(), handle);
    }

    /// # Panics
    ///
    /// If any thread panics.
    pub fn join_one(&mut self) -> Option<T> {
        if self.handles.is_empty() {
            return None;
        }

        let id = self.finished.1.recv().expect("all threads panicked");
        let handle = self
            .handles
            .remove(&id)
            .expect("thread was joined previously");

        Some(handle.join().expect("a thread panicked"))
    }

    pub fn join(&mut self) -> Join<'_, 'scope, T> {
        Join(self)
    }
}

#[derive(Debug)]
pub struct Join<'a, 'scope, T>(&'a mut ScopedJoinSet<'scope, T>);

impl<T> Iterator for Join<'_, '_, T> {
    type Item = T;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.join_one()
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let len = self.0.len();
        (len, Some(len))
    }
}

impl<T> ExactSizeIterator for Join<'_, '_, T> {
    fn len(&self) -> usize {
        self.0.len()
    }
}

impl<T> FusedIterator for Join<'_, '_, T> {}
