//! Acceptance helper (Task 16): builds a throwaway mailbox holding one
//! hostile mail whose remote references point at a local canary server.
//!
//! cargo run -p roligmail-desktop --example seed_canary -- <data_dir> <port> <eml>
//! then start the app with HOME set so that <data_dir> is
//! `$HOME/Library/Application Support/mailclient`, on Linux
//! `$HOME/.local/share/mailclient`.

use roligmail_core::blobs::BlobStore;
use roligmail_core::store::{Flags, MessageMeta, Store};
use std::path::PathBuf;

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = PathBuf::from(args.next().expect("data_dir"));
    let port = args.next().expect("port");
    let eml = std::fs::read_to_string(args.next().expect("eml")).expect("read eml");
    let raw = eml
        .replace("CANARY", &port)
        .replace('\n', "\r\n")
        .into_bytes();
    std::fs::create_dir_all(&dir).unwrap();

    let secret = dir.join("client_secret.json");
    std::fs::write(
        &secret,
        r#"{"installed":{"client_id":"canary","client_secret":"canary","auth_uri":"http://127.0.0.1:9/auth","token_uri":"http://127.0.0.1:9/token"}}"#,
    )
    .unwrap();

    let mut store = Store::open(&dir.join("mail.db")).unwrap();
    let acct = store.ensure_account("canary@example.invalid").unwrap();
    let all = store.ensure_special_folder(acct, "\\All").unwrap();
    store
        .kv_set("client_secret_path", secret.to_str().unwrap())
        .unwrap();
    store
        .upsert_messages(
            acct,
            all,
            &[MessageMeta {
                gm_msgid: 1,
                gm_thrid: 1,
                uid: 1,
                flags: Flags::empty(),
                labels: vec!["\\Inbox".into()],
                internal_date: 1_797_000_000,
                size: raw.len() as u32,
                modseq: 1,
                subject: "Hostile canary".into(),
                from: "Attacker <evil@example.com>".into(),
                from_name: Some("Attacker".into()),
                from_email: Some("evil@example.com".into()),
                to: vec!["canary@example.invalid".into()],
                cc: vec![],
                message_id: None,
                in_reply_to: None,
                references: vec![],
                bodystructure: None,
            }],
        )
        .unwrap();
    let h = BlobStore::new(dir.join("blobs")).put(&raw).unwrap();
    let parsed = roligmail_core::mime::parse(&raw);
    store
        .store_body(acct, 1, &h, raw.len() as u64, &parsed)
        .unwrap();
    println!("seeded {}", dir.display());
}
