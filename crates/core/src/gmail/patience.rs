//! A stream that gives up on a silent peer.
//!
//! A connection that died while the Mac slept gives no error: a read on it
//! waits forever. The limit is on silence, not on a whole command, so a
//! large mail on a slow line may take as long as it needs.

use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::time::{Sleep, sleep};

/// Fails a read or write with [`io::ErrorKind::TimedOut`] when no byte
/// moved for `limit`.
#[derive(Debug)]
pub(super) struct Patience<S> {
    inner: S,
    limit: Option<Duration>,
    /// Runs while a read or write waits.
    timer: Option<Pin<Box<Sleep>>>,
}

impl<S> Patience<S> {
    pub(super) fn new(inner: S, limit: Duration) -> Self {
        Patience {
            inner,
            limit: Some(limit),
            timer: None,
        }
    }

    /// `None` waits forever.
    pub(super) fn set_limit(&mut self, limit: Option<Duration>) {
        self.limit = limit;
        self.timer = None;
    }

    fn watch<T>(&mut self, cx: &mut Context<'_>, p: Poll<io::Result<T>>) -> Poll<io::Result<T>> {
        let (Poll::Pending, Some(limit)) = (&p, self.limit) else {
            self.timer = None;
            return p;
        };
        let timer = self.timer.get_or_insert_with(|| Box::pin(sleep(limit)));
        if timer.as_mut().poll(cx).is_pending() {
            return Poll::Pending;
        }
        self.timer = None;
        Poll::Ready(Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the server did not answer",
        )))
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Patience<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let p = Pin::new(&mut this.inner).poll_read(cx, buf);
        this.watch(cx, p)
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Patience<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let p = Pin::new(&mut this.inner).poll_write(cx, buf);
        this.watch(cx, p)
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let p = Pin::new(&mut this.inner).poll_flush(cx);
        this.watch(cx, p)
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        let p = Pin::new(&mut this.inner).poll_shutdown(cx);
        this.watch(cx, p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const LIMIT: Duration = Duration::from_secs(60);

    #[tokio::test(start_paused = true)]
    async fn slow_answer_is_read_to_its_end() {
        let (ours, mut theirs) = tokio::io::duplex(64);
        let mut ours = Patience::new(ours, LIMIT);
        let mut got = [0; 5];
        let (_, r) = tokio::join!(
            async {
                for _ in 0..5 {
                    sleep(Duration::from_secs(40)).await;
                    theirs.write_all(b"x").await.unwrap();
                }
            },
            ours.read_exact(&mut got)
        );
        r.unwrap();
        assert_eq!(&got, b"xxxxx");
    }

    #[tokio::test(start_paused = true)]
    async fn silent_peer_ends_reads_and_writes() {
        let (ours, _theirs) = tokio::io::duplex(4);
        let mut ours = Patience::new(ours, LIMIT);
        let e = ours.read_u8().await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
        let e = ours.write_all(b"more than four").await.unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::TimedOut);
    }

    #[tokio::test(start_paused = true)]
    async fn no_limit_waits() {
        let (ours, _theirs) = tokio::io::duplex(4);
        let mut ours = Patience::new(ours, LIMIT);
        ours.set_limit(None);
        let r = tokio::time::timeout(10 * LIMIT, ours.read_u8()).await;
        assert!(r.is_err(), "still waiting");
    }
}
