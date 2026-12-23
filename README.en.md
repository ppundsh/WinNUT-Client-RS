<p align="right"><a href="README.md">繁體中文</a> | <b>English</b></p>

<div align="center">
  <img src="assets/dashboard-v0.1.5.png" alt="WinNUT Client Dashboard" width="100%" />

  <h1 align="center">WinNUT Rust Client</h1>

  <p align="center">
    <strong>A modern, high-performance desktop client for monitoring UPS devices via NUT.</strong>
  </p>

  <p align="center">
    <a href="https://github.com/tatsuyakari1203/WinNUT-Rust-Client/blob/main/LICENSE">
      <img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License" />
    </a>
    <img src="https://img.shields.io/badge/platform-Windows-lightgrey" alt="Platform" />
    <img src="https://img.shields.io/badge/status-stable-green" alt="Status" />
  </p>

  <p align="center">
    Built with <b>Tauri v2</b> and <b>React</b>, focusing on aesthetics, performance, and native Windows integration.<br>
    Say goodbye to clunky, outdated monitoring tools.
  </p>
</div>

<br />

## ✨ Features at a Glance

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>📈 Advanced Analytics</h3>
      <p>Track your power metrics with precision. Visualize Input/Output voltage, load, battery charge, and runtime with sub-second latency.</p>
      <p>Interactive, zoomable charts let you analyze historical trends to understand your power usage patterns over time.</p>
    </td>
    <td width="50%">
      <img src="assets/history-v0.1.5.png" alt="Historical Data Graph" width="100%" />
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="assets/settings-themes-v0.1.5.png" alt="Theme Selection" width="100%" />
    </td>
    <td width="50%" valign="top">
      <h3>🎨 Beautiful Theming</h3>
      <p>Personalize your experience with a rich collection of themes. Whether you prefer the icy cool of <b>Nord</b>, the vibrancy of <b>Dracula</b>, or the classic <b>Catppuccin</b>, we have your style covered.</p>
      <ul>
        <li><b>Catppuccin</b> 🐱</li>
        <li><b>Dracula</b> 🧛</li>
        <li><b>Nord</b> ❄️</li>
        <li><b>Monokai</b> 🎨</li>
        <li><b>GitHub Dark</b> 🐙</li>
      </ul>
    </td>
  </tr>
  <tr>
    <td width="50%" valign="top">
      <h3>⚡ Powerful Control & Native Integration</h3>
      <p>More than just a monitor.</p>
      <ul>
        <li><b>Remote Control</b>: Send commands (Test Battery, Toggle Beeper) directly to your UPS.</li>
        <li><b>Native Shutdown</b>: Safely shuts down your Windows PC using native schedulers when battery is critical.</li>
        <li><b>System Tray</b>: Quick status at a glance.</li>
      </ul>
    </td>
    <td width="50%">
      <img src="assets/remote-control-v0.1.5.png" alt="Remote Control Panel" width="100%" />
    </td>
  </tr>
</table>

<br />

## 🚀 Installation

### Download Binary
Go to the [Releases](https://github.com/ppundsh/WinNUT-Client-RS/releases) page and download the latest `winnut-client-rs-<version>-windows-x64-setup.exe` (per-user, no admin rights needed).
Up to and including v0.1.11 the file is named `WinNUT.Rust.Client_<version>_x64-setup.exe`.

> Up to v0.1.10 both an `.msi` and a `-setup.exe` were published, and the updater could leave two copies installed
> (two "WinNUT Rust Client" entries in Installed apps). From v0.1.11 only the `-setup.exe` is shipped, and it removes
> a leftover MSI copy during install (one admin prompt).

### Verifying a download
The following applies to versions after v0.1.11:

- `SHA256SUMS.txt` lists the SHA-256 of the installer, the source archive and the SBOM. The SBOM covers Rust dependencies only. Compare with `Get-FileHash <file> -Algorithm SHA256` in PowerShell.
- Build provenance: `gh attestation verify <file> --repo ppundsh/WinNUT-Client-RS`.

### Prerequisites
- A running **NUT (Network UPS Tools)** server (e.g., on a Raspberry Pi, Synology NAS, or Linux server).
- **Windows 10/11** (x64).

---

## ⚙️ Configuration Guide

<details>
<summary><strong>Click to expand configuration steps</strong></summary>

1.  **Connection**:
    - Open Settings (Gear icon).
    - Enter your NUT Server IP, Port (default 3493) and the **UPS name exactly as defined on the server** (`ups.conf`, e.g. `qnapups` on QNAP). Use the server button next to the field to list the UPS names the server offers.
    - Username and Password are optional. They are used for remote commands (`INSTCMD`) and, with Automation enabled, to log in to the NUT server. Leave them empty for read-only monitoring. The password is stored in plain text in the application data folder of the current Windows user, so an account and password used only for NUT are recommended.
    - Click **"Test & Connect"**. It now reads the UPS once, so a wrong UPS name, an ACL problem or a stale driver is reported immediately (also shown as a red badge in the title bar).
2.  **Automation (Shutdown)**:
    - Enable "Automation" in Settings.
    - Set thresholds (e.g., Battery < 30% or Runtime < 120s).
    - If any number field is invalid, no settings are saved, and the allowed range is shown below the field. Invalid numbers saved by an earlier version are replaced by the defaults at start-up.
    - Choose Action: **Shutdown**, **Hibernate**, or **Sleep**.
    - When triggered, a countdown is shown and can be cancelled until it ends. After a cancel, these two values do not shut down the PC until the battery level and the remaining time are back above the thresholds, the app is restarted, or Automation is switched off and on again. If the UPS does not report one of the two values for 60 seconds, only the other one counts.
    - If the connection to the NUT server is lost during a countdown, the countdown goes on and the action is carried out. If the PC was asleep during the countdown, it waits for a new reading first. By default, a connection lost before a countdown has started does not shut down the PC.
    - The countdown also starts when the NUT server sends a forced shutdown notice (`FSD`), regardless of the battery level. This includes a test with `upsmon -c fsd` on line power. This countdown takes 5 seconds at most, or the configured delay if that is shorter. After a cancel, the same `FSD` does not start the countdown again. If both values were above their thresholds at that time, a countdown still starts when one drops below; if one was already below, the cancel also covers both values as described above. An `FSD` that is already present when the app starts, Automation is switched on again, the PC resumes from sleep or another UPS is selected neither starts a countdown nor keeps an earlier one going; it has to disappear and appear again.
    - **Login to the NUT server**: with Automation enabled and a username and password entered, the app stays logged in while monitoring. After an `FSD`, the primary host then waits for this PC until the connection ends or its limit is reached (`HOSTSYNC`, 15 seconds by default). The account needs the `upsmon secondary` role in `upsd.users` (`upsmon slave` in NUT 2.7 and earlier). The Automation section of the dashboard shows the login status. If the login was rejected and you then change the role of the account on the server, apply the settings again or restart the app to log in again. Without a login, monitoring and automatic shutdown work as usual, but the primary host does not wait for this PC. It also stops waiting once Windows has started to shut down and has closed the app, so the UPS still has to supply power long enough for Windows to finish.
    - **Shut down if the connection is lost on battery** (off by default): while the UPS is on battery, the countdown starts when there has been no connection to the NUT server for the wait time (60 seconds by default). Use it if the server shuts down before the battery reaches the threshold. Network equipment that is not powered by a UPS loses the connection as soon as the power fails. After a cancel, a lost connection does not start the countdown again during the same outage, but the thresholds still apply. Once the power has returned, a connection lost in the next outage starts the countdown again.
3.  **Update**:
    - Open Settings -> Update Tab to check for the latest features.
    - Before installing, the app verifies the minisign signature, the SHA-256 of the file and the approval signature of the maintainer. If any of them does not match, nothing is installed.

</details>

<br />

## 🌐 Languages

The interface, notifications and the tray menu are available in **English, 繁體中文, 简体中文 and 日本語**.
The language follows Windows by default and can be changed in **Settings → General → Language**.

To add a language:
1. Copy `src/i18n/locales/en.ts` to `src/i18n/locales/<code>.ts` and translate the values (keep the `{placeholders}`).
2. Register it in `src/i18n/languages.ts` (`Lang`, `LANGUAGES`, `matchLang`) and `src/i18n/index.ts` (`DICTS`).
3. Run `bun run check:i18n` — it fails on missing / empty strings or mismatched placeholders (TypeScript also rejects missing keys).

<br />

## 🛠️ Tech Stack

<div align="center">
  <img src="https://img.shields.io/badge/Tauri-2.0-FEC00F?style=for-the-badge&logo=tauri&logoColor=black" />
  <img src="https://img.shields.io/badge/React-19-61DAFB?style=for-the-badge&logo=react&logoColor=black" />
  <img src="https://img.shields.io/badge/TypeScript-007ACC?style=for-the-badge&logo=typescript&logoColor=white" />
  <img src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white" />
  <img src="https://img.shields.io/badge/Tailwind_CSS-38B2AC?style=for-the-badge&logo=tailwind-css&logoColor=white" />
</div>

<br />

## 💻 Development

If you want to build from source or contribute:

```bash
# Clone
git clone https://github.com/ppundsh/WinNUT-Client-RS.git
cd WinNUT-Client-RS

# Install
bun install

# Run Dev
bun run tauri dev
```

### One-step Windows build

`build.cmd` (double-click) or `scripts\build-windows.ps1` checks the toolchain (Rust MSVC, Bun,
Visual Studio C++ Build Tools, WebView2), runs the i18n check, the TypeScript check and
`cargo test`, then builds the `-setup.exe` installer into
`src-tauri\target\release\bundle\`. Everything is logged to `checks.log`.

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1                 # check + test + build installers
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -InstallMissing  # also install missing tools with winget
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Dev             # run the dev build instead
```

### Troubleshooting the NUT connection

`src-tauri/examples/debug_nut.rs` dumps the server's raw replies:

```bash
cd src-tauri
cargo run --example debug_nut -- 192.168.1.10 3493 myups            # LIST UPS / LIST VAR / LIST CMD
cargo run --example debug_nut -- 192.168.1.10 3493 myups user pass  # with login
```

## 🍴 About this fork

Forked from [tatsuyakari1203/WinNUT-Rust-Client](https://github.com/tatsuyakari1203/WinNUT-Rust-Client). Changes in this fork:

- **Fix:** UPS data was only parsed when the UPS was named `ups`; any other name (e.g. `qnapups`) showed empty values. NUT `ERR` replies are now reported, empty credentials are no longer sent, and connect/read time-outs prevent hangs.
- **Fix:** only one background polling task runs (re-applying settings used to start another one); poll errors are shown in the title bar; "Test & Connect" now actually reads the UPS.
- **Feature:** UI in English, 繁體中文, 简体中文 and 日本語.
- **Build:** one-step Windows build script (`build.cmd`), mock-server tests for the NUT client.
- The in-app updater points at this fork's releases.

## 🤝 Contributing & License

Contributions are welcome! Please submit a Pull Request.
Distributed under the **MIT License**.
