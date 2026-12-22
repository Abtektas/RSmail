# Gmail Masaüstü İstemcisi: Temel ve Çekirdek Analizi

Tarih: 2026-12-10. Durum: taslak, tasarım dokümanına girdi.
Kaynak etiketleri: **[V]** birincil kaynaktan veya canlı denemeyle doğrulandı. **[T]** gerçek hesapla test edilmeli.

## 1. Amaç ve ilkeler

Kişisel, açık kaynak, macOS öncelikli bir Gmail istemcisi. Reklam yok, kalabalık arayüz yok.

Öncelik sırası:

1. **Mail kaçırmamak.** Hiçbir yeni mail, işlem veya gönderim sessizce kaybolmaz.
2. **Gecikme olmaması.** Her şey lokal veriden anında gösterilir. Ağ arka planda çalışır.
3. **Mailleri ve ekleri sorunsuz göstermek.** HTML, resimler, ekler ve tuhaf MIME yapıları doğru görünür.
4. **Sağlam ve esnek temel.** MCP, local LLM ve çoklu hesap sonradan, yeniden yazım gerektirmeden eklenebilir.

Kapsam dışı (MVP): MCP, LLM, takvim, kişiler, mobil, Gmail dışı sağlayıcı, çoklu hesap arayüzü.

### 1.1 Neden

Kullanıcı Gmail web'deki reklamlardan, kalabalık arayüzden ve dikkat dağıtıcı öğelerden yoruluyor. Hedef, kendi kullanımına göre şekillenmiş, hızlı ve sade bir istemci.

Proje açık kaynak olacak. Başkaları da kendi kurulumlarını yapabilir, ama tasarım tek bir kullanıcıya göre yapılır.

### 1.2 Hedefler, hedef olmayanlar, başarısızlık

**Hedefler (MVP):**
- Tek Gmail hesabı.
- Okuma: thread görünümü, HTML ve düz metin, resimler ve ekler.
- Gmail'deki gibi Primary ve Promotions sekmeleri, Spam ayrı bir görünümde.
- İşlemler: arşivleme, silme, etiketleme, yıldızlama, okundu işaretleme.
- Zengin metinle mail yazma, ekler, taslaklar, gönderimi geri alma.
- Lokal arama ve sunucu araması.
- Klavye kısayolları, bildirimler, tepsi ikonu.

**Başarı ölçütü:** Kullanıcı 1 hafta boyunca Gmail web'i hiç açmadan bu istemciyle idare eder.

**Hedef olmayanlar:**
- Gmail ile tam eşdeğerlik.
- Takvim ve kişiler.
- Mobil uygulama.
- Başka mail sağlayıcıları.
- Herkese dağıtılacak, Google tarafından doğrulanmış bir uygulama.

**Teknik olarak çalışsa bile başarısızlık sayılır:**
- Bir mailin sessizce kaçması ya da geç gelmesi.
- Gönderilen bir mailin kaybolması ya da iki kez gitmesi.
- Bir ekin açılamaması veya bozuk görünmesi.
- Arayüzün ağı beklemesi yüzünden takılması.
- Bir mailin içeriğinin uygulamaya veya sisteme erişebilmesi.
- Takip piksellerinin izinsiz yüklenmesi.

### 1.3 Değerlendirilen yaklaşımlar

| | Yaklaşım | Artı | Eksi | Karar |
|---|---|---|---|---|
| **A** | Tauri v2 + Rust core + IMAP (All Mail) + SQLite | Hızlı ilk senkron, kota yok, IDLE ile anlık bildirim, sunucu gerekmez | Gmail IMAP tuhaflıkları elle yönetilir | **Seçildi.** Gecikme ve mail kaçırma kaygılarına en doğrudan cevap |
| B | Tauri + Gmail REST API | Etiket, thread ve history desteği hazır | Kullanıcı başına kota: dakikada yaklaşık 100 tam mail, yani 50 bin mailde ilk senkron saatler sürer. Anlık bildirim için sunucu ya da polling gerekir | Reddedildi. İleride senkron katmanı olarak değiştirilebilir (§14) |
| C | Native Rust arayüz (Slint veya iced) + ayrı webview | Saf Rust, düşük bellek | HTML gösterme ve zengin metin yazma için yine webview gerekir. İki arayüz teknolojisi birlikte yürütülür | Reddedildi |

### 1.4 Geliştiriciye bırakılanlar

- Svelte 5 ile SolidJS arasındaki seçim (benim önerim Svelte 5, ekosistemi daha geniş).
- Görsel tasarımın ayrıntıları (bir HTML mockup ile netleşecek).
- §10'daki spike sonuçlarına göre senkron ayarları (pencere boyutu, tarama aralıkları).

## 2. Mimari

```
┌──────────────────────── Tauri uygulaması (tek süreç) ────────────────────────┐
│  Frontend (Svelte 5 veya SolidJS + TanStack Virtual + TipTap v3)             │
│     │ komutlar (JSON)         ▲ olaylar (debounce)       ▲ mail://localhost/  │
│  ───┼─────────────────────────┼──────────────────────────┼──────────────────  │
│  apps/desktop: Tauri komutları, mail:// şema işleyicisi, tepsi, bildirimler   │
│     │                         │                          │                    │
│  crates/core  ── MailService (tek kamu API'si) ──────────────────────────────  │
│     ├─ store    (SQLite WAL + FTS5 + migration)                              │
│     ├─ blobs    (içerik adresli dosya deposu: ham mailler, ekler)            │
│     ├─ sync     (IDLE döngüsü, artımlı senkron, uzlaştırma)                  │
│     ├─ ops      (kalıcı işlem kuyruğu: etiket, bayrak, taşıma, gönderim)     │
│     ├─ gmail    (async-imap oturumu, X-GM-* eşlemesi, lettre SMTP)           │
│     ├─ auth     (OAuth loopback + PKCE, Keychain)                            │
│     ├─ mime     (mail-parser okuma, mail-builder yazma)                      │
│     ├─ render   (ammonia temizleme, cid yeniden yazma, alıntı tespiti)       │
│     └─ events   (tokio broadcast: CoreEvent)                                 │
└──────────────────────────────────────────────────────────────────────────────┘
Sonra: apps/mcp (ayrı ikili, aynı core, SQLite'ı salt-okunur açar)
```

Kararlar ve gerekçeleri:

- **`core` Tauri'yi bilmez.** Saf bir Rust kütüphanesidir. Testi kolaydır ve MCP ikilisi aynı crate'i kullanır.
- **Tek süreç.** Ayrı bir daemon yok. MCP gelince ayrı bir süreç olarak SQLite'ı WAL modunda salt-okunur açar. WAL eşzamanlı okumaya izin verir. Daemon ve IPC karmaşasına gerek kalmaz.
- **Sağlayıcı soyutlaması yok.** `gmail` modülü net sınırlı bir modüldür, trait değildir. İkinci sağlayıcı gelince trait bu modülden çıkarılır. Tek uygulamalı arayüz bugün sadece yük olurdu.
- **`account_id` baştan her tabloda.** Çoklu hesap bir veri değişikliği değil, bir arayüz özelliği olur.

## 3. Gmail erişimi

### 3.1 Kimlik doğrulama

- OAuth 2.0 "installed app" akışı kullanılır: loopback yönlendirme (`http://127.0.0.1:<port>`) ve PKCE S256. Google masaüstü için bunu öneriyor, OOB akışı kapandı. [V]
- **Kendi client ID'ni getir:** Kullanıcı kendi GCP projesini açar ve consent ekranını "In production" (unverified) moduna alır. Tek kullanıcılı kişisel kullanım Google kurallarına göre doğrulama gerektirmez. "Testing" modu refresh token'ı 7 günde düşürdüğü için kullanılmaz. [V]
- Scope: `https://mail.google.com/` (IMAP/SMTP için tek seçenek, restricted).
- Refresh token macOS Keychain'de tutulur (`keyring` 4.x). Access token yalnızca bellekte kalır ve süresi dolmadan yenilenir. `invalid_grant` gelirse `AuthRequired` olayı tetiklenir ve arayüz yeniden giriş ister. [V]
- Refresh token şu durumlarda ölür: 6 ay kullanılmazsa, şifre değişirse, ya da client başına 100 token sınırı aşılırsa. Uygulama bu durumdan kurtulabilmeli. [V]
- Yedek yol: app password ile `AUTH=PLAIN`. Kurulum belgesinde "hızlı başlangıç" olarak anlatılır.
- README'de GCP kurulum rehberi yer alır. Açık kaynak dağıtımda herkes kendi client'ını açar.

### 3.2 IMAP gerçekleri

- **Giriş öncesi CAPABILITY** (canlı deneme): `IMAP4rev1 UNSELECT IDLE NAMESPACE QUOTA ID XLIST CHILDREN X-GM-EXT-1 XYZZY SASL-IR AUTH=XOAUTH2 ...`. [V]
- **Giriş sonrası** CONDSTORE, MOVE, UIDPLUS, COMPRESS=DEFLATE, SPECIAL-USE ve ESEARCH bekleniyor. QRESYNC yok. [T]
  - Kural: yetenekler giriş sonrası okunur ve `accounts.capabilities` alanına yazılır. Kod her yeteneği kontrol ederek kullanır.
- Klasör adları yerelleştirilmiştir. Klasörler `LIST` sonucundaki special-use bayraklarıyla bulunur: `\All \Trash \Junk \Sent \Drafts`. Ad sabit kodlanmaz. [V]
- Sadece `\All` (All Mail) tam senkronlanır. Spam ve Trash All Mail'de yoktur. Onlar ayrıca, yalnız başlık düzeyinde senkronlanır.
- Kimlikler şöyle eşlenir:
  - `X-GM-MSGID` (u64): kalıcı kimlik.
  - `X-GM-THRID`: thread.
  - `X-GM-LABELS`: etiketler. Hem `\Inbox` gibi sistem bayrakları hem de modified-UTF-7 kodlu kullanıcı etiketleri gelir. [V]
- **async-imap 0.12** sağlayanlar: `select_condstore`, ham sorgulu `uid_fetch` (`CHANGEDSINCE` dahil), `uid_store`, `uid_mv`, `uid_expunge`, `idle`, `compress` ve özel `Authenticator`. [V]
  - Eksik 1: `Fetch` üzerinde `gmail_thr_id()` yok. Ham `AttributeValue` okunur ya da küçük bir upstream yaması gönderilir.
  - Eksik 2: ESEARCH için tipli API yok.
- Gönderilen mail SMTP ile gönderilince Gmail'de otomatik olarak Sent'e kaydedilir. Sent klasörüne APPEND yapılmaz. [V]
- **Silme:** Gmail web'deki IMAP ayarlarına güvenilmez. `UID MOVE` ile `\Trash` klasörüne taşınır. [T: All Mail'de EXPUNGE davranışı]
- **Arşivleme:** `UID STORE <uid> -X-GM-LABELS (\Inbox)`.
- **Bağlantı bütçesi:** En fazla 3 bağlantı kullanılır: 1 IDLE, 1 işçi, 1 ek indirme. Gmail sınırı yaklaşık 15.
- **Bant genişliği:** Günde yaklaşık 2.5 GB indirme sınırı var. `[THROTTLED]` veya `BYE` gelirse geri çekilme (backoff) uygulanır.

## 4. Veri modeli (SQLite, WAL)

```sql
accounts(id, email, auth_kind, capabilities, created_at)
folders(id, account_id, path, special_use, uidvalidity, uidnext, highestmodseq,
        synced_min_uid, last_full_reconcile_at)
messages(id, account_id, gm_msgid UNIQUE, gm_thrid, folder_id, uid,
         internal_date, size, flags, modseq,
         message_id_hdr, in_reply_to, references_hdr,
         subject, from_addr, to_json, cc_json, snippet,
         has_attachments, body_state,          -- none | fetching | ready | failed
         raw_blob)                              -- ham RFC822'nin blob hash'i
labels(id, account_id, name, system_kind, color)
message_labels(message_id, label_id)            -- çoka-çok
threads(id = gm_thrid, account_id, last_date, subject, participants,
        unread_count, message_count, label_mask) -- liste için hazır özet
parts(message_id, idx, mime, filename, size, content_id, disposition, blob)
blobs(hash, size, refcount)                     -- dosyalar: blobs/ab/cd/<sha256>
ops(id, account_id, kind, payload, state, attempts, next_attempt_at,
    last_error, created_at)                     -- kalıcı işlem kuyruğu
drafts(id, account_id, gm_msgid NULL, in_reply_to, html, to_json, ...,
       updated_at, server_state)
messages_fts (FTS5, external content: subject, from, to, body_text)
remote_content_allow(account_id, sender_or_domain)
schema_migrations
```

Kararlar:

- **`threads` tablosu bir önbellektir.** Kaynak `messages`'tır. Mail değişince aynı transaction içinde güncellenir. Liste sorgusu `ORDER BY last_date DESC` ile keyset sayfalama kullanır ve tek tabloyu okur. 100 bin mailde bile hızlı kalır.
- **Ham mail esastır.** Gövde istendiğinde `BODY.PEEK[]` ile ham RFC822 indirilir. Blob deposuna zstd ile sıkıştırılarak yazılır, `mail-parser` ile ayrıştırılır, sonra `parts` ve FTS doldurulur.
  - Neden: charset, iç içe `message/rfc822`, bozuk MIME ve TNEF gibi sorunlar tek yerde, olgun bir parser'da çözülür. "Gelen maili sorunsuz görüntüleme" isteğinin temeli budur.
  - Bedeli: büyük ekli mail açılınca ekin tamamı da iner. Bunu prefetch politikası yönetir (§5.3).
- **FTS:** `unicode61 remove_diacritics 2` tokenizer'ı kullanılır. Türkçe `İ/ı` büyük-küçük harf dönüşümü SQLite'ta doğru değil. Bu yüzden indekslemeden önce ve sorguda Rust tarafında Türkçe-duyarlı küçük harfe çevirme yapılır. [T]
- **Migration:** her sürümde ileri yönlü. Uygulama başlarken otomatik çalışır. Başlamadan önce veritabanının bir yedeği alınır.

## 5. Senkron motoru

### 5.1 İlk senkron

1. Giriş yapılır, CAPABILITY ve `LIST` okunur, special-use klasörleri eşlenir.
2. `SELECT "[Gmail]/All Mail" (CONDSTORE)` çalıştırılır. UIDVALIDITY, UIDNEXT ve HIGHESTMODSEQ fetch'ten **önce** kaydedilir.
3. Başlıklar en yeniden eskiye doğru, UID pencereleriyle çekilir: `UID FLAGS INTERNALDATE RFC822.SIZE X-GM-MSGID X-GM-THRID X-GM-LABELS BODYSTRUCTURE BODY.PEEK[HEADER.FIELDS (...)]`.
   - Her pencere bir transaction'dır. `synced_min_uid` imleci kalıcı tutulur. Uygulama kapanırsa kaldığı yerden devam eder.
   - İlk pencere (yaklaşık 500 mail) birkaç saniyede gelir. Gelen kutusu hemen kullanılabilir olur.
4. COMPRESS=DEFLATE varsa açılır. Pencere boyutu mail sayısına göre değil bayt bütçesine göre ayarlanır.

### 5.2 Artımlı senkron (mail kaçırmamanın çekirdeği)

Üç bağımsız güvence vardır:

| Katman | Tetik | Ne yakalar |
|---|---|---|
| IDLE | `EXISTS` / `EXPUNGE` / `FETCH` bildirimi | Yeni mail, anında (saniyeler içinde) |
| Kısa tarama | IDLE uyanışı + her 2 dk | UIDNEXT ile yeni UID'ler; `CHANGEDSINCE` ile bayrak ve etiket değişiklikleri; mesaj sayısı farklıysa `UID SEARCH ALL` ile silinenler |
| Derin uzlaştırma | Günde bir, açılışta ve uykudan uyanınca | Tam UID ve bayrak karşılaştırması; CHANGEDSINCE'in kaçırdığı her şey |

- IDLE yaklaşık 9 dakikada bir yeniden verilir (sunucu 29 dakikadan önce düşürüyor). TCP keepalive açılır. macOS uykudan uyanma ve ağ değişikliği olaylarında bağlantı yeniden kurulur ve hemen kısa tarama yapılır.
- Etiket değişikliği MODSEQ'i artırıyor mu? [T] Artırmıyorsa kısa tarama, son N UID'nin etiketlerini de okur (Mailspring yaklaşımı).
- UIDVALIDITY değişirse lokal veri silinmez. UID eşlemesi `X-GM-MSGID` üzerinden yeniden kurulur. Gövdeler ve ekler korunur.
- Spam ve Trash için aynı döngü daha seyrek çalışır.
- **Sağlık göstergesi:** Arayüzde son başarılı senkron zamanı ve bağlantı durumu görünür. Senkron 5 dakikadan uzun süre başarısızsa görünür bir uyarı çıkar. Sessiz başarısızlık olmaz.

### 5.3 Gövde ve ek indirme politikası

- **Tüm gövdeler lokale indirilir.** Hedef hesap birkaç GB boyutunda. zstd ile sıkıştırılınca daha az yer tutar. Bu sayede her mail çevrimdışı açılır ve tamamı lokalde aranabilir.
- İndirme sırası en yeniden eskiye doğrudur. Arka planda kısılarak (throttle) yapılır. Gmail'in günlük yaklaşık 2.5 GB IMAP indirme sınırı nedeniyle tamamı yaklaşık 2 günde biter. Bu sırada eski maillerde sunucu araması devreye girer.
- Kullanıcının açtığı mail indirme kuyruğunda öne alınır.
- Ekler ham mailden çıkarılıp blob deposuna yazılır. Aynı dosya iki kez saklanmaz. İndirilmiş bir ek bir daha ağa gitmez.
- İleride: disk kotası ve eski blob'ları temizleme. Ham mail her zaman yeniden indirilebilir, yani temizlik veri kaybı değildir.

## 6. İşlem kuyruğu (gecikmesiz arayüz)

```
Kullanıcı "arşivle" → [tek transaction: lokal durum güncellenir + ops'a satır eklenir]
                    → CoreEvent::ThreadsChanged → arayüz anında güncellenir (<50 ms)
                    → işçi: ops sırayla Gmail'e uygulanır → başarılı: done
                                                     → geçici hata: üstel backoff
                                                     → kalıcı hata: lokal geri alınır + bildirim
```

- İşlemler `gm_msgid` ile tanımlanır. UID çalıştırma anında çözülür. Etiket ekleme ve çıkarma küme tabanlıdır ve idempotenttir.
- **Çakışma kuralı:** Sunucudan gelen bir değişiklik, aynı mail için bekleyen lokal işlemin üzerine yazmaz. Bekleyen işlemler sunucu durumunun üstüne "overlay" olarak uygulanır. İşlem bitince sunucu durumu esastır.
- İşlem türleri: `set_flags`, `add_labels`/`remove_labels`, `archive`, `move_to_trash`, `mark_spam`, `send`, `save_draft`, `delete_draft`.
- **Gönderim** (kaybolmayan, çift gitmeyen):
  1. Taslak `mail-builder` ile ham MIME'e çevrilir. Message-ID'yi biz üretiriz. Ham mail blob olarak yazılır ve `send` işlemi kuyruğa eklenir.
  2. Geri alma penceresi (10 sn) bekleme olarak uygulanır. Bu süre içinde iptal edilebilir.
  3. Gönderim `lettre` ile `smtp.gmail.com:465` üzerinden XOAUTH2 kullanılarak yapılır. [V]
  4. Bağlantı DATA'dan sonra koparsa tekrar denemeden önce `X-GM-RAW "rfc822msgid:<id>"` ile Sent kontrol edilir. Mail oradaysa ikinci kez gönderilmez.
  5. Sent'te bulunan mail lokal kayda bağlanır. [T: Gmail Message-ID'yi koruyor mu]
- **Taslaklar:** Lokal otomatik kayıt her 2 saniyede bir yapılır. Gmail'e senkron 10 saniyelik debounce ile yapılır: yeni APPEND, ardından eskisi silinir.

## 7. Görüntüleme hattı

```
ham mail ─ mail-parser ─► gövde seçimi (html > text) ─► ammonia temizleme
  ─► cid: → mail://localhost/cid/<id>/<cid>     uzak URL → yer tutucu (izin yoksa)
  ─► alıntı tespiti (gmail_quote, blockquote[type=cite], Outlook) → katlanır blok
  ─► mail://localhost/msg/<id>.html  (yanıt başlığı: sıkı CSP, nosniff)
  ─► <iframe sandbox="" src=...>  (script yok, null origin)
```

- **Varsayılan görünüm HTML'dir** (temizlenmiş ve güvenli). Tek tuşla düz metne geçilir: `text/plain` parçası varsa o kullanılır, yoksa `html2text` çıktısı. Gönderene göre "hep düz metin" tercihi de kaydedilebilir.
- **Güvenlik katmanları:**
  1. Rust tarafında `ammonia` ile allowlist temizliği yapılır: script, form, base, meta refresh ve olay öznitelikleri silinir.
  2. Belge CSP'si: `default-src 'none'; img-src mail: data:; style-src 'unsafe-inline'`.
  3. Iframe `sandbox=""` ile açılır.
  4. Tauri capability'leri `mail:` origin'ine IPC izni vermez.
  - [T] Bir test mailiyle `window.parent.__TAURI_INTERNALS__` erişiminin başarısız olduğu kanıtlanmalı.
- **Takip pikselleri ve uzak resimler** varsayılan olarak engellenir. Mail başına veya gönderen başına izin verilebilir. İzin verilince resimler Rust üzerinden çekilir: çerez ve referrer gönderilmez, sonuç önbelleğe alınır.
- **Linkler** iframe içinde gezinmez. `http`, `https` ve `mailto` dışındaki şemalar engellenir. Link sistem tarayıcısında açılır (`tauri-plugin-opener`). Görünen metin ile gerçek adres farklıysa uyarı gösterilir.
- **Ekler** `mail://localhost/att/<id>/<idx>` üzerinden sunulur.
  - 8 MB'tan büyük ekler yalnızca `Range` dilimleriyle sunulur (en fazla 4 MB). S7'de 200 MB'lık tek parça bir yanıt, bellekte yaklaşık 2 kat (400 MB) yer kapladı.
  - Medya dışındaki büyük dosyalar geçici bir dosyaya yazılır ve Quick Look'ta açılır.
  - Resimler satır içi önizlenir. Küçük resimler `image` crate'iyle üretilir, HEIC için macOS ImageIO kullanılır.
  - PDF, WKWebView'un yerel PDF görüntüleyicisinde açılır.
  - Diğer türler için Quick Look veya "varsayılan uygulamayla aç" sunulur.
  - Diske kaydedilen eke `com.apple.quarantine` özniteliği eklenir. Çalıştırılabilir dosyalar için uyarı çıkar.
- **Karanlık mod:** Kendi arka planı olan mail beyaz bir kart üzerinde gösterilir. Arka planı olmayan mailler temaya uyar. `filter: invert` kullanılmaz.
- **Iframe yüksekliği (S6 ile doğrulandı):**
  - Iframe `sandbox="allow-scripts"` ile açılır, `allow-same-origin` verilmez.
  - CSP yalnızca tek bir sabit script'in hash'ine izin verir (`script-src 'sha256-…'`). Bu script yüksekliği `postMessage` ile ana sayfaya bildirir.
  - Maildeki tüm script'ler zaten ammonia tarafından silinir.

## 8. Yazma hattı

- **Editör:** TipTap v3 (MIT çekirdek), kalın, italik, liste, link, alıntı ve resim desteğiyle. Yapıştırılan içerik ProseMirror şemasıyla temizlenir, Word'ün `mso-*` kalıntıları atılır.
- **Satır içi resimler:** Yapıştırılan veya sürüklenen resim `cid:` ekine dönüşür. Baytlar Rust'a ikili veri olarak gider, JSON kullanılmaz.
- **MIME üretimi:** `mail-builder` kullanılır. HTML ve `html2text` ile üretilen düz metin `multipart/alternative` içinde, satır içi resimler `related` içinde, ekler `mixed` içinde yer alır. [T: üretilen MIME ağacı bir testle doğrulanmalı]
- **Yanıt ve iletme:** Alıntı başlığı, `In-Reply-To` ve `References` eklenir. İletmede orijinal ekler blob deposundan alınır.
- Gmail'in 25 MB gönderim sınırı vardır. Sınır aşılırsa gönderimden önce uyarı çıkar.

## 9. Olaylar ve frontend sözleşmesi

- Core olay türleri: `CoreEvent::{ThreadsChanged{ids}, MessageChanged{id}, SyncStatus{..}, AuthRequired, OpFailed{op, error}, NewMail{ids}}`.
- Tauri olayları 50 ms debounce ile iletir. Frontend yalnızca görünür penceredeki veriyi yeniden ister. 100 bin satır asla JS'e taşınmaz.
- Komutlar: `list_threads(label, cursor, limit)`, `get_thread(id)`, `apply(op)`, `search(q, cursor)`, `compose_*`, `sync_status()`.
- İlerleme bildirimi (ilk senkron, büyük ek indirme) `tauri::ipc::Channel` ile yapılır. [V]
- Arama iki aşamalıdır: önce lokal FTS (anında). Sonuç yetersizse veya kullanıcı isterse `X-GM-RAW` ile sunucu araması yapılır ve sonuçlar birleştirilir.

## 10. Belirsizlikler ve doğrulama spike'ları (Faz 0)

| # | Soru | Nasıl doğrulanır | Sonuç tasarımı değiştirirse |
|---|---|---|---|
| S1 | Giriş sonrası CAPABILITY | Gerçek hesapla giriş yapıp çıktıyı kaydetmek | CONDSTORE yoksa yalnızca UID ve tarama tabanlı senkron |
| S2 | Etiket değişikliği MODSEQ'i artırıyor mu | STORE +X-GM-LABELS, ardından CHANGEDSINCE | Artırmıyorsa kısa taramaya etiket okuması eklenir |
| S3 | All Mail'de EXPUNGE ne yapıyor | Test mailiyle denemek | Silme ve kalıcı silme semantiği |
| S4 | Message-ID SMTP sonrası korunuyor mu | Gönderip Sent'te aramak | Gönderim eşlemesi stratejisi |
| S5 | Sandbox iframe Tauri IPC'ye erişemiyor mu | Kötü niyetli test HTML'i | Güvenlik modeli |
| S6 | Iframe otomatik yüksekliği | Prototip | Mail görünümü düzeni |
| S7 | Şema işleyicisinde büyük ek belleği | 200 MB ek | Range zorunluluğu, akış alternatifi |
| S8 | async-imap `X-GM-THRID` erişimi | Kod okuma ve test | Upstream yaması veya fork |

## 11. Test ve gözlemlenebilirlik

- **Birim testleri:** MIME ayrıştırma ve üretimi, temizleme (XSS korpusu), alıntı tespiti, Türkçe küçük harf dönüşümü, op kuyruğu durum makinesi.
- **Senkron testleri:**
  - Senkron mantığı ağdan ayrılır. Kaydedilmiş IMAP oturum dökümleri (transcript) ile deterministik testler yazılır: kopma, UIDVALIDITY değişimi, silinen mail, çakışan işlem.
  - Genel IMAP davranışı için Docker içinde Dovecot veya GreenMail kullanılır. Gmail uzantılarını taklit etmezler, bu yüzden X-GM yolu transcript testleriyle kapsanır.
- **Gerçek Gmail duman testi:** Ayrı bir test hesabıyla elle veya gece çalıştırılır.
- **Mail korpusu:** Gerçek hayattan zor mailler (Outlook, Apple Mail, bültenler, Türkçe charset'ler, TNEF, iç içe ekler) toplanır. Ekran görüntüsüyle regresyon testi yapılır.
- **Log:** `tracing` ile dosyaya yazılır. Arayüzde bir "Tanılama" ekranı olur: senkron geçmişi, bekleyen ve başarısız işlemler. Kişisel veri loglanmaz (konu ve gövde yazılmaz).

## 12. Performans hedefleri

| Ölçüt | Hedef |
|---|---|
| Soğuk açılışta gelen kutusunun görünmesi | < 1 sn (lokal veriden) |
| Önbellekteki maili açma | < 100 ms |
| Arşivle, yıldızla gibi işlemlerin arayüze yansıması | < 50 ms |
| Yeni mailin gelişten sonra görünmesi | < 10 sn |
| Lokal arama (100 bin mail) | < 200 ms |

## 13. Genişleme noktaları (bugün kurulan, sonra kullanılan)

- **MCP:** Ayrı bir `apps/mcp` ikilisi olur. Aynı `core` crate'ini kullanır ve SQLite'ı salt-okunur açar. Araçları: arama, thread okuma, ek listesi. İlk sürümde yazma işlemi yok.
- **Local LLM:** `core::ai` modülü OpenAI uyumlu bir uç noktaya (Ollama veya LM Studio) bağlanır. Özetleme, sınıflandırma ve taslak önerisi yapar. Sonuçlar ayrı bir tabloda tutulur. Mail içeriği makineden çıkmaz.
  - LLM her zaman arka planda çalışır. Arayüz asla LLM'i beklemez.
  - Modeller (F6 değerlendirmesi, 2026-12-17). Ölçüm: 45 maskeli gerçek mail (15 TR, 15 NO, 15 EN). Altın bilgiler özetlerden önce yazıldı. Puanlama kör ve karışık sırayla yapıldı.
    - **Özet, varsayılan:** `gemma4:e4b-it-q4_K_M`, thinking kapalı, en fazla 3 cümle, gönderen adı geçer.
      - Kapsama 0.94 (%95 GA 0.89–0.97), 45 özette 1 hata.
      - Özet başına ~3.5 s, çalışırken ~3.9 GB bellek, dosya 6.6 GB.
    - **Özet, yedek:** `gemma4:e2b-it-q4_K_M`, en fazla 2 cümle. Düşük RAM veya pil modu için bir ayar.
      - Kapsama 0.83 (GA 0.78–0.88), 3 hata.
      - Özet başına 1.3–1.6 s, ~2.3 GB bellek.
    - Model tek başına fark yaratmıyor: e4b 2 cümleyle 0.84, e2b 3 cümleyle 0.86 aldı. Kazancı ikisi birlikte getiriyor.
    - Dil kodda algılanır ve prompt'ta adıyla yazılır. "Aynı dilde yaz" demek NO maillerinin ~%60'ında İngilizce özet verdi.
    - Regex ile HTML temizliği kaliteyi düşürdü. Temizlik HTML yapısına göre Rust tarafında yapılır.
    - **Sınıflandırma ve arama:** `embeddinggemma-2:270m-q8_0-text`, gövdenin ilk 1000 karakteri.
      - 10 çok dilli aday ve TR/NO'ya özel modeller berabere kaldı veya kaybetti.
      - Kategori = kNN oyu + aynı gönderen adresinin geçmiş etiket dağılımı (ağırlık 1). Geçmişe bakan testte doğruluk %85.0'dan %88.0'a çıktı.
      - Alan adı, thread ve kişi sinyalleri katkı vermedi. LLM ile sınıflandırma yapılmaz.
  - Özet yalnızca yeni gelen ve açılan maillere yapılır. 45 bin eski maili e4b ile özetlemek ~44 saat sürer.
  - **Model bellekte sürekli tutulmaz.** Ollama'ya kısa bir `keep_alive` verilir (örneğin `"30s"`). İşler toplu yapılır ve bitince model bellekten atılır.
    - Neden: Benchmark sırasında boş RAM 0.8 GB'a düştü, swap 2 GB'a çıktı. Bellek baskısı gerçek.
  - Büyük toplu işler (ilk sınıflandırma gibi) makine boştayken veya şarjdayken çalışır. Kesin politika F6'da belirlenir.
  - Sağlayıcı olarak Ollama kullanılır. Sağlayıcı yalnızca bir URL'dir.
    - llama-server daha yavaştı (özet başına 1.53 s, Ollama 1.30 s). LM Studio aynı motorları kullanıyor, bir şey katmıyor.
    - Ollama'nın varsayılan sunucu ayarları en hızlısı çıktı. Flash attention, KV q8 ve ctx 4096 yavaşlattı.
- **Çoklu hesap:** Şema hazır. Hesap başına bir senkron görevi ve birleşik bir gelen kutusu sorgusu eklenir.
- **İkinci sağlayıcı:** `gmail` modülünden trait çıkarılır, genel IMAP uygulaması yazılır.

## 14. Riskler

| Risk | Etki | Önlem |
|---|---|---|
| Google, IMAP veya OAuth politikasını değiştirir | Yüksek | Hem OAuth hem app password desteklenir. Senkron katmanı ileride Gmail API ile değiştirilebilir, çünkü ops ve store sağlayıcıdan bağımsızdır |
| HTML mail sınır durumları | Orta | Korpus ve görsel regresyon testleri. Düz metin kaçış yolu her zaman açık |
| IDLE'ın sessizce kopması | Yüksek (mail kaçar) | Üç katmanlı güvence (§5.2) ve sağlık göstergesi |
| Gmail sekmeleri (Primary/Promotions) IMAP'te etiket olarak görünmüyor | Orta | Gerekirse `X-GM-RAW "category:primary"` ile sorgulanır (bkz. açık soru) |
| Tek kişilik geliştirme yükü | Orta | Fazlı roadmap. Her faz kendi başına kullanılabilir bir ürün çıkarır |

## 15. Açık sorular (kullanıcıya)

1. ~~Gmail sekmeleri~~. **Karar:** Kullanıcı Primary, Promotions ve Spam kullanıyor. Tüm mailler senkronlanır, filtreleme yapılmaz.
   - Gmail sekmeleri IMAP'te etiket olarak gelmez. Bu yüzden her yeni UID grubu için `UID SEARCH X-GM-RAW "category:promotions"` çalıştırılır ve sonuç lokalde `category` alanına yazılır.
   - Gelen kutusunda iki sekme olur: Primary (varsayılan) ve Promotions. Spam ayrı bir görünümde durur.
   - Bildirim varsayılanı (öneri): yalnızca Primary.
2. ~~Lokal veri miktarı~~. **Karar:** Hesap birkaç GB olduğu için tüm gövdeler lokale indirilir (§5.3).

### 15.1 Geliştirici kontrolü sonrası kararlar (benim kararlarım, düzeltilebilir)

- **Kategoriler:**
  - `messages` tablosuna `category` alanı eklenir. Değerleri: `primary`, `promotions`, `social`, `updates`, `forums`.
  - Promotions sekmesi yalnızca `promotions` kategorisini gösterir. Primary sekmesi diğer tüm kategorileri (`primary`, `updates`, `social`, `forums`) toplar; Gmail de kapalı bir sekmenin maillerini Primary'de gösterir.
  - İlk senkronda kategoriler tüm All Mail için bir kez `X-GM-RAW "category:X"` aramasıyla doldurulur. Derin uzlaştırma bunu günde bir kez tazeler, böylece Gmail'de sekme değiştiren mailler de güncellenir.
  - Uygulamadan sekme değiştirmek MVP'de yok.
- **İşlemlerin kapsamı:** Arşivleme, silme, etiketleme ve okundu işaretleme thread düzeyinde çalışır (Gmail davranışı). Op, o anda thread'deki tüm `gm_msgid`'leri taşır. Yıldız mail düzeyindedir.
- **Geri alma:** Arşivleme, çöpe atma ve etiket işlemlerinden sonra 5 saniyelik bir "Geri al" bildirimi çıkar. Geri al, ters işlemi kuyruğa ekler.
- **Kalıcı silme:** Yalnızca Trash içinde yapılabilir ve onay penceresi ister. Geri alınamaz.
- **Spam ve Trash:**
  - Gövde, mail açılınca indirilir.
  - Spam'de uzak içerik her zaman engelli kalır, izin verilemez.
  - Ters işlemler eklenir: `unmark_spam` (Inbox'a döner) ve `restore_from_trash`.
- **Uzak içerik izni:** "Bu mail için" izni yalnızca bellekte tutulur, uygulama kapanınca kaybolur. Kalıcı izin gönderen veya alan adı düzeyinde verilir ve `remote_content_allow` tablosuna yazılır.
- **Etiketler (MVP):** Var olan etiketler uygulanabilir ve yeni etiket oluşturulabilir. Etiketi yeniden adlandırma, silme ve renk değiştirme sonraya kalır.
- **Platform:** v1 yalnızca macOS. Tepsi, Quick Look, quarantine ve ImageIO macOS'a özeldir. Bu kod `platform/macos` modülünde tutulur.

## 16. Roadmap taslağı

| Faz | İçerik | Çıkış ölçütü |
|---|---|---|
| F0 Spike'lar (~1 hafta) | OAuth, giriş sonrası CAPABILITY, S1–S8 | Belirsizlik tablosu kapanır |
| F1 Okuyucu | Senkron, liste, thread, görüntüleme, ekler, arama | Gmail web yerine okuma için kullanılabilir |
| F2 İşlemler | Op kuyruğu, arşivle, sil, etiketle, yıldızla, kısayollar | Gelen kutusu yönetilebilir |
| F3 Yazma | TipTap, ekler, taslaklar, gönder, geri al | Mail gönderilebilir |
| F4 Günlük kullanım | Bildirim, tepsi, otomatik başlatma, tanılama, cila | 1 hafta Gmail web açılmaz |
| F5 | MCP (salt-okunur) | |
| F6 | Local LLM (özet ve sınıflandırma) | |
| F7 | Çoklu hesap | |
