use base64::Engine;
use rsmail_core::mime;
use rsmail_core::render::{FRAME_SCRIPT, RemotePolicy, RenderOpts, render};
use sha2::{Digest, Sha256};

fn corpus(name: &str) -> mime::ParsedMessage {
    let raw = std::fs::read(format!(
        "{}/tests/corpus/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    mime::parse(&raw)
}

fn all_corpus() -> Vec<(String, mime::ParsedMessage)> {
    let dir = format!("{}/tests/corpus", env!("CARGO_MANIFEST_DIR"));
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "eml"))
        .map(|p| {
            (
                p.display().to_string(),
                mime::parse(&std::fs::read(&p).unwrap()),
            )
        })
        .collect();
    v.sort_by(|a, b| a.0.cmp(&b.0));
    v
}

const BLOCK: RenderOpts = RenderOpts {
    plain: false,
    remote: RemotePolicy::Block,
};

/// Every remote reference that could load something by itself.
fn remote_refs(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut found = Vec::new();
    for key in [
        "src=\"http",
        "src='http",
        "srcset=\"http",
        "background=\"http",
        "poster=\"http",
        "url(http",
        "url('http",
        "url(\"http",
        "url(//",
        "@import",
    ] {
        if lower.contains(key) {
            found.push(key.to_owned());
        }
    }
    found
}

#[test]
fn strips_active_content() {
    let r = render(&corpus("hostile.eml"), 1, &BLOCK);
    let lower = r.html.to_ascii_lowercase();
    for bad in [
        "onclick",
        "onerror",
        "onload",
        "<form",
        "<base",
        "http-equiv",
        "<iframe",
        "javascript:",
        "<object",
        "__tauri",
    ] {
        assert!(!lower.contains(bad), "{bad} survived");
    }
    assert_eq!(lower.matches("<script").count(), 1);
    assert!(r.html.contains(&format!("<script>{FRAME_SCRIPT}</script>")));
    assert!(r.html.contains("Hello <b>there</b>"));
    assert!(r.html.contains("https://ok.example/page"));
}

#[test]
fn csp_pins_frame_script() {
    let r = render(&corpus("hostile.eml"), 1, &BLOCK);
    let hash =
        base64::engine::general_purpose::STANDARD.encode(Sha256::digest(FRAME_SCRIPT.as_bytes()));
    assert!(r.csp.contains("default-src 'none'"));
    assert!(r.csp.contains("img-src mail: data:"));
    assert!(r.csp.contains(&format!("script-src 'sha256-{hash}'")));
}

#[test]
fn remote_refs_never_survive() {
    for (name, parsed) in all_corpus() {
        let r = render(&parsed, 1, &BLOCK);
        assert!(
            remote_refs(&r.html).is_empty(),
            "{name}: {:?}",
            remote_refs(&r.html)
        );
    }
    assert!(render(&corpus("hostile.eml"), 1, &BLOCK).remote_count >= 2);
}

#[test]
fn plain_mode_escapes() {
    let parsed = mime::ParsedMessage {
        text: Some("<b>x</b> see https://a.b/c, and mailto:me@x.no.".into()),
        html: None,
        parts: vec![],
        warnings: vec![],
    };
    let r = render(
        &parsed,
        1,
        &RenderOpts {
            plain: true,
            remote: RemotePolicy::Block,
        },
    );
    assert!(r.html.contains("&lt;b&gt;x&lt;/b&gt;"));
    assert!(
        r.html
            .contains("<a href=\"https://a.b/c\">https://a.b/c</a>,")
    );
    assert!(
        r.html
            .contains("<a href=\"mailto:me@x.no\">mailto:me@x.no</a>.")
    );
}

#[test]
fn styled_mail_keeps_light_card_plain_follows_theme() {
    let r = render(&corpus("hostile.eml"), 1, &BLOCK);
    assert!(r.html.contains("color-scheme: light;"));
    let plain = mime::ParsedMessage {
        text: Some("hi".into()),
        html: None,
        parts: vec![],
        warnings: vec![],
    };
    let r = render(&plain, 1, &BLOCK);
    assert!(r.html.contains("color-scheme: light dark;"));
}

#[test]
fn whole_corpus_renders() {
    for (name, parsed) in all_corpus() {
        for plain in [false, true] {
            let r = render(
                &parsed,
                9,
                &RenderOpts {
                    plain,
                    remote: RemotePolicy::Allow,
                },
            );
            assert!(r.html.starts_with("<!DOCTYPE html>"), "{name}");
        }
    }
}
