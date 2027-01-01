<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Local Network Chatter: Chat directly with a teammate on your LAN"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Local Network Chatter</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/LocalNetworkChatter/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/LocalNetworkChatter/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/LocalNetworkChatter/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/LocalNetworkChatter/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>
<p align="center"><a href="#windows-downloads">Install</a> &middot; <a href="#get-started">Get started</a> &middot; <a href="#connection-and-privacy">Privacy</a> &middot; <a href="#build">Build</a> &middot; <a href="https://github.com/rusty-win-tools/LocalNetworkChatter/blob/main/docs/images/icon.ico?raw=true">Windows icon</a></p>

Start a private, short-lived text room for up to eight people on a trusted local network. No account, hosted chat service or internet connection is needed.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/LocalNetworkChatter/releases/latest/download/LocalNetworkChatter-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/LocalNetworkChatter/releases/latest/download/LocalNetworkChatter-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/LocalNetworkChatter/releases/latest/download/LocalNetworkChatter-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/LocalNetworkChatter/releases/latest/download/LocalNetworkChatter-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Local Network Chatter** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `LocalNetworkChatter.exe`. Keep `rusty-localnetworkchatter-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`LocalNetworkChatter.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\LocalNetworkChatter-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/LocalNetworkChatter/releases/latest/download/SHA256SUMS.txt) from the same release.

Use the same app version on Windows 10 or 11. One instance runs per Windows user.

## Get started

1. **Host:** In **Chat → Start a room**, enter a display name and this PC’s private IPv4 address. Find it under **Windows Settings → Network & internet → Wi-Fi or Ethernet → Properties**. Choose **Start room**.
2. Send **both** the copied address and **Copy invitation** text to your intended guests over a trusted private channel. The address does not include a port. Keep invitations out of public chats and clear clipboard history if appropriate.
3. **Guest:** Choose **Join a room**, enter a distinct display name, type the exact host address, paste the entire `RLC1-` invitation and choose **Join room**. Check the people list before sharing anything.
4. Enter inserts a line break. **Ctrl+Enter** starts, joins or sends. Select text to copy, or right-click a message to copy it. **Ctrl+1 / 2 / 3** switch between chat, room details and the guide; **Ctrl+B** toggles the sidebar.
5. **Leave room** disconnects a guest. **Stop room** disconnects everyone and expires the invitation. **Clear & return** discards the in-memory view and draft. Closing Chatter disconnects; it does not minimize to a service.

## Connection and privacy

- Startup is offline unless you enable automatic update checks. Hosting binds only the entered address on **TCP 47381**. Joining contacts only the entered address. Chat uses no discovery, automatic reconnect, DNS lookup, cloud relay, remote control or file transfer.
- Use private IPv4 (`10.x.x.x`, `172.16–31.x.x`, `192.168.x.x`). Loopback such as `127.0.0.1` stays on that PC. Public addresses, hostnames, IPv6, link-local and addresses ending in `.0` or `.255` are unsupported. Windows Firewall, Wi-Fi isolation or network policy may block connections. Check the host, address, invitation and network permissions; the app does not change firewall settings.
- Each room creates fresh keys. The invitation contains the address, host public key and random pairing secret for the `snow` library’s **Noise NKpsk0** protocol. Each guest has an authenticated, encrypted connection **to the host**. The host sees and distributes room messages; this is not guest-to-guest end-to-end encryption. Anyone with the current invitation and access to the address can join. Names are not verified identities. Stop and restart to revoke an invitation.
- Names are limited to 32 characters; messages to 2,000 characters and 24 lines. Each window keeps at most 200 recent events in memory, timestamped at local receipt. New participants get no earlier messages. A sent message indicates room acceptance, not a read receipt. An unconfirmed draft may have arrived before a disconnect.
- There is no transcript, invitation or name saved by Chatter. Appearance and a session lock live under `%LOCALAPPDATA%\Rusty\LocalNetworkChatter.WinUI`. Copies you put on the Windows clipboard and any copies made by other participants are outside the app’s control.

## App updates

**App updates > Check for updates** compares this copy with the latest stable release on GitHub.
Turn on **Check automatically** for daily checks while the app is open and an in-app notice for each new version.
Checks are optional and off by default. They request only this app's public release address, never upload
your files or install anything. Check preferences and results are saved locally.

## Worksets and offline guide

Open **Worksets** from the sidebar or press **Ctrl+Alt+J**. Search page names,
saved worksets and the built-in guide. Press Enter to open the first matching page.
Choose **Build**, add pages in the order you use them, rearrange the steps and
save a named workset. Reopen it under **Saved** and choose a step to go there.
Press **Ctrl+Alt+J** again to pick up at the next step. A step changes the view;
it never automatically runs a command. Up to 24 worksets are stored locally in
`worksets.txt` alongside appearance settings.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\LocalNetworkChatter.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyLocalNetworkChatter.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `LocalNetworkChatter.exe` in the build output. Keep `rusty-localnetworkchatter-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use stable Rust with the relevant MSVC target, Visual Studio C++ Build Tools (including the target architecture), the Windows SDK and PowerShell. From the repository root:

```powershell
cargo test --locked
.\release.ps1
```

Tests use isolated, short-lived loopback rooms, not your LAN. The release script checks formatting, tests and Clippy, then builds a self-contained WinUI ZIP under `dist`. Use `.\release.ps1 -Architecture x64` or `.\release.ps1 -Architecture arm64` to select a target. Cross-compiled tests need to run on the target architecture.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
