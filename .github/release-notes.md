This is a test version. **Nobody has confirmed yet that signing in with an Apple ID works on it**, so please [say how it went](https://github.com/camhoc/Levada/issues).

- **Windows:** `Levada-windows-x64.zip`, for 64-bit Windows 10 or 11. You also need [iTunes](https://support.apple.com/en-us/106372).
- **Mac:** `Levada-mac-universal.zip`, for Apple silicon and Intel.

Open `READ ME FIRST.txt` in the zip for the steps. Neither app is signed, so Windows and macOS will warn you the first time.

New in 0.2.2:
- Windows: fixes a crash that closed Levada a few seconds after opening it. If 0.2.1 or older didn't open for you, use this one.

New in 0.2.1:
- Fixes the sign-in error "Your account information was entered incorrectly (-20970)", which Apple has given for correct logins since December 25. Checked against Apple's server with an empty account name, not yet with a real Apple ID.
- Tries up to 20 times when Apple refuses the sign-in with error -29004, so signing in can take over a minute.

If signing in fails, please don't keep trying. Repeated tries can lock your Apple ID.

New in 0.2.0:
- Checks for newer versions of your apps. Add the app's source link on the App Updates page. Nothing installs until you press the button.
- You can sign with your own certificate and provisioning profile. Add them in Settings.
- When your Apple certificate changes, auto-refresh reinstalls all the apps it looks after, so they keep opening.
- Signing in shows an error instead of crashing when Apple sends something unexpected. A mistyped code lets you try again.
- Pairing errors are clearer.
- New icon.
- Large .ipa files no longer freeze the window.

Levada is based on [Impactor](https://github.com/claration/Impactor) by CLARATION. Some of these fixes come from [ympactor](https://github.com/DevYatsu/ympactor) by DevYatsu.
