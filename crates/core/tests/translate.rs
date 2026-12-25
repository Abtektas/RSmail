//! Translation of whole mails with a made-up translator.

use roligmail_core::mime::{self, ParsedMessage};
use roligmail_core::render::{
    FRAME_SCRIPT, RemotePolicy, RenderOpts, Rendered, Texts, render, render_translated,
};
use roligmail_core::translate::{Outcome, Stopped, language};

fn corpus() -> Vec<(String, ParsedMessage)> {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/corpus");
    let mut all: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "eml"))
        .map(|p| {
            let name = p.file_name().unwrap().to_str().unwrap().to_owned();
            (name, mime::parse(&std::fs::read(&p).unwrap()))
        })
        .collect();
    all.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(all.len() >= 16);
    all
}

/// The corpus, each mail with a paragraph that mixes text, links, images and
/// formatting: the made-up mails themselves have few links inside sentences.
fn corpus_with_links() -> Vec<(String, ParsedMessage)> {
    const EXTRA: &str = r#"<p>Please <b>read <a href="https://one.example/?a=1&amp;b=2">the first</a></b> and <a href="mailto:me@example.com"><i>the</i> second</a>,<br>then <a href="https://three.example/"><img src="https://img.example/3.png"></a> or <a href="https://four.example/">https://four.example/</a>.</p>"#;
    let mut all = corpus();
    for (_, parsed) in &mut all {
        parsed.html = Some(parsed.html.take().unwrap_or_default() + EXTRA);
    }
    all
}

fn every_opts() -> impl Iterator<Item = RenderOpts> {
    [false, true].into_iter().flat_map(|plain| {
        [RemotePolicy::Block, RemotePolicy::Allow].map(|remote| RenderOpts { plain, remote })
    })
}

fn translated(
    parsed: &ParsedMessage,
    opts: &RenderOpts,
    answer: impl Fn(&str) -> String,
) -> Rendered {
    let mut translate =
        |texts: &[String]| Ok(Outcome::Done(texts.iter().map(|t| answer(t)).collect()));
    match render_translated(parsed, 7, opts, true, &mut Texts::new(), &mut translate).unwrap() {
        Outcome::Done(r) => r,
        Outcome::Stopped(why) => panic!("{why:?}"),
    }
}

/// Every tag of the document, in order. Text has no unescaped `<`.
fn tags(html: &str) -> Vec<String> {
    let body = html
        .replace(FRAME_SCRIPT, "")
        // The one change: translated history is shown open.
        .replace("<details open=\"\" class=\"q\"", "<details class=\"q\"");
    body.split('<')
        .skip(1)
        .map(|t| t[..=t.find('>').unwrap_or_else(|| panic!("open tag: <{t}"))].to_owned())
        .collect()
}

fn links(html: &str) -> Vec<String> {
    let mut links = tags(html);
    links.retain(|t| t.starts_with("a "));
    links
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

#[test]
fn a_good_translator_changes_no_tag() {
    let mut with_links = 0;
    for (name, parsed) in corpus() {
        for opts in every_opts() {
            let before = render(&parsed, 7, &opts);
            let after = translated(&parsed, &opts, |t| t.replace(['a', 'e'], "ø"));
            assert_eq!(tags(&after.html), tags(&before.html), "{name} {opts:?}");
            assert_eq!(after.csp, before.csp);
            assert_eq!(after.remote_count, before.remote_count);
            assert_eq!(after.remote_urls, before.remote_urls);
            with_links += usize::from(!links(&before.html).is_empty());
        }
    }
    assert!(with_links > 0, "the corpus has links to check");
}

/// Swaps the numbers of the first two tags.
fn swap(text: &str) -> String {
    text.replace("x1>", "x0>")
        .replace("x2>", "x1>")
        .replace("x0>", "x2>")
}

#[test]
fn a_hostile_translator_adds_no_markup() {
    const EVIL: &str = "<script>alert(1)</script><img src=x onerror=alert(1)><a href=\"https://evil.example/\">x</a></p></a></body><style>*{}</style>\"'><!--&lt;b&gt;";
    type Answer = fn(&str) -> String;
    let hostile: [(&str, Answer); 9] = [
        ("replaces", |_| EVIL.into()),
        ("adds", |t| format!("{EVIL}{t}{EVIL}")),
        ("inside a link", |t| {
            t.replace("</x1>", &format!("{EVIL}</x1>"))
        }),
        ("extra tag", |t| format!("{t}<x9>more</x9>")),
        ("missing tag", |t| t.replace("</x1>", "")),
        ("swapped tags", swap),
        ("nested tags", |t| format!("<x1>{t}</x1>")),
        ("no answer", |_| String::new()),
        ("control characters", |t| format!("\0\u{202e}{t}\u{1b}<")),
    ];
    for (name, parsed) in corpus().into_iter().chain(corpus_with_links()) {
        for opts in every_opts() {
            let before = render(&parsed, 7, &opts);
            for (how, answer) in hostile {
                let after = translated(&parsed, &opts, answer);
                let (old, new) = (tags(&before.html), tags(&after.html));
                assert_eq!(
                    sorted(links(&after.html)),
                    sorted(links(&before.html)),
                    "{name} {opts:?} {how}"
                );
                // The list of links under a block adds line breaks, no more.
                let without_br = |mut v: Vec<String>| {
                    v.retain(|t| t != "br>");
                    sorted(v)
                };
                assert_eq!(without_br(new), without_br(old), "{name} {opts:?} {how}");
                assert_eq!(after.html.matches("<script>").count(), 1);
            }
        }
    }
}

#[test]
fn links_in_text_survive_a_good_and_a_bad_translator() {
    for (name, parsed) in corpus_with_links() {
        for opts in every_opts().filter(|o| !o.plain) {
            let before = render(&parsed, 7, &opts);
            assert!(links(&before.html).len() >= 4);
            let good = translated(&parsed, &opts, upper);
            assert_eq!(links(&good.html), links(&before.html), "{name}");
            assert!(good.html.contains(">https://four.example/</a>"), "{name}");
            let bad = translated(&parsed, &opts, |_| "text".into());
            assert_eq!(
                sorted(links(&bad.html)),
                sorted(links(&before.html)),
                "{name}"
            );
        }
    }
}

fn upper(text: &str) -> String {
    text.to_uppercase()
        .replace("<X", "<x")
        .replace("</X", "</x")
}

#[test]
fn a_missing_pack_is_a_result_and_not_an_error() {
    let (_, parsed) = corpus().remove(0);
    let opts = every_opts().next().unwrap();
    for why in [Stopped::NotInstalled, Stopped::Unsupported] {
        let mut known = Texts::new();
        let result = render_translated(&parsed, 7, &opts, true, &mut known, &mut |_| {
            Ok(Outcome::Stopped(why))
        });
        assert_eq!(result.unwrap(), Outcome::Stopped(why));
        assert!(known.is_empty(), "nothing to cache");
    }
}

#[test]
fn a_cancel_ends_the_work() {
    let parsed = ParsedMessage {
        html: Some("<p>see <a href=\"https://a.example/\">this</a> page</p>".into()),
        ..Default::default()
    };
    let opts = every_opts().next().unwrap();
    let mut calls = 0;
    // The first answer has no tags, so the block needs a second request.
    let result = render_translated(&parsed, 7, &opts, true, &mut Texts::new(), &mut |texts| {
        calls += 1;
        Ok(match calls {
            1 => Outcome::Done(texts.iter().map(|_| "no tags".into()).collect()),
            _ => Outcome::Stopped(Stopped::Cancelled),
        })
    });
    assert_eq!(result.unwrap(), Outcome::Stopped(Stopped::Cancelled));
    assert_eq!(calls, 2);
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "needs the language detection of macOS"
)]
fn finds_the_language_of_the_new_text() {
    let mail = |text: &str| ParsedMessage {
        text: Some(text.into()),
        ..Default::default()
    };
    let english = "> We could meet on Thursday to talk about the garden and the new fence.\n";
    let norwegian = "Hei! Det passer fint for meg på torsdag, så da sees vi i hagen.\n";
    let reply = format!("{norwegian}\n{}", english.repeat(20));
    assert_eq!(language(&mail(&reply)).as_deref(), Some("nb"));
    assert_eq!(language(&mail(&english.repeat(2))).as_deref(), Some("en"));
    let html = ParsedMessage {
        html: Some(format!(
            "<p>Merhaba, perşembe günü bahçede buluşmak bana uyar.</p><div class=\"gmail_quote\">{}</div>",
            english.replace('>', "").repeat(20)
        )),
        ..Default::default()
    };
    assert_eq!(language(&html).as_deref(), Some("tr"));
    for unclear in [
        "",
        "Ok",
        "Ses vi i morgen?",
        "12 345",
        "https://example.com/a/long/address/in/english",
    ] {
        assert_eq!(language(&mail(unclear)), None, "{unclear}");
    }
}

const WITH_HISTORY: &str = "<p>new</p><blockquote type=\"cite\"><p>old</p></blockquote>";

#[test]
fn folded_history_is_translated_only_when_asked_for() {
    let parsed = ParsedMessage {
        html: Some(WITH_HISTORY.into()),
        ..Default::default()
    };
    let opts = every_opts().next().unwrap();
    let show = |quotes| {
        let mut asked = Vec::new();
        let mut upper = |texts: &[String]| {
            asked.extend(texts.to_vec());
            Ok(Outcome::Done(
                texts.iter().map(|t| t.to_uppercase()).collect(),
            ))
        };
        let mut known = Texts::new();
        match render_translated(&parsed, 7, &opts, quotes, &mut known, &mut upper).unwrap() {
            Outcome::Done(r) => (r.html, asked),
            Outcome::Stopped(why) => panic!("{why:?}"),
        }
    };
    let (html, asked) = show(false);
    assert_eq!(asked, ["new"]);
    assert!(html.contains("<p>NEW</p><details class=\"q\">") && html.contains("<p>old</p>"));
    let (html, asked) = show(true);
    assert_eq!(asked, ["new", "old"]);
    assert!(html.contains("<details open=\"\" class=\"q\">") && html.contains("<p>OLD</p>"));
}
