# Google Cloud OAuth kurulumu

Proje ID'si her kurulumda farklı olur. Kendi projeni kullan.

1. https://console.cloud.google.com/projectcreate adresinde "mailclient" adlı bir proje oluştur.
2. APIs & Services → Library → Gmail API → **Enable**.
3. Google Auth Platform → Get started. Bilgileri şöyle doldur:
   - App name: `mailclient`
   - Support email ve contact email: kendi adresin
   - Audience: **External**
   - User Data Policy'yi kabul et ve **Create**'e bas.
4. Audience → Test users → **Add users** ile kendi adresini ekle.
   - Uygulama **Testing** modunda kalır, bu yüzden refresh token 7 gün sonra geçersiz olur.
   - Production'a almak ("Publish app") için Branding sayfasında homepage ve privacy policy URL'si gerekir. Bu adım F4'te yapılacak.
5. Clients → Create client:
   - Type: **Desktop app**
   - Name: `mailclient-desktop`
6. Client ID ve secret'ı terminalde aşağıdaki komutla kaydet. Komut secret'ı ekrana yazmadan alır ve dosyayı 600 izniyle oluşturur:

   ```bash
   mkdir -p ~/.config/mailclient && read "CID?Client ID: " && read -s "CSEC?Client secret: " && echo && printf '{"installed":{"client_id":"%s","client_secret":"%s","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","redirect_uris":["http://localhost"]}}\n' "$CID" "$CSEC" > ~/.config/mailclient/client_secret.json && chmod 600 ~/.config/mailclient/client_secret.json && unset CSEC && echo ok
   ```

7. Kurulumu doğrula. Komut `ok` yazmalı:

   ```bash
   test -f ~/.config/mailclient/client_secret.json && echo ok
   ```
