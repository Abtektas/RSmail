//! Acceptance helper (Task 16): times the reader's local paths on the
//! real mailbox, read-only (no sync, no network).
//!
//! cargo run --release -p roligmail-desktop --example bench_reader

use roligmail_core::service::{MailService, default_data_dir};
use roligmail_core::store::{BodyState, Category, View};
use std::time::Instant;

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

fn main() {
    let t = Instant::now();
    let svc = MailService::open(&default_data_dir().unwrap()).unwrap();
    let first = svc
        .list_threads(View::Inbox(Category::Primary), None, 100)
        .unwrap();
    println!(
        "open + first page: {:.1} ms",
        t.elapsed().as_secs_f64() * 1e3
    );

    let mut list = Vec::new();
    for _ in 0..10 {
        let t = Instant::now();
        svc.list_threads(View::All, None, 100).unwrap();
        list.push(t.elapsed().as_secs_f64() * 1e3);
    }
    println!("list_threads All 100: median {:.1} ms", median(list));

    let mut open = Vec::new();
    for th in first.iter().take(40) {
        let d = svc.get_thread(th.thrid).unwrap();
        let Some(m) = d.messages.last() else { continue };
        if m.body_state != BodyState::Ready {
            continue;
        }
        let t = Instant::now();
        svc.get_thread(th.thrid).unwrap();
        svc.render_message(m.gm_msgid, false, false).unwrap();
        open.push(t.elapsed().as_secs_f64() * 1e3);
        if open.len() == 20 {
            break;
        }
    }
    println!(
        "cached open (get_thread + render), {} mails: median {:.1} ms, max {:.1} ms",
        open.len(),
        median(open.clone()),
        open.iter().cloned().fold(0.0, f64::max)
    );

    for q in [
        "søknad mottatt",
        "application received",
        "rabatt",
        "kode",
        "discount code",
        "from:github",
    ] {
        let mut v = Vec::new();
        let mut n = 0;
        for _ in 0..10 {
            let t = Instant::now();
            n = svc.search_local(q, 50).unwrap().len();
            v.push(t.elapsed().as_secs_f64() * 1e3);
        }
        println!("search_local {q:?}: {n} hits, median {:.1} ms", median(v));
    }
}
