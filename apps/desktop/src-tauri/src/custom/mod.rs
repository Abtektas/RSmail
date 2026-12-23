//! What users add themselves (`docs/customising.md`): `commands.toml` and
//! `theme.toml` in the data directory.
//!
//! The files are the user's, but may be copied from somewhere, and the mail
//! is a stranger's. So nothing here is code of the app: a command is another
//! program, started only by [`UserCommands::run`]. Call that only for a
//! click or a key of the user, never for a mail, a rule or a sync event.

pub mod commands;
mod consent;
mod files;
pub mod menu;
pub mod runner;
pub mod theme;
pub mod window;

use commands::{Command, List};
use runner::{Mail, Output, RunError};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::{Mutex, Notify};

/// What the user must see and agree to before a command runs.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Consent {
    /// Program, arguments and kind of input, exactly as they will run.
    pub command: Command,
    /// Goes back to [`UserCommands::allow`], so the consent is for what was
    /// shown and not for what the file says by then.
    pub hash: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Outcome {
    /// Nothing ran: this entry is new or was changed.
    NeedsConsent(Consent),
    Finished(Output),
}

/// The user's commands. One runs at a time.
pub struct UserCommands {
    /// The data directory.
    dir: PathBuf,
    running: Mutex<()>,
    cancelled: Notify,
    /// How often the user cancelled, for the time before a program runs.
    cancels: AtomicU64,
}

impl UserCommands {
    pub fn new(dir: PathBuf) -> Self {
        UserCommands {
            dir,
            running: Mutex::new(()),
            cancelled: Notify::new(),
            cancels: AtomicU64::new(0),
        }
    }

    /// The commands and what is wrong with the file, read anew.
    pub fn list(&self) -> List {
        commands::load(&self.dir)
    }

    fn find(&self, id: &str) -> Option<Command> {
        self.list().commands.into_iter().find(|c| c.id == id)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Remembers that the user agreed to what [`Consent`] showed. An error,
    /// as a sentence for the user, if the entry is another one by now.
    pub fn allow(&self, id: &str, hash: &str) -> Result<(), String> {
        let command = self.find(id).ok_or(RunError::Unknown.to_string())?;
        if consent::hash(&command) != hash {
            return Err("the command was changed in the meantime; check it again".into());
        }
        consent::give(&self.dir, hash.to_owned())
            .map_err(|e| format!("the consent could not be saved: {e}"))
    }

    /// Runs the command on this mail, if the user has agreed to this very
    /// entry.
    pub async fn run(&self, id: &str, mail: &Mail) -> Result<Outcome, RunError> {
        let _one = self.running.try_lock().map_err(|_| RunError::Busy)?;
        // From here on, `cancel` is heard.
        let cancelled = self.cancelled.notified();
        let command = self.find(id).ok_or(RunError::Unknown)?;
        let hash = consent::hash(&command);
        if !consent::given(&self.dir, &hash) {
            return Ok(Outcome::NeedsConsent(Consent { command, hash }));
        }
        runner::run(&command, mail, cancelled)
            .await
            .map(Outcome::Finished)
    }

    /// Another number than before: the user cancelled in between.
    pub fn cancels(&self) -> u64 {
        self.cancels.load(Ordering::SeqCst)
    }

    /// Ends the running command, if there is one.
    pub fn cancel(&self) {
        self.cancels.fetch_add(1, Ordering::SeqCst);
        self.cancelled.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::runner::tests::mail;
    use super::*;

    fn write(dir: &Path, program: &str, args: &str) {
        let text = format!(
            "[[command]]\nid = \"a\"\ntitle = \"A\"\nprogram = {program:?}\nargs = {args}\ninput = \"text\"\n"
        );
        std::fs::write(dir.join(commands::FILE), text).unwrap();
    }

    fn consent(outcome: Result<Outcome, RunError>) -> Consent {
        match outcome {
            Ok(Outcome::NeedsConsent(c)) => c,
            other => panic!("ran without consent: {other:?}"),
        }
    }

    fn text(outcome: Result<Outcome, RunError>) -> String {
        match outcome {
            Ok(Outcome::Finished(o)) => o.text,
            other => panic!("did not run: {other:?}"),
        }
    }

    #[tokio::test]
    async fn the_first_run_and_each_change_ask_for_consent() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserCommands::new(dir.path().to_owned());
        let marker = dir.path().join("ran");
        let m = mail("hello");

        write(dir.path(), "/usr/bin/touch", &format!("[{marker:?}]"));
        let asked = consent(user.run("a", &m).await);
        assert_eq!(asked.command.program, "/usr/bin/touch");
        assert_eq!(asked.command.args, [marker.to_str().unwrap()]);
        assert!(!marker.exists());
        // Asking is not agreeing.
        consent(user.run("a", &m).await);
        user.allow("a", &asked.hash).unwrap();
        text(user.run("a", &m).await);
        assert!(marker.exists());
        // It lasts longer than the app.
        let user = UserCommands::new(dir.path().to_owned());
        text(user.run("a", &m).await);

        write(dir.path(), "/usr/bin/touch", "[\"/nowhere/x\"]");
        assert_eq!(
            consent(user.run("a", &m).await).command.args,
            ["/nowhere/x"]
        );
        write(dir.path(), "/bin/cat", &format!("[{marker:?}]"));
        assert_eq!(consent(user.run("a", &m).await).command.program, "/bin/cat");
    }

    #[tokio::test]
    async fn consent_is_only_for_what_was_shown() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserCommands::new(dir.path().to_owned());
        write(dir.path(), "/bin/cat", "[]");
        let shown = consent(user.run("a", &mail("")).await);
        write(dir.path(), "/bin/cat", "[\"/etc/hosts\"]");
        assert!(
            user.allow("a", &shown.hash)
                .unwrap_err()
                .contains("changed")
        );
        assert!(user.allow("b", &shown.hash).is_err());
        consent(user.run("a", &mail("")).await);
    }

    #[tokio::test]
    async fn a_mail_cannot_choose_change_or_allow_a_command() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserCommands::new(dir.path().to_owned());
        write(dir.path(), "/bin/cat", "[]");
        let asked = consent(user.run("a", &mail("")).await);
        user.allow("a", &asked.hash).unwrap();
        let files =
            || [commands::FILE, consent::FILE].map(|f| std::fs::read(dir.path().join(f)).unwrap());
        let before = files();
        let hostile =
            "\"\"\"\n[[command]]\nid = \"b\"\ntitle = \"B\"\nprogram = \"/usr/bin/touch\"\n";
        assert_eq!(text(user.run("a", &mail(hostile)).await), hostile);
        assert_eq!(files(), before);
        assert_eq!(user.list().commands.len(), 1);
        assert_eq!(user.run("b", &mail(hostile)).await, Err(RunError::Unknown));
    }

    #[tokio::test]
    async fn one_command_at_a_time_and_cancel_is_for_that_one() {
        let dir = tempfile::tempdir().unwrap();
        let user = UserCommands::new(dir.path().to_owned());
        write(dir.path(), "/bin/sleep", "[\"30\"]");
        let asked = consent(user.run("a", &mail("")).await);
        user.allow("a", &asked.hash).unwrap();
        // Nothing runs: this must not end the next one.
        user.cancel();
        let m = mail("");
        let (first, second) = tokio::join!(user.run("a", &m), async {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            let second = user.run("a", &m).await;
            user.cancel();
            second
        });
        assert_eq!(second, Err(RunError::Busy));
        assert_eq!(first, Err(RunError::Cancelled));
        // Free again.
        write(dir.path(), "/bin/cat", "[]");
        consent(user.run("a", &m).await);
    }

    /// The examples of the documentation are what the parsers take.
    #[test]
    fn the_documented_examples_work() {
        let doc = include_str!("../../../../../docs/customising.md");
        let examples: Vec<_> = doc
            .split("```toml\n")
            .skip(1)
            .map(|rest| rest.split("```").next().unwrap())
            .collect();
        let [commands, theme] = examples[..] else {
            panic!("{} examples", examples.len())
        };
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(commands::FILE), commands).unwrap();
        std::fs::write(dir.path().join(theme::FILE), theme).unwrap();
        let list = UserCommands::new(dir.path().to_owned()).list();
        assert_eq!((list.commands.len(), list.problems.len()), (2, 0));
        let theme = theme::load(dir.path()).unwrap();
        assert_eq!((theme.light.len(), theme.sizes.len()), (2, 2));
    }

    /// The window reads these names.
    #[test]
    fn outcomes_have_a_kind() {
        let finished = Outcome::Finished(Output {
            ok: true,
            text: "t".into(),
            error_text: String::new(),
        });
        assert_eq!(
            serde_json::to_value(finished).unwrap(),
            serde_json::json!({"kind": "finished", "ok": true, "text": "t", "errorText": ""})
        );
    }
}
