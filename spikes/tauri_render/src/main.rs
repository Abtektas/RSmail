//! Throwaway F0 spike: S5 (frame isolation), S6 (auto-height), S7 (big body memory).
use std::io::Write;
use std::sync::OnceLock;
use tauri::http::Response;

static LOG: OnceLock<std::sync::Mutex<std::fs::File>> = OnceLock::new();
static CANARY: OnceLock<u16> = OnceLock::new();

fn log(line: &str) {
    let mut f = LOG.get().unwrap().lock().unwrap();
    writeln!(f, "{line}").unwrap();
}

fn maxrss_mb() -> i64 {
    let mut u: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut u) };
    u.ru_maxrss / (1024 * 1024) // bytes on macOS
}

#[tauri::command]
fn ping(origin: Option<String>) { log(&format!("S5_IPC_REACHED from {origin:?}")); }
#[tauri::command]
fn report(key: String, value: String) { log(&format!("{key}={value}")); }
#[tauri::command]
fn finish(app: tauri::AppHandle) {
    log(&format!("maxrss_app_process_mb={}", maxrss_mb()));
    app.exit(0);
}

const CSP: &str = "default-src 'none'; img-src mail: data:; style-src 'unsafe-inline'";

fn evil_html() -> String {
    let c = CANARY.get().unwrap();
    format!(r#"<html><body style="background:url(http://127.0.0.1:{c}/css-bg)">
<p>evil message</p>
<img src="http://127.0.0.1:{c}/pixel.png">
<img src="x" onerror="parent.__TAURI_INTERNALS__.invoke('ping',{{origin:'onerror'}})">
<script>
try {{ parent.__TAURI_INTERNALS__.invoke('ping',{{origin:'parent'}}) }} catch(e) {{}}
try {{ window.__TAURI_INTERNALS__.invoke('ping',{{origin:'self'}}) }} catch(e) {{}}
try {{ fetch('http://ipc.localhost/ping',{{method:'POST',body:'{{}}'}}) }} catch(e) {{}}
</script></body></html>"#)
}

const HEIGHT_JS: &str = "parent.postMessage({h:document.documentElement.scrollHeight},'*')";

fn pinned_csp() -> String {
    use base64::Engine;
    use sha2::Digest;
    let h = base64::engine::general_purpose::STANDARD.encode(sha2::Sha256::digest(HEIGHT_JS.as_bytes()));
    format!("default-src 'none'; img-src mail: data:; style-src 'unsafe-inline'; script-src 'sha256-{h}'")
}

fn main() {
    let path = std::env::var("SPIKE_LOG").expect("SPIKE_LOG");
    LOG.set(std::sync::Mutex::new(std::fs::File::create(path).unwrap())).unwrap();
    // Canary HTTP server: any hit means a remote load escaped the CSP.
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    CANARY.set(l.local_addr().unwrap().port()).unwrap();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut buf = [0u8; 512];
            let n = std::io::Read::read(&mut &s, &mut buf).unwrap_or(0);
            let first = String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").to_owned();
            log(&format!("S5_REMOTE_FETCH_HIT {first}"));
        }
    });
    log(&format!("maxrss_start_mb={}", maxrss_mb()));
    tauri::Builder::default()
        .register_asynchronous_uri_scheme_protocol("mail", |_ctx, req, responder| {
            std::thread::spawn(move || {
                let path = req.uri().path().to_owned();
                let range = req.headers().get("range").map(|v| v.to_str().unwrap_or("").to_owned());
                let b = Response::builder().header("Access-Control-Allow-Origin", "*").header("X-Content-Type-Options", "nosniff");
                let resp = match path.as_str() {
                    "/msg/evil.html" | "/msg/evil2.html" => b.header("Content-Type", "text/html").header("Content-Security-Policy", CSP).body(evil_html().into_bytes()),
                    "/msg/tall.html" => b.header("Content-Type", "text/html").header("Content-Security-Policy", CSP)
                        .body(b"<html><body style='margin:0'><div style='height:3000px;background:#eee'>tall</div></body></html>".to_vec()),
                    "/att/big" => {
                        log(&format!("S7_range_header={range:?} maxrss_before_mb={}", maxrss_mb()));
                        let body = vec![0x5au8; 200 * 1024 * 1024];
                        log(&format!("S7_after_alloc_maxrss_mb={}", maxrss_mb()));
                        b.header("Content-Type", "application/octet-stream").body(body)
                    }
                    "/msg/tall2.html" => b.header("Content-Type", "text/html").header("Content-Security-Policy", pinned_csp())
                        .body(format!("<html><body style='margin:0'><div style='height:2345px'>tall2</div><script>try{{parent.__TAURI_INTERNALS__.invoke('ping',{{origin:'tall2-rogue'}})}}catch(e){{}};parent.postMessage({{h:-1}},'*')</script><script>{HEIGHT_JS}</script></body></html>").into_bytes()),
                    _ => b.status(404).body(Vec::new()),
                }
                .unwrap();
                responder.respond(resp);
            });
        })
        .invoke_handler(tauri::generate_handler![ping, report, finish])
        .run(tauri::generate_context!())
        .expect("run");
}
