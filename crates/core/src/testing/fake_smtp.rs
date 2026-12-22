use crate::smtp::{SendFuture, SmtpError, SmtpSender};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

/// One message the fake server accepted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SentMail {
    pub from: String,
    pub rcpt: Vec<String>,
    pub raw: Vec<u8>,
}

#[derive(Default)]
struct State {
    sent: Vec<SentMail>,
    attempts: usize,
    failures: VecDeque<SmtpError>,
}

/// An SMTP server in memory. Clones share state.
#[derive(Clone, Default)]
pub struct FakeSmtp {
    state: Arc<Mutex<State>>,
}

impl FakeSmtp {
    pub fn new() -> Self {
        Self::default()
    }

    /// Messages accepted so far.
    pub fn sent(&self) -> Vec<SentMail> {
        self.state.lock().unwrap().sent.clone()
    }

    /// Calls to `send`, failed ones included.
    pub fn attempts(&self) -> usize {
        self.state.lock().unwrap().attempts
    }

    /// The next `send` fails with `e` (queued in order).
    pub fn fail_next(&self, e: SmtpError) {
        self.state.lock().unwrap().failures.push_back(e);
    }
}

impl SmtpSender for FakeSmtp {
    fn send<'a>(
        &'a self,
        envelope_from: &'a str,
        rcpt: &'a [String],
        raw: &'a [u8],
    ) -> SendFuture<'a> {
        let mut s = self.state.lock().unwrap();
        s.attempts += 1;
        let out = match s.failures.pop_front() {
            Some(e) => Err(e),
            None => {
                s.sent.push(SentMail {
                    from: envelope_from.to_owned(),
                    rcpt: rcpt.to_vec(),
                    raw: raw.to_vec(),
                });
                Ok(())
            }
        };
        Box::pin(async move { out })
    }
}
