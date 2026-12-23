//! Runs one of the user's commands on one mail.
//!
//! Without a shell: the program and its arguments are what `commands.toml`
//! says, and the mail goes only to standard input. The program leads its own
//! process group, and that group is ended when the run is over, however it
//! ends. A program that leaves its group on purpose (`setsid`) is not found
//! again; it is the user's own.

use super::commands::{Command, Input};
use serde::Serialize;
use std::fmt;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::pin::pin;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

const LIMITS: Limits = Limits {
    time: Duration::from_secs(60),
    output: 1024 * 1024,
};

/// How long output may still come after the program and its group ended.
const DRAIN: Duration = Duration::from_secs(1);

#[derive(Clone, Copy)]
struct Limits {
    time: Duration,
    /// Bytes, for standard output and standard error each.
    output: usize,
}

/// What a command gets to know of a mail (`docs/customising.md`). The names
/// are a promise to the users' programs.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Mail {
    pub from: Address,
    pub to: Vec<String>,
    pub cc: Vec<String>,
    /// Unix seconds.
    pub date: i64,
    pub subject: String,
    /// The mail as plain text.
    pub text: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Address {
    pub name: Option<String>,
    pub address: String,
}

/// What the program answered: plain text, to be shown and nothing else.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Output {
    /// The program reported success (exit status 0).
    pub ok: bool,
    pub text: String,
    /// What it wrote to standard error.
    pub error_text: String,
}

/// Why there is no output. No text of the program or the mail in it.
#[derive(Debug, PartialEq, Eq)]
pub enum RunError {
    /// `commands.toml` has no usable command with this id.
    Unknown,
    /// Another command is running.
    Busy,
    /// The program file is missing, not executable, or others can change it.
    Program(&'static str),
    NotStarted(io::ErrorKind),
    TimedOut,
    Cancelled,
    TooMuchOutput,
    /// It ended, but something it started outside its group did not.
    StillOpen,
}

impl fmt::Display for RunError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            RunError::Unknown => f.write_str("commands.toml has no such command"),
            RunError::Busy => f.write_str("another command is still running"),
            RunError::Program(why) => write!(f, "the program {why}"),
            RunError::NotStarted(e) => write!(f, "the program did not start: {e}"),
            RunError::TimedOut => write!(
                f,
                "the program took more than {} seconds and was ended",
                LIMITS.time.as_secs()
            ),
            RunError::Cancelled => f.write_str("cancelled"),
            RunError::TooMuchOutput => write!(
                f,
                "the program wrote more than {} KB and was ended",
                LIMITS.output / 1024
            ),
            RunError::StillOpen => {
                f.write_str("the program left something running that keeps its output open")
            }
        }
    }
}

impl std::error::Error for RunError {}

fn stdin_of(input: Input, mail: &Mail) -> Vec<u8> {
    #[derive(Serialize)]
    struct Versioned<'a> {
        version: u32,
        #[serde(flatten)]
        mail: &'a Mail,
    }
    match input {
        Input::Json => serde_json::to_vec(&Versioned { version: 1, mail })
            .expect("strings and numbers are valid JSON"),
        Input::Text => mail.text.clone().into_bytes(),
    }
}

/// Runs `command` to its end, or until `cancelled` is ready. Only
/// `UserCommands::run` calls this, after the consent check.
pub(super) async fn run(
    command: &Command,
    mail: &Mail,
    cancelled: impl Future<Output = ()>,
) -> Result<Output, RunError> {
    run_within(LIMITS, command, mail, cancelled).await
}

async fn run_within(
    limits: Limits,
    command: &Command,
    mail: &Mail,
    cancelled: impl Future<Output = ()>,
) -> Result<Output, RunError> {
    check_program(Path::new(&command.program))?;
    let stdin = stdin_of(command.input, mail);
    // The two first branches drop the run, which ends the group.
    tokio::select! {
        biased;
        () = cancelled => Err(RunError::Cancelled),
        () = tokio::time::sleep(limits.time) => Err(RunError::TimedOut),
        result = to_end(command, stdin, limits.output) => result,
    }
}

/// The consent names the program, not what is in it. So nobody else may be
/// able to change the file. A link is followed: Homebrew installs links.
fn check_program(path: &Path) -> Result<(), RunError> {
    let meta = std::fs::metadata(path).map_err(|_| RunError::Program("was not found"))?;
    if !meta.is_file() || meta.mode() & 0o111 == 0 {
        return Err(RunError::Program("is not an executable file"));
    }
    if others_can_change(meta.uid(), meta.mode()) {
        return Err(RunError::Program("can be changed by other users"));
    }
    Ok(())
}

/// The owner can always change a file, whatever its mode says.
fn others_can_change(owner: u32, mode: u32) -> bool {
    // SAFETY: only reads the id of this process.
    let me = unsafe { libc::geteuid() };
    !(owner == 0 || owner == me) || mode & 0o022 != 0
}

/// Ends every process of the group when dropped.
struct Group(libc::pid_t);

impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: only sends a signal. The id is that of our child: this
        // runs before the child is reaped, or right after it, long before
        // macOS gives out the same number again.
        unsafe { libc::killpg(self.0, libc::SIGKILL) };
    }
}

async fn to_end(command: &Command, input: Vec<u8>, max: usize) -> Result<Output, RunError> {
    let mut cmd = tokio::process::Command::new(&command.program);
    cmd.args(&command.args)
        .env_clear()
        .envs(environment())
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| RunError::NotStarted(e.kind()))?;
    let group = Group(child.id().expect("not reaped yet") as libc::pid_t);

    let mut stdin = child.stdin.take().expect("piped");
    let stdout = child.stdout.take().expect("piped");
    let stderr = child.stderr.take().expect("piped");
    let feed = async move {
        // A program may end or close its input without reading all of it.
        let _ = stdin.write_all(&input).await;
        Ok(())
    };
    // All three at once: a program that writes before it has read everything
    // would otherwise wait for us while we wait for it.
    let mut pipes =
        pin!(async { tokio::try_join!(feed, read_up_to(stdout, max), read_up_to(stderr, max)) });

    let (status, ((), text, error_text)) = tokio::select! {
        done = &mut pipes => {
            let done = done?;
            (child.wait().await, done)
        }
        status = child.wait() => {
            // What it left behind must not hold the pipes open.
            drop(group);
            let rest = tokio::time::timeout(DRAIN, pipes).await;
            (status, rest.map_err(|_| RunError::StillOpen)??)
        }
    };
    Ok(Output {
        ok: status.is_ok_and(|s| s.success()),
        text: plain(&text),
        error_text: plain(&error_text),
    })
}

/// Only what programs need to find their files; nothing of Roligmail's own
/// environment beyond that, and nothing of the mail.
fn environment() -> impl Iterator<Item = (&'static str, std::ffi::OsString)> {
    let kept = ["HOME", "USER", "LOGNAME", "TMPDIR"]
        .into_iter()
        .filter_map(|name| Some((name, std::env::var_os(name)?)));
    let fixed = [
        ("PATH", "/usr/bin:/bin:/usr/sbin:/sbin"),
        // UTF-8 in and out.
        ("LANG", "en_US.UTF-8"),
    ];
    kept.chain(fixed.map(|(name, value)| (name, value.into())))
}

async fn read_up_to(from: impl AsyncRead + Unpin, max: usize) -> Result<Vec<u8>, RunError> {
    let mut bytes = Vec::new();
    // A read error ends the output like its end does.
    let _ = from.take(max as u64 + 1).read_to_end(&mut bytes).await;
    if bytes.len() > max {
        return Err(RunError::TooMuchOutput);
    }
    Ok(bytes)
}

/// Text without control characters, except line breaks and tabs.
fn plain(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .replace("\r\n", "\n")
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect()
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use std::future::pending;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::time::Instant;

    const QUICK: Limits = Limits {
        time: Duration::from_secs(2),
        output: 64 * 1024,
    };

    pub(in crate::custom) fn mail(text: &str) -> Mail {
        Mail {
            from: Address {
                name: Some("Shop".into()),
                address: "shop@example.com".into(),
            },
            to: vec!["me@example.com".into()],
            cc: vec![],
            date: 1_766_000_000,
            subject: "Hello".into(),
            text: text.into(),
        }
    }

    fn command(program: &str, args: &[&str], input: Input) -> Command {
        Command {
            id: "test".into(),
            title: "Test".into(),
            key: None,
            program: program.into(),
            args: args.iter().map(|a| (*a).to_owned()).collect(),
            input,
        }
    }

    /// The shell is the program under test here, never Roligmail's own doing.
    fn script(text: &str) -> Command {
        command("/bin/sh", &["-c", text], Input::Text)
    }

    async fn output(command: &Command, mail: &Mail) -> Output {
        run(command, mail, pending()).await.unwrap()
    }

    /// Whether the process whose id the script wrote to `file` is gone.
    async fn gone(file: &Path) -> bool {
        let pid: libc::pid_t = std::fs::read_to_string(file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        for _ in 0..100 {
            // SAFETY: signal 0 only asks whether the process exists.
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        false
    }

    /// Starts a second process and writes down its id.
    fn with_helper(dir: &Path, then: &str) -> (Command, PathBuf) {
        let file = dir.join("pid");
        let text = format!("sleep 600 & echo $! > '{}'; {then}", file.display());
        (script(&text), file)
    }

    const HOSTILE: &[&str] = &[
        "'; touch pwned; '",
        "\" && touch pwned && \"",
        "$(touch pwned) `touch pwned` ${HOME}",
        "a\nb\r\n--flag\n-rf /",
        "nul \0 and more",
        "| tee pwned > pwned & ; exit 1",
        "%s%n \\0 \u{202e} \u{1b}[2J",
    ];

    #[tokio::test]
    async fn hostile_text_arrives_unchanged_on_standard_input_only() {
        // Tells everything the program can see: arguments, environment, input.
        let all = r#"printf '%s\n' "$#" "$@"; env | sort; printf 'INPUT\n'; od -An -v -tx1"#;
        let c = command(
            "/bin/sh",
            &["-c", all, "sh", "fixed one", "$(two)"],
            Input::Text,
        );
        let before = |o: &Output| o.text.split_once("INPUT\n").unwrap().0.to_owned();
        let harmless = before(&output(&c, &mail("harmless")).await);
        assert!(harmless.starts_with("2\nfixed one\n$(two)\n"), "{harmless}");
        for text in HOSTILE {
            let got = output(&c, &mail(text)).await;
            assert!(got.ok);
            assert_eq!(before(&got), harmless, "{text:?}");
            let hex: String = got.text.split_once("INPUT\n").unwrap().1.to_owned();
            let bytes: Vec<u8> = hex
                .split_whitespace()
                .map(|h| u8::from_str_radix(h, 16).unwrap())
                .collect();
            assert_eq!(bytes, text.as_bytes());
        }
    }

    #[tokio::test]
    async fn json_holds_hostile_text_as_one_value() {
        let c = command("/bin/cat", &[], Input::Json);
        for text in HOSTILE {
            let mut m = mail(text);
            m.subject = (*text).to_owned();
            m.from.name = Some((*text).to_owned());
            let got = output(&c, &m).await;
            // One line, so a program can read line by line.
            assert_eq!(got.text.lines().count(), 1);
            let json: serde_json::Value = serde_json::from_str(&got.text).unwrap();
            assert_eq!(
                json,
                serde_json::json!({
                    "version": 1,
                    "from": {"name": text, "address": "shop@example.com"},
                    "to": ["me@example.com"],
                    "cc": [],
                    "date": 1_766_000_000,
                    "subject": text,
                    "text": text,
                })
            );
        }
    }

    #[tokio::test]
    async fn a_very_large_mail_arrives_whole() {
        let text = "x".repeat(20_000_000);
        let c = command("/usr/bin/wc", &["-c"], Input::Text);
        let got = output(&c, &mail(&text)).await;
        assert_eq!(got.text.trim(), "20000000");
    }

    #[tokio::test]
    async fn a_program_that_writes_while_it_reads_does_not_lock_up() {
        let c = command("/bin/cat", &[], Input::Text);
        let text = "0123456789".repeat(100_000);
        assert_eq!(output(&c, &mail(&text)).await.text, text);
    }

    #[tokio::test]
    async fn the_environment_is_small() {
        let c = command("/usr/bin/env", &[], Input::Text);
        let text = output(&c, &mail("")).await.text;
        for line in text.lines() {
            let name = line.split('=').next().unwrap();
            assert!(
                // macOS adds the last one itself.
                [
                    "HOME",
                    "USER",
                    "LOGNAME",
                    "TMPDIR",
                    "PATH",
                    "LANG",
                    "__CF_USER_TEXT_ENCODING"
                ]
                .contains(&name),
                "{name}"
            );
        }
        assert!(text.contains("PATH=/usr/bin:/bin:/usr/sbin:/sbin"));
    }

    #[tokio::test]
    async fn a_program_that_ignores_its_input_is_no_error() {
        let big = mail(&"x".repeat(5_000_000));
        let c = command("/bin/echo", &["done"], Input::Text);
        assert_eq!(output(&c, &big).await.text, "done\n");
        let c = script("exec <&-; echo closed");
        assert_eq!(output(&c, &big).await.text, "closed\n");
    }

    #[tokio::test]
    async fn a_program_that_hangs_is_ended_with_its_helpers() {
        let runs = [
            "sleep 600",
            // Ignores the polite signals, and its input.
            "trap '' TERM INT HUP; while :; do sleep 1; done",
            // Closes its output, but stays.
            "exec >&- 2>&-; sleep 600",
        ]
        .map(|then| {
            tokio::spawn(async move {
                let dir = tempfile::tempdir().unwrap();
                let (c, pid) = with_helper(dir.path(), then);
                let start = Instant::now();
                let big = mail(&"x".repeat(1_000_000));
                let got = run_within(QUICK, &c, &big, pending()).await;
                assert_eq!(got, Err(RunError::TimedOut), "{then}");
                assert!(start.elapsed() < Duration::from_secs(10));
                assert!(gone(&pid).await, "{then}");
            })
        });
        for run in runs {
            run.await.unwrap();
        }
    }

    #[tokio::test]
    async fn cancelling_ends_the_group() {
        let dir = tempfile::tempdir().unwrap();
        let (c, pid) = with_helper(dir.path(), "sleep 600");
        let cancel = async {
            while !std::fs::read_to_string(&pid).is_ok_and(|s| s.ends_with('\n')) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        assert_eq!(run(&c, &mail(""), cancel).await, Err(RunError::Cancelled));
        assert!(gone(&pid).await);
    }

    #[tokio::test]
    async fn a_flood_ends_the_program() {
        let limits = Limits {
            time: Duration::from_secs(30),
            ..QUICK
        };
        for c in [command("/usr/bin/yes", &[], Input::Text), script("yes >&2")] {
            let start = Instant::now();
            let got = run_within(limits, &c, &mail(""), pending()).await;
            assert_eq!(got, Err(RunError::TooMuchOutput));
            assert!(start.elapsed() < Duration::from_secs(10));
        }
    }

    #[tokio::test]
    async fn output_up_to_the_limit_is_kept() {
        let c = command("/bin/cat", &[], Input::Text);
        let full = "x".repeat(QUICK.output);
        let got = run_within(QUICK, &c, &mail(&full), pending()).await;
        assert_eq!(got.unwrap().text, full);
        let got = run_within(QUICK, &c, &mail(&format!("{full}x")), pending()).await;
        assert_eq!(got, Err(RunError::TooMuchOutput));
    }

    #[tokio::test]
    async fn a_helper_left_behind_does_not_hold_up_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (c, pid) = with_helper(dir.path(), "echo answer");
        let start = Instant::now();
        let got = output(&c, &mail("")).await;
        assert_eq!((got.ok, got.text.as_str()), (true, "answer\n"));
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(gone(&pid).await);
    }

    #[tokio::test]
    async fn a_failure_is_an_answer_too() {
        let got = output(&script("echo half; echo why >&2; exit 3"), &mail("")).await;
        assert_eq!(
            got,
            Output {
                ok: false,
                text: "half\n".into(),
                error_text: "why\n".into(),
            }
        );
    }

    #[test]
    fn output_is_plain_text() {
        assert_eq!(plain(b"a\r\nb\tc\0\x1b[31m\x07\xff"), "a\nb\tc[31m\u{fffd}");
    }

    #[tokio::test]
    async fn a_program_that_is_missing_or_not_safe_is_not_started() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("tool");
        let c = command(file.to_str().unwrap(), &[], Input::Text);
        let why = async || match run(&c, &mail(""), pending()).await {
            Err(RunError::Program(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(why().await, "was not found");
        std::fs::write(&file, "#!/bin/sh\necho ran\n").unwrap();
        let mode = |m| std::fs::set_permissions(&file, PermissionsExt::from_mode(m)).unwrap();
        mode(0o644);
        assert_eq!(why().await, "is not an executable file");
        mode(0o775);
        assert_eq!(why().await, "can be changed by other users");
        mode(0o755);
        assert_eq!(output(&c, &mail("")).await.text, "ran\n");
        let me = std::fs::metadata(&file).unwrap().uid();
        assert!(!others_can_change(me, 0o755) && !others_can_change(0, 0o755));
        assert!(others_can_change(me + 1, 0o755));
    }
}
