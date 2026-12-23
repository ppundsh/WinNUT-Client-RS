<p align="right"><b>繁體中文</b> | <a href="README.en.md">English</a></p>

<div align="center">
  <img src="assets/dashboard-v0.1.5.png" alt="WinNUT Client 儀表板" width="100%" />

  <h1 align="center">WinNUT Rust Client</h1>

  <p align="center">
    <strong>透過 NUT 監控 UPS 的現代化、高效能 Windows 桌面程式。</strong>
  </p>

  <p align="center">
    <a href="https://github.com/tatsuyakari1203/WinNUT-Rust-Client/blob/main/LICENSE">
      <img src="https://img.shields.io/badge/license-MIT-blue.svg" alt="License" />
    </a>
    <img src="https://img.shields.io/badge/platform-Windows-lightgrey" alt="Platform" />
    <img src="https://img.shields.io/badge/status-stable-green" alt="Status" />
  </p>

  <p align="center">
    以 <b>Tauri v2</b> 與 <b>React</b> 打造，重視外觀、效能與 Windows 原生整合。<br>
    告別笨重又過時的監控工具。
  </p>
</div>

<br />

## ✨ 功能一覽

<table>
  <tr>
    <td width="50%" valign="top">
      <h3>📈 進階分析</h3>
      <p>精確追蹤電力數據：輸入／輸出電壓、負載、電池電量與續航時間，即時更新。</p>
      <p>可縮放的互動圖表，讓你從歷史趨勢了解長期的用電狀況。</p>
    </td>
    <td width="50%">
      <img src="assets/history-v0.1.5.png" alt="歷史資料圖表" width="100%" />
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="assets/settings-themes-v0.1.5.png" alt="佈景主題選擇" width="100%" />
    </td>
    <td width="50%" valign="top">
      <h3>🎨 多樣佈景主題</h3>
      <p>內建多款佈景主題，冷冽的 <b>Nord</b>、鮮明的 <b>Dracula</b>、經典的 <b>Catppuccin</b> 任你挑選。</p>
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
      <h3>⚡ 遠端控制與原生整合</h3>
      <p>不只是監看。</p>
      <ul>
        <li><b>遠端控制</b>：直接對 UPS 下指令（電池測試、切換蜂鳴器等）。</li>
        <li><b>原生關機</b>：電池電量達臨界值時，以 Windows 原生機制安全關機、休眠或睡眠。</li>
        <li><b>系統匣</b>：一眼掌握 UPS 狀態。</li>
      </ul>
    </td>
    <td width="50%">
      <img src="assets/remote-control-v0.1.5.png" alt="遠端控制面板" width="100%" />
    </td>
  </tr>
</table>

<br />

## 🚀 安裝

### 下載安裝檔
到 [Releases](https://github.com/ppundsh/WinNUT-Client-RS/releases) 頁面下載最新的 `winnut-client-rs-<版本>-windows-x64-setup.exe`（免系統管理員權限，安裝到目前使用者）。
v0.1.11（含）以前的版本，檔名為 `WinNUT.Rust.Client_<版本>_x64-setup.exe`。

> v0.1.10 以前同時提供 `.msi` 與 `-setup.exe`，自動更新可能讓電腦裝了兩份（「已安裝的應用程式」出現兩個 WinNUT Rust Client）。
> 從 v0.1.11 起只提供 `-setup.exe`，安裝時會自動移除舊的 MSI 版本（會跳出一次系統管理員確認）。

### 驗證下載的檔案
以下項目適用於 v0.1.11 之後的版本：

- `SHA256SUMS.txt`：列出安裝檔、原始碼壓縮檔與 SBOM 的 SHA-256。SBOM 只含 Rust 相依套件。在 PowerShell 以 `Get-FileHash <檔案> -Algorithm SHA256` 比對。
- 建置來源證明：`gh attestation verify <檔案> --repo ppundsh/WinNUT-Client-RS`。

### 需求
- 一台執行中的 **NUT（Network UPS Tools）** 伺服器，例如 Raspberry Pi、Synology / QNAP NAS 或 Linux 主機。
- **Windows 10/11**（x64）。

---

## ⚙️ 設定說明

<details>
<summary><strong>展開設定步驟</strong></summary>

1.  **連線**：
    - 點齒輪圖示開啟設定。
    - 輸入 NUT 伺服器 IP、連接埠（預設 3493），以及**與伺服器上設定完全相同的 UPS 名稱**（`ups.conf`，例如 QNAP 是 `qnapups`）。可按欄位旁的伺服器按鈕列出伺服器上的 UPS 名稱。
    - 帳號、密碼為選填，用於遠端控制指令（`INSTCMD`），以及啟用自動關機時登入 NUT 伺服器；只監看時留空即可。密碼以明文儲存在目前 Windows 使用者的應用程式資料夾，建議使用 NUT 專用的帳號與密碼。
    - 按 **「測試並連線」**。程式會實際讀取一次 UPS 資料，UPS 名稱錯誤、存取權限問題或驅動程式資料過期都會立即顯示（標題列也會出現紅色提示）。
2.  **自動關機**：
    - 在設定中啟用「自動關機」。
    - 設定觸發門檻（例如電量低於 30% 或剩餘時間低於 120 秒）。
    - 任一數字欄位無效時，所有設定都不會儲存，欄位下方會顯示允許的範圍；先前版本儲存的無效值，啟動時會改為預設值。
    - 選擇動作：**關機**、**休眠**或**睡眠**。
    - 觸發時會顯示倒數視窗，可在倒數結束前取消。取消後，電量與剩餘時間恢復到門檻以上之前，不會再因這兩項數值自動關機；重新啟動程式，或停用後再啟用自動關機，也會重新啟用。UPS 連續 60 秒沒有回報其中一項時，只以另一項判斷。
    - 倒數期間若與 NUT 伺服器失去連線，倒數會繼續並執行設定的動作；電腦在倒數中睡眠過時，會等到取得新的讀值才繼續。尚未開始倒數時失去連線，預設不會自動關機。
    - NUT 伺服器發出強制關機通知（`FSD`）時也會開始倒數，不論電量多少，也包括市電正常時以 `upsmon -c fsd` 進行的測試。這項倒數最多 5 秒，設定的延遲較短時使用設定的延遲。取消後，同一個 `FSD` 不再觸發：取消時兩項數值都在門檻以上，之後低於門檻仍會倒數；取消時已有一項低於門檻，則兩項數值都依上述取消規則處理。程式啟動、重新啟用自動關機、電腦睡眠後恢復或更換 UPS 時已存在的 `FSD` 不會觸發，也不會讓先前的倒數繼續；消失後再次出現才會觸發。
    - **登入 NUT 伺服器**：啟用自動關機並填寫帳號、密碼時，監看期間會保持登入，主機發出 `FSD` 後會等待這台電腦，直到連線中斷或達到主機的等待上限（`HOSTSYNC`，預設 15 秒）。帳號在 `upsd.users` 中需要 `upsmon secondary` 角色（NUT 2.7 以前為 `upsmon slave`）。登入狀態顯示在儀表板的「自動化」區塊；登入被拒絕後，在伺服器上修改帳號角色時，需重新套用設定或重新啟動程式才會再次登入。沒有登入時，監看與自動關機仍正常運作，但主機不會等待這台電腦。Windows 開始關機、程式結束後，主機就不再等待，因此 UPS 停止供電的延遲仍須足夠讓 Windows 完成關機。
    - **停電中失去連線時關機**（預設關閉）：UPS 使用電池時，與 NUT 伺服器失去連線達到等待時間（預設 60 秒）後開始倒數，適用於伺服器會在電量降到門檻前先關機的情況。網路設備若沒有接 UPS，停電時會立即失去連線。取消後，同一次停電不會再因失去連線而倒數，但電量或剩餘時間低於門檻時仍會倒數；市電恢復後再次停電，失去連線會重新觸發。
3.  **更新**：
    - 到「設定 › 更新」檢查新版本。
    - 安裝前依序驗證 minisign 簽章、檔案的 SHA-256 與維護者的核准簽章；任何一項不符就不安裝。

</details>

<br />

## 🌐 語言

介面、通知與系統匣選單支援 **繁體中文、简体中文、English、日本語**。
預設跟隨 Windows 語言，可在 **設定 › 一般 › 語言** 切換。

新增語言的方式：
1. 複製 `src/i18n/locales/en.ts` 為 `src/i18n/locales/<語言代碼>.ts`，翻譯其中的字串（保留 `{占位符}`）。
2. 在 `src/i18n/languages.ts`（`Lang`、`LANGUAGES`、`matchLang`）與 `src/i18n/index.ts`（`DICTS`）登記。
3. 執行 `bun run check:i18n`：缺漏、空字串或占位符不一致都會失敗（TypeScript 也會擋下缺少的 key）。

<br />

## 🛠️ 技術架構

<div align="center">
  <img src="https://img.shields.io/badge/Tauri-2.0-FEC00F?style=for-the-badge&logo=tauri&logoColor=black" />
  <img src="https://img.shields.io/badge/React-19-61DAFB?style=for-the-badge&logo=react&logoColor=black" />
  <img src="https://img.shields.io/badge/TypeScript-007ACC?style=for-the-badge&logo=typescript&logoColor=white" />
  <img src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white" />
  <img src="https://img.shields.io/badge/Tailwind_CSS-38B2AC?style=for-the-badge&logo=tailwind-css&logoColor=white" />
</div>

<br />

## 💻 開發

從原始碼建置或參與開發：

```bash
# 取得原始碼
git clone https://github.com/ppundsh/WinNUT-Client-RS.git
cd WinNUT-Client-RS

# 安裝相依套件
bun install

# 啟動開發版
bun run tauri dev
```

### Windows 一鍵建置

雙擊 `build.cmd`，或執行 `scripts\build-windows.ps1`。它會檢查建置工具（Rust MSVC、Bun、
Visual Studio C++ Build Tools、WebView2），依序執行翻譯檢查、TypeScript 型別檢查與
`cargo test`，最後在 `src-tauri\target\release\bundle\` 產生 `-setup.exe` 安裝檔。
完整輸出記錄在 `checks.log`。

```powershell
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1                 # 檢查 + 測試 + 產生安裝檔
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -InstallMissing  # 缺少的工具用 winget 自動安裝
powershell -ExecutionPolicy Bypass -File scripts\build-windows.ps1 -Dev             # 改為啟動開發版
```

### 排查 NUT 連線問題

`src-tauri/examples/debug_nut.rs` 會印出伺服器的原始回應：

```bash
cd src-tauri
cargo run --example debug_nut -- 192.168.1.10 3493 myups            # LIST UPS / LIST VAR / LIST CMD
cargo run --example debug_nut -- 192.168.1.10 3493 myups user pass  # 需要登入時
```

## 🍴 關於這個 fork

本專案 fork 自 [tatsuyakari1203/WinNUT-Rust-Client](https://github.com/tatsuyakari1203/WinNUT-Rust-Client)，主要變更：

- **修正**：原本只有 UPS 名稱叫 `ups` 時才解析得到資料，其他名稱（例如 `qnapups`）全部顯示空值。現在會回報 NUT 的 `ERR` 錯誤、不再送出空白帳密，並加上連線／讀取逾時避免卡住。
- **修正**：背景輪詢只會有一個（原本每次套用設定都會多開一個）；輪詢錯誤顯示在標題列；「測試並連線」會實際讀取 UPS。
- **新功能**：介面支援繁體中文、简体中文、English、日本語。
- **建置**：Windows 一鍵建置腳本（`build.cmd`）、NUT 用戶端的模擬伺服器測試。
- 程式內的自動更新改為指向本 fork 的 Releases。

## 🤝 參與貢獻與授權

歡迎提交 Pull Request。
以 **MIT 授權** 釋出。
