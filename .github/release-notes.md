This is a test version. **Nobody has confirmed yet that signing in with an Apple ID works on it**, so please [say how it went](https://github.com/camhoc/Levada/issues).

- **Windows:** `Levada-windows-x64.zip`, for 64-bit Windows 10 or 11. You also need [iTunes](https://support.apple.com/en-us/106372).
- **Mac:** `Levada-mac-universal.zip`, for Apple silicon and Intel.

Open `READ ME FIRST.txt` in the zip for the steps. Neither app is signed, so Windows and macOS will warn you the first time.

Changes since Impactor 2.7.3:
- Presents a current Mac to Apple, because Apple refused the old one at the two-factor step.
- Tries another sign-in server if the first one doesn't answer.
- Tries again with a new identity when Apple refuses the sign-in with error -29004.

Levada is based on [Impactor](https://github.com/claration/Impactor) by CLARATION.
