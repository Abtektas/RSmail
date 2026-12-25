//! Translates made-up mails with the translator of macOS. It needs the
//! English and Turkish language packs and its own `main`: macOS answers only
//! while the main thread runs the main queue.

use libtest_mimic::{Arguments, Trial};
use roligmail_core::mime::{self, ParsedMessage};
use roligmail_core::render::{RemotePolicy, RenderOpts, Texts, render, render_translated};
use roligmail_core::translate::{Cancel, Outcome, Stopped, language, with_macos};
use std::time::Instant;

/// Never returns: the tests end the process.
#[cfg(target_os = "macos")]
fn run_main_queue() -> ! {
    unsafe extern "C" {
        fn dispatch_main() -> !;
    }
    // SAFETY: called once, on the main thread.
    unsafe { dispatch_main() }
}

/// There is no main queue.
#[cfg(not(target_os = "macos"))]
fn run_main_queue() -> ! {
    loop {
        std::thread::park();
    }
}

fn main() {
    let test = |name: &str, run: fn()| {
        Trial::test(name, move || {
            run();
            Ok(())
        })
        .with_ignored_flag(true)
    };
    let tests = vec![
        test("macos_keeps_every_link", macos_keeps_every_link),
        test("macos_cancel", macos_cancel),
    ];
    std::thread::spawn(move || libtest_mimic::run(&Arguments::from_args(), tests).exit());
    run_main_queue()
}

const OPTS: RenderOpts = RenderOpts {
    plain: false,
    remote: RemotePolicy::Block,
};

const ENGLISH: &str = r#"<p>Hi Anna,</p><p>The invoice is due on Friday. Please <a href="https://pay.example/1">pay it here</a> or <a href="https://help.example/">write to us</a> if something is wrong.</p>
<p>Do <b>not</b> open the attachment before you <a href="https://check.example/">check the sender</a>.</p>
<p>The <a href="https://garden.example/">garden plan</a> has three parts, and the last one starts in <i>May</i>.</p>
<p>You can read the rules at <a href="https://rules.example/a">https://rules.example/a</a>, but they are long.</p>
<p><a href="https://a.example/">Home</a> | <a href="https://b.example/">Orders</a> | <a href="https://c.example/">Unsubscribe</a></p>"#;

const TURKISH: &str = r#"<p>Merhaba Ayşe,</p><p>Fatura cuma günü ödenmeli. Lütfen <a href="https://pay.example/1">buradan ödeyin</a> ya da bir sorun varsa <a href="https://help.example/">bize yazın</a>.</p>
<p><a href="https://check.example/">Göndereni kontrol etmeden</a> eki <b>açmayın</b>.</p>
<p>Kuralları <a href="https://rules.example/a">https://rules.example/a</a> adresinde okuyabilirsiniz, ama uzunlar.</p>"#;

fn links(html: &str) -> Vec<&str> {
    let mut links: Vec<_> = html
        .match_indices("<a ")
        .map(|(i, _)| &html[i..=i + html[i..].find('>').unwrap()])
        .collect();
    links.sort_unstable();
    links
}

fn html(text: &str) -> ParsedMessage {
    ParsedMessage {
        html: Some(text.into()),
        ..Default::default()
    }
}

fn macos_keeps_every_link() {
    let mut mails = vec![
        ("english".to_owned(), html(ENGLISH)),
        ("turkish".to_owned(), html(TURKISH)),
    ];
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    for entry in std::fs::read_dir(corpus).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        mails.push((name, mime::parse(&std::fs::read(entry.path()).unwrap())));
    }
    let mut done = 0;
    for (name, parsed) in mails {
        let Some(source) = language(&parsed) else {
            println!("{name}: no clear language");
            continue;
        };
        let target = if source == "tr" { "en" } else { "tr" };
        let (mut known, mut requests, start) = (Texts::new(), 0, Instant::now());
        let cancel = Cancel::new();
        let mut macos = with_macos(&source, target, &cancel);
        let result = render_translated(&parsed, 1, &OPTS, true, &mut known, &mut |texts| {
            requests += 1;
            macos(texts)
        });
        match result.unwrap() {
            Outcome::Done(after) => {
                let before = render(&parsed, 1, &OPTS);
                assert_eq!(links(&after.html), links(&before.html), "{name}");
                assert_ne!(after.html, before.html, "{name}");
                println!(
                    "{name}: {source} to {target}, {} texts, {requests} request(s), {:?}",
                    known.len(),
                    start.elapsed()
                );
                done += 1;
            }
            Outcome::Stopped(why) => println!("{name}: {source} to {target}: {why:?}"),
        }
        for (from, to) in &known {
            println!("    {from}\n    = {to}");
        }
    }
    assert!(done >= 2, "at least the English and the Turkish mail");
}

fn macos_cancel() {
    let long: String = (0..500)
        .map(|i| format!("<p>Sentence number {i} of a long letter about the garden.</p>"))
        .collect();
    let cancel = Cancel::new();
    let stop = cancel.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        stop.cancel();
    });
    let start = Instant::now();
    let mut macos = with_macos("en", "tr", &cancel);
    let result = render_translated(&html(&long), 1, &OPTS, true, &mut Texts::new(), &mut macos);
    assert_eq!(result.unwrap(), Outcome::Stopped(Stopped::Cancelled));
    assert!(start.elapsed().as_secs() < 2, "{:?}", start.elapsed());
}
