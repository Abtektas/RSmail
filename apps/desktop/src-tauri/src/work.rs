//! Work of macOS on one mail, which ends when the mail is closed: a
//! translation or a summary.

use crate::commands::{CmdResult, err};
use roligmail_core::translate::Cancel;
use std::collections::BTreeMap;
use std::sync::Mutex;
use tauri::async_runtime::spawn_blocking;

#[derive(Default)]
pub struct Work {
    /// One at a time: macOS does them in turn anyway, and two for the same
    /// mail would do the same twice.
    turn: tokio::sync::Mutex<()>,
    running: Mutex<Running>,
}

#[derive(Default)]
struct Running {
    /// By the number of the request; two can be for the same mail.
    of: BTreeMap<u64, (u64, Cancel)>,
    last: u64,
}

impl Running {
    fn add(&mut self, mail: u64) -> (u64, Cancel) {
        self.last += 1;
        let cancel = Cancel::new();
        self.of.insert(self.last, (mail, cancel.clone()));
        (self.last, cancel)
    }

    fn stop(&self, mail: u64) {
        for (_, cancel) in self.of.values().filter(|(m, _)| *m == mail) {
            cancel.cancel();
        }
    }
}

impl Work {
    /// Runs `work` for `mail` on a worker thread when its turn comes.
    pub async fn run<T: Send + 'static>(
        &self,
        mail: u64,
        work: impl FnOnce(&Cancel) -> CmdResult<T> + Send + 'static,
    ) -> CmdResult<T> {
        let (number, cancel) = self.running.lock().unwrap().add(mail);
        let _turn = self.turn.lock().await;
        let answer = spawn_blocking(move || work(&cancel)).await.map_err(err);
        self.running.lock().unwrap().of.remove(&number);
        answer?
    }

    /// The mail was closed.
    pub fn stop(&self, mail: u64) {
        self.running.lock().unwrap().stop(mail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_mail_stops_only_its_own_work() {
        let mut running = Running::default();
        let (first, a) = running.add(7);
        let (_, b) = running.add(7);
        let (_, other) = running.add(8);
        running.of.remove(&first);
        running.stop(7);
        assert!(!a.is_cancelled() && b.is_cancelled() && !other.is_cancelled());
    }
}
