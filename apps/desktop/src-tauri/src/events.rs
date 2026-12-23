//! Forwards core events to the window, merging bursts of
//! `ThreadsChanged` into one event per 50 ms (main design §9).

use roligmail_core::events::{CoreEvent, SyncHealth};
use std::time::Duration;
use tokio::sync::broadcast::{self, error::RecvError};
use tokio::time::Instant;

const WINDOW: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    /// Empty when events were missed: the window refetches everything.
    ThreadsChanged(Vec<u64>),
    NewMail(Vec<u64>),
    SyncStatus(SyncHealth),
    OpFailed {
        thrid: u64,
        kind: String,
        subject: String,
    },
    Sent {
        draft_id: i64,
    },
    SendFailed {
        draft_id: i64,
        reason: String,
    },
    SendRetrying {
        draft_id: i64,
        reason: String,
    },
    OutboxChanged,
    DraftsChanged,
}

fn merge(into: &mut Vec<u64>, ids: Vec<u64>) {
    for id in ids {
        if !into.contains(&id) {
            into.push(id);
        }
    }
}

/// Runs until the core's event bus closes.
pub async fn forward(mut rx: broadcast::Receiver<CoreEvent>, mut emit: impl FnMut(Outgoing)) {
    let mut pending: Option<(Instant, Vec<u64>)> = None;
    loop {
        let event = match &pending {
            Some((deadline, _)) => tokio::select! {
                e = rx.recv() => e,
                _ = tokio::time::sleep_until(*deadline) => {
                    let (_, ids) = pending.take().unwrap();
                    emit(Outgoing::ThreadsChanged(ids));
                    continue;
                }
            },
            None => rx.recv().await,
        };
        match event {
            Ok(CoreEvent::ThreadsChanged(ids)) => {
                let p = pending.get_or_insert_with(|| (Instant::now() + WINDOW, Vec::new()));
                merge(&mut p.1, ids);
            }
            Ok(CoreEvent::NewMail(ids)) => emit(Outgoing::NewMail(ids)),
            Ok(CoreEvent::SyncStatus(h)) => emit(Outgoing::SyncStatus(h)),
            // The `SyncStatus` sent with it carries `SyncProblem::SignedOut`.
            Ok(CoreEvent::AuthRequired) => {}
            Ok(CoreEvent::OpFailed {
                thrid,
                kind,
                subject,
            }) => emit(Outgoing::OpFailed {
                thrid,
                kind,
                subject,
            }),
            Ok(CoreEvent::Sent { draft_id }) => emit(Outgoing::Sent { draft_id }),
            Ok(CoreEvent::SendFailed { draft_id, reason }) => {
                emit(Outgoing::SendFailed { draft_id, reason })
            }
            Ok(CoreEvent::SendRetrying { draft_id, reason }) => {
                emit(Outgoing::SendRetrying { draft_id, reason })
            }
            Ok(CoreEvent::OutboxChanged) => emit(Outgoing::OutboxChanged),
            Ok(CoreEvent::DraftsChanged) => emit(Outgoing::DraftsChanged),
            Err(RecvError::Lagged(_)) => {
                pending
                    .get_or_insert_with(|| (Instant::now() + WINDOW, Vec::new()))
                    .1
                    .clear();
                emit(Outgoing::ThreadsChanged(Vec::new()));
                emit(Outgoing::DraftsChanged);
                pending = None;
            }
            Err(RecvError::Closed) => {
                if let Some((_, ids)) = pending.take() {
                    emit(Outgoing::ThreadsChanged(ids));
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    #[tokio::test(start_paused = true)]
    async fn debounce_merges_ids() {
        let (tx, rx) = broadcast::channel(16);
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink = out.clone();
        let task = tokio::spawn(forward(rx, move |o| sink.lock().unwrap().push(o)));
        tx.send(CoreEvent::ThreadsChanged(vec![1, 2])).unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
        tx.send(CoreEvent::ThreadsChanged(vec![2, 3])).unwrap();
        tx.send(CoreEvent::NewMail(vec![9])).unwrap();
        tx.send(CoreEvent::ThreadsChanged(vec![4])).unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(
            *out.lock().unwrap(),
            vec![
                Outgoing::NewMail(vec![9]),
                Outgoing::ThreadsChanged(vec![1, 2, 3, 4])
            ]
        );
        drop(tx);
        task.await.unwrap();
    }

    #[tokio::test]
    async fn op_failed_is_forwarded() {
        let (tx, rx) = broadcast::channel(16);
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink = out.clone();
        let task = tokio::spawn(forward(rx, move |o| sink.lock().unwrap().push(o)));
        tx.send(CoreEvent::OpFailed {
            thrid: 7,
            kind: "archive".into(),
            subject: "Hello".into(),
        })
        .unwrap();
        drop(tx);
        task.await.unwrap();
        assert_eq!(
            *out.lock().unwrap(),
            vec![Outgoing::OpFailed {
                thrid: 7,
                kind: "archive".into(),
                subject: "Hello".into()
            }]
        );
    }

    #[tokio::test]
    async fn send_events_are_forwarded() {
        let (tx, rx) = broadcast::channel(16);
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink = out.clone();
        let task = tokio::spawn(forward(rx, move |o| sink.lock().unwrap().push(o)));
        tx.send(CoreEvent::OutboxChanged).unwrap();
        tx.send(CoreEvent::Sent { draft_id: 3 }).unwrap();
        tx.send(CoreEvent::SendFailed {
            draft_id: 4,
            reason: "550 no".into(),
        })
        .unwrap();
        drop(tx);
        task.await.unwrap();
        assert_eq!(
            *out.lock().unwrap(),
            vec![
                Outgoing::OutboxChanged,
                Outgoing::Sent { draft_id: 3 },
                Outgoing::SendFailed {
                    draft_id: 4,
                    reason: "550 no".into()
                },
            ]
        );
    }

    #[tokio::test]
    async fn send_retrying_is_forwarded() {
        let (tx, rx) = broadcast::channel(16);
        let out = Arc::new(Mutex::new(Vec::new()));
        let sink = out.clone();
        let task = tokio::spawn(forward(rx, move |o| sink.lock().unwrap().push(o)));
        tx.send(CoreEvent::SendRetrying {
            draft_id: 2,
            reason: "421".into(),
        })
        .unwrap();
        drop(tx);
        task.await.unwrap();
        assert_eq!(
            *out.lock().unwrap(),
            vec![Outgoing::SendRetrying {
                draft_id: 2,
                reason: "421".into()
            }]
        );
    }
}
