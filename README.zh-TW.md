# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <b>繁體中文</b>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**直接在你的 AI 助理裡，把市場炒作與真金白銀的部位擺在一起對照。**

當所有人都在為一檔股票狂熱（或恐慌）時，你很難判斷故事是不是早就反映在股價裡，還是內部人與交易員正在悄悄站在對面。**Crowd vs. Cash** 從官方申報文件、交易場所和新聞來源抓取免費公開資料，整理成一份乾淨的檔案，讓你的 AI 助理（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）幫你做一次有憑有據的「情緒 vs. 現實」體檢。

* **免付費訂閱：** 核心資料來源 100% 免費，不需要任何 API Key。
* **拒絕黑箱「買賣評分」：** 只給真實數字、白話的資料品質警訊，絕不編造評級。
* **本機運行、保護隱私：** 所有資料都存在你電腦裡的單一資料庫檔案中。

> **注意：** Crowd vs. Cash 是研究工具，不構成投資建議。

---

## 你可以怎麼問你的 AI 助理？

裝好之後，直接用自然語言提問就行：

* *「幫我對 **NVDA** 做一次逆向掃描——新聞滿天飛的時候，內部人是在買還是在賣？」*
* *「掃一下我的自選股，看看哪些股票出現了異常關注度或內部人買進。」*
* *「現在美國總體經濟市場對聯準會、通膨和衰退的氣氛怎麼樣？」*

---

## 它到底查什麼

針對任何一檔美股，`cvc` 會把事實拆成五個區塊：

1. **公眾關注度：** 將維基百科頁面瀏覽量與該股過去 90 天的基準線對比，並自動過濾非金融類的突發流量。
2. **新聞、熱度增速與社群討論：** 彙整近期頭條（Yahoo Finance、Seeking Alpha、Google News 及可選 Finnhub）、去重後的 90 天新聞增速（`log-MAD z`、卜瓦松尾部、催化劑分類），以及 Reddit/4chan 提及排名（ApeWisdom），整理乾淨讓 AI 能辨識炒作、恐慌或反諷。
3. **公司內部人交易（SEC Form 4）：** 看高階主管和董事怎麼動自己的錢，明確拆分為**自主公開市場買進**、**預先排程的（`10b5-1`）賣出**以及**其他賣出**，並在多名內部人同步行動時標記提醒。
4. **放空活動（FINRA）：** 將每日場外放空成交量與該股過去 90 天的歷史紀錄對比。
5. **真金白銀的預測市場：** 從 **Polymarket** 與 **Kalshi** 取得與個股或總經主題關聯事件的即時賠率及每週變動。

它也會直接從 SEC 官方財報抓取**營收與 EPS**，並附上近期的**重大公告**（`8-K`、激進投資人 `13D`）。在總體經濟層面，`cvc macro` 將 Polymarket/Kalshi 上關於利率、衰退、通膨、就業與成長的賠率，與 **CFTC COT** 期貨部位資料以及可選的 **FRED** 指標（涵蓋利率、信用、通膨、就業、金融狀況與流動性）整合在一起。

### 內建資料安全檢查

你不需要自己猜某個數字靠不靠譜。每個區塊都附有狀態徽章：

* **`ok`** — 歷史樣本充足、資料乾淨，可以放心解讀。
* **`thin`** — 歷史樣本太少（例如剛 IPO 的公司）；百分位會隱藏，避免誤導。
* **`suspect`** — 資料看起來不太對勁（例如維基百科連結失效，或 IPO 當天的內部人賣出）；會直接說明原因。
* **`missing`** — 暫無資料或尚未設定（例如無法解析 SEC CIK，或未關聯預測市場）。

當你改天再次查詢同一檔股票時，`cvc` 會自動標出**自上次掃描以來發生了哪些變化**——你也可以隨時透過 `cvc diff` 或 `cvc scan --diff` 離線查詢每日快照變動。

---

## 快速上手（3 步驟）

### 步驟 1：安裝 `cvc`

請先確認已安裝 [Rust (`cargo`)](https://rustup.rs/)，接著執行安裝腳本：

**Windows (PowerShell)：**
```powershell
.\scripts\install.ps1
```

**macOS / Linux：**
```bash
./scripts/install.sh
```

> **Windows 提示：** 如果安裝腳本提示缺少 C 編譯器，請安裝 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)，或安裝 MinGW 並執行 `rustup toolchain install stable-x86_64-pc-windows-gnu`，接著執行 `cargo +stable-x86_64-pc-windows-gnu install --path .`。

### 步驟 2：填入聯絡信箱（免費，SEC 與維基百科強制要求）

安裝腳本會在 `~/.crowd-vs-cash/.env` 建立設定檔。打開它，把佔位信箱換成你自己的——SEC 與維基百科都要求在 `User-Agent` 標頭中提供聯絡信箱，才允許免費公開存取：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 可選（於 https://finnhub.io/register 免費註冊）：
# 加入即時股價、華爾街分析師評級、財報日期與盈餘驚喜資料。
# FINNHUB_API_KEY=""

# 可選（於 https://fred.stlouisfed.org/docs/api/api_key.html 免費申請）：
# 為 cvc macro 加入利率、信用、通膨、就業、金融狀況與流動性指標。
# FRED_API_KEY=""
```

### 步驟 3：試跑看看

在終端機跑幾條指令確認一下，或直接回到你的 AI 助理：

```powershell
cvc status              # 確認本機設定是否正常
cvc analyze NVDA        # 取得輝達的完整純文字分析摘要
cvc watch add AAPL      # 將股票加入個人自選股清單
cvc scan                # 依異常活躍度替自選股排序
cvc macro               # 查看聯準會 / 衰退 / 通膨賠率
```

---

## 連接到你的 AI 助理

安裝腳本會自動為 **Antigravity** 註冊外掛。其他 AI 工具的設定方式如下：

| AI 工具 | 設定指令 |
|---|---|
| **Antigravity** | 安裝腳本自動完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 將 `mcp.json` 中的項目複製到 `~/.cursor/mcp.json` |

---

## CLI 指令參考

以下所有指令都能直接在終端機執行。研究類指令預設輸出易讀的純文字；加上 `--json` 即可輸出結構化 JSON。

為了方便腳本串接，`link`、`watch add` 與 `watch remove` 在 `stdout` 被重新導向時會自動輸出 JSON，在互動式終端機則預設輸出人類可讀文字（除非明確傳入 `--json`）。設定 `NO_COLOR=1` 可關閉終端機配色。CLI 錯誤訊息會附帶修復步驟；設定 `CVC_LOG=debug` 可檢視底層技術診斷日誌。MCP 的錯誤回傳格式維持不變。

CLI 新聞區塊（`analyze` 與 `macro`）統一採用去重後的標準格式：`[H01] YYYY-MM-DD [Publisher] <Clean Headline>`（無日期時顯示 `unknown-date`，僅顯示出版方標籤），直接整合 Yahoo Finance、Seeking Alpha、Google News 以及已設定的 Finnhub 新聞。

### 指令總覽

| 指令 | 用途 |
|---|---|
| `cvc analyze <SYMBOL>` | 抓取並顯示某檔美股的完整逆向研究檔案 |
| `cvc scan` | 依客觀指標對本機快取的自選股排序（可選 `--diff` 快照變動分診） |
| `cvc diff <SYMBOL>` | 離線對比個股最新每日快照與歷史基準線的變動 |
| `cvc macro` | 檢視美國總經預測市場賠率、CFTC COT 部位、FRED 指標與總經頭條 |
| `cvc watch <add\|remove\|list>` | 管理本機 SQLite 自選股清單 |
| `cvc search-markets <QUERY>` | 搜尋 Polymarket 與 Kalshi 上的即時預測市場 |
| `cvc link <SYMBOL> ...` | 將 Polymarket 或 Kalshi 合約關聯到指定股票 |
| `cvc sync [SYMBOLS...]` | 批次更新自選股（或指定代號）的快取資料 |
| `cvc status` | 離線檢視本機資料庫路徑、快取統計與已設定的標頭/金鑰 |
| `cvc mcp` | 為 AI 助理啟動 stdio MCP 伺服器 |

### 用戶端清單檔

以下每個清單檔都指向同一個本機 `cvc mcp` stdio 指令，僅用於符合各用戶端預期的檔名與 Schema：

| 檔案 | 適用用戶端 |
|---|---|
| `.mcp.json` | Claude Code 專案層級 MCP 自動探索 |
| `mcp.json` | Antigravity / agent-plugins.org（`$schema`）與 Cursor（`~/.cursor/mcp.json`） |
| `plugin.json` | Antigravity / agent-plugins.org 外掛中繼資料 |
| `.claude-plugin/plugin.json` | Claude Code 外掛登錄檔（`claude plugin add`） |
| `gemini-extension.json` | Gemini CLI 擴充功能（`gemini extensions link`） |

---

### 個股與總經研究

#### `cvc analyze <SYMBOL>`
為一檔美股建立事實檔案：報價、估值倍數、分析師評級、EPS 預估修正、財報驚喜紀錄、SEC XBRL 實際財報數據、維基百科關注度、新聞增速、ApeWisdom 散戶討論、FINRA 放空量、SEC Form 4 內部人交易分類、關聯預測市場、近期 SEC 公告、新聞頭條，以及自上次掃描以來的變化。公告、頭條與關聯市場在 `--json` 輸出中保留原始連結，文字模式下加上 `--urls` 時顯示。注意：FINRA 數據衡量的是每日放空成交佔比，而非放空餘額（Short Interest）。

* `--refresh` — 略過本機快取，直接從上游抓取最新資料。
* `--urls` / `--no-urls` — 在文字輸出中顯示或隱藏來源 URL（預設隱藏）。
* `--json` — 輸出結構化 JSON 報告（`cvc.ticker_dossier`）。

```bash
cvc analyze NVDA
cvc analyze NVDA --urls
cvc analyze NVDA --refresh
cvc analyze NVDA --json
```

#### `cvc scan`
以精簡表格對所有已快取的自選股進行排序篩選，顯示觸發的經驗標記、維基百科/新聞/放空百分位、90 天自主內部人買進、分析師買進評級比例與過去 12 個月本益比（Trailing P/E）。

* `--sort-by <METRIC>` — 排序依據（預設：`flag_count`；別名 `flag-count`）。亦支援：`wiki_pct_desc`、`news_vel_desc`、`short_pct_desc`、`insider_buys_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`、`pe_asc`、`fcf_yield_desc`。
* `--limit <N>` — 最大顯示筆數，範圍 1 至 100（預設：`25`）。
* `--diff` — 在掃描表格前印出本機每日快照變動分診（搭配 `--json` 時輸出 `{"scan": [...], "diff": [...]}`）。
* `--since <BASELINE>` — `--diff` 的對比基準線：`last`（預設）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。需搭配 `--diff` 使用。
* `--json` — 以 JSON 格式輸出排序結果（啟用 `--diff` 時輸出 `{scan, diff}`）。

```bash
cvc scan
cvc scan --diff --since 7d
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by flag-count --json
```

#### `cvc diff <SYMBOL>`
完全離線、唯讀地將某檔股票的最新每日快照與歷史基準線進行對比（不發起網路請求），呈現新增或消除的經驗標記、最新 Form 4 / 10-Q / 10-K 申報文件，以及達到門檻的估值、內部人淨額、關注度 z-score 與預測市場賠率變動（`actionable`、`minor` 或 `unchanged`）。

* `--since <BASELINE>` — 對比基準線：`last`（預設）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。
* `--json` — 以 JSON 格式輸出結構化快照對比報告。

```bash
cvc diff NVDA
cvc diff NVDA --since 7d
cvc diff NVDA --since 2026-01-01 --json
```

#### `cvc macro`
顯示 Polymarket 與 Kalshi 上高成交量的美國總經事件機率，並並列 CFTC 交易員持倉報告（COT）投機部位（淨合約數、佔未平倉量比例、4 週變化與 52 週百分位）、總經頭條（Google News 與 Seeking Alpha 市場新聞）以及總經狀態綜整。若已設定 `FRED_API_KEY`，還會顯示 9 項涵蓋利率、信用、通膨、就業、金融狀況與流動性的指標及其近期變化與 52 週百分位；未設定金鑰時會略過 FRED 並發出非致命警告。

* `--refresh` — 強制重新抓取最新資料，不讀取快取。
* `--diff <WINDOW>` — 與先前的快照比較：`7d` 或 `30d`。
* `--section <SECTION>` — 僅顯示一個區段：`odds`、`cot`、`fred`、`news` 或 `flags`。
* `--compact` — 僅顯示 Regime/Divergence Banner 與極端訊號。
* `--urls` / `--no-urls` — 在文字輸出中顯示或隱藏預測市場 URL（預設隱藏）。
* `--json` — 以 JSON 格式輸出完整總經報告。

```bash
cvc macro
cvc macro --refresh
cvc macro --json
```

---

### 自選股與預測市場

#### `cvc watch <add|remove|list>`
管理儲存在本機 SQLite 資料庫中的股票代號。

* `cvc watch add <SYMBOL> [--wiki-slug <SLUG>] [--json]` — 新增或更新股票。當公司名稱在維基百科有歧義時，可用 `--wiki-slug` 手動覆寫詞條。
* `cvc watch remove <SYMBOL> [--yes] [--json]` — 永久移除該股票及其本機指標、散戶討論、EPS 預期快照、檔案歷史、市場關聯與快照。互動式終端機會要求確認；加上 `--yes` 可略過確認，`--json` 模式絕不提示。
* `cvc watch list [--json]` — 列出所有追蹤中的股票及其 SEC CIK 與維基百科詞條。

```bash
cvc watch add ANT --wiki-slug Anthropic
cvc watch list
cvc watch remove ANT
cvc watch remove ANT --yes
```

#### `cvc search-markets <QUERY>`
搜尋 Polymarket 與 Kalshi 上的即時預測市場，取得合約 ID、目前 `YES` 機率與客觀市場訊號（24 小時成交量、24 小時機率變動、買賣價差過大警訊、距離結算天數與省略的同事件合約數），支援事件去重、排序與篩選。

* `--venue <VENUE>` — 依平台篩選：`all`、`polymarket` 或 `kalshi`（預設：`all`）。
* `--limit <N>` — 最大結果數，範圍 1 至 30（預設：`10`）。
* `--sort <FIELD>` — 排序欄位：`volume`（預設）、`volume-24h`、`price-change-24h` 或 `close-time`。
* `--max-per-event <N>` — 每個事件最多顯示的合約數，至少為 1（預設：`1`）。
* `--extreme <PROBABILITY>` — 僅保留距離 `0` 或 `1` 在此門檻內的機率（`0`–`0.5`）。
* `--min-move-24h <PROBABILITY>` — 24 小時機率絕對變動下限（例如 `0.05`）。
* `--max-days <DAYS>` — 距離合約結算的最大天數。
* `--min-volume <AMOUNT>` — 歷史累計成交量下限。
* `--min-volume-24h <AMOUNT>` — 24 小時成交量下限。
* `--max-spread <PROBABILITY>` — YES 盤口買賣價差上限（`0`–`1`，例如 `0.05`）。
* `--no-cache` — 略過搜尋結果快取（24 小時排序預設 60 秒 TTL，其餘 10 分鐘）。
* `--urls` / `--no-urls` — 在文字輸出中顯示或隱藏市場 URL（預設隱藏）。
* `--json` — 以 JSON 格式輸出市場清單與資料來源警告。

```bash
cvc search-markets "Fed"
cvc search-markets "Nvidia" --venue polymarket --limit 5
cvc search-markets "Fed rate cut" --sort price-change-24h --min-volume-24h 5000 --max-spread 0.05
```

#### `cvc link <SYMBOL> <CONTRACT_ID>`
將 Polymarket 或 Kalshi 合約關聯到某檔股票，使其出現在後續的 `cvc analyze` 報告中。平台與市場標題會依據 `<CONTRACT_ID>` 自動解析，並在儲存前先抓取一次初始報價；若失敗則不會儲存，你可以直接重試 `cvc link`。一旦儲存成功，後續更新失敗也不會破壞關聯或已快取的快照——執行 `cvc analyze <SYMBOL> --refresh` 即可重試。

* `--relation <RELATION>` — 合約與該股票的關聯方向：`bullish`（看多）、`bearish`（看空）或 `macro`（總經，預設）。
* `--json` — 輸出 `link`、`initial_snapshot` 與 `source_errors`。

```bash
cvc link NVDA <CONTRACT_ID> --relation bullish
```

---

### 維護與整合

#### `cvc sync [SYMBOLS...]`
批次更新所有自選股（或僅限你指定的代號）的快取資料，並寫入當日快照（含關聯預測市場報價），非常適合搭配每日 cron 或排程任務為 `cvc diff` 與 `cvc scan --diff` 累積歷史基準線。注意：傳入尚未追蹤的股票代號會將其永久加入自選股；若只是臨時更新一次，事後請執行 `cvc watch remove <SYMBOL>`。

* `[SYMBOLS...]` — 可選，指定要同步的股票代號清單（省略則同步整份自選股）。
* `--json` — 以 JSON 格式輸出同步摘要。

人類可讀輸出會清楚區分「完全成功」與「附帶資料來源警告的更新」，發生非致命抓取失敗時也會保留既有快取。`cvc sync` 遵循快取 TTL；若需強制略過快取，請使用 `analyze --refresh` 或 `macro --refresh`。它也會清理過期的 HTTP 快取項目與超過 120 天的 EPS 預期快照。

```bash
cvc sync
cvc sync NVDA AAPL MSFT
cvc sync --json
```

#### `cvc status`
印出本機 SQLite 資料庫路徑、已追蹤股票數、有效/總快取項目數、是否已設定自訂 SEC/維基百科 User-Agent，以及哪些可選資料來源已啟用。全程**完全離線、不發起任何網路請求**——僅檢查本機儲存空間與設定，不測試上游連線。

* `--json` — 以 JSON 格式輸出狀態詳情。

```bash
cvc status
cvc status --json
```

#### `cvc mcp`
以 `stdio` 模式啟動 Model Context Protocol (MCP) 伺服器供 AI 助理呼叫。日誌輸出至 `stderr`（透過 `CVC_LOG` 控制，預設 `warn`），確保 `stdout` 維持純淨的 JSON-RPC 通訊。

```bash
cvc mcp
```

---

<details>
<summary><strong>開發者參考：架構與 Schema 概覽</strong></summary>

![Crowd vs. Cash architecture](cvc_architecture.png)

* **單一確定性 Rust 執行檔（`cvc`）：** 同時作為 CLI（`clap`）與 stdio MCP 伺服器（`rmcp`，提供 9 個工具，包含 `get_ticker_diff` 與 `get_watchlist_diff`，日誌輸出至 `stderr`）。
* **本機 SQLite WAL 資料庫：** 位於 `~/.crowd-vs-cash/data.db`，採用 `STRICT` 資料表、具 TTL 的 HTTP 快取（包含 FINRA 假日負快取）、Finnhub API 配額帳本，以及以內容雜湊為鍵的每日快照資料表 `ticker_snapshots`（支援 `changes_since_last_scan`、`cvc diff` 與 `cvc scan --diff`）。
* **對 LLM 友善的 Schema（`cvc.ticker_dossier`）：** 每個欄位皆附有 `#[schemars(description = ...)]` 說明；統一 `0..100` 尺度且受樣本數保護的可空百分位；估值倍數與 5 年百分位；90 天去重新聞增速；ApeWisdom 散戶討論；經發行人驗證的 Form 4 分類（獨立拆出 `10%-owner` 與 `10b5-1`）；欄式 `CompactTable` 陣列（`columns` + `rows`）；以及末尾移除 HTML 與 URL、附帶 `H#` 編號的 `untrusted_text` 區塊。
* **Agent 指引檔案：** `skills/expectations-audit/SKILL.md`（個股與觀察清單預期審計工作流程）、`skills/macro-regime/SKILL.md`（美國總經狀態診斷工作流程）與 `rules/AGENTS.md`（資料完整性護欄與 `docs/YYYY-MM-DD/<report-slug>.md` Markdown 報告寫入規範）。

</details>