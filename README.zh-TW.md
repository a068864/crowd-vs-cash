# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <b>繁體中文</b>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**直接在你的 AI 助手中，對比市場炒作情緒與真金白銀的部位動向。**

當所有人都對某檔股票狂熱（或恐慌）時，你很難判斷利多／利空是否已經充分反映在股價中，也很難看清公司內部人與專業交易員是否在悄悄反向操作。**Crowd vs. Cash** 從官方監管申報文件、交易市場與新聞來源擷取免費的公開資料，整合成一份清晰的研究報告，讓你的 AI 助手（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）為你提供有據可依的「情緒 vs. 現實」交叉核驗。

* **無需付費訂閱：** 核心資料來源 100% 免費，無需任何 API 金鑰。
* **拒絕黑箱「買進／賣出」評分：** 只提供真實數據、淺顯易懂的資料品質警告，絕不編造主觀評級。
* **本機運行與隱私保護：** 所有資料皆儲存在你電腦本機的單一資料庫檔案中。

> **免責聲明：** Crowd vs. Cash 僅作為研究工具使用，不構成任何投資建議。

---

## 你可以向 AI 助手提問什麼？

安裝完成後，直接用自然語言提問即可：

* *「幫我對 **NVDA** 做一次逆向掃描——在新聞鋪天蓋地的時候，公司內部人是在買進還是賣出？」*
* *「掃描我的自選股清單，看看哪些股票出現了異常關注度或內部人買進。」*
* *「目前美國市場對聯準會、通膨與經濟衰退的總經情緒如何？」*

---

## 核心監測維度（白話說明）

針對任意美股，`cvc` 會將客觀事實整理為五個清晰的維度：

1. **公眾關注度：** 統計該公司維基百科頁面的瀏覽量並與過去 90 天進行對比（內建自動過濾機制，排除非金融事件引發的流量異常）。
2. **新聞、傳播速度與社群討論：** 彙整近期頭條新聞（Yahoo Finance、Google News、Finnhub 及選用的 Seeking Alpha），結合去重後的 90 天新聞傳播速度（`log-MAD z`、卜瓦松尾部機率、催化劑分類）以及 Reddit/4chan 提及熱度排名（ApeWisdom），並經過清理處理，方便 AI 辨識狂熱、恐慌或反諷情緒。
3. **公司內部人交易（SEC Form 4）：** 追蹤高階主管與董事以自有資金進行的交易——自動區分為**自主公開市場買進**、**常規預設交易計畫（`10b5-1`）賣出**以及**其他賣出**，並標記是否存在多名內部人集中同步交易（集群行為）。
4. **放空活動（FINRA）：** 將每日場外放空成交量與該股票過去 90 天的歷史資料進行對比。
5. **真金白銀的預測市場：** 取得 **Polymarket** 與 **Kalshi** 上與個股或總經主題關聯事件的即時賠率及週度變化。

此外，`cvc` 還會直接從 SEC 官方文件擷取**公司營收與每股盈餘（EPS）**以及近期**重大 SEC 公告**（`8-K`、激進投資人 `13D`），並透過 `cvc macro` 整合**美國總經共識**，將 Polymarket/Kalshi 的聯準會／衰退／通膨賠率與 **CFTC COT** 期貨部位資料（標普 500、10 年期美債、黃金、原油）結合分析。

### 內建資料安全檢查

你無需猜測某項指標是否可靠。每個資料區塊都會附帶一個清晰的狀態標籤：

* **`ok`** — 歷史資料充足且乾淨，可供正常解讀。
* **`thin`** — 歷史資料過少（例如剛上市的新股）；此時會隱藏百分位數以免誤導判斷。
* **`suspect`** — 資料存在異常（例如維基百科連結失效或 IPO 當日的內部人賣出）；系統會明確說明原因。
* **`missing`** — 資料不可用或尚未設定（例如無法解析 SEC CIK，或尚未關聯預測市場契約）。

當你日後再次查詢同一檔股票時，`cvc` 會自動標示**自上次掃描以來的變化**。

---

## 快速開始（3 步驟完成）

### 步驟 1：安裝 `cvc`

請先確保你的電腦已安裝 [Rust (`cargo`)](https://rustup.rs/)，然後執行安裝腳本：

**Windows (PowerShell):**
```powershell
.\scripts\install.ps1
```

**macOS / Linux:**
```bash
./scripts/install.sh
```

> **Windows 提示：** 如果安裝腳本提示缺少 C 編譯器，請安裝 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)，或安裝 MinGW + `rustup toolchain install stable-x86_64-pc-windows-gnu`，然後執行 `cargo +stable-x86_64-pc-windows-gnu install --path .`。

### 步驟 2：填寫聯絡信箱（免費，SEC / 維基百科介面必需）

安裝腳本會在 `~/.crowd-vs-cash/.env` 建立設定檔。用任意文字編輯器開啟該檔案，將範例信箱替換為你自己的信箱（SEC 與維基百科要求免費公開存取時於請求標頭中附帶聯絡信箱）：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 選用（於 https://finnhub.io/register 免費註冊）：
# 啟用後可取得即時股價、華爾街分析師評級以及財報日期／驚喜數據。
# FINNHUB_API_KEY=""

# 選用 RSS 訂閱來源：
# CVC_ENABLE_SEEKING_ALPHA=1
```

### 步驟 3：立即體驗

在終端機中執行快速檢查，或直接在你的 AI 助手中開始使用：

```powershell
cvc status              # 檢查本機設定是否正常
cvc analyze NVDA        # 取得輝達（Nvidia）的完整純文字研究報告
cvc watch add AAPL      # 將股票加入個人自選股清單
cvc scan                # 依異常活動對自選股進行排序
cvc macro               # 查看聯準會 / 經濟衰退 / 通膨預測賠率
```

---

## 連結至你的 AI 助手

安裝腳本會自動為 **Antigravity** 註冊外掛。其他 AI 工具的設定方式如下：

| AI 工具 | 設定指令 / 方式 |
|---|---|
| **Antigravity** | 安裝腳本自動完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 將 `mcp.json` 中的設定項目複製到 `~/.cursor/mcp.json` |

---

## CLI 指令參考

以下所有指令皆可直接在終端機中執行。大多數資料指令均支援 `--json` 參數以輸出結構化資料。

### 指令總覽

| 指令 | 用途 |
|---|---|
| `cvc analyze <SYMBOL>` | 擷取並顯示單檔美股的完整逆向研究檔案 |
| `cvc scan` | 依指定客觀指標對所有已快取的自選股進行排序 |
| `cvc macro` | 查看美國總經預測市場賠率、CFTC COT 部位及總經新聞 |
| `cvc watch <add\|remove\|list>` | 管理本機 SQLite 資料庫中的自選股清單 |
| `cvc search-markets <QUERY>` | 搜尋 Polymarket 與 Kalshi 上的即時預測市場 |
| `cvc link <SYMBOL> ...` | 將 Polymarket 或 Kalshi 契約關聯至指定股票 |
| `cvc sync [SYMBOLS...]` | 批次更新自選股（或指定股票代碼）的本機快取資料 |
| `cvc status` | 離線檢視本機資料庫檔名、快取統計及已設定的標頭／金鑰 |
| `cvc mcp` | 啟動供 AI 助手呼叫的 stdio MCP 伺服器 |

### 用戶端清單檔案

以下清單檔案皆指向同一個本機 `cvc mcp` stdio 指令，僅用於對應各自用戶端生態所需的檔名與 Schema：

| 檔案 | 適用用戶端 |
|---|---|
| `.mcp.json` | Claude Code 專案層級 MCP 自動偵測 |
| `mcp.json` | Antigravity / agent-plugins.org（`$schema`）及 Cursor（`~/.cursor/mcp.json`） |
| `plugin.json` | Antigravity / agent-plugins.org 外掛中繼資料 |
| `.claude-plugin/plugin.json` | Claude Code 外掛登錄檔（`claude plugin add`） |
| `gemini-extension.json` | Gemini CLI 擴充功能（`gemini extensions link`） |

---

### 個股與總經研究

#### `cvc analyze <SYMBOL>`
為指定美股產生完整的客觀事實檔案——包含即時報價、估值倍數、分析師評級、EPS 預期修正、財報驚喜表現、SEC XBRL 財務實績、維基百科關注度、新聞傳播速度、ApeWisdom 散戶討論度、FINRA 放空成交量、SEC Form 4 內部人交易分類、已關聯或候選的預測市場、近期 SEC 公告、新聞頭條以及自上次掃描以來的變化。

* `--refresh` — 略過本機快取，直接從上游資料來源擷取最新資料。
* `--json` — 輸出完整的結構化 JSON 報告（`cvc.ticker_dossier`）。

```bash
cvc analyze NVDA
cvc analyze NVDA --refresh --json
```

#### `cvc scan`
以精簡表格的形式對所有已快取的自選股進行篩選排序，顯示觸發的經驗訊號數量、維基百科／新聞／放空百分位數、90 天內部人自主買進次數、分析師買進評級佔比以及滾動本益比（Trailing P/E）。

* `--sort-by <METRIC>` — 排序依據（預設：`flag_count`）。同時支援：`wiki_pct_desc`、`news_vel_desc`、`short_pct_desc`、`insider_buys_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`、`pe_asc`、`fcf_yield_desc`。
* `--limit <N>` — 最多顯示的列數（預設：`25`）。
* `--json` — 以 JSON 格式輸出排序結果。

```bash
cvc scan
cvc scan --sort-by insider_buys_desc --limit 10
```

#### `cvc macro`
顯示 Polymarket 與 Kalshi 目前的美國總經事件機率，以及 CFTC 交易商持倉報告（COT）的投機性部位資料（淨契約數、未平倉契約佔比、4 週變化及 52 週百分位數）。

* `--refresh` — 強制擷取最新資料，不讀取快取。
* `--json` — 以 JSON 格式輸出完整的總經報告。

```bash
cvc macro
cvc macro --refresh
```

---

### 自選股與預測市場

#### `cvc watch <add|remove|list>`
管理儲存在本機 SQLite 資料庫中的自選股清單。

* `cvc watch add <SYMBOL> [--wiki-slug <SLUG>]` — 新增或更新股票。如果公司名稱存在歧義，可使用 `--wiki-slug` 手動指定維基百科頁面識別碼。
* `cvc watch remove <SYMBOL>` — 從自選股清單中移除股票。
* `cvc watch list [--json]` — 列出所有追蹤中的股票及其 SEC CIK 與維基百科頁面識別碼。

```bash
cvc watch add ANT --wiki-slug Anthropic
cvc watch list
cvc watch remove ANT
```

#### `cvc search-markets <QUERY>`
在 Polymarket 與 Kalshi 中搜尋即時預測市場，取得契約 ID 及目前的 `YES` 機率。

* `--venue <VENUE>` — 依平台篩選（預設：`all`；可選 `polymarket`、`kalshi`）。
* `--limit <N>` — 最多回傳的結果數（預設：`10`）。
* `--json` — 以 JSON 格式輸出市場清單及資料來源警告訊息。

```bash
cvc search-markets "Fed"
cvc search-markets "Nvidia" --venue polymarket --limit 5
```

#### `cvc link <SYMBOL> <VENUE> <EXTERNAL_ID> <TITLE>`
將 Polymarket 或 Kalshi 契約關聯至指定股票，使其出現在後續的 `cvc analyze` 報告中，並立即記錄初始賠率快照。

* `--relation <RELATION>` — 契約與股票的關聯方向（預設：`macro`；可選 `bullish`、`bearish`、`macro`）。

```bash
cvc link NVDA polymarket <ID> "<Title>" --relation bullish
```

---

### 維護與整合

#### `cvc sync [SYMBOLS...]`

傳入尚未在自選股中的股票代碼會將其永久加入自選股清單。如果僅需臨時更新，請在同步後執行 `cvc watch remove <SYMBOL>`。
批次更新所有自選股（或指定股票代碼）的本機快取資料，非常適合搭配 cron 排程任務或定期更新使用。

* `[SYMBOLS...]` — 選用的股票代碼清單（留空則同步整個自選股清單）。
* `--json` — 以 JSON 格式輸出同步摘要。

```bash
cvc sync
cvc sync NVDA AAPL MSFT
```

#### `cvc status`
輸出本機 SQLite 資料庫檔名、追蹤股票數量、有效／總快取項目數、是否已設定自訂 SEC／維基百科 User-Agent，以及目前啟用的選用資料來源。此指令**不發起任何網路請求**。

* `--json` — 以 JSON 格式輸出狀態詳情。

```bash
cvc status
```

#### `cvc mcp`
以 Model Context Protocol (MCP) 伺服器模式透過 `stdio` 執行 `cvc`，供 AI 助手呼叫。日誌始終輸出至 `stderr`（可透過環境變數 `CVC_LOG` 控制層級，預設為 `warn`），確保 `stdout` 保持純淨的 JSON-RPC 通訊。

```bash
cvc mcp
```

---

<details>
<summary><strong>開發者參考：架構與 Schema 概覽</strong></summary>

* **單一確定性 Rust 執行檔（`cvc`）：** 同時作為 CLI 工具（`clap`）與 stdio MCP 伺服器（`rmcp`，提供 7 個工具，日誌輸出至 `stderr`）。
* **本機 SQLite WAL 資料庫**（`~/.crowd-vs-cash/data.db`）：採用 `STRICT` 資料表結構，內建具 TTL 的 HTTP 快取（包含 FINRA 假日負快取）、Finnhub API 配額帳本，以及用於縱向差異對比（`changes_since_last_scan`）的 `dossier_snapshots` 資料表。
* **針對 LLM 最佳化的 Schema（`cvc.ticker_dossier`）：** 每個欄位均帶有 `#[schemars(description = ...)]` 說明，統一 `0..100` 區間且具樣本數保護的可空百分位數、估值倍數及 5 年百分位數、90 天去重新聞傳播速度、ApeWisdom 散戶討論度、經發行人核驗的 Form 4 交易分類（分離 `10%-owner` 與 `10b5-1`）、欄式 `CompactTable` 陣列（`columns` + `rows`），以及末尾移除 HTML 與 URL 並帶有 `H#` 編號的 `untrusted_text` 文字區塊。
* **Agent 指導檔案：** `skills/contrarian-scan/SKILL.md`（分析工作流程）與 `rules/AGENTS.md`（資料完整性護欄）。

</details>