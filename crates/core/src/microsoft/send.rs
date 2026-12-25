//! Sending: the mail becomes a draft at Microsoft, and the draft is sent.
//!
//! Its id stays the same when it is sent, so after a broken connection we can
//! ask what became of it, and nothing goes out twice.

use super::mirror::{self, By};
use super::{MAX_MIME, Mailbox, TOO_LARGE, bare_id, text};
use crate::CoreError;
use crate::microsoft::http::Body;
use crate::smtp::{SendFuture, SmtpError, SmtpSender};
use crate::sync::unix_now;
use reqwest::{Method, StatusCode};
use serde_json::{Value, json};
use std::sync::Arc;

/// A mail in neither Drafts nor Sent Items: the copy in Sent Items can take a
/// moment. After this time somebody else moved or deleted it.
const LOOK_FOR_SECS: i64 = 3600;

/// Sends the mail of one Microsoft 365 account.
pub struct GraphSender(Arc<Mailbox>);

impl GraphSender {
    pub fn new(mailbox: Arc<Mailbox>) -> Self {
        Self(mailbox)
    }
}

impl SmtpSender for GraphSender {
    fn send<'a>(&'a self, _from: &'a str, rcpt: &'a [String], raw: &'a [u8]) -> SendFuture<'a> {
        Box::pin(self.send_now(rcpt, raw))
    }
}

/// The Message-ID of a raw mail, without its angle brackets.
pub(super) fn message_id(raw: &[u8]) -> Option<String> {
    let headers = mail_parser::MessageParser::default().parse_headers(raw)?;
    headers.message_id().map(|id| bare_id(id).to_owned())
}

/// An error before Microsoft was asked to send.
fn before(e: CoreError) -> SmtpError {
    match e {
        CoreError::Rejected(text) => SmtpError::Permanent(text),
        e => SmtpError::Transient(e.to_string()),
    }
}

impl GraphSender {
    async fn send_now(&self, rcpt: &[String], raw: &[u8]) -> Result<(), SmtpError> {
        let mailbox = &self.0;
        if raw.len() > MAX_MIME {
            return Err(SmtpError::Permanent(TOO_LARGE.into()));
        }
        let mid = message_id(raw)
            .ok_or_else(|| SmtpError::Permanent("the mail has no Message-ID".into()))?;
        let _round = mailbox.round.lock().await;
        let mut send = mailbox
            .mirror()
            .send(&mid)
            .map_err(before)?
            .unwrap_or_default();
        if send.sent {
            return Ok(());
        }
        let id = match self.draft(&mid, &mut send, raw).await? {
            Some(id) => id,
            None => return self.sent(&mid, send),
        };
        let result = self.address(&id, rcpt).await;
        if let Err(e) = result {
            return Err(self.give_up(&mid, &id, e).await);
        }
        send.asked_at.get_or_insert_with(unix_now);
        mailbox.mirror().save_send(&mid, &send).map_err(before)?;
        let url = mailbox.graph.url(&["messages", &id, "send"], &[]);
        let reply = mailbox.graph.send(Method::POST, url, Body::None).await;
        match reply.map(|r| (r.status, r.ok())) {
            Ok((_, Ok(_))) => self.sent(&mid, send),
            Ok((_, Err(CoreError::Rejected(e)))) => {
                Err(self.give_up(&mid, &id, CoreError::Rejected(e)).await)
            }
            Ok((StatusCode::TOO_MANY_REQUESTS | StatusCode::UNAUTHORIZED, Err(e))) => {
                Err(SmtpError::Transient(e.to_string()))
            }
            Ok((_, Err(e))) | Err(e) => Err(SmtpError::AfterData(e.to_string())),
        }
    }

    fn sent(&self, mid: &str, mut send: mirror::Send) -> Result<(), SmtpError> {
        send.sent = true;
        // It is out: an error here must not send it again.
        if let Err(e) = self.0.mirror().save_send(mid, &send) {
            tracing::warn!(class = e.class(), "sent mail not noted");
        }
        Ok(())
    }

    /// The draft at Microsoft for this mail, from an earlier try or new.
    /// `None` if it went out already.
    async fn draft(
        &self,
        mid: &str,
        send: &mut mirror::Send,
        raw: &[u8],
    ) -> Result<Option<String>, SmtpError> {
        let mailbox = &self.0;
        if let Some(id) = &send.graph_id {
            match (
                mailbox.draft_state(id).await.map_err(before)?,
                send.asked_at,
            ) {
                (Some(true), _) => return Ok(Some(id.clone())),
                (Some(false), _) => return Ok(None),
                // Never asked to send, so somebody removed the draft.
                (None, None) => {}
                (None, Some(at)) if unix_now() - at < LOOK_FOR_SECS => {
                    return Err(SmtpError::AfterData(
                        "Microsoft 365 has not confirmed this mail yet".into(),
                    ));
                }
                (None, Some(_)) => {
                    return Err(SmtpError::Permanent(
                        "Microsoft 365 never confirmed this mail; look in Sent Items before you send it again"
                            .into(),
                    ));
                }
            }
        }
        // The answer to an earlier try may have been lost.
        let found = match send.created_at {
            0 => Vec::new(),
            _ => mailbox.find_mid(mid).await.map_err(before)?,
        };
        if send.created_at == 0 {
            send.created_at = unix_now();
            mailbox.mirror().save_send(mid, send).map_err(before)?;
        }
        let made = match found.into_iter().find(|m| m["isDraft"] == true) {
            Some(m) => m,
            None => match mailbox.create(raw).await {
                Ok(m) => m,
                Err(e) => {
                    if matches!(e, CoreError::Rejected(_)) {
                        mailbox.mirror().forget_send(mid).map_err(before)?;
                    }
                    return Err(before(e));
                }
            },
        };
        let id = text(&made, "id").map_err(before)?.to_owned();
        send.graph_id = Some(id.clone());
        let mut mirror = mailbox.mirror();
        // From now on it is no draft of the user's.
        mirror.save_send(mid, send).map_err(before)?;
        let drafts = mirror.well_known("drafts").map_err(before)?;
        if let Some(drafts) = drafts {
            mirror.put(&drafts, &made, By::Server).map_err(before)?;
        }
        Ok(Some(id))
    }

    /// Adds the recipients that no header names (Bcc).
    async fn address(&self, id: &str, rcpt: &[String]) -> crate::Result<()> {
        let mailbox = &self.0;
        let select = [("$select", "toRecipients,ccRecipients,bccRecipients")];
        let url = mailbox.graph.url(&["messages", id], &select);
        let draft = mailbox.graph.get(url).await?.json()?;
        let there = draft
            .as_object()
            .map(|d| mirror::addresses(d, &["toRecipients", "ccRecipients", "bccRecipients"]))
            .unwrap_or_default();
        let hidden: Vec<&String> = rcpt
            .iter()
            .filter(|r| !there.contains(&r.to_lowercase()))
            .collect();
        if hidden.is_empty() {
            return Ok(());
        }
        let mut bcc = match &draft["bccRecipients"] {
            Value::Array(list) => list.clone(),
            _ => Vec::new(),
        };
        bcc.extend(
            hidden
                .iter()
                .map(|r| json!({ "emailAddress": { "address": r } })),
        );
        let url = mailbox.graph.url(&["messages", id], &[]);
        let change = Body::Json(json!({ "bccRecipients": bcc }));
        let reply = mailbox.graph.send(Method::PATCH, url, change).await?;
        reply.ok().map(drop)
    }

    /// Removes the draft of a mail that Microsoft refuses.
    async fn give_up(&self, mid: &str, id: &str, e: CoreError) -> SmtpError {
        if matches!(e, CoreError::Rejected(_)) {
            let removed = self.0.delete(id).await;
            if let Err(e) = removed.and_then(|()| self.0.mirror().forget_send(mid)) {
                tracing::warn!(class = e.class(), "draft of a refused mail not removed");
            }
        }
        before(e)
    }
}
