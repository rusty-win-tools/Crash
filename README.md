<p align="center"><img src="docs/images/banner.svg" width="100%" alt="Rusty Crash: Investigate crashes, blue screens and reliability"></p>
<h1 align="center"><img src="docs/images/icon.svg" width="40" height="40" align="middle" alt=""> Rusty Crash</h1>
<p align="center">
  <a href="https://github.com/rusty-win-tools/Crash/actions/workflows/windows.yml"><img src="https://github.com/rusty-win-tools/Crash/actions/workflows/windows.yml/badge.svg?branch=main" alt="Windows CI and release"></a>
  <a href="https://github.com/rusty-win-tools/Crash/actions/workflows/security.yml"><img src="https://github.com/rusty-win-tools/Crash/actions/workflows/security.yml/badge.svg?branch=main" alt="Repository security"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
</p>

Investigate crashes, blue screens and reliability.

## Windows downloads

Choose the download that matches **Settings > System > About > System type**. No GitHub account is required.

| Your PC | Installer | Portable |
| --- | --- | --- |
| Intel or AMD (x64) | [Install x64](https://github.com/rusty-win-tools/Crash/releases/latest/download/Crash-windows-x64.msi) | [x64 ZIP](https://github.com/rusty-win-tools/Crash/releases/latest/download/Crash-windows-x64.zip) |
| Windows on Arm (ARM64) | [Install ARM64](https://github.com/rusty-win-tools/Crash/releases/latest/download/Crash-windows-arm64.msi) | [ARM64 ZIP](https://github.com/rusty-win-tools/Crash/releases/latest/download/Crash-windows-arm64.zip) |

- **Installer:** Close the app before updating. Run the MSI, then open **Rusty Crash** from Start. It installs for your account only. Uninstall in **Settings > Apps** without removing your data or portable copies.
- **Portable:** Extract the **entire ZIP** into a new folder and run `Crash.exe`. Keep `rusty-crash-engine.exe`, the runtime, resources and subfolders together.

Both formats contain the WinUI 3 app, its local Rust engine, .NET and the Windows App SDK.
`Crash.exe` alone is not a portable copy. To check the download in PowerShell, run
`Get-FileHash .\Crash-windows-x64.msi -Algorithm SHA256`, replacing the filename with your MSI or ZIP.
Compare the hash with the entry in [SHA256SUMS.txt](https://github.com/rusty-win-tools/Crash/releases/latest/download/SHA256SUMS.txt) from the same release.

## Using Crash

1. Choose **Scan this PC** (F5). No scan, repair, background service or elevation runs on launch. **Sources** shows which providers returned data and what was skipped. A missing entry does not prove that a crash never happened.
2. Use **Trends** to compare daily activity. Select a bar or event type for the matching records in **Timeline**. Search (Ctrl+F) by app, module, code, date, report ID or message. Date ranges use UTC calendar days through the capture date, not today on the viewing PC. **Reset** clears all filters.
3. In **Repeats**, group crashes, hangs and blue screens by signature, module or code. Select a group to see its events. The same known report ID counts once per group; other sources may still describe one incident more than once. Timeline and charts count records, not unique incidents.
4. Select an event for its provider, record number, available versions, details and suggested next checks. **Related evidence** looks outside the filters for matching report IDs and records within two minutes. Timing and faulting modules do not establish a cause. **Copy event** places the summary on the clipboard.
5. **Export** writes the complete report, not just matches, to a new JSON file. Use **Open** (Ctrl+O), drop one `.json` file or pass `--handoff` with one local report path. Only Rusty Crash format `rusty.crash/1` is accepted (UTF-8, up to 24 MiB and 6,500 records). Loading replaces the view, not the original file. Imported text and paths are evidence only, never commands.

**Dump header** separately reads up to 64 bytes of a local `.dmp` or `.mdmp` selected with the file picker. It shows recognized minidump or Windows PAGE header fields, not memory, stacks or a diagnosis. Headers are not included in exports.

**Coverage.** Read-only Windows queries use `wevtutil` (up to 1,600 matching Application and 1,000 System events) and a fixed, no-profile Windows PowerShell query (up to 1,500 recent `Win32_ReliabilityRecords`). WER reads `Report.wer` metadata only, from up to 300 recent directories among the first 5,000 entries per user/machine ReportArchive or ReportQueue. Files over 512 KiB are skipped. Policy, log retention and disabled providers can limit results. Individual queries stop after 50 seconds or 24 MiB. Some messages and fields are shortened.

**Privacy.** Reports stay in memory until exported. Names, file paths, software versions, identifiers, messages and source errors may be sensitive. Review exports before sharing; the app does not upload them. Appearance and Worksets are stored under `%LOCALAPPDATA%\Rusty\Crash.WinUI`.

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

To reuse inputs, drop them into the app first. **Attach last drop** adds up to
64 local paths to a draft. Saving records the paths in plain text, not the files
or unsaved changes. Review the list and use **Open inputs in this view** to send
it through the normal drop handler. Existing format and item limits still apply.
Removing a workset never removes source files.

## WinUI 3 and local builds

The Windows downloads use WinUI 3 and a local Rust engine. Settings and
Worksets live in `%LOCALAPPDATA%\Rusty\Crash.WinUI`, separate from the classic app.

For a framework-dependent build, use the .NET 10 SDK, Windows App Runtime 2, stable Rust
for MSVC, Visual C++ tools and the Windows SDK:

```powershell
dotnet build .\winui\RustyCrash.csproj -c Release -r win-x64 -p:Platform=x64
cargo test --locked --release --manifest-path .\winui\engine\Cargo.toml
```

Open `Crash.exe` in the build output. Keep `rusty-crash-engine.exe` and
the other output files beside it. Press **Ctrl+Alt+J** for Worksets and help.

For a self-contained build, run `.\release.ps1` from the repository root.
It checks the Rust engine, publishes the WinUI project and verifies the ZIP
under `dist`. The root Cargo project also contains the classic interface.
GitHub Actions builds x64 and ARM64, checks the installers against the ZIPs,
and publishes both formats and checksums only for the PR merge at the tip of `main`.

## Build

Use stable Rust with the MSVC toolchain, Visual Studio C++ build tools and the Windows SDK. Run `cargo test --locked` and `cargo clippy --locked --all-targets -- -D warnings`.

For a native WinUI build, run `.\release.ps1 -Architecture x64` or `.\release.ps1 -Architecture arm64` with the corresponding Rust target and MSVC libraries installed. Run tests on the target architecture when cross-compiling.

### Build the Windows installer

From the repository root in PowerShell 7.3 or later, with the .NET 10 SDK:

```powershell
.\release.ps1 -Architecture x64
.\installer\build.ps1 -Architecture x64
```

Use `arm64` in both commands for Windows on Arm. The installer script restores WiX 5.0.2
in a temporary folder and checks every installed file against the ZIP before writing
the MSI to `dist`.
