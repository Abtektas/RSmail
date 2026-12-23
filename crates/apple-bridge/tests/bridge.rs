//! Has its own `main`, because macOS answers only while the main thread runs
//! the main queue, and the one of the standard test harness does not.

use libtest_mimic::{Arguments, Trial};
use roligmail_apple_bridge::{
    Availability, Cancel, Failed, Outcome, Stopped, availability, language, translate,
};
use std::time::{Duration, Instant};

unsafe extern "C" {
    fn dispatch_main() -> !;
}

fn main() {
    let test = |name: &str, run: fn()| {
        Trial::test(name, move || {
            run();
            Ok(())
        })
    };
    let tests = vec![
        test("unknown_language", an_unknown_language_is_unsupported),
        test("missing_pack", a_missing_pack_is_a_normal_result),
        test("cancelled_before", a_cancelled_translation_does_not_start),
        test("finds_the_language", finds_the_language),
        // These need the English and Turkish language packs.
        test("translates_in_order", translates_in_order).with_ignored_flag(true),
        test("cancel_while_running", cancel_stops_a_running_translation).with_ignored_flag(true),
    ];
    assert_eq!(
        availability("en", "tr"),
        Err(Failed),
        "a call from the main thread must not hang"
    );
    std::thread::spawn(move || libtest_mimic::run(&Arguments::from_args(), tests).exit());
    // SAFETY: called once, on the main thread.
    unsafe { dispatch_main() }
}

fn texts(list: &[&str]) -> Vec<String> {
    list.iter().map(|t| (*t).to_owned()).collect()
}

fn an_unknown_language_is_unsupported() {
    assert_eq!(availability("en", "xx"), Ok(Availability::Unsupported));
    assert_eq!(availability("", ""), Ok(Availability::Unsupported));
    assert_eq!(
        translate(&texts(&["Hello"]), "en", "xx", &Cancel::new()),
        Ok(Outcome::Stopped(Stopped::Unsupported))
    );
}

/// Every pair answers without an error, whatever this Mac has installed: a
/// missing pack or an old macOS is a normal result.
fn a_missing_pack_is_a_normal_result() {
    for (source, target) in [("nb", "en"), ("nb", "tr"), ("en", "uk"), ("ja", "th")] {
        let expected = match availability(source, target).unwrap() {
            Availability::Installed => continue,
            Availability::NotInstalled => Stopped::NotInstalled,
            Availability::Unsupported => Stopped::Unsupported,
        };
        assert_eq!(
            translate(&texts(&["Hello"]), source, target, &Cancel::new()),
            Ok(Outcome::Stopped(expected)),
            "{source} to {target}"
        );
    }
}

fn a_cancelled_translation_does_not_start() {
    let cancel = Cancel::new();
    cancel.clone().cancel();
    assert!(cancel.is_cancelled());
    assert_eq!(
        translate(&texts(&["Hello"]), "en", "tr", &cancel),
        Ok(Outcome::Stopped(Stopped::Cancelled))
    );
}

fn finds_the_language() {
    for (text, code) in [
        (
            "Møtet er flyttet til torsdag, og jeg sender en ny innkalling i kveld.",
            "nb",
        ),
        (
            "Toplantı perşembeye alındı, akşam yeni bir davet göndereceğim.",
            "tr",
        ),
        (
            "The meeting has moved to Thursday, and I will send a new invitation.",
            "en",
        ),
    ] {
        let (found, likely) = language(text).unwrap();
        assert_eq!(found, code);
        assert!(likely > 0.8 && likely <= 1.0, "{code}: {likely}");
    }
    assert_eq!(language(""), None);
    assert_eq!(language("12345 67"), None);
}

fn translates_in_order() {
    let source = texts(&["Good morning", "", "Red\0 car", "One hundred and seven"]);
    let Ok(Outcome::Done(out)) = translate(&source, "en", "tr", &Cancel::new()) else {
        panic!("no translation");
    };
    assert_eq!(out.len(), 4);
    assert!(out[0].contains("aydın"), "{out:?}");
    assert!(out[2].contains("raba"), "{out:?}");
    assert!(out[3].contains("yedi") || out[3].contains('7'), "{out:?}");
}

fn cancel_stops_a_running_translation() {
    let many: Vec<String> = (0..3000)
        .map(|i| format!("This is sentence number {i} of a very long letter about the garden."))
        .collect();
    let cancel = Cancel::new();
    let stopper = cancel.clone();
    let thread = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        stopper.cancel();
        Instant::now()
    });
    let result = translate(&many, "en", "tr", &cancel);
    let returned = Instant::now();
    assert_eq!(result, Ok(Outcome::Stopped(Stopped::Cancelled)));
    let waited = returned.saturating_duration_since(thread.join().unwrap());
    assert!(waited < Duration::from_millis(500), "{waited:?}");
    // macOS does not go on with the rest: the next mail gets its answer soon.
    let start = Instant::now();
    let again = translate(&texts(&["Good morning"]), "en", "tr", &Cancel::new());
    assert!(matches!(again, Ok(Outcome::Done(_))), "{again:?}");
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}
