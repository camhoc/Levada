<img src="../package/linux/icons/hicolor/128x128/apps/io.github.camhoc.Levada.png" width="96" alt="Levada icon">

# Levada

Install `.ipa` apps on your own iPhone or iPad from a Windows PC or a Mac, using your Apple ID.

> [!WARNING]
> Levada is a test version. Testers have signed in on Windows with a free Apple ID and with a developer account. Nobody has reported signing in on the Mac version yet. If you try it, please [say how it went](https://github.com/camhoc/Levada/issues).

Levada is based on [Impactor](https://github.com/claration/Impactor) by [CLARATION](https://github.com/claration). The original is no longer being updated, so Levada carries on from version 2.7.3 with fixes for signing in. It is a separate project, and the maker of Impactor isn't involved in it. Please don't send them problems with Levada.

## Download

Get the newest version from [Releases](https://github.com/camhoc/Levada/releases).

| Computer | File |
| --- | --- |
| Windows 10 or 11, 64-bit | `Levada-windows-x64.zip` |
| Mac, Apple silicon or Intel | `Levada-mac-universal.zip` |

Levada isn't signed with a paid certificate, so Windows and macOS will warn you the first time you open it. The steps for getting past that are in `READ ME FIRST.txt` inside the zip.

## Before you start

You need:

- An iPhone or iPad and its cable.
- An Apple ID. Use a spare one if you can.
- The `.ipa` file you want to install.
- On Windows, [iTunes](https://support.apple.com/en-us/106372), which has the drivers for talking to the phone.

Don't use a phone that has SideStore or AltStore apps on it. Levada may have to reset your signing certificate, which breaks those apps.

## Install an app

1. Open Levada, go to Settings, press **Add Account** and sign in.
2. Type the code Apple sends you.
3. Plug in the phone, unlock it and tap **Trust**.
4. Go back, choose the `.ipa` and press **Install**.
5. If the phone won't open the app, turn on Developer Mode in **Settings > Privacy & Security**, and trust your Apple ID in **Settings > General > VPN & Device Management**.

With a free Apple ID, Apple makes the app stop opening after 7 days, and you have to install it again. Apple also limits how many apps you can have at once.

## Check for newer versions

This is new in version 0.2.0. If the maker of an app gives you a source link (the kind AltStore and SideStore use), add it on the **App Updates** page. Levada then checks it every few hours while it's open and tells you when a newer version is out. It only downloads and installs when you press the button.

## What happens when you sign in

Levada signs in to Apple the way Xcode does, so it can ask Apple for a certificate that lets the app run on your phone.

- Your password is used to sign in to Apple, and Levada doesn't save it. It does save a sign-in token on your computer, so you don't have to sign in every time.
- Apple also wants proof that the request comes from a Mac. Levada gets that from a public server that other sideloading apps use too: `mac-ani.jkcoxson.com`, or `new.ani.sidestore.io`, `ani.iloader.app` or `ani3.stikstore.app` if that one doesn't answer. Your email address and password aren't sent to these servers.

## Building it yourself

You need [Rust](https://rustup.rs/) and [CMake](https://cmake.org/download/). [CONTRIBUTING.md](CONTRIBUTING.md) lists what else each system needs, and [build.yml](workflows/build.yml) shows how the downloads are made. The code still uses Impactor's internal names, such as `plumeimpactor`. Linux code is still here, but we don't make or test a Linux download.

## Credits

- [CLARATION](https://github.com/claration) made Impactor, which is almost all of the code here. [Everyone who contributed](https://github.com/claration/Impactor/graphs/contributors) to it is in this project's history.
- [ympactor](https://github.com/DevYatsu/ympactor) by DevYatsu, another version of Impactor: some of the fixes in 0.2.0.
- [SideStore](https://github.com/SideStore/apple-private-apis): Apple sign-in and Omnisette.
- [gms.py](https://gist.github.com/JJTech0130/049716196f5f1751b8944d93e73d3452): Apple sign-in reference.
- [isideload](https://github.com/nab138/isideload): getting the Xcode token.
- [Sideloader](https://github.com/Dadoum/Sideloader) and [PyDunk](https://github.com/nythepegasus/PyDunk): Apple Developer API references.
- [idevice](https://github.com/jkcoxson/idevice): talking to the phone.
- [apple-codesign](https://github.com/indygreg/apple-platform-rs): signing apps.
- [iced](https://github.com/iced-rs/iced): the app's windows and buttons.

## License

MIT, the same as Impactor. See [LICENSE](../LICENSE). `crates/plume_core`, `3rdparty/omnisette` and `3rdparty/apple-codesign-0.29.0` are under the Mozilla Public License 2.0, and each folder has its own license file.
