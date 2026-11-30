use std::io::{self, Read};

/// Counts bytes flowing through readers and reports `(done, total)`.
pub(crate) struct Tracker<'a> {
    done: u64,
    total: u64,
    callback: &'a mut dyn FnMut(u64, u64),
}

impl<'a> Tracker<'a> {
    pub(crate) fn new(total: u64, callback: &'a mut dyn FnMut(u64, u64)) -> Self {
        callback(0, total);
        Self { done: 0, total, callback }
    }

    fn add(&mut self, n: usize) {
        self.done += n as u64;
        (self.callback)(self.done, self.total);
    }
}

/// A reader that reports every read to a [`Tracker`].
pub(crate) struct TrackedReader<'t, 'a, R> {
    inner: R,
    tracker: &'t mut Tracker<'a>,
}

impl<'t, 'a, R> TrackedReader<'t, 'a, R> {
    pub(crate) fn new(inner: R, tracker: &'t mut Tracker<'a>) -> Self {
        Self { inner, tracker }
    }
}

impl<R: Read> Read for TrackedReader<'_, '_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.tracker.add(n);
        Ok(n)
    }
}
