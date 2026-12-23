# Google Cloud OAuth setup

You need this only for "Sign in with Google" and for `mailctl login`. With an app password it is not needed; see [Signing in](../README.md#signing-in).

The project ID differs for every installation. Use your own project.

1. Create a project named "mailclient" at https://console.cloud.google.com/projectcreate.
2. APIs & Services → Library → Gmail API → **Enable**.
3. Google Auth Platform → Get started. Fill in:
   - App name: `mailclient`
   - Support email and contact email: your own address
   - Audience: **External**
   - Accept the User Data Policy and click **Create**.
4. Audience → Test users → **Add users** and add your own address.
   - The app stays in **Testing** mode, so the refresh token expires after 7 days.
   - Moving to production ("Publish app") requires homepage and privacy policy URLs on the Branding page. This step is planned for F4.
5. Clients → Create client:
   - Type: **Desktop app**
   - Name: `mailclient-desktop`
6. Save the client ID and secret with the terminal command below. It reads the secret without echoing it and creates the file with mode 600:

   ```bash
   mkdir -p ~/.config/mailclient && read "CID?Client ID: " && read -s "CSEC?Client secret: " && echo && printf '{"installed":{"client_id":"%s","client_secret":"%s","auth_uri":"https://accounts.google.com/o/oauth2/auth","token_uri":"https://oauth2.googleapis.com/token","redirect_uris":["http://localhost"]}}\n' "$CID" "$CSEC" > ~/.config/mailclient/client_secret.json && chmod 600 ~/.config/mailclient/client_secret.json && unset CSEC && echo ok
   ```

7. Verify the setup. The command should print `ok`:

   ```bash
   test -f ~/.config/mailclient/client_secret.json && echo ok
   ```
