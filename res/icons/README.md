# Spice Launcher icon

The official app icon, made by mo0n2k for this fork.

| File | Used for |
| --- | --- |
| `spice-launcher.png` | 1024 px master image |
| `spice-launcher.ico` | Windows: embedded in `touchHLE.exe` and `touchHLE-launcher.exe` by `build.rs` (via `res/spice_launcher.rc` and the Windows SDK's `rc.exe`) |
| `spice-launcher.icns` | macOS app bundle icon |
| `hicolor/<size>/apps/spice-launcher.png` | Linux icon theme (16 to 1024 px). The 256 px copy is also the launcher's window icon and logo, and the README logo. The game window uses the icon from the player's own IPA, or this one in blue if it has none |

## Packaging

**Windows**: nothing to do, the icon is in the executables.

**macOS**: copy `spice-launcher.icns` to `<App>.app/Contents/Resources/` and set
`CFBundleIconFile` to `spice-launcher` (no extension) in `Contents/Info.plist`.
`res/macos/Info.plist.snippet` has the keys for a launcher bundle, and
`dev-scripts/make-macos-bundle.sh` already copies the icon.

**Linux**: install the icon theme tree and the desktop entry:

```sh
cp -r res/icons/hicolor /usr/share/icons/          # or ~/.local/share/icons/
cp res/linux/spice-launcher.desktop /usr/share/applications/
gtk-update-icon-cache -f /usr/share/icons/hicolor  # optional
```

`res/linux/spice-launcher.desktop` uses `Icon=spice-launcher` and
`Exec=touchHLE-launcher` (on the `PATH`; use a full path for a portable folder).
For an AppImage, put the desktop file and `hicolor/256x256/apps/spice-launcher.png`
(as `spice-launcher.png`) at the AppDir root.
