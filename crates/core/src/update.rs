//! Finds a newer release of Roligmail and downloads it.
//!
//! Where a download comes from is not enough: who takes over the GitHub account
//! could send a program to every user. So each release has a file `update.txt`
//! with its version and the SHA-256 of every file, signed with a key that is not
//! on GitHub (see `scripts/release.sh`). Only a version newer than this one is
//! accepted, so that nobody can bring back an old one with a known hole.

use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256, Sha512};
use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::time::Duration;
use thiserror::Error;
use tokio::io::AsyncWriteExt;

/// The signature's namespace, `-n` of `ssh-keygen -Y sign`.
const CONTEXT: &str = "roligmail-update";
const LIST: &str = "update.txt";
const MAX_LIST: usize = 64 << 10;
const MAX_FILE: u64 = 500 << 20;

/// The app for this computer in a release; see `scripts/release.sh`.
pub const MAC_APP: &str = if cfg!(target_arch = "aarch64") {
    "Roligmail-macos-arm64.zip"
} else {
    "Roligmail-macos-x64.zip"
};

/// The texts are for the user.
#[derive(Debug, Error)]
pub enum UpdateError {
    #[error("GitHub could not be reached")]
    Network,
    #[error("GitHub answered with an error ({0})")]
    Status(u16),
    #[error("the new version is not signed by the maker of Roligmail")]
    NotSigned,
    #[error("the new version has no program for this computer")]
    NoFile,
    #[error("the download is damaged")]
    Damaged,
    #[error("the download could not be saved: {0}")]
    Io(#[from] std::io::Error),
}

type Result<T> = std::result::Result<T, UpdateError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 3]);

impl Version {
    /// Reads `1.2.3`.
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|p| {
            let digits = !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
            digits.then(|| p.parse().ok()).flatten()
        });
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }

    pub fn current() -> Self {
        Self::parse(crate::VERSION).expect("Cargo.toml has a version such as 1.2.3")
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [a, b, c] = self.0;
        write!(f, "{a}.{b}.{c}")
    }
}

/// A signed list of what a release holds.
#[derive(Debug)]
pub struct Release {
    pub version: Version,
    /// SHA-256 in hex, by file name.
    sums: BTreeMap<String, String>,
}

impl Release {
    /// Checks the signature that `ssh-keygen -Y sign` made and that stands at
    /// the end of `text`. `key` is the second field of a `.pub` file.
    fn read(text: &str, key: &str) -> Result<Self> {
        let (body, rest) = text
            .split_once("-----BEGIN SSH SIGNATURE-----")
            .ok_or(UpdateError::NotSigned)?;
        let (armored, _) = rest
            .split_once("-----END SSH SIGNATURE-----")
            .ok_or(UpdateError::NotSigned)?;
        let bytes = |text: String| STANDARD.decode(text).map_err(|_| UpdateError::NotSigned);
        let envelope = bytes(armored.split_whitespace().collect())?;
        let public = bytes(key.trim().to_owned())?;
        // The key and the kind of signature are fixed, so nothing else in the
        // two envelopes matters. What was signed: PROTOCOL.sshsig of OpenSSH.
        let signature = envelope.last_chunk::<64>().ok_or(UpdateError::NotSigned)?;
        let public = public.last_chunk::<32>().ok_or(UpdateError::NotSigned)?;
        let hash = Sha512::digest(body.as_bytes());
        let mut signed = b"SSHSIG".to_vec();
        for part in [CONTEXT.as_bytes(), b"", b"sha512", hash.as_slice()] {
            signed.extend((part.len() as u32).to_be_bytes());
            signed.extend(part);
        }
        UnparsedPublicKey::new(&ED25519, public)
            .verify(&signed, signature)
            .map_err(|_| UpdateError::NotSigned)?;

        let mut lines = body.lines();
        let version = lines
            .next()
            .and_then(|l| Version::parse(l.strip_prefix('v')?))
            .ok_or(UpdateError::NotSigned)?;
        let sums = lines
            .filter_map(|l| l.split_once("  "))
            .map(|(sum, name)| (name.to_owned(), sum.to_owned()))
            .collect();
        Ok(Self { version, sums })
    }
}

/// Where new versions come from.
pub struct Source {
    /// The address of the releases page.
    releases: String,
    key: String,
    http: reqwest::Client,
}

impl Source {
    /// `None` in a build that `scripts/release.sh` did not make: who builds
    /// Roligmail from its source does not want it replaced by another program.
    pub fn of_this_build() -> Option<Self> {
        // `ROLIGMAIL_RELEASES` is for trying an update against a local server.
        let releases = option_env!("ROLIGMAIL_RELEASES")
            .unwrap_or("https://github.com/Abtektas/Roligmail/releases");
        Self::new(releases, option_env!("ROLIGMAIL_UPDATE_KEY")?)
    }

    fn new(releases: &str, key: &str) -> Option<Self> {
        let http = reqwest::Client::builder()
            .https_only(releases.starts_with("https:"))
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(60))
            .build()
            .ok()?;
        Some(Self {
            releases: releases.into(),
            key: key.into(),
            http,
        })
    }

    /// The page on which a user can download `version`.
    pub fn page(&self, version: Version) -> String {
        format!("{}/tag/v{version}", self.releases)
    }

    /// The newest release, if it is newer than `current`.
    pub async fn newer_than(&self, current: Version) -> Result<Option<Release>> {
        let mut answer = self.get(&format!("latest/download/{LIST}")).await?;
        let mut text = Vec::new();
        while let Some(chunk) = answer.chunk().await.map_err(|_| UpdateError::Network)? {
            text.extend(chunk);
            if text.len() > MAX_LIST {
                return Err(UpdateError::NotSigned);
            }
        }
        let text = str::from_utf8(&text).map_err(|_| UpdateError::NotSigned)?;
        let release = Release::read(text, &self.key)?;
        Ok((release.version > current).then_some(release))
    }

    /// Saves the file `name` of the release as `to`, which must not exist.
    /// After an error, what is there is no usable file.
    pub async fn download(
        &self,
        release: &Release,
        name: &str,
        to: &Path,
        progress: impl Fn(u8),
    ) -> Result<()> {
        let sum = release.sums.get(name).ok_or(UpdateError::NoFile)?;
        let mut answer = self
            .get(&format!("download/v{}/{name}", release.version))
            .await?;
        let size = answer.content_length();
        let mut file = tokio::fs::File::create_new(to).await?;
        let mut hash = Sha256::new();
        let (mut got, mut shown) = (0, None);
        while let Some(chunk) = answer.chunk().await.map_err(|_| UpdateError::Network)? {
            got += chunk.len() as u64;
            if got > MAX_FILE {
                return Err(UpdateError::Damaged);
            }
            hash.update(&chunk);
            file.write_all(&chunk).await?;
            if let Some(size) = size {
                let percent = (100 * got / size.max(got)) as u8;
                if shown.replace(percent) != Some(percent) {
                    progress(percent);
                }
            }
        }
        file.sync_all().await?;
        let hash: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if hash != *sum {
            return Err(UpdateError::Damaged);
        }
        Ok(())
    }

    async fn get(&self, path: &str) -> Result<reqwest::Response> {
        let answer = self
            .http
            .get(format!("{}/{path}", self.releases))
            .send()
            .await
            .map_err(|_| UpdateError::Network)?;
        match answer.status() {
            s if s.is_success() => Ok(answer),
            s => Err(UpdateError::Status(s.as_u16())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use wiremock::matchers::path;
    use wiremock::{Mock, MockServer, ResponseTemplate};

    // Made with `ssh-keygen -Y sign`, with a key that was thrown away.
    const SIGNED: &str = "\
v0.2.0
d69ea8cda2433733c1ce02de65da8f48e6a3dbba6bb18876a2062908e54ef7cb  Roligmail-macos-arm64.zip
-----BEGIN SSH SIGNATURE-----
U1NIU0lHAAAAAQAAADMAAAALc3NoLWVkMjU1MTkAAAAgKUfMXdkBu2cgHY6DNVh8rBptWh
wnMQI3QIE0qX6rrxsAAAAQcm9saWdtYWlsLXVwZGF0ZQAAAAAAAAAGc2hhNTEyAAAAUwAA
AAtzc2gtZWQyNTUxOQAAAEBBgVnusOUWt+3kVZRj5ziI4ym7ASCgQYxiD5sBpeOehoAypb
ynbcWowEZaY+p3+87CZ2rhttg+5/o792zbvecN
-----END SSH SIGNATURE-----
";
    const KEY: &str = "AAAAC3NzaC1lZDI1NTE5AAAAIClHzF3ZAbtnIB2OgzVYfKwabVocJzECN0CBNKl+q68b";
    const FILE: &str = "Roligmail-macos-arm64.zip";

    fn version(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version("1.0.0") > version("0.99.99"));
        assert_eq!(version("1.2.3").to_string(), "1.2.3");
        for bad in [
            "",
            "1.2",
            "1.2.3.4",
            "1.2.x",
            "1.2.+3",
            "1..3",
            "1.2.3-beta",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
        Version::current();
    }

    #[test]
    fn a_signed_list_is_read() {
        let release = Release::read(SIGNED, KEY).unwrap();
        assert_eq!(release.version, version("0.2.0"));
        assert_eq!(release.sums.keys().collect::<Vec<_>>(), [FILE]);
    }

    #[test]
    fn a_changed_or_unsigned_list_is_refused() {
        let other = "AAAAC3NzaC1lZDI1NTE5AAAAILI+RoGbmLia5YBeMxN6qYyOeURaXgSTp2WbDCuOef9e";
        for (text, key) in [
            (SIGNED.replace("v0.2.0", "v0.3.0"), KEY),
            (SIGNED.replace("arm64", "x64"), KEY),
            (format!("v9.0.0\n{SIGNED}"), KEY),
            (SIGNED.split("-----").next().unwrap().into(), KEY),
            (SIGNED.into(), other),
            (SIGNED.into(), ""),
            (String::new(), KEY),
        ] {
            let read = Release::read(&text, key);
            assert!(matches!(read, Err(UpdateError::NotSigned)), "{text}");
        }
    }

    async fn server(list: &str, file: &str) -> (MockServer, Source) {
        let server = MockServer::start().await;
        for (at, body) in [
            ("/latest/download/update.txt".to_owned(), list),
            (format!("/download/v0.2.0/{FILE}"), file),
        ] {
            Mock::given(path(at))
                .respond_with(ResponseTemplate::new(200).set_body_string(body))
                .mount(&server)
                .await;
        }
        let source = Source::new(&server.uri(), KEY).unwrap();
        (server, source)
    }

    #[tokio::test]
    async fn only_a_newer_version_is_offered() {
        let (_server, source) = server(SIGNED, "").await;
        let found = async |current| source.newer_than(version(current)).await.unwrap();
        assert_eq!(found("0.1.9").await.unwrap().version, version("0.2.0"));
        assert!(found("0.2.0").await.is_none());
        assert!(found("0.3.0").await.is_none());
    }

    #[tokio::test]
    async fn a_download_must_be_the_signed_file() {
        let dir = tempfile::tempdir().unwrap();
        let release = Release::read(SIGNED, KEY).unwrap();
        let seen = Mutex::new(vec![]);
        let progress = |p| seen.lock().unwrap().push(p);

        let (_server, source) = server(SIGNED, "a program").await;
        let to = dir.path().join("good");
        source
            .download(&release, FILE, &to, progress)
            .await
            .unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"a program");
        assert_eq!(seen.lock().unwrap().last(), Some(&100));
        // It never writes over a file.
        let again = source.download(&release, FILE, &to, |_| {}).await;
        assert!(matches!(again, Err(UpdateError::Io(_))));
        let none = source.download(&release, "other", &to, |_| {}).await;
        assert!(matches!(none, Err(UpdateError::NoFile)));

        let (_server, source) = server(SIGNED, "a virus").await;
        let bad = dir.path().join("bad");
        let done = source.download(&release, FILE, &bad, |_| {}).await;
        assert!(matches!(done, Err(UpdateError::Damaged)));
    }

    #[tokio::test]
    async fn without_a_release_the_answer_is_an_error() {
        let server = MockServer::start().await;
        let source = Source::new(&server.uri(), KEY).unwrap();
        let found = source.newer_than(Version::current()).await;
        assert!(matches!(found, Err(UpdateError::Status(404))));
    }
}
