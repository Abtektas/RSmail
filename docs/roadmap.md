# Roadmap

Tasarım: [2026-12-10-gmail-client-design.md](2026-12-10-gmail-client-design.md). Süreler tek kişilik, yarı zamanlı çalışmaya göre kaba tahmindir.

| Faz | Teslim | Çıkış ölçütü | Plan | Süre |
|---|---|---|---|---|
| **F0 Spike'lar** | `spikes/imap_probe`, `spikes/tauri_render`, `docs/spike-results.md` | S1–S8 cevaplandı, tasarım güncellendi | plan | 1 hafta |
| **F1a Çekirdek (arayüzsüz)** | `crates/core` + `mailctl` komut satırı aracı | `mailctl sync` gerçek hesabı senkronlar, `list/show/search` doğru çalışır, IDLE ile yeni mail 10 sn içinde görünür | plan | 3–4 hafta |
| F1b Okuyucu arayüzü | Tauri kabuğu, thread listesi, mail görünümü, `mail://` şeması, ekler, arama | Gmail web yerine okuma için kullanılabilir | plan, kabul | 3 hafta |
| F2 İşlemler | Op kuyruğu, arşivle, sil, spam, okundu/okunmadı, geri al (yıldız, etiket ve kısayollar çıkarıldı) | Gelen kutusu yönetilebilir | plan, kabul | 2 hafta |
| F3a Yazma ve gönderme | TipTap, MIME üretimi, ekler, yerel taslaklar, outbox, 10 sn geri al | Mail gönderilebilir, hiç kaybolmaz, iki kez gitmez | plan, kabul (canlı koşu bekliyor) | 3 hafta |
| F3b Gmail taslakları | Taslakların Gmail Drafts ile senkronu, yapıştırılan satır içi resimler | Telefonda başlanan taslak RSmail'de düzenlenir | ayrı plan | 1 hafta |
| F4 Günlük kullanım | Bildirim, tepsi, otomatik başlatma, tanılama ekranı, cila | 1 hafta Gmail web açılmaz | ayrı plan | 2 hafta |
| F5 MCP | `apps/mcp`, salt-okunur araçlar | Claude mail arayıp okuyabilir | ayrı plan | 1 hafta |
| F6 Local LLM | `core::ai`, özet, sınıflandırma, embedding araması | Arayüz LLM'i hiç beklemez | ayrı plan | 2 hafta |
| F7 Çoklu hesap | Hesap başına senkron, birleşik gelen kutusu | | ayrı plan | 1–2 hafta |

Hardening before F3 (2026-12-14): plan, results.

Kural: her faz kendi planıyla başlar. Planlar bir önceki fazın gerçek sonuçlarına göre yazılır.

## Public release (before making the repo public)

- Translate all docs to English.
- No credentials, personal data or real mail in the repo or its history (`gitleaks` in CI). The test corpus is synthetic only.
- README with setup (own GCP client), LICENSE (MIT OR Apache-2.0), SECURITY.md.
- GitHub Actions: `cargo fmt --check`, `clippy -D warnings`, `cargo test` on macOS, secret scan, and later signed release builds.
