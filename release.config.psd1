# dev-standards-template: release.config.psd1 v1
# 專案發行設定（docs/release-standard.md §5.1）。由 ds release init 產生，各欄位依專案填寫。
@{
    Repo              = 'ppundsh/WinNUT-Client-RS'
    AppName           = 'WinNUT Rust Client'                 # Release 標題 '<AppName> vX.Y.Z'
    Type              = 'A'                          # A（有更新器）| B（沒有更新器）| C | D
    AssetBase         = 'winnut-client-rs'                      # 小寫、數字、連字號；資產名稱的開頭
    ApprovalNamespace = 'winnut-client-rs-release'              # 必須與更新器程式中的常數相同
    # GitHub 的 About（§5.3）。Description：一行，最多 350 字。Topics：小寫英數字與連字號，最多 20 個。
    Description       = 'A modern, high-performance desktop client for monitoring UPS devices via NUT.'
    Topics            = @('nut', 'ups', 'tauri', 'rust', 'windows')
    # 每個版本檔一筆；Regex 的第一個群組擷取版本。ds release 一起更新，ds check 與 CI 檢查全部一致。
    VersionFiles      = @(
        @{ Path = 'src-tauri/tauri.conf.json'; Regex = '"version"\s*:\s*"([^"]+)"' }
        @{ Path = 'package.json'; Regex = '"version"\s*:\s*"([^"]+)"' }
        # Only the version of the [package] section.
        @{ Path = 'src-tauri/Cargo.toml'; Regex = '(?m)^\[package\](?:(?!^\[)[\s\S])*?^version\s*=\s*"([^"]+)"' }
    )
}
