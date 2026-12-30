# RustView — TradingView 致敬版（美股）v0.3.3

Rust + Tauri 2 桌面程式，TradingView 式看盤介面，目前只支援美股。設計說明見 `DESIGN.md`。

> **非官方個人專案**，與 TradingView、Yahoo 沒有任何關係，也未獲其認可；相關名稱與商標屬各自所有者。程式會向 Yahoo Finance 的非官方介面抓延遲報價、向 TradingView 抓公司 logo，使用前請自行確認其服務條款。資料可能延遲或有誤，僅供個人學習，不構成投資建議。

## 建置與執行（Windows 11）

需要：

- Rust（https://rustup.rs，MSVC toolchain）
- **Microsoft C++ Build Tools**：Visual Studio Installer 勾選「使用 C++ 的桌面開發」工作負載（Tauri 在 Windows 需要 MSVC 連結器 `link.exe`；`build.ps1` 會先檢查，缺了會明說不硬編）
- WebView2（Windows 11 內建）

```powershell
.\build.ps1                    # 建置、複製成品、啟動
.\build.ps1 -NoRun             # 建置+複製，不啟動
.\build.ps1 -Installer         # 連 NSIS 安裝程式一起產，複製到成品資料夾（不強制啟動；加 -Run 才啟動）
.\build.ps1 -OutDir D:\apps    # 成品改放自訂資料夾
.\build.ps1 -Clean             # 先清外部編譯快取再建置（全重編，較慢）
.\build.ps1 -CleanOldTarget    # 連舊版留在原始碼內的 target 一起刪，再建置
```

若 PowerShell 擋下腳本（執行原則），在該視窗先跑一次：

```powershell
Set-ExecutionPolicy -Scope Process -ExecutionPolicy Bypass
```

### 三者分離（v0.1.5）：原始碼／編譯快取／成品

| 東西 | 位置 | 說明 |
| --- | --- | --- |
| 原始碼 | 解壓的 `rustview\` 資料夾 | 只有程式碼與文件，保持乾淨；建置不再往裡面塞 `target` |
| 編譯快取 | `%LOCALAPPDATA%\rustview-build\target` | `build.ps1` 以 `CARGO_TARGET_DIR` 指定到原始碼外；cargo 中間檔全在這裡，可用 `-Clean` 清掉 |
| 成品 | 桌面 `rustview-app\`（`-OutDir` 可改） | 建置完成自動複製 `rustview.exe`；`-Installer` 另複製帶版號的 NSIS 安裝程式（如 `RustView_0.3.3_x64-setup.exe`）。日常只需這個資料夾 |

- **安裝程式必須在 Windows 上建置**：交付 zip 只含原始碼＋`build.ps1`＋文件，沒有現成安裝程式（Linux 無法產 NSIS／WebView2 安裝包）；在 Windows 跑 `.\build.ps1 -Installer` 即產出並複製到成品資料夾。
- 舊版（v0.1.4 以前）留在原始碼內的 `target\`、`src-tauri\target\` 已不再使用，`build.ps1` 偵測到會提示大小；加 `-CleanOldTarget` 才會刪（不自動刪使用者檔案），或手動刪。清掉 1.36 GB 這類舊快取不影響程式與資料。刪除防護：`target` 若是 junction／symlink 只刪連結本身、不遞迴刪連結目標；樹內含 junction／symlink 則拒絕刪除並明示，請手動移除連結後重跑。清理在工具鏈檢查通過後才執行，缺工具不會先刪快取。
- `-OutDir` 可給相對路徑，腳本會先轉成絕對路徑（相對目前目錄），建夾／複製／啟動都用同一位置。NSIS 安裝程式檔名架構依實際產出檔名或環境判定，判斷不出保留原名，不寫死 x64。
- 資料（Watch List、設定、畫線、提醒、版面、公司 logo 快取）存在 Tauri app data 目錄（identifier `com.rustview.app`）的 `rustview.db`（SQLite），只存本機，清快取／換成品資料夾都不受影響。圖表截圖存到下載資料夾，存完介面會顯示完整路徑。

## 功能

版面比照 TradingView web 版：頂部單排工具列、左側畫線工具、中央圖表、底部區間按鈕與美東時鐘、右側 Watchlist＋代號詳情、最右側圖示列。

- **圖表**：K 線／Heikin Ashi／折線／面積；1m、5m、15m、30m、1h、4h、日、週、月；成交量疊在主圖底部；十字線圖例；比較代號（百分比）；底部 1D–All 區間；截圖 PNG。
- **指標**：Volume、MA、EMA、布林通道、Envelope、VWAP、RSI 7/14、MACD、Stochastic、CCI、ADX、ATR、OBV，參數在指標對話框調整。
- **畫線**：趨勢線、射線、水平線、斐波那契、矩形；畫完自動回到游標；Delete 刪除、Ctrl+Z／Ctrl+Y 復原重做；依代號保存。
- **回放**：先在圖上點選起點，再步進或播放；期間不顯示未來資料。
- **多圖**：1／2／4 圖，點選圖格後用頂部工具列切換代號與週期，格線可拖；版面可命名儲存／載入／刪除。
- **Watchlist**：多份清單、書籤顏色與篩選、表頭排序、拖曳重排、公司 logo，30 秒自動刷新。清單管理在標題與「⋯」選單。
- **代號詳情**：現價、Day's range、52wk range、關鍵數據、股利、技術評級儀表；「More technicals」展開明細與樞軸點。
- **提醒**：上穿／下穿，須真正穿越才觸發（應用內通知）。
- 左上「☰」選單：深色主題、盤前盤後時段、Finnhub 即時報價、全螢幕。

## 資料來源與限制

- Yahoo Finance 免費資料（chart / spark / search API），**可能延遲、非官方即時行情**，介面標示「延遲資料」與資料時間。
- **Finnhub 即時現價（選用）**：在「☰ → Finnhub 即時報價」貼上自己的 [Finnhub](https://finnhub.io) API key。美股現價改用 Finnhub；指數、K 線、成交量，以及失敗或超額時仍用 Yahoo。Watchlist 代號旁有紫點的是 Yahoo 延遲價。金鑰未加密存在本機資料庫，請勿分享該檔案。為了和其他共用金鑰的程式並存，自限每分鐘 30 次：盤中輪流更新，22 檔約每分鐘輪完一次，目前圖表那檔每 30 秒更新。
- 無 bid/ask（來源不提供），因此不顯示 TradingView 的 SELL／BUY 框；也沒有產業分類。
- 盤前盤後**預設關閉**；開啟時零量 indicative 垃圾根自動清洗（夾回 high/low、偏離前收 >3% 丟棄），成交量未知的根原樣保留。
- Watchlist 只顯示正規盤價；延長時段價（來源 `fulldayPrice`，無成交時間）以紫色標籤顯示在圖表價格軸。
- 30 分 K 線抓最近 58 個交易日（來源對此週期的歷史長度有上限）；夜盤無真成交，資料停在盤後。
- 技術評級依 TradingView「Technical Ratings」官方說明自算；K 線來源不同，數值可能與 TradingView 有小差異。

## 與 TradingView 的差距（本版不做）

對數軸、磁鐵吸附、文字/箭頭畫線、畫線拖移編輯、新聞、基本面/財報、選股器全市場掃描、Pine Script、指標參數全自訂、即時串流報價、bid/ask、產業分類、下單交易。這些是平台功能或付費資料範圍，致敬版先做看盤核心。

## 開發

```bash
cargo test                                    # 核心單元測試
cargo clippy --all-targets -- -D warnings
cargo fmt --check
node --check ui/app.js                        # 前端語法檢查
node ui/pure.test.js                          # 前端純函式測試
node ui/chart-harness.test.js                 # 帶狀填色、logo 重試、頁面結構
```

架構：根目錄 `rustview_core`（指標、評級、Yahoo 解析、SQLite），`src-tauri` 為 Tauri GUI，`ui/` 純 HTML/CSS/JS 無 Node 建置，圖表用 TradingView lightweight-charts v4.2.3（Apache 2.0，`ui/vendor/` 本地打包）。

- v0.3.3：Watchlist 可顯示成交量（⋯ 選單開關）；刪除鈕不再蓋住數字。
- v0.3.2：Finnhub 用量大減（休市只抓一次、盤中輪流更新並沿用上次價格），不再忽然整批退回 Yahoo。
- v0.3.1：Watchlist 標題列固定顯示報價來源；修正收盤後 Finnhub 價格可能被當成舊價。
- v0.3.0：可選用 Finnhub 即時現價（自備金鑰），Yahoo 為備援。
- v0.2.2：修正清單超過 20 檔時報價全部停在「載入中」。
- v0.2.1：30 分線多抓歷史，1M 區間左段的長週期指標不再缺一截；網路暫時錯誤自動重試，連續失敗兩次才通知。
- v0.2.0：移除 TradingView 沒有的功能，版面改為 web 版配置；修正資料與評級錯誤（詳見 `DESIGN.md` 文末）。
