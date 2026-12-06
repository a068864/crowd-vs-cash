# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <b>繁體中文</b>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**在你的 AI 助手裡，直接把市場炒作與真金白銀的部位擺在一起看。**

當所有人都在為一檔股票狂熱（或恐慌）時，很難判斷故事是不是已經反映在股價裡，還是說公司內部人與交易員正在悄悄反向操作。**Crowd vs. Cash** 從官方申報文件、交易場所與新聞來源擷取免費公開資料，整理成一份乾淨的報告，讓你的 AI 助手（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）幫你做一次腳踏實地的「情緒 vs. 現實」核查。

* **無需付費訂閱：** 核心資料來源 100% 免費，不需要任何 API Key。
* **沒有黑箱「買賣評分」：** 只提供真實數據、淺顯易懂的資料品質提示，絕不編造評級。
* **本機私密運作：** 所有資料都儲存在你電腦上的單一資料庫檔案中。

> **免責聲明：** Crowd vs. Cash 是研究工具，不構成任何投資建議。

---

## 你可以怎麼問 AI 助手？

安裝完成後，直接用自然語言提問即可：

* *「幫我反向掃描一下 **NVDA** —— 最近新聞這麼熱，公司內部人是在買還是賣？」*
* *「掃描我的自選股，看看哪些股票出現異常關注度或內部人買進。」*
* *「目前美國總體經濟市場對聯準會、通膨和衰退的情緒如何？」*

---

## 它會檢查什麼（白話版）

針對任意一檔美股，`cvc` 會把事實整理為五個面向：

1. **公眾關注度：** 將該公司的維基百科瀏覽量與過去 90 天的基準對比，並自動過濾非金融類突發事件帶來的雜訊。
2. **新聞熱度、增速與社群討論：** 彙整近期新聞標題（Yahoo Finance、Google News、Finnhub，可選 Seeking Alpha）、去重後的 90 天新聞增速（`log-MAD z`、卜瓦松尾部、催化劑分類）以及 Reddit/4chan 提及排名（ApeWisdom），清理文本以協助 AI 辨識炒作、恐慌或反諷。
3. **公司內部人交易（SEC Form 4）：** 高層與董事如何用自己的真金白銀下注——自動區分為**自主公開市場買進**、**預先排程（`10b5-1`）賣出**與**其他賣出**，並在多位內部人集中行動時加上標記。
4. **放空活動（FINRA）：** 每日場外放空成交量佔比，並與該股自身 90 天歷史資料對比。
5. **真金白銀的預測市場：** 來自 **Polymarket** 與 **Kalshi** 的即時賠率與週度變化，涵蓋你連結到個股或總經主題的預測事件。

此外，它也會直接從 SEC 官方文件擷取**營收與 EPS** 以及近期**重大公告**（`8-K`、激進投資人 `13D`）。在總體經濟層面，`cvc macro` 將 Polymarket/Kalshi 上關於聯準會、衰退與通膨的賠率，與 **CFTC COT** 期貨部位（標普 500、10 年期美債、黃金、原油）結合呈現。

### 內建資料安全檢查

你不需要自己猜某個數字靠不靠譜。每個區塊都附有清楚的狀態標記：

* **`ok`** — 歷史資料充足、品質乾淨，可以直接解讀。
* **`thin`** — 歷史樣本太少（例如剛上市的新股）；百分位數會隱藏，避免誤導。
* **`suspect`** — 資料看起來有異常（例如維基百科條目配對錯誤或 IPO 當日的內部人賣股）；系統會說明具體原因。
* **`missing`** — 資料無法取得或尚未設定（例如未解析到 SEC CIK，或尚未連結預測市場）。

之後再次查看同一檔股票時，`cvc` 會自動標示**自上次掃描以來的變化**。

---

## 快速設定（3 步驟）

### 步驟 1：安裝 `cvc`

確認電腦已安裝 [Rust (`cargo`)](https://rustup.rs/)，接著執行安裝腳本：

**Windows (PowerShell)：**
```powershell
.\scripts\install.ps1
```

**macOS / Linux：**
```bash
./scripts/install.sh
```

> **Windows 提示：** 如果安裝過程提示缺少 C 編譯器，請安裝 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)，或安裝 MinGW 並執行 `rustup toolchain install stable-x86_64-pc-windows-gnu`，接著執行 `cargo +stable-x86_64-pc-windows-gnu install --path .`。

### 步驟 2：填入聯絡 Email（免費，SEC / 維基百科強制要求）

安裝腳本會在 `~/.crowd-vs-cash/.env` 建立設定檔。用任意文字編輯器開啟它，將範例 Email 替換成你自己的信箱——SEC 與維基百科要求在 User-Agent 標頭中附上聯絡 Email，才能免費存取公開介面：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 可選（於 https://finnhub.io/register 免費註冊）：
# 增加即時股價、華爾街分析師評級，以及財報日期/業績驚喜資料。
# FINNHUB_API_KEY=""

# 可選開啟的 RSS 訂閱源：
# CVC_ENABLE_SEEKING_ALPHA=1
```

### 步驟 3：開始體驗

在終端機跑幾個指令試試，或直接回到你的 AI 助手：

```powershell
cvc status              # 確認本機設定正常
cvc analyze NVDA        # 取得輝達的完整純文字分析報告
cvc watch add AAPL      # 將股票加入個人自選清單
cvc scan                # 依異常活躍度排序自選股
cvc macro               # 查看美國聯準會 / 衰退 / 通膨賠率
```

---

## 連接你的 AI 助手

安裝腳本會自動為 **Antigravity** 註冊外掛。其他 AI 工具的設定方式如下：

| AI 工具 | 設定指令 |
|---|---|
| **Antigravity** | 安裝腳本自動完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 將 `mcp.json` 中的條目複製到 `~/.cursor/mcp.json` |

---

## CLI 指令參考

以下所有指令皆可直接在終端機執行。研究類指令預設輸出易讀的純文字；加上 `--json` 即可輸出結構化 JSON。

為了相容腳本管線，當 stdout 被重新導向時，`link`、`watch add` 與 `watch remove` 會輸出 JSON；在互動式終端機中預設輸出人類可讀文字，除非明確傳入 `--json`。設定 `NO_COLOR=1` 可關閉顏色輸出。CLI 錯誤訊息會附上復原指引；設定 `CVC_LOG=debug` 可檢視技術診斷日誌。

### 指令總覽

| 指令 | 用途 |
|---|---|
| `cvc analyze <SYMBOL>` | 擷取並顯示單一美股的完整反向研究檔案 |
| `cvc scan` | 依客觀指標排序所有已快取的自選股 |
| `cvc macro` | 查看美國總經預測市場賠率、CFTC COT 部位與總經新聞 |
| `cvc watch <add\|remove\|list>` | 管理本機 SQLite 自選股清單 |
| `cvc search-markets <QUERY>` | 搜尋 Polymarket 與 Kalshi 上的即時預測市場 |
| `cvc link <SYMBOL> ...` | 將 Polymarket 或 Kalshi 合約連結到指定股票 |
| `cvc sync [SYMBOLS...]` | 批次重新整理自選股（或指定代號）的快取資料 |
| `cvc status` | 離線檢查本機資料庫路徑、快取統計與已設定的標頭/金鑰 |
| `cvc mcp` | 啟動面向 AI 助手的 stdio MCP 伺服器 |

### 用戶端清單檔案

以下清單檔案全部指向同一個本機 `cvc mcp` stdio 指令，僅用於滿足各用戶端生態系的檔名與 Schema 要求：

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
為單一美股建立完整的事實檔案：報價、估值倍數、分析師評級、EPS 預期修正、財報驚喜紀錄、SEC XBRL 實際財報數據、維基百科關注度、新聞增速、ApeWisdom 散戶討論度、FINRA 放空成交量、SEC Form 4 內部人交易分類、已連結或候選預測市場、近期 SEC 公告、新聞標題，以及自上次掃描以來的變化。公告、新聞與已連結預測市場皆在可用時附上原始來源網址。注意：FINRA 數據衡量的是每日放空成交量佔比，而非融券餘額（short interest）。

* `--refresh` — 略過本機快取，直接從上游資料來源擷取最新資料。
* `--json` — 輸出結構化 JSON 報告（`cvc.ticker_dossier`）。

```bash
cvc analyze NVDA
cvc analyze NVDA --refresh
cvc analyze NVDA --json
```

#### `cvc scan`
以精簡表格彙整所有已快取的自選股，顯示觸發的經驗標記、維基百科/新聞/放空百分位數、90 天自主內部人買進筆數、分析師買進評級佔比及滾動本益比（TTM P/E）。

* `--sort-by <METRIC>` — 排序指標（預設：`flag_count`；別名 `flag-count`）。另支援：`wiki_pct_desc`、`news_vel_desc`、`short_pct_desc`、`insider_buys_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`、`pe_asc`、`fcf_yield_desc`。
* `--limit <N>` — 最大回傳列數，範圍 1 到 100（預設：`25`）。
* `--json` — 以 JSON 格式輸出排序結果。

```bash
cvc scan
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by flag-count --json
```

#### `cvc macro`
顯示 Polymarket 與 Kalshi 上目前的美國總經事件機率，並附上 CFTC 交易員持倉報告（COT）的投機部位數據（淨合約數、未平倉合約佔比、4 週變化與 52 週百分位數）。

* `--refresh` — 強制擷取最新資料，不讀取快取。
* `--json` — 以 JSON 格式輸出完整總經報告。

```bash
cvc macro
cvc macro --refresh
cvc macro --json
```

---

### 自選股與預測市場

#### `cvc watch <add|remove|list>`
管理儲存在本機 SQLite 資料庫中的自選股代號。

* `cvc watch add <SYMBOL> [--wiki-slug <SLUG>] [--json]` — 新增或更新股票代號。若公司維基百科條目有歧義，可用 `--wiki-slug` 手動指定條目名稱。
* `cvc watch remove <SYMBOL> [--yes] [--json]` — 永久移除股票及其本機指標、歷史檔案、市場連結與快照。互動式終端機會要求確認；傳入 `--yes` 可略過確認，傳入 `--json` 不會跳出提示。
* `cvc watch list [--json]` — 列出所有追蹤中的股票代號及其 SEC CIK 與維基百科條目名稱。

```bash
cvc watch add ANT --wiki-slug Anthropic
cvc watch list
cvc watch remove ANT
cvc watch remove ANT --yes
```

#### `cvc search-markets <QUERY>`
搜尋 Polymarket 與 Kalshi 上的即時預測市場，尋找合約 ID 與目前 `YES` 機率。

* `--venue <VENUE>` — 依平台篩選：`all`、`polymarket` 或 `kalshi`（預設：`all`）。
* `--limit <N>` — 最大結果數，範圍 1 到 30（預設：`10`）。
* `--json` — 以 JSON 格式輸出市場清單與資料來源警告。

```bash
cvc search-markets "Fed"
cvc search-markets "Nvidia" --venue polymarket --limit 5
```

#### `cvc link <SYMBOL> <VENUE> <EXTERNAL_ID> <TITLE>`
將 Polymarket 或 Kalshi 合約連結到指定股票，使其出現在後續的 `cvc analyze` 報告中。儲存前會先擷取一次初始報價；若失敗則不會儲存連結，可重新執行 `cvc link`。儲存成功後，若日後重新整理失敗，系統會保留該連結與已快取的快照，屆時可執行 `cvc analyze <SYMBOL> --refresh` 重試。

* `--relation <RELATION>` — 合約與股票的關係：`bullish`、`bearish` 或 `macro`（預設：`macro`）。
* `--json` — 輸出 `link`、`initial_snapshot` 與 `source_errors`。

```bash
cvc link NVDA polymarket <ID> "<Title>" --relation bullish
```

---

### 維護與整合

#### `cvc sync [SYMBOLS...]`
批次重新整理所有自選股（或你指定的股票代號）的快取資料，適合搭配 cron 或排程任務使用。注意：傳入尚未追蹤的股票代號會將其永久加入自選股清單；如果只是想臨時更新一次，事後請執行 `cvc watch remove <SYMBOL>`。

* `[SYMBOLS...]` — 可選的股票代號清單（省略則同步整個自選股清單）。
* `--json` — 以 JSON 格式輸出同步摘要。

人類可讀輸出會清楚區分「完全成功」與「包含資料來源警告」的更新；遇到非致命資料來源錯誤時，系統會保留既有快取值。`cvc sync` 會遵循快取 TTL；如需強制略過快取，請使用 `analyze --refresh` 或 `macro --refresh`。

```bash
cvc sync
cvc sync NVDA AAPL MSFT
cvc sync --json
```

#### `cvc status`
印出本機 SQLite 資料庫路徑、追蹤股票數量、有效/總計快取條目數、是否已設定自訂 SEC/維基百科 User-Agent，以及哪些可選資料來源已啟用。完全離線運作，**不發起任何網路請求**。

* `--json` — 以 JSON 格式輸出狀態詳情。

```bash
cvc status
cvc status --json
```

#### `cvc mcp`
透過 `stdio` 將 `cvc` 作為 Model Context Protocol (MCP) 伺服器執行，供 AI 助手呼叫。日誌固定輸出至 `stderr`（透過 `CVC_LOG` 環境變數控制，預設為 `warn`），確保 `stdout` 維持純淨的 JSON-RPC 通訊。

```bash
cvc mcp
```

---

<details>
<summary><strong>開發者指南：架構與 Schema 概覽</strong></summary>

* **單一確定性 Rust 執行檔（`cvc`）：** 同時作為 CLI（`clap`）與 stdio MCP 伺服器（`rmcp`，7 個工具，日誌輸出至 `stderr`）。
* **本機 SQLite WAL 資料庫（`~/.crowd-vs-cash/data.db`）：** 採用 `STRICT` 資料表結構、TTL HTTP 快取（包含 FINRA 假日負快取）、Finnhub API 配額帳本，以及用於縱向對比（`changes_since_last_scan`）的 `dossier_snapshots`。
* **面向 LLM 最佳化的 Schema（`cvc.ticker_dossier`）：** 每個欄位皆附有 `#[schemars(description = ...)]` 描述、統一 `0..100` 尺度且具樣本數保護的可空百分位數、估值倍數與 5 年百分位數、90 天去重新聞增速、ApeWisdom 散戶討論度、經發行人驗證的 Form 4 分類（區分 `10%-owner` 與 `10b5-1`）、欄式 `CompactTable` 陣列（`columns` + `rows`），以及末尾剝離 HTML 與 URL、具 `H#` 編號的 `untrusted_text` 區塊。
* **Agent 指引檔案：** `skills/contrarian-scan/SKILL.md`（分析工作流）與 `rules/AGENTS.md`（資料完整性護欄）。

</details>