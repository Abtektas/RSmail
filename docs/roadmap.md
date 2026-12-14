# Roadmap

Tasarım: [2026-12-10-gmail-client-design.md](2026-12-10-gmail-client-design.md). Süreler tek kişilik, yarı zamanlı çalışmaya göre kaba tahmindir.

| Faz | Teslim | Çıkış ölçütü | Plan | Süre |
|---|---|---|---|---|
| **F0 Spike'lar** | `spikes/imap_probe`, `spikes/tauri_render`, `docs/spike-results.md` | S1–S8 cevaplandı, tasarım güncellendi | [plan](superpowers/plans/2026-12-10-f0-f1a-core.md) | 1 hafta |
| **F1a Çekirdek (arayüzsüz)** | `crates/core` + `mailctl` komut satırı aracı | `mailctl sync` gerçek hesabı senkronlar, `list/show/search` doğru çalışır, IDLE ile yeni mail 10 sn içinde görünür | [plan](superpowers/plans/2026-12-10-f0-f1a-core.md) | 3–4 hafta |
| F1b Okuyucu arayüzü | Tauri kabuğu, thread listesi, mail görünümü, `mail://` şeması, ekler, arama | Gmail web yerine okuma için kullanılabilir | [plan](superpowers/plans/2026-12-11-f1b-reader.md), [kabul](f1b-acceptance.md) | 3 hafta |
| F2 İşlemler | Op kuyruğu, arşivle, sil, spam, okundu/okunmadı, geri al (yıldız, etiket ve kısayollar çıkarıldı) | Gelen kutusu yönetilebilir | [plan](superpowers/plans/2026-12-12-f2-actions.md), [kabul](f2-acceptance.md) | 2 hafta |
| F3 Yazma | TipTap, MIME üretimi, ekler, taslaklar, gönder ve geri al | Mail gönderilebilir, hiç kaybolmaz | ayrı plan | 3 hafta |
| F4 Günlük kullanım | Bildirim, tepsi, otomatik başlatma, tanılama ekranı, cila | 1 hafta Gmail web açılmaz | ayrı plan | 2 hafta |
| F5 MCP | `apps/mcp`, salt-okunur araçlar | Claude mail arayıp okuyabilir | ayrı plan | 1 hafta |
| F6 Local LLM | `core::ai`, özet, sınıflandırma, embedding araması | Arayüz LLM'i hiç beklemez | ayrı plan | 2 hafta |
| F7 Çoklu hesap | Hesap başına senkron, birleşik gelen kutusu | | ayrı plan | 1–2 hafta |

Hardening before F3 (2026-12-14): [plan](superpowers/plans/2026-12-14-hardening-pre-f3.md), [results](hardening-acceptance.md).

Kural: her faz kendi planıyla başlar. Planlar bir önceki fazın gerçek sonuçlarına göre yazılır.

## Public release (before making the repo public)

- Translate all docs to English.
- No credentials, personal data or real mail in the repo or its history (`gitleaks` in CI). The test corpus is synthetic only.
- README with setup (own GCP client), LICENSE (MIT OR Apache-2.0), SECURITY.md.
- GitHub Actions: `cargo fmt --check`, `clippy -D warnings`, `cargo test` on macOS, secret scan, and later signed release builds.
