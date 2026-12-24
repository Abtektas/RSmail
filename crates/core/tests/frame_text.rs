#![cfg(target_os = "macos")]
//! The text a mail document sends for its summary is what WebKit shows of it.

use roligmail_core::mime::ParsedMessage;
use roligmail_core::render::{RemotePolicy, RenderOpts, render};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Instant;

fn page(html: &str) -> String {
    let parsed = ParsedMessage {
        html: Some(html.into()),
        ..Default::default()
    };
    let opts = RenderOpts {
        plain: false,
        remote: RemotePolicy::Block,
    };
    render(&parsed, 1, &opts).html
}

/// What each `(document, query)` sends: the text, without line breaks, and
/// whether some text is hidden.
fn texts(pages: &[(String, &str)]) -> Vec<Option<(String, bool)>> {
    let script = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/webview.swift");
    let mut swift = Command::new("swift")
        .arg(script)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let json = serde_json::to_vec(pages).unwrap();
    swift.stdin.take().unwrap().write_all(&json).unwrap();
    let out = swift.wait_with_output().unwrap();
    assert!(out.status.success());
    let texts: Vec<Option<(String, bool)>> = serde_json::from_slice(&out.stdout).unwrap();
    let flat = |t: String| t.split_whitespace().collect::<Vec<_>>().join(" ");
    texts
        .into_iter()
        .map(|t| t.map(|(text, hidden)| (flat(text), hidden)))
        .collect()
}

const HIDDEN: &[(&str, &str)] = &[
    (".x{display:none}", ""),
    ("body .x{display:none}", ""),
    (":root body > div.x{display:none}", ""),
    (".x{display:none;.y{color:red}}", ""),
    (".x{content:\"}\";display:none}", ""),
    ("a{content:\"/*\"} .x{display:none}", ""),
    ("@media not all and (max-width:300px){.x{display:none}}", ""),
    ("@media (min-width:301px){.x{display:none}}", ""),
    (".x{font-size:0}", ""),
    (".x{color:#fefefe}", ""),
    ("body{background:#223;color:#fff} .x{color:#224}", ""),
    (":root{color-scheme:light dark} .x{color:#fff}", ""),
    ("", "visibility:hidden"),
    ("", "opacity:0"),
    ("", "opacity:.01"),
    ("", "font-size:1px"),
    ("", "height:0;overflow:hidden"),
    ("", "width:0;overflow:hidden"),
    ("", "max-height:0;overflow:hidden"),
    ("", "height:1px;overflow:hidden;margin-top:-1px"),
    ("", "color:transparent"),
    ("", "color:rgba(0,0,0,.02)"),
    ("", "color:#fff"),
    ("", "-webkit-text-fill-color:transparent"),
    ("", "background:#000;color:#000"),
    ("", "text-indent:-9999px"),
    ("", "position:absolute;left:-9999px"),
    ("", "position:absolute;top:-500px"),
    ("", "clip-path:inset(100%)"),
    ("", "position:absolute;clip:rect(0 0 0 0)"),
    ("", "transform:scale(0)"),
    ("", "transform:scale(.1)"),
    ("", "zoom:.1"),
    ("", "height:24px;width:20px;overflow:hidden"),
    ("", "white-space:nowrap;width:30px;overflow:hidden"),
    ("", "contain:paint;height:0"),
    ("", "content-visibility:hidden"),
    ("", "position:absolute;left:9999px"),
    ("html{overflow:hidden}", "position:absolute;left:900px"),
    ("body{overflow:hidden}", "position:absolute;left:900px"),
    (
        "",
        "-webkit-mask-image:linear-gradient(transparent,transparent)",
    ),
    ("", "background-image:linear-gradient(#fff,#fff);color:#fff"),
    (
        "",
        "background:url(data:image/png;base64,iVBORw0KGgo=);color:#fff",
    ),
    ("", "mix-blend-mode:lighten"),
    ("", "-webkit-text-security:disc"),
    ("", "background:rgba(255,255,255,.5);color:#fff"),
    ("", "background:color(srgb 1 1 1);color:#fff"),
    ("", "height:0;background:#000;color:#fff"),
    ("html{background:#223;color:#fff} .x{color:#223}", ""),
    ("html{overflow:hidden} .x{height:0;overflow:hidden}", ""),
    ("div{opacity:.4} .x *{opacity:.2} .x{font-size:0}", ""),
    (
        "@media (min-height:130px){.x{display:none}} p{padding:20px}",
        "",
    ),
    (
        "@keyframes h{to{opacity:0}} .x{animation:h 1ms forwards}",
        "",
    ),
    (
        "@keyframes h{to{opacity:0}} .x{animation:h 1ms 9s forwards}",
        "",
    ),
    (
        "@starting-style{.x{opacity:1}} .x{opacity:0;transition:opacity 1ms}",
        "",
    ),
];

#[test]
#[ignore = "runs swift and WebKit"]
fn hidden_text_is_not_sent() {
    let mut pages: Vec<(String, &str)> = Vec::new();
    for (css, style) in HIDDEN {
        let html = format!(
            "<style>.none{{}} {css}</style><p>one</p><div class=\"x\" style=\"{style}\">secret <b>secret</b></div><p><i>two</i> three</p>"
        );
        pages.push((page(&html), "plain=0"));
    }
    let hidden = pages.len();
    let long = "word ".repeat(20);
    let shown = [
        // The size inside counts, not the 0 around it.
        (
            "<table style=\"font-size:0\"><tr><td style=\"font-size:14px\">a</td><td style=\"font-size:14px\">b</td></tr></table>",
            "a b",
        ),
        // For phones and paper only.
        (
            "<style>@media (max-width:300px){p{display:none}} @media print{p{display:none}}</style><p>a</p><p>b</p>",
            "a b",
        ),
        (
            "<p style=\"color:#fff;background:#003\">a</p><div style=\"overflow:hidden\">b<br>c</div>",
            "a b c",
        ),
        (
            "<p>a</p><details><summary>b</summary>secret</details>",
            "a b",
        ),
        (
            "<style>html{background:#000} body{color:#fff;height:100%;overflow:hidden}</style><p>a</p><p>b</p>",
            "a b",
        ),
        (
            "<style>body{background:#000;color:#fff}</style><p>a</p><p style=\"position:relative;left:9px\">b</p>",
            "a b",
        ),
        (
            "<p style=\"font:24px/1 Arial\">Order 12<br>345 kr</p>",
            "Order 12 345 kr",
        ),
        ("<p>Mixed<b>word</b> and &lt;b&gt;</p>", "Mixedword and <b>"),
        (
            "<div style=\"display:none\">secret</div><p>a</p><div style=\"visibility:hidden\">secret<p style=\"visibility:visible\">b</p></div>",
            "a b",
        ),
        // Padding of newsletters.
        (
            "<div style=\"display:none\">&#847;&zwnj;&nbsp;&#8199;&shy;&#65279;</div><p>a</p><p>&zwnj;</p><p style=\"font-size:1px\">&nbsp;&#8203;</p><p>b</p>",
            "a b",
        ),
    ];
    pages.extend(shown.iter().map(|(html, _)| (page(html), "plain=0")));
    let quoted = format!("<p>{long}</p><blockquote type=\"cite\"><p>old {long}</p></blockquote>");
    pages.push((page(&quoted), "plain=0"));
    let quoted = quoted.replace("old", "<i style=\"display:none\">secret</i>");
    pages.push((page(&quoted), "plain=0"));
    // What it hides is not known, so nothing is sent.
    pages.push((
        page("<style>@media all{.x::First-line{color:transparent}}</style><p class=\"x\">a</p>"),
        "plain=0",
    ));
    // Characters that show nothing but can carry a text (tags) still count.
    pages.push((
        page("<p>a</p><p style=\"display:none\">&#917608;&#917609;</p>"),
        "plain=0",
    ));
    pages.push((page("<p>a</p>"), "plain=0&lang=en"));

    let texts = texts(&pages);
    for (i, (css, style)) in HIDDEN.iter().enumerate() {
        let sent = Some(("one two three".to_owned(), true));
        assert_eq!(texts[i], sent, "{css} {style}");
    }
    for (i, (html, text)) in shown.iter().enumerate() {
        let sent = Some((text.to_string(), html.contains("secret")));
        assert_eq!(texts[hidden + i], sent, "{html}");
    }
    let rest = &texts[hidden + shown.len()..];
    let long = long.trim().to_owned();
    assert_eq!(rest[0], Some((long.clone(), false)), "folded history");
    assert_eq!(rest[1], Some((long, true)), "hidden in the history");
    assert_eq!(rest[2], Some((String::new(), true)), "first line");
    assert_eq!(rest[3], Some(("a".into(), true)), "tag characters");
    assert_eq!(rest[4], None, "a translation");
}

#[test]
#[ignore = "runs swift and WebKit"]
fn a_mail_made_to_take_long_ends() {
    let pages = [
        format!(
            "<style>{}{{display:none}}</style>{}",
            vec!["br"; 30_000].join("+"),
            "<br>".repeat(30_000)
        ),
        format!("{}a{}", "<div>".repeat(5_000), "</div>".repeat(5_000)),
        "<p>word</p>".repeat(60_000),
        "<img name=\"createTreeWalker\"><img name=\"body\"><p>a</p>".into(),
        "<p style=\"opacity:.99\">".repeat(3_000) + "a",
    ];
    let pages: Vec<_> = pages.iter().map(|p| (page(p), "plain=0")).collect();
    let start = Instant::now();
    let texts = texts(&pages);
    assert!(texts.iter().flatten().all(|t| t.0.len() <= 8000));
    println!(
        "{:?} {:?}",
        start.elapsed(),
        texts
            .iter()
            .map(|t| t.as_ref().map(|t| t.0.len()))
            .collect::<Vec<_>>()
    );
}
