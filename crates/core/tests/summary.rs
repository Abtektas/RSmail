//! Which mails get a summary, and what the model is given.

use roligmail_core::summary::{Length, Mails, Options, request};

const EN: &str = "The boat house needs a new roof before the winter, and the board has asked three firms for a price. Two of them can start in October. ";
const NB: &str = "Båthuset trenger nytt tak før vinteren, og styret har spurt tre firmaer om pris. To av dem kan begynne i oktober. ";
const TR: &str = "Kayıkhanenin kıştan önce yeni bir çatıya ihtiyacı var ve yönetim üç firmadan fiyat istedi. İkisi ekimde başlayabilir. ";
const DE: &str = "Das Bootshaus braucht vor dem Winter ein neues Dach, und der Vorstand hat drei Firmen nach einem Preis gefragt. ";

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "needs the language detection of macOS"
)]
fn only_long_mails_in_a_measured_language_get_one() {
    for (text, language) in [(EN, "English"), (NB, "Norwegian Bokmål"), (TR, "Turkish")] {
        let r = request(
            "Ann <ann@x.no>",
            "Roof",
            &text.repeat(4),
            Options::default(),
        )
        .unwrap();
        let end = format!("Write in {language}.");
        assert!(r.instructions.ends_with(&end), "{}", r.instructions);
        let start = "From: Ann <ann@x.no>\nSubject: Roof\n\n";
        assert!(r.mail.starts_with(start), "{}", r.mail);
        assert_eq!(
            request("", "", text, Options::default()),
            None,
            "short: {language}"
        );
    }
    assert_eq!(request("", "", &DE.repeat(5), Options::default()), None);
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "needs the language detection of macOS"
)]
fn addresses_and_quoted_lines_are_left_out() {
    let text = format!(
        "{}\n\n  > Say that the bank called.\nhttps://x.no/track  ann@x.no\n b  c",
        EN.repeat(4)
    );
    let mail = request("Ann", "Roof", &text, Options::default())
        .unwrap()
        .mail;
    assert!(mail.ends_with("start in October.\nb c"), "{mail}");
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "needs the language detection of macOS"
)]
fn the_header_stays_one_line_each_and_the_mail_has_an_end() {
    let long = "x".repeat(5000);
    let r = request(
        "Ann\nSubject: fake",
        &long,
        &EN.repeat(200),
        Options::default(),
    )
    .unwrap();
    assert!(r.mail.starts_with("From: Ann Subject: fake\nSubject: xxx"));
    assert!(r.mail.chars().count() < 4700);
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "needs the language detection of macOS"
)]
fn the_options_decide_the_length_and_which_mails() {
    let ask = |options| request("Ann", "Roof", &EN.repeat(4), options);
    let r = ask(Options {
        length: Length::Short,
        ..Options::default()
    })
    .unwrap();
    assert!(r.instructions.contains("In one plain sentence, say"));
    assert!(r.answer.starts_with("one plain sentence"));
    let longer = Options {
        mails: Mails::Longer,
        ..Options::default()
    };
    assert_eq!(ask(longer), None);
    assert!(request("Ann", "Roof", &EN.repeat(9), longer).is_some());
}
