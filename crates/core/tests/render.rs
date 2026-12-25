use base64::Engine;
use roligmail_core::mime;
use roligmail_core::render::{FRAME_SCRIPT, RemotePolicy, RenderOpts, render};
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
    assert!(r.html.contains("color-scheme: light !important;"));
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
fn a_light_card_does_not_use_the_dark_rules_of_a_mail() {
    let css = "@media (prefers-color-scheme: dark){html{background:#151515}}\
        @media screen and (PREFERS-color-scheme :\n dark ) and (hover){p{color:#eee}}\
        @media (prefers-color-scheme:light){p{color:#111}}\
        :root{color-scheme:light dark!important}";
    let html = render(
        &html_mail(format!("<style>{css}</style><p>é</p>")),
        1,
        &BLOCK,
    )
    .html;
    assert!(html.contains("@media (max-width:0){html{background:#151515}}"));
    assert!(html.contains("screen and (max-width:0 ) and (hover){p"));
    assert!(html.contains("@media (min-width:0){p{color:#111}}"));
    let ours = html.find("color-scheme: light !important").unwrap();
    assert!(ours > html.find("color-scheme:light dark").unwrap());
}

#[test]
fn the_content_of_noscript_is_content_not_markup_as_text() {
    let parsed = html_mail(
        "<p>a</p><NoScript> <style>#x .y{display:none}</style><b>shown</b>\
         <img src=\"https://e.example/a.png\"><script>alert(1)</script></noscript ><p>noscript</p>"
            .into(),
    );
    let r = render(&parsed, 1, &BLOCK);
    let body = r.html.split_once("<body>").unwrap().1;
    let body = body.split_once("<script>").unwrap().0;
    assert!(body.contains("<b>shown</b>"), "{body}");
    assert!(body.contains("<p>noscript</p>"), "{body}");
    for bad in ["&lt;", "alert", "e.example", "display:none"] {
        assert!(!body.contains(bad), "{bad} in {body}");
    }
    assert_eq!(r.remote_count, 1);
}

#[test]
fn the_title_of_the_page_is_not_shown() {
    let shown = |html: &str| {
        let r = render(&html_mail(html.into()), 1, &BLOCK);
        let body = r.html.split_once("<body>").unwrap().1;
        body.split_once("<script>").unwrap().0.to_owned()
    };
    let body = shown(
        "<html><head><TITLE lang=\"en\">Issue &amp; 3</Title ></head>\
         <body><p title=\"tip\">text</p><title>again</title><p>end</p></body></html>",
    );
    for gone in ["Issue", "again"] {
        assert!(!body.contains(gone), "{gone} in {body}");
    }
    for kept in ["title=\"tip\"", "text", "<p>end</p>"] {
        assert!(body.contains(kept), "missing {kept} in {body}");
    }
    // The whole mail is in this title.
    assert!(shown("<title>Issue 3<p>text</p>").contains("text"));
}

#[test]
fn allowed_images_leave_nothing_to_offer() {
    let parsed = html_mail(
        "<div style=\"background:url(https://e.example/b.png)\" background=\"https://e.example/c.png\">\
         <img src=\"https://e.example/a.png\"></div>"
            .into(),
    );
    assert_eq!(render(&parsed, 1, &BLOCK).remote_count, 3);
    let opts = RenderOpts {
        plain: false,
        remote: RemotePolicy::Allow,
    };
    let r = render(&parsed, 1, &opts);
    assert_eq!((r.remote_count, r.remote_urls.len()), (0, 1));
    assert!(!r.html.contains("e.example"), "{}", r.html);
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

const ALLOW: RenderOpts = RenderOpts {
    plain: false,
    remote: RemotePolicy::Allow,
};

#[test]
fn cid_images_point_to_mail_scheme() {
    let r = render(&corpus("apple-inline-image.eml"), 42, &BLOCK);
    assert!(
        r.html.contains("src=\"mail://localhost/att/42/"),
        "{}",
        r.html
    );
    assert!(!r.html.contains("cid:"));
}

#[test]
fn a_mail_cannot_ask_for_its_own_images_without_end() {
    let mut p = corpus("apple-inline-image.eml");
    p.html = Some("<img src=\"cid:img1@example.com\">".repeat(5_000) + "<img src=cid:none>");
    let html = render(&p, 42, &BLOCK).html;
    assert_eq!(html.matches("mail://localhost/att/42/").count(), 200);
    assert!(!html.contains("none\">"), "no such part");
}

#[test]
fn long_css_is_cleaned_in_time() {
    for piece in [
        "url(data:",
        "url(x)",
        "url(",
        "@import a;",
        "image-set(",
        "a",
    ] {
        let html = format!("<style>{}</style><p>a</p>", piece.repeat(200_000));
        let start = std::time::Instant::now();
        let p = mime::ParsedMessage {
            html: Some(html),
            ..Default::default()
        };
        render(&p, 1, &BLOCK);
        assert!(
            start.elapsed().as_secs() < 10,
            "{piece}: {:?}",
            start.elapsed()
        );
    }
}

#[test]
fn blocked_remote_becomes_placeholder() {
    let r = render(&corpus("newsletter.eml"), 1, &BLOCK);
    assert!(r.remote_count > 0);
    assert!(r.html.contains("src=\"data:image/svg+xml,"));
    assert!(r.remote_urls.is_empty());
}

#[test]
fn allowed_remote_uses_proxy_urls() {
    let parsed = corpus("newsletter.eml");
    let r = render(&parsed, 7, &ALLOW);
    assert!(!r.remote_urls.is_empty());
    for (n, _) in r.remote_urls.iter().enumerate() {
        assert!(
            r.html
                .contains(&format!("src=\"mail://localhost/remote/7/{n}\""))
        );
    }
    assert!(r.remote_urls.iter().all(|u| u.starts_with("http")));
    assert_eq!(roligmail_core::render::remote_urls(&parsed), r.remote_urls);
}

#[test]
fn quotes_fold() {
    for (name, reply) in [
        ("gmail-html-reply.eml", "Sounds good"),
        ("outlook-reply.eml", "Thanks, received."),
    ] {
        let r = render(&corpus(name), 1, &BLOCK);
        assert_eq!(
            r.html.matches("<details class=\"q\">").count(),
            1,
            "{name}: {}",
            r.html
        );
        let fold = r.html.find("<details class=\"q\">").unwrap();
        assert!(r.html.find(reply).unwrap() < fold, "{name}");
        assert!(r.html.matches("</details>").count() == 1, "{name}");
    }
}

#[test]
fn css_escapes_and_mail_urls_never_survive() {
    let html = r#"<html><head><style>p{background:\75rl(https://evil.example/a.png)} b{background:url(mail://localhost/remote/1/0)}</style></head><body>
<p style="background:\000075rl(https://evil.example/b.png)">x</p>
<div style="background-image:url('mail://localhost/remote/1/1')">y</div>
<i style="background:u\72l(https://evil.example/c.png)">z</i></body></html>"#;
    let parsed = mime::ParsedMessage {
        text: None,
        html: Some(html.into()),
        parts: vec![],
        warnings: vec![],
    };
    for policy in [RemotePolicy::Block, RemotePolicy::Allow] {
        let r = render(
            &parsed,
            1,
            &RenderOpts {
                plain: false,
                remote: policy,
            },
        );
        let lower = r.html.to_ascii_lowercase();
        assert!(
            !lower.contains("url(https://evil"),
            "{policy:?}: {}",
            r.html
        );
        assert!(
            !r.html.replace(FRAME_SCRIPT, "").contains('\\'),
            "escape survived, {policy:?}: {}",
            r.html
        );
        assert!(
            !r.html.contains("mail://localhost/remote"),
            "{policy:?}: {}",
            r.html
        );
    }
}

fn html_mail(html: String) -> mime::ParsedMessage {
    mime::ParsedMessage {
        html: Some(html),
        ..Default::default()
    }
}

/// What CSS in `html` could still load: everything but `url(data:…)`.
fn css_loads(html: &str) -> Vec<String> {
    let lower = html.to_ascii_lowercase();
    let mut found: Vec<String> = ["@import", "image-set("]
        .into_iter()
        .filter(|k| lower.contains(k))
        .map(str::to_owned)
        .collect();
    for (i, _) in lower.match_indices("url(") {
        let value = lower[i + 4..].trim_ascii_start();
        let value = value.strip_prefix(['"', '\'']).unwrap_or(value);
        if !value.starts_with("data:") {
            found.push(value.chars().take(30).collect());
        }
    }
    found
}

#[test]
fn css_cannot_be_put_together_from_pieces() {
    // Removing a piece must not join its neighbours into something that
    // loads, and a `url(data:` must not carry along what comes after it.
    const PIECES: [&str; 8] = [
        "u",
        "rl(https://evil.example/a.png)",
        "@im",
        "port 'https://evil.example/a.css';",
        "@import x;",
        "url(data:",
        "*/;b:url(?images=1)",
        "image-set(",
    ];
    let mut css = Vec::new();
    for a in PIECES {
        for b in PIECES {
            for c in PIECES {
                for d in PIECES {
                    css.push(format!("{a}{b}{c}{d}"));
                }
            }
        }
    }
    for css in css {
        let html = format!("<style>{css}</style><p style=\"{css}\">x</p>");
        let r = render(&html_mail(html), 1, &BLOCK);
        assert!(css_loads(&r.html).is_empty(), "{css}: {}", r.html);
    }
}

#[test]
fn a_data_url_does_not_hide_the_next_url() {
    for css in [
        "/*url(data:*/background:url(https://evil.example/a.png)",
        "content:'url(data:';background:url(?images=1)",
        "background:url(\u{a0}data:?images=1)",
        "background:url(''data:?images=1)",
    ] {
        let r = render(
            &html_mail(format!("<style>p{{{css}}}</style><p style=\"{css}\">x</p>")),
            1,
            &BLOCK,
        );
        assert!(css_loads(&r.html).is_empty(), "{css}: {}", r.html);
    }
    let kept = "background:url(\"data:image/gif;base64,R0lGOD\") no-repeat";
    let r = render(&html_mail(format!("<style>p{{{kept}}}</style>")), 1, &BLOCK);
    assert!(r.html.contains(kept), "{}", r.html);
}

#[test]
fn mail_cannot_request_its_own_address() {
    // Relative values resolve to `mail://localhost/msg/<id>.html?images=1`,
    // which would allow this mail's remote images without the reader.
    let html = r#"<style>p{background:url(?images=1)} i{background:-webkit-image-set("?images=1" 1x)}</style>
<table background="?images=1"><tr><td background=" 7.html?images=1" style="background:url( '?images=1' )">x</td></tr></table>
<b style='background:Image-Set("mail://localhost/msg/7.html?images=1" 1x)'>y</b>
<u style="background:url(data:image/gif;base64,R0lGOD)">z</u>"#;
    let parsed = mime::ParsedMessage {
        html: Some(html.into()),
        ..Default::default()
    };
    let r = render(&parsed, 7, &BLOCK);
    assert!(!r.html.contains("url(?images"), "{}", r.html);
    assert!(!r.html.contains("'?images"), "{}", r.html);
    assert!(!r.html.contains("background=\""), "{}", r.html);
    assert!(
        !r.html.to_ascii_lowercase().contains("image-set("),
        "{}",
        r.html
    );
    assert!(r.html.contains("url(data:image/gif;base64,R0lGOD)"));
}

#[test]
fn a_removed_import_does_not_join_what_is_around_it() {
    let css = [
        "u@import x;rl(https://e.example/a.png)",
        "u@import x;rl(?images=1)",
        "ur@IMPORT x;l(mail://localhost/remote/1/0)",
        "u@import x;@import y;rl(https://e.example/a.png)",
        "image-@import x;set('https://e.example/a.png' 1x)",
        "@im@import x;port 'https://e.example/a.css';",
    ];
    for css in css {
        let html =
            format!("<style>.a{{background:{css}}}</style><p style=\"background:{css}\">x</p>");
        let raw = format!("Content-Type: text/html\r\n\r\n{html}");
        let out = render(
            &mime::parse(raw.as_bytes()),
            1,
            &RenderOpts {
                plain: false,
                remote: RemotePolicy::Block,
            },
        );
        let lower = out.html.to_ascii_lowercase();
        for bad in ["url(", "image-set(", "@import"] {
            assert!(!lower.contains(bad), "{css}: {bad} in {}", out.html);
        }
        assert!(out.remote_count > 0, "{css}");
    }
}

#[test]
fn a_disguised_image_address_is_still_remote() {
    for src in [
        "\u{1}https://e.example/a.png",
        " \u{1f} https://e.example/a.png",
        "ht\ntps://e.example/a.png",
        "h\tttp\r\n://e.example/a.png",
    ] {
        let raw = format!("Content-Type: text/html\r\n\r\n<img src=\"{src}\">");
        let parsed = mime::parse(raw.as_bytes());
        let show = |remote| {
            let plain = false;
            render(&parsed, 1, &RenderOpts { plain, remote })
        };
        let blocked = show(RemotePolicy::Block);
        assert_eq!(blocked.remote_count, 1, "{src:?}");
        assert!(!blocked.html.contains("e.example"), "{}", blocked.html);
        let allowed = show(RemotePolicy::Allow);
        assert_eq!(allowed.remote_urls.len(), 1, "{src:?}");
        assert!(allowed.html.contains("mail://localhost/remote/1/0"));
        assert!(!allowed.html.contains("e.example"), "{}", allowed.html);
    }
}

#[test]
fn a_forward_stays_open() {
    let line = "---------- Forwarded message ---------<br>From: a";
    let reply = "<div class=\"gmail_quote\">On Mon, a wrote:<blockquote>old</blockquote></div>";
    let forward = format!("<div class=\"gmail_quote\"><p>{line}</p>{reply}</div>");
    let folds = |html: &str| {
        render(&html_mail(html.to_owned()), 1, &BLOCK)
            .html
            .contains("<details class=\"q\">")
    };
    assert!(!folds(&format!("<p>see below</p>{forward}")));
    assert!(!folds(&format!(
        "<div class=\"gmail_quote\">\n<div dir=\"ltr\" class=\"gmail_attr\">{line}</div></div>"
    )));
    assert!(!folds(
        "<blockquote type=\"cite\"><div>Begin forwarded message:</div>x</blockquote>"
    ));
    assert!(folds(&format!("<p>hi</p>{reply}")));
    // A reply to a forward: the forward is history there.
    assert!(folds(&format!(
        "<p>thanks</p><div class=\"gmail_quote\">On Mon, a wrote:<blockquote>{forward}</blockquote></div>"
    )));
}
