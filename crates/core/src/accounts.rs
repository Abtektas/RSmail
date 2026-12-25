//! Accounts by number. Each account has its own data folder and its own
//! [`MailService`](crate::service::MailService); two accounts can hold the
//! same Gmail ids and the same row ids, so outside a service an id always goes
//! with the number of its account.

use crate::error::io_class;
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error};
use std::fmt::{self, Display};
use std::path::{Path, PathBuf};
use std::str::FromStr;

/// The folder of the accounts after the first, in the data folder.
const FOLDER: &str = "accounts";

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

    fn try_from(number: u32) -> Result<Self, Self::Error> {
        Self::new(number).ok_or("there is no account 0")
    }
}

impl Display for AccountNo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The accounts of `data_dir`, in order. The first is always there, signed
/// in or not; the others are the folders that hold a mailbox.
pub fn numbers(data_dir: &Path) -> Vec<AccountNo> {
    let mut found = vec![AccountNo::FIRST];
    match std::fs::read_dir(data_dir.join(FOLDER)) {
        Ok(entries) => found.extend(entries.flatten().filter_map(|e| {
            let name = e.file_name();
            let number = AccountNo::new(name.to_str()?.parse().ok()?)?;
            // Not `02`: its files would be looked for in `2`.
            let own = number != AccountNo::FIRST && number.to_string().as_str() == name;
            (own && e.path().join("mail.db").is_file()).then_some(number)
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => tracing::warn!(class = io_class(&e), "other accounts not found"),
    }
    found.sort_unstable();
    found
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

    fn from_str(s: &str) -> Result<Self, BadId> {
        let parse = || {
            let (account, id) = s.split_once('-')?;
            let account = AccountNo::new(account.parse().ok()?)?;
            Some(InAccount::new(account, id.parse().ok()?))
        };
        parse().ok_or_else(|| BadId(s.to_owned()))
    }
}

impl<T: Display> Serialize for InAccount<T> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de, T: FromStr> Deserialize<'de> for InAccount<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d)?.parse().map_err(D::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(numbers(dir.path()), [no(1)]);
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
}
