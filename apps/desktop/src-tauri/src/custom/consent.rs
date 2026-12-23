//! Which commands the user has agreed to run: `command-consent.json`, next
//! to `commands.toml` and not in it, so a copied entry cannot bring its own
//! consent along.

use super::commands::Command;
use super::files;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::io;
use std::path::Path;

pub const FILE: &str = "command-consent.json";

#[derive(Serialize, Deserialize, Default)]
struct Consents {
    allowed: BTreeSet<String>,
}

/// SHA-256 of the whole entry. As JSON, so no two entries give the same
/// bytes by moving text from one field or argument to the next.
pub fn hash(command: &Command) -> String {
    let bytes = serde_json::to_vec(command).expect("strings are valid JSON");
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A missing, broken or refused file means no consent: Roligmail asks again.
fn load(dir: &Path) -> Consents {
    files::read(dir, FILE)
        .ok()
        .flatten()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn given(dir: &Path, hash: &str) -> bool {
    load(dir).allowed.contains(hash)
}

pub fn give(dir: &Path, hash: String) -> io::Result<()> {
    let mut consents = load(dir);
    consents.allowed.insert(hash);
    files::replace(dir, FILE, &serde_json::to_vec_pretty(&consents)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::custom::commands::Input;

    fn command() -> Command {
        Command {
            id: "a".into(),
            title: "A".into(),
            key: None,
            program: "/bin/cat".into(),
            args: vec!["ab".into(), "c".into()],
            input: Input::Json,
        }
    }

    #[test]
    fn every_change_gives_another_hash() {
        let changes: [fn(&mut Command); 8] = [
            |c| c.id = "b".into(),
            |c| c.title = "B".into(),
            |c| c.key = Some("cmd+1".into()),
            |c| c.program = "/bin/cat2".into(),
            |c| c.args = vec!["a".into(), "bc".into()],
            |c| c.args = vec!["abc".into()],
            |c| c.args.push(String::new()),
            |c| c.input = Input::Text,
        ];
        let mut hashes = BTreeSet::from([hash(&command())]);
        for change in changes {
            let mut c = command();
            change(&mut c);
            assert!(hashes.insert(hash(&c)), "{c:?}");
        }
        assert_eq!(hash(&command()), hash(&command()));
    }

    #[test]
    fn consent_lasts_and_a_broken_file_means_none() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!given(dir.path(), "one"));
        give(dir.path(), "one".into()).unwrap();
        give(dir.path(), "two".into()).unwrap();
        assert!(given(dir.path(), "one") && given(dir.path(), "two"));
        std::fs::write(dir.path().join(FILE), "{broken").unwrap();
        assert!(!given(dir.path(), "one"));
        give(dir.path(), "one".into()).unwrap();
        assert!(given(dir.path(), "one") && !given(dir.path(), "two"));
    }

    #[test]
    fn a_consent_file_others_can_write_counts_for_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        give(dir.path(), "one".into()).unwrap();
        let open = std::fs::Permissions::from_mode(0o666);
        std::fs::set_permissions(dir.path().join(FILE), open).unwrap();
        assert!(!given(dir.path(), "one"));
    }
}
