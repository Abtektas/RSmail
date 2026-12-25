//! Accounts by number. Each account has its own data folder and its own
//! [`MailService`](crate::service::MailService); two accounts can hold the
//! same Gmail ids and the same row ids, so outside a service an id always goes
//! with the number of its account.

use crate::auth::{self, SecretStore};
use crate::compose::prefill::mailbox_key;
use crate::error::io_class;
use crate::lock::{SyncLock, private_dir};
use crate::store::Store;
use crate::{AuthError, CoreError, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::fmt::{self, Display};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::Mutex;

/// The folder of the accounts after the first, in the data folder.
///
/// A removed account leaves an empty file `<number>.removed` here, so that
/// its number is not given out again: an old notification could otherwise
/// open a mail of another account. While its files are being deleted the
/// file is called `<number>.removing`.
const FOLDER: &str = "accounts";
const REMOVED: &str = "removed";
const REMOVING: &str = "removing";

const DATABASE: &str = "mail.db";

/// What the first account keeps in the data folder, which holds the settings
/// and the other accounts too. The database goes first: without it there is
/// no account.
const FILES_OF_FIRST: [&str; 7] = [
    DATABASE,
    "mail.db-wal",
    "mail.db-shm",
    "mail.db.bak",
    "blobs",
    "remote",
    "sync.lock",
];

/// Names an account for good. Not the row id in its database, which is
/// the same in each: [`AccountId`](crate::AccountId).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "u32")]
pub struct AccountNo(u32);

impl AccountNo {
    /// The account whose files lie in the data folder itself.
    pub const FIRST: AccountNo = AccountNo(1);

    /// `None` for 0.
    pub fn new(number: u32) -> Option<Self> {
        (number > 0).then_some(AccountNo(number))
    }

    pub fn get(self) -> u32 {
        self.0
    }

    /// Where the account keeps its files.
    pub fn folder(self, data_dir: &Path) -> PathBuf {
        match self {
            Self::FIRST => data_dir.to_path_buf(),
            _ => data_dir.join(FOLDER).join(self.to_string()),
        }
    }
}

impl TryFrom<u32> for AccountNo {
    type Error = &'static str;

    fn try_from(number: u32) -> std::result::Result<Self, Self::Error> {
        Self::new(number).ok_or("there is no account 0")
    }
}

impl Display for AccountNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

fn marker(data_dir: &Path, number: AccountNo, state: &str) -> PathBuf {
    data_dir.join(FOLDER).join(format!("{number}.{state}"))
}

/// The names in the folder of the accounts.
fn names(data_dir: &Path) -> std::io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(data_dir.join(FOLDER)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let name = |e: std::io::Result<std::fs::DirEntry>| Ok(e?.file_name().into_string().ok());
    entries.filter_map(|e| name(e).transpose()).collect()
}

/// The accounts of `data_dir` that hold a mailbox, in order; signed in or not.
pub fn numbers(data_dir: &Path) -> Vec<AccountNo> {
    let names = names(data_dir).unwrap_or_else(|e| {
        tracing::warn!(class = io_class(&e), "other accounts not found");
        Vec::new()
    });
    let number = |name: String| {
        let number = AccountNo::new(name.parse().ok()?)?;
        // Not `02`: its files would be looked for in `2`.
        (number != AccountNo::FIRST && number.to_string() == name).then_some(number)
    };
    let mut found: Vec<_> = names.into_iter().filter_map(number).collect();
    found.push(AccountNo::FIRST);
    found.retain(|n| {
        n.folder(data_dir).join(DATABASE).is_file() && !marker(data_dir, *n, REMOVING).exists()
    });
    found.sort_unstable();
    found
}

/// The address in the database of account `number`; `None` if there is none.
fn address(data_dir: &Path, number: AccountNo) -> Result<Option<String>> {
    if !numbers(data_dir).contains(&number) {
        return Ok(None);
    }
    let store = Store::open(&number.folder(data_dir).join(DATABASE))?;
    Ok(store.first_account()?.map(|(_, email)| email))
}

/// The accounts and their addresses, in order. One whose database cannot be
/// read is left out.
pub fn list(data_dir: &Path) -> Vec<(AccountNo, String)> {
    let read = |number: AccountNo| match address(data_dir, number) {
        Ok(email) => Some((number, email?)),
        Err(e) => {
            tracing::warn!(class = e.class(), %number, "account not read");
            None
        }
    };
    numbers(data_dir).into_iter().filter_map(read).collect()
}

/// The account that signing in with `email` leads to, and its address as it
/// is stored. `None`: it is a new account. With `wanted`, only that account
/// will do.
pub(crate) fn holder(
    data_dir: &Path,
    wanted: Option<AccountNo>,
    email: &str,
) -> Result<Option<(AccountNo, String)>> {
    let same = |stored: &str| mailbox_key(stored) == mailbox_key(email);
    if let Some(number) = wanted {
        return match address(data_dir, number)? {
            Some(stored) if same(&stored) => Ok(Some((number, stored))),
            Some(stored) => Err(AuthError::OtherAccount(stored).into()),
            // Nobody has signed in on this Mac yet.
            None if number == AccountNo::FIRST && next_number(data_dir)? == number => Ok(None),
            None => Err(CoreError::NotFound),
        };
    }
    for number in numbers(data_dir) {
        // One that cannot be read could be the same address: no second copy.
        if let Some(stored) = address(data_dir, number)?.filter(|stored| same(stored)) {
            return Ok(Some((number, stored)));
        }
    }
    Ok(None)
}

/// [`holder`], but a new account gets a number and an empty mailbox.
pub(crate) fn take(
    data_dir: &Path,
    wanted: Option<AccountNo>,
    email: &str,
) -> Result<(AccountNo, String)> {
    // Two sign-ins that end at once must not make two accounts.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = TURN.lock().expect("no panic while it is held");
    if let Some(found) = holder(data_dir, wanted, email)? {
        return Ok(found);
    }
    let number = next_number(data_dir)?;
    let folder = number.folder(data_dir);
    private_dir(&folder)?;
    Store::open(&folder.join(DATABASE))?.ensure_account(email)?;
    Ok((number, email.to_owned()))
}

/// The lowest number above all that were ever given out.
fn next_number(data_dir: &Path) -> Result<AccountNo> {
    let given = |name: &String| name.split('.').next()?.parse::<u32>().ok();
    let last = names(data_dir)?.iter().filter_map(given).max();
    // The first has no folder. Its database can be there without an account:
    // from a sign-in that failed.
    let last = match last {
        None if address(data_dir, AccountNo::FIRST)?.is_some() => 1,
        last => last.unwrap_or(0),
    };
    let next = last.checked_add(1).and_then(AccountNo::new);
    next.ok_or_else(|| CoreError::Parse("no account number is left".into()))
}

/// What an account holds that has not reached Gmail: it is lost when the
/// account is removed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Unsent {
    /// The subjects of the drafts.
    pub drafts: Vec<String>,
    /// The subjects of the mails that wait to be sent.
    pub sends: Vec<String>,
    /// Actions such as archive or delete.
    pub actions: u32,
}

pub fn unsent(data_dir: &Path, number: AccountNo) -> Result<Unsent> {
    if !numbers(data_dir).contains(&number) {
        return Err(CoreError::NotFound);
    }
    let store = Store::open(&number.folder(data_dir).join(DATABASE))?;
    let Some((acct, _)) = store.first_account()? else {
        return Ok(Unsent::default());
    };
    let mut drafts = Vec::new();
    for draft in store.list_drafts(acct)? {
        let synced = match draft.id {
            Some(id) => store.draft_sync(acct, id)?.synced,
            None => false,
        };
        if !synced {
            drafts.push(draft.subject);
        }
    }
    Ok(Unsent {
        drafts,
        sends: store.waiting_sends(acct)?,
        actions: store.op_counts(acct)?.0,
    })
}

/// Deletes the sign-in and the files of an account; Gmail is not told. Its
/// service must be closed. [`CoreError::SyncBusy`] if another process syncs
/// it. After an error the account is either still there or, once its files
/// began to go, gone: [`finish_removals`] deletes the rest.
pub fn remove(data_dir: &Path, number: AccountNo, secrets: &dyn SecretStore) -> Result<()> {
    let email = address(data_dir, number)?.ok_or(CoreError::NotFound)?;
    let _lock = SyncLock::acquire(&number.folder(data_dir))?;
    auth::forget(secrets, &email)?;
    private_dir(&data_dir.join(FOLDER))?;
    std::fs::write(marker(data_dir, number, REMOVING), "")?;
    delete_files(data_dir, number)
}

/// Deletes what is left of accounts whose removal was cut off. Such an account
/// is in no list any more, so the others can be open meanwhile.
pub fn finish_removals(data_dir: &Path) {
    let names = names(data_dir).unwrap_or_default();
    let cut_off = names.iter().filter_map(|name| {
        let (number, state) = name.split_once('.')?;
        let number = AccountNo::new(number.parse().ok()?)?;
        // The exact name only: this deletes files.
        (state == REMOVING && *name == format!("{number}.{REMOVING}")).then_some(number)
    });
    for number in cut_off {
        if let Err(e) = delete_files(data_dir, number) {
            tracing::warn!(class = e.class(), %number, "removed account not fully deleted");
        }
    }
}

fn delete_files(data_dir: &Path, number: AccountNo) -> Result<()> {
    let folder = number.folder(data_dir);
    if number == AccountNo::FIRST {
        for name in FILES_OF_FIRST {
            delete(&folder.join(name))?;
        }
    } else {
        delete(&folder)?;
    }
    let done = marker(data_dir, number, REMOVED);
    Ok(std::fs::rename(marker(data_dir, number, REMOVING), done)?)
}

/// Deletes a file or a folder; one that is gone is no error.
fn delete(path: &Path) -> std::io::Result<()> {
    let deleted = match path.symlink_metadata() {
        Ok(m) if m.is_dir() => std::fs::remove_dir_all(path),
        Ok(_) => std::fs::remove_file(path),
        Err(e) => Err(e),
    };
    deleted.or_else(|e| match e.kind() {
        ErrorKind::NotFound => Ok(()),
        _ => Err(e),
    })
}

/// An id and the account it is of, written `2-1885474521709770048`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct InAccount<T> {
    pub account: AccountNo,
    pub id: T,
}

impl<T> InAccount<T> {
    pub fn new(account: AccountNo, id: T) -> Self {
        InAccount { account, id }
    }
}

impl<T: Display> Display for InAccount<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.account, self.id)
    }
}

/// The text is not an id with the number of its account.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("bad id {0:?}")]
pub struct BadId(String);

/// A bare id is refused: nothing says which account it is of.
impl<T: FromStr> FromStr for InAccount<T> {
    type Err = BadId;

    fn from_str(s: &str) -> std::result::Result<Self, BadId> {
        let parse = || {
            let (account, id) = s.split_once('-')?;
            let account = AccountNo::new(account.parse().ok()?)?;
            Some(InAccount::new(account, id.parse().ok()?))
        };
        parse().ok_or_else(|| BadId(s.to_owned()))
    }
}

impl<T: Display> Serialize for InAccount<T> {
    fn serialize<S: Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de, T: FromStr> Deserialize<'de> for InAccount<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::MemoryStore;

    fn no(n: u32) -> AccountNo {
        AccountNo::new(n).unwrap()
    }

    #[test]
    fn the_first_account_stays_in_the_data_folder() {
        let data = Path::new("/data");
        assert_eq!(AccountNo::FIRST.folder(data), data);
        assert_eq!(no(2).folder(data), Path::new("/data/accounts/2"));
        assert_eq!(AccountNo::new(0), None);
    }

    #[test]
    fn only_folders_with_a_mailbox_are_accounts() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(numbers(dir.path()), [] as [AccountNo; 0]);
        std::fs::write(dir.path().join(DATABASE), "").unwrap();
        for name in ["10", "2", "1", "0", "03", "+4", "x"] {
            let folder = dir.path().join(FOLDER).join(name);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("mail.db"), "").unwrap();
        }
        std::fs::create_dir(dir.path().join(FOLDER).join("5")).unwrap();
        assert_eq!(numbers(dir.path()), [no(1), no(2), no(10)]);
    }

    #[test]
    fn an_id_keeps_its_account() {
        let id = InAccount::new(no(2), u64::MAX);
        assert_eq!(id.to_string(), "2-18446744073709551615");
        assert_eq!(id.to_string().parse(), Ok(id));
        for bad in ["7", "", "-7", "0-7", "x-7", "2-", "2-x", "2-7-1", "2--7"] {
            assert!(bad.parse::<InAccount<u64>>().is_err(), "{bad}");
        }
        let json = serde_json::to_string(&(no(2), id)).unwrap();
        assert_eq!(json, r#"[2,"2-18446744073709551615"]"#);
        assert_eq!(serde_json::from_str(&json).ok(), Some((no(2), id)));
        assert!(serde_json::from_str::<AccountNo>("0").is_err());
    }

    fn add(dir: &Path, email: &str) -> u32 {
        take(dir, None, email).unwrap().0.get()
    }

    /// Everything in `dir`, at any depth.
    fn files(dir: &Path) -> Vec<String> {
        let mut found = Vec::new();
        let mut folders = vec![dir.to_path_buf()];
        while let Some(folder) = folders.pop() {
            for e in std::fs::read_dir(folder).unwrap() {
                let path = e.unwrap().path();
                found.push(path.strip_prefix(dir).unwrap().display().to_string());
                if path.is_dir() {
                    folders.push(path);
                }
            }
        }
        found.sort();
        found
    }

    #[test]
    fn an_address_is_added_once() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        assert_eq!(add(dir, "firstlast@gmail.com"), 1);
        assert!(!dir.join(FOLDER).exists(), "one account looks as before");
        assert_eq!(add(dir, "bob@example.com"), 2);
        assert_eq!(add(dir, "First.Last@googlemail.com"), 1);
        assert_eq!(add(dir, "BOB@example.com"), 2);
        let all = [(1, "firstlast@gmail.com"), (2, "bob@example.com")];
        assert_eq!(list(dir), all.map(|(n, email)| (no(n), email.to_owned())));
    }

    #[test]
    fn signing_in_again_takes_only_the_same_address() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        assert_eq!(take(dir, Some(no(1)), "a@example.com").unwrap().0, no(1));
        add(dir, "b@example.com");
        assert_eq!(take(dir, Some(no(2)), "B@example.com").unwrap().0, no(2));
        let e = take(dir, Some(no(2)), "a@example.com").unwrap_err();
        assert!(matches!(e, CoreError::Auth(AuthError::OtherAccount(a)) if a == "b@example.com"));
        let e = take(dir, Some(no(3)), "c@example.com").unwrap_err();
        assert!(matches!(e, CoreError::NotFound));
        assert_eq!(numbers(dir), [no(1), no(2)]);
    }

    #[test]
    fn a_number_is_not_given_out_again() {
        let dir = tempfile::tempdir().unwrap();
        let (dir, keys) = (dir.path(), MemoryStore::default());
        add(dir, "a@example.com");
        assert_eq!(add(dir, "b@example.com"), 2);
        remove(dir, no(2), &keys).unwrap();
        assert_eq!(add(dir, "b@example.com"), 3);
        remove(dir, no(1), &keys).unwrap();
        remove(dir, no(3), &keys).unwrap();
        assert_eq!(numbers(dir), []);
        // Not even to who asks for it.
        assert!(take(dir, Some(no(1)), "a@example.com").is_err());
        assert_eq!(add(dir, "a@example.com"), 4);
    }

    #[test]
    fn removing_an_account_leaves_the_others_and_the_settings() {
        for gone in [1, 2] {
            let dir = tempfile::tempdir().unwrap();
            let (dir, keys) = (dir.path(), MemoryStore::default());
            std::fs::write(dir.join("settings.json"), "{}").unwrap();
            std::fs::write(dir.join("commands.toml"), "").unwrap();
            for n in [1, 2] {
                let email = format!("user{n}@example.com");
                assert_eq!(add(dir, &email), n);
                for kind in ["refresh_token", "app_password"] {
                    keys.set(&format!("{kind}:{email}"), "secret").unwrap();
                }
                let folder = no(n).folder(dir);
                std::fs::create_dir_all(folder.join("blobs/ab/cd")).unwrap();
                std::fs::create_dir_all(folder.join("remote")).unwrap();
                for file in ["blobs/ab/cd/x", "mail.db.bak", "sync.lock"] {
                    std::fs::write(folder.join(file), "x").unwrap();
                }
            }
            let of_second = |f: &String| f.starts_with("accounts/2");
            let mut left = files(dir);
            left.retain(|f| match gone {
                1 => of_second(f) || ["accounts", "settings.json", "commands.toml"].contains(&&**f),
                _ => !of_second(f),
            });
            left.push(format!("accounts/{gone}.removed"));
            left.sort();
            remove(dir, no(gone), &keys).unwrap();
            assert_eq!(files(dir), left);
            for n in [1, 2] {
                for kind in ["refresh_token", "app_password"] {
                    let key = keys.get(&format!("{kind}:user{n}@example.com")).unwrap();
                    assert_eq!(key.is_some(), n != gone);
                }
            }
            assert_eq!(numbers(dir), [no(3 - gone)]);
        }
    }

    struct Locked;

    impl SecretStore for Locked {
        fn get(&self, _: &str) -> Result<Option<String>> {
            unreachable!()
        }
        fn set(&self, _: &str, _: &str) -> Result<()> {
            unreachable!()
        }
        fn delete(&self, _: &str) -> Result<()> {
            Err(AuthError::Keychain("locked".into()).into())
        }
    }

    #[test]
    fn an_account_that_cannot_be_removed_stays_whole() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        add(dir, "a@example.com");
        assert!(remove(dir, no(1), &Locked).is_err());
        let other_process = SyncLock::acquire(dir).unwrap();
        let busy = remove(dir, no(1), &MemoryStore::default()).unwrap_err();
        assert!(matches!(busy, CoreError::SyncBusy));
        drop(other_process);
        assert_eq!(list(dir), [(no(1), "a@example.com".to_owned())]);
    }

    #[test]
    fn a_removal_that_was_cut_off_is_finished() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        for n in 1..=3 {
            assert_eq!(add(dir, &format!("user{n}@example.com")), n);
        }
        for n in [1, 2] {
            std::fs::write(marker(dir, no(n), REMOVING), "").unwrap();
        }
        assert_eq!(numbers(dir), [no(3)]);
        finish_removals(dir);
        assert!(!dir.join(DATABASE).exists() && !dir.join("accounts/2").exists());
        assert_eq!(list(dir), [(no(3), "user3@example.com".to_owned())]);
        // The marks of finished removals delete nothing.
        std::fs::write(dir.join("blobs"), "").unwrap();
        finish_removals(dir);
        assert!(dir.join("blobs").exists());
        assert_eq!(add(dir, "user1@example.com"), 4);
    }
}
