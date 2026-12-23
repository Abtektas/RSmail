//! The `mail://localhost/…` protocol: rendered mail documents, `cid:`
//! images, attachments and proxied remote images. The mail frame loads
//! only from here; this origin has no IPC capability.

use roligmail_core::CoreError;
use roligmail_core::compose::DraftId;
use roligmail_core::gmail::{Idle, ImapOps};
use roligmail_core::render::Rendered;
use roligmail_core::service::{MailService, Show};
use roligmail_core::translate::{Outcome, Stopped};
use tauri::http::{Response, StatusCode, header};

/// Parts above this are never sent whole (spike S7: WebKit copies the
/// whole body per load).
const WHOLE_MAX: usize = 8 * 1024 * 1024;
const SLICE_MAX: usize = 4 * 1024 * 1024;
/// Non-document responses: if one is ever opened as a page it runs nothing.
const PART_CSP: &str = "sandbox; default-src 'none'";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Msg {
        id: u64,
        show: Show,
        /// Translated into this language, as `translation::translate` kept it.
        lang: Option<String>,
    },
    Cid {
        id: u64,
        cid: String,
    },
    Att {
        id: u64,
        idx: u32,
    },
    Remote {
        id: u64,
        n: u32,
    },
    /// An inline image of a draft in the compose panel.
    DraftCid {
        id: i64,
        cid: String,
    },
}

pub fn parse_route(uri: &str) -> Option<Route> {
    let rest = uri.strip_prefix("mail://localhost/")?;
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let flag = |k: &str| query.split('&').any(|kv| kv == format!("{k}=1"));
    let seg: Vec<&str> = path.split('/').collect();
    match seg.as_slice() {
        ["msg", file] => Some(Route::Msg {
            id: file.strip_suffix(".html")?.parse().ok()?,
            show: Show {
                plain: flag("plain"),
                images: flag("images"),
                quotes: flag("quotes"),
            },
            lang: query
                .split('&')
                .find_map(|kv| kv.strip_prefix("lang="))
                .map(str::to_owned),
        }),
        ["cid", id, cid] if !cid.is_empty() => Some(Route::Cid {
            id: id.parse().ok()?,
            cid: percent_decode(cid)?,
        }),
        ["draft-cid", id, cid] if !cid.is_empty() => Some(Route::DraftCid {
            id: id.parse().ok()?,
            cid: percent_decode(cid)?,
        }),
        ["att", id, idx] => Some(Route::Att {
            id: id.parse().ok()?,
            idx: idx.parse().ok()?,
        }),
        ["remote", id, n] => Some(Route::Remote {
            id: id.parse().ok()?,
            n: n.parse().ok()?,
        }),
        _ => None,
    }
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn base(status: StatusCode) -> tauri::http::response::Builder {
    Response::builder()
        .status(status)
        .header(header::X_CONTENT_TYPE_OPTIONS, "nosniff")
        .header(header::CACHE_CONTROL, "no-store")
}

fn status_only(status: StatusCode) -> Response<Vec<u8>> {
    base(status).body(Vec::new()).unwrap()
}

fn error(e: &CoreError) -> Response<Vec<u8>> {
    match e {
        CoreError::NotFound => status_only(StatusCode::NOT_FOUND),
        CoreError::Refused(_) => status_only(StatusCode::FORBIDDEN),
        _ => status_only(StatusCode::BAD_GATEWAY),
    }
}

/// `bytes=START-` or `bytes=START-END`; suffix ranges are not supported.
/// A range that ends before it starts is invalid and counts as none.
fn parse_range(h: &str) -> Option<(usize, Option<usize>)> {
    let (a, b) = h.trim().strip_prefix("bytes=")?.split_once('-')?;
    let start = a.trim().parse().ok()?;
    let end = match b.trim() {
        "" => None,
        e => Some(e.parse().ok().filter(|end| *end >= start)?),
    };
    Some((start, end))
}

fn whole(mime: &str, bytes: Vec<u8>) -> Response<Vec<u8>> {
    base(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_SECURITY_POLICY, PART_CSP)
        .header(header::ACCEPT_RANGES, "bytes")
        .body(bytes)
        .unwrap()
}

/// A part's bytes, whole when small, otherwise in slices of at most 4 MB.
fn part(mime: &str, bytes: Vec<u8>, range: Option<&str>) -> Response<Vec<u8>> {
    let len = bytes.len();
    let wanted = range.and_then(parse_range);
    if wanted.is_none() && len <= WHOLE_MAX {
        return whole(mime, bytes);
    }
    let (start, end) = wanted.unwrap_or((0, None));
    if start >= len {
        return base(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{len}"))
            .body(Vec::new())
            .unwrap();
    }
    let last = end
        .unwrap_or(usize::MAX)
        .min(start + SLICE_MAX - 1)
        .min(len - 1);
    let slice = bytes[start..=last].to_vec();
    base(StatusCode::PARTIAL_CONTENT)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CONTENT_SECURITY_POLICY, PART_CSP)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_RANGE, format!("bytes {start}-{last}/{len}"))
        .body(slice)
        .unwrap()
}

/// The translation the window asked for just before. Nothing is translated
/// here: a request of the frame cannot be cancelled.
fn kept_translation<S>(
    svc: &MailService<S>,
    id: u64,
    show: Show,
    lang: &str,
) -> roligmail_core::Result<Option<Rendered>>
where
    S: ImapOps + Idle + Send + 'static,
{
    let Some(source) = svc.message_language(id)? else {
        return Ok(None);
    };
    let page = svc.translate_message(id, show, (&source, lang), &mut |_| {
        Ok(Outcome::Stopped(Stopped::Cancelled))
    })?;
    let Some(Outcome::Done(t)) = page else {
        return Ok(None);
    };
    svc.gate_images(id, show.images)?;
    Ok(Some(t.body))
}

/// Answers one request. Async because `remote` may fetch and an uncached
/// message body is downloaded first.
pub async fn respond<S>(
    svc: &MailService<S>,
    route: Route,
    range: Option<&str>,
) -> Response<Vec<u8>>
where
    S: ImapOps + Idle + Send + 'static,
{
    match route {
        Route::Msg { id, show, lang } => {
            if let Ok(None) = svc.cached_body(id)
                && let Err(e) = svc.get_message_body(id).await
            {
                return error(&e);
            }
            let page = match lang {
                Some(lang) => kept_translation(svc, id, show, &lang),
                None => svc.render_message(id, show.plain, show.images),
            };
            match page {
                Ok(Some(r)) => base(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/html; charset=utf-8")
                    .header(header::CONTENT_SECURITY_POLICY, r.csp)
                    .body(r.html.into_bytes())
                    .unwrap(),
                Ok(None) => status_only(StatusCode::NOT_FOUND),
                Err(e) => error(&e),
            }
        }
        Route::Cid { id, cid } => {
            let found = svc.cached_body(id).and_then(|p| {
                let p = p.ok_or(CoreError::NotFound)?;
                let idx = p
                    .parts
                    .iter()
                    .find(|x| {
                        x.content_id
                            .as_deref()
                            .map(|c| c.trim().trim_matches(['<', '>']))
                            == Some(cid.as_str())
                    })
                    .ok_or(CoreError::NotFound)?
                    .idx;
                svc.attachment(id, idx)
            });
            match found {
                Ok((info, bytes)) => part(&info.mime, bytes, range),
                Err(e) => error(&e),
            }
        }
        Route::Att { id, idx } => match svc.attachment(id, idx) {
            Ok((info, bytes)) => part(&info.mime, bytes, range),
            Err(e) => error(&e),
        },
        // Whole at any size: an `<img>` does not ask for the rest.
        Route::DraftCid { id, cid } => match svc.draft_image(DraftId(id), &cid) {
            Ok((mime, bytes)) => whole(&mime, bytes),
            Err(e) => error(&e),
        },
        Route::Remote { id, n } => match svc.remote_image(id, n).await {
            Ok((mime, bytes)) => part(&mime, bytes, range),
            Err(e) => error(&e),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roligmail_core::CoreError;
    use roligmail_core::service::MailService;
    use roligmail_core::store::Flags;
    use roligmail_core::testing::FakeImap;

    #[test]
    fn parses_routes() {
        assert_eq!(
            parse_route("mail://localhost/msg/12.html?plain=1&images=0"),
            Some(Route::Msg {
                id: 12,
                show: Show {
                    plain: true,
                    images: false,
                    quotes: false
                },
                lang: None,
            })
        );
        assert_eq!(
            parse_route("mail://localhost/msg/12.html"),
            Some(Route::Msg {
                id: 12,
                show: Show {
                    plain: false,
                    images: false,
                    quotes: false
                },
                lang: None,
            })
        );
        assert_eq!(
            parse_route("mail://localhost/cid/12/img1%40example.com"),
            Some(Route::Cid {
                id: 12,
                cid: "img1@example.com".into()
            })
        );
        assert_eq!(
            parse_route("mail://localhost/draft-cid/7/ab%40roligmail"),
            Some(Route::DraftCid {
                id: 7,
                cid: "ab@roligmail".into()
            })
        );
        assert_eq!(
            parse_route("mail://localhost/att/12/3"),
            Some(Route::Att { id: 12, idx: 3 })
        );
        assert_eq!(
            parse_route("mail://localhost/remote/12/0"),
            Some(Route::Remote { id: 12, n: 0 })
        );
        for bad in [
            "mail://localhost/msg/x.html",
            "mail://localhost/att/12",
            "mail://evil/msg/1.html",
            "mail://localhost/../etc",
        ] {
            assert_eq!(parse_route(bad), None, "{bad}");
        }
    }

    #[tokio::test]
    async fn a_kept_translation_is_served_and_nothing_is_translated_here() {
        let dir = tempfile::tempdir().unwrap();
        let mut fake = FakeImap::new();
        let raw = "Subject: s\r\nContent-Type: text/html; charset=utf-8\r\n\r\n<p>Hei, møtet er flyttet til torsdag klokken ti. Gi beskjed hvis det ikke passer for deg.</p>";
        fake.add(meta(1));
        fake.set_raw(1, raw.as_bytes().to_vec());
        let svc = MailService::with_connector(dir.path(), "u@example.com", move || {
            let c = fake.clone();
            async move { Ok::<_, CoreError>(c) }
        })
        .unwrap();
        svc.sync_once().await.unwrap();
        svc.get_message_body(1).await.unwrap();
        assert_eq!(svc.message_language(1).unwrap().as_deref(), Some("nb"));

        let url = "mail://localhost/msg/1.html?plain=0&images=0&quotes=0&lang=en";
        let get = || respond(&svc, parse_route(url).unwrap(), None);
        assert_eq!(get().await.status(), 404);
        let mut asked = 0;
        for _ in 0..2 {
            let done = svc.translate_message(1, Show::default(), ("nb", "en"), &mut |texts| {
                asked += texts.len();
                Ok(Outcome::Done(
                    texts.iter().map(|t| t.to_uppercase()).collect(),
                ))
            });
            let Some(Outcome::Done(t)) = done.unwrap() else {
                panic!("not translated")
            };
            assert_eq!(t.subject, "S");
        }
        assert_eq!(asked, 2, "subject and paragraph, once");
        let r = get().await;
        assert_eq!(r.status(), 200);
        assert!(r.headers().contains_key("content-security-policy"));
        let html = String::from_utf8(r.into_body()).unwrap();
        assert!(html.contains("<p>HEI, MØTET ER FLYTTET"));
    }

    #[test]
    fn backwards_range_is_ignored() {
        assert_eq!(parse_range("bytes=2-5"), Some((2, Some(5))));
        assert_eq!(parse_range("bytes=5-5"), Some((5, Some(5))));
        assert_eq!(parse_range("bytes=5-2"), None);
        let r = part("image/png", vec![0; 10], Some("bytes=5-2"));
        assert_eq!(r.status(), 200);
        assert_eq!(r.body().len(), 10);
    }

    fn meta(id: u64) -> roligmail_core::store::MessageMeta {
        roligmail_core::store::MessageMeta {
            gm_msgid: id,
            gm_thrid: id,
            uid: id as u32,
            flags: Flags::empty(),
            labels: vec!["\\Inbox".into()],
            internal_date: id as i64,
            size: 1,
            modseq: 1,
            subject: "s".into(),
            from: "a@example.com".into(),
            from_name: None,
            from_email: Some("a@example.com".into()),
            to: vec![],
            cc: vec![],
            message_id: None,
            in_reply_to: None,
            references: vec![],
            bodystructure: None,
        }
    }

    /// Message 1: HTML; message 2: a 9 MB attachment.
    async fn service(dir: &tempfile::TempDir) -> MailService<FakeImap> {
        let mut fake = FakeImap::new();
        fake.add(meta(1));
        fake.set_raw(1, b"Content-Type: text/html\r\n\r\n<p>hi</p>".to_vec());
        fake.add(meta(2));
        let big = vec![b'A'; 9 * 1024 * 1024];
        let b64: String = {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(&big)
        };
        let raw = format!(
            "Content-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nsee file\r\n--b\r\nContent-Type: application/octet-stream\r\nContent-Disposition: attachment; filename=big.bin\r\nContent-Transfer-Encoding: base64\r\n\r\n{b64}\r\n--b--\r\n"
        );
        fake.set_raw(2, raw.into_bytes());
        let shared = fake.clone();
        let svc = MailService::with_connector(dir.path(), "u@example.com", move || {
            let c = shared.clone();
            async move { Ok::<_, CoreError>(c) }
        })
        .unwrap();
        svc.sync_once().await.unwrap();
        svc.get_message_body(1).await.unwrap();
        svc.get_message_body(2).await.unwrap();
        svc
    }

    #[tokio::test]
    async fn msg_has_csp_and_nosniff() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir).await;
        let r = respond(
            &svc,
            Route::Msg {
                id: 1,
                show: Show::default(),
                lang: None,
            },
            None,
        )
        .await;
        assert_eq!(r.status(), 200);
        assert!(
            r.headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("default-src 'none'")
        );
        assert_eq!(r.headers()["x-content-type-options"], "nosniff");
        assert!(String::from_utf8_lossy(r.body()).contains("<p>hi</p>"));
        let missing = respond(
            &svc,
            Route::Msg {
                id: 99,
                show: Show::default(),
                lang: None,
            },
            None,
        )
        .await;
        assert_eq!(missing.status(), 404);
    }

    #[tokio::test]
    async fn draft_images_come_only_from_their_draft() {
        use roligmail_core::compose::Draft;
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir).await;
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.resize(WHOLE_MAX + 1, 0);
        let img = svc.add_inline_image(&png).unwrap();
        let cid = img.content_id.clone().unwrap();
        let save = |attachments| {
            let d = Draft {
                attachments,
                ..Default::default()
            };
            svc.save_draft(d).unwrap().id.0
        };
        let (with, without) = (save(vec![img]), save(vec![]));
        let get = async |id, cid: &str| {
            let cid = cid.to_owned();
            respond(&svc, Route::DraftCid { id, cid }, None).await
        };
        let r = get(with, &cid).await;
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["content-type"], "image/png");
        assert_eq!(r.body().len(), png.len(), "not cut into slices");
        assert_eq!(get(without, &cid).await.status(), 404);
        assert_eq!(get(with, "other@roligmail").await.status(), 404);
        assert!(svc.add_inline_image(b"<svg/>").is_err());
    }

    #[tokio::test]
    async fn range_slices_large_parts() {
        let dir = tempfile::tempdir().unwrap();
        let svc = service(&dir).await;
        let idx = svc.cached_body(2).unwrap().unwrap().parts[0].idx;
        let len = 9 * 1024 * 1024;
        let whole = respond(&svc, Route::Att { id: 2, idx }, None).await;
        assert_eq!(whole.status(), 206);
        assert_eq!(whole.body().len(), 4 * 1024 * 1024);
        let r = respond(&svc, Route::Att { id: 2, idx }, Some("bytes=0-")).await;
        assert_eq!(r.status(), 206);
        assert_eq!(r.body().len(), 4 * 1024 * 1024);
        assert_eq!(
            r.headers()["content-range"],
            format!("bytes 0-4194303/{len}")
        );
        let tail = respond(&svc, Route::Att { id: 2, idx }, Some("bytes=9437000-")).await;
        assert_eq!(tail.status(), 206);
        assert_eq!(tail.body().len(), len - 9437000);
        let past = respond(
            &svc,
            Route::Att { id: 2, idx },
            Some(&format!("bytes={len}-")),
        )
        .await;
        assert_eq!(past.status(), 416);
        assert_eq!(past.headers()["content-range"], format!("bytes */{len}"));
    }
}
