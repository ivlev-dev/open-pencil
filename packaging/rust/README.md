# Rust + Slint desktop packaging (draft)

Packaging templates and scripts for the Rust + Slint rewrite app
(`crates/open-pencil-app`, binary `open-pencil-desktop`) and its headless CLI
(`crates/open-pencil-cli`, binary `open-pencil`). The folder is a draft: it is not
wired into `.github/workflows/build.yml`, has no signing or notarization, and does
not publish installers yet. The current release pipeline keeps packaging the
Vue/Tauri application.

No `cargo-dist` or `cargo-packager` dependency or configuration exists in the
workspace, so packaging uses checked-in scripts and metadata templates rather
than a bundler configuration.

## Build first

Run from the repository root:

```sh
bun run generate:icons --target desktop
cargo build --release -p open-pencil-app --bin open-pencil-desktop
cargo build --release -p open-pencil-cli --bin open-pencil
```

`bun run generate:icons --target desktop` writes `desktop/icons/icon.png`,
`icon.ico`, `icon.icns`, and the PNG sizes used below; the directory is ignored
and generated, never committed. Linux builds also need the system libraries
listed in `.github/workflows/rust-rewrite.yml` (`libfontconfig1-dev`,
`libxkbcommon-dev`, Wayland/X11 and GL headers). The version comes from
`crates/open-pencil-app/Cargo.toml`; pass `APP_VERSION=...` or `-Version` to
override it.

## Linux

```sh
packaging/rust/package.sh linux
```

Outputs under `target/package/`:

- `open-pencil-<version>-linux-<arch>.tar.gz` — relocatable archive with
  `bin/open-pencil-desktop`, `bin/open-pencil`, the `.desktop` entry, AppStream
  metainfo, hicolor icons, and licenses.
- `open-pencil_<version>_<arch>.deb` — Debian package built with `dpkg-deb` when
  available. `control.in` declares `libc6` and `libfontconfig1` as runtime
  dependencies; add the other libraries the binary links before shipping it.

An AppImage is not generated: it needs `linuxdeploy` or a bundler and is left for
the release integration. The AppStream metainfo and `.desktop` file are the
inputs such a bundle would use.

## macOS

```sh
packaging/rust/package.sh macos
```

Builds `target/package/macos/OpenPencil.app`, a zip archive (`.zip`), and a
compressed disk image (`.dmg`) when `hdiutil` is available. `Info.plist` carries
`net.dannote.open-pencil`, the version, and document type declarations for
`.fig`, `.jam`, `.deck`, `.pen`, `.sketch`, `.drawio`, and `.dio`. The bundle is
unsigned and unnotarized; sign and notarize before distribution.

## Windows

From PowerShell at the repository root:

```powershell
pwsh packaging/rust/windows/package.ps1
```

Writes `target/package/OpenPencil-<version>-windows-<arch>.zip` with both
executables, `icon.ico`, licenses, and the user guide.

An NSIS installer script is in `windows/open-pencil.nsi`. Build it after the
release binaries and icons exist, from the repository root:

```powershell
pwsh packaging/rust/windows/package.ps1
makensis /DAPP_VERSION=0.1.0 packaging/rust/windows/open-pencil.nsi
```

It installs per user into `%LOCALAPPDATA%\Programs\OpenPencil`, creates Start
menu and desktop shortcuts, and registers an uninstaller under
`HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\OpenPencil`. An MSI
package is not drafted yet.

## Files

- `package.sh` — Linux/macOS staging and archive/deb/dmg generation.
- `linux/open-pencil.desktop`, `linux/net.dannote.open-pencil.metainfo.xml`,
  `linux/control.in` — desktop entry, AppStream metadata, and `.deb` control
  template (GPL-3.0-only, matching the rewrite crates).
- `macos/Info.plist` — `.app` bundle metadata template.
- `windows/package.ps1`, `windows/open-pencil.nsi` — portable zip and NSIS
  installer.
- Icons come from `desktop/icons/` after `bun run generate:icons --target desktop`.
