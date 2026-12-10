# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <a href="README.zh-CN.md">简体中文</a> | <b>繁體中文</b>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**直接在你的 AI 助理裡，用真金白銀的部位與 SEC 財報排雷去檢驗市場故事。**

當一檔股票鋪天蓋地都是新聞時，最難判斷的不是故事本身，而是**目前股價已經反映了多少預期**，以及**真正押上真金白銀的人在做什麼**。**Crowd vs. Cash** 把 SEC 官方申報文件、預測市場、期貨部位與新聞來源的免費公開資料抓回你的本機電腦，用確定性的會計排雷與部位規則算清底帳，交給你的 AI 助理（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）產出一份每項數字都有出處的研究檔案。

* **免付費資料訂閱：** 核心資料來源（SEC EDGAR、FINRA、CFTC、美國財政部、Polymarket、Kalshi、維基百科、主流財經新聞）100% 免費，不需要任何 API Key。
* **拒絕黑箱「買賣評分」：** 真金白銀的硬部位與軟性的社群熱度嚴格分開。只給真實數字、40 項規則透明的經驗標記、白話的資料品質提示，絕不編造綜合評級。
* **本機私密、極速離線：** 你的自選股與歷史資料完全保存在自己的電腦裡。同步完成後，日常篩選、財報措辭對比與個股深度分析全部離線秒開。

> **注意：** Crowd vs. Cash 是實證投研工具，不構成投資建議。

---

## 你可以怎麼問你的 AI 助理？

裝好之後，直接像問買方研究員一樣提問：

* *「幫我對 **NVDA** 做一次預期審計——現在的估值隱含了未來十年多少自由現金流成長？新聞最熱的時候，高階主管在公開市場是買還是賣？」*
* *「掃一下我的自選股，找找有哪些帳面乾淨卻乏人問津的冷門好股，或是散戶一窩蜂但浮現股權獎勵稀釋與年報風險措辭硬化的價值陷阱。」*
* *「幫我對一下目前的美國總經狀態：預測市場的降息賠率，跟 CFTC 期貨部位、薩姆規則就業趨勢還有聯準會淨流動性吻合嗎？」*

---

## 它到底查什麼

針對任何一檔美股，`cvc` 會把**市場嘴上在聊什麼**與**資金和帳面真實發生了什麼**拆開對照：

1. **會計排雷與隱含預期（SEC XBRL 與 10-K/10-Q 措辭對比）：**
   * **獲利品質與現金流含金量：** Sloan 應計利潤率、Beneish M-Score 財報操縱檢驗、Piotroski F-Score（9 項基本面體質指標）、營運資金背離（應收帳款或存貨增速異常跑贏營收/成本），以及 ROIC 與增量投入資本回報率（ROIIC）。
   * **資本配置與資產負債表隱憂：** 股權獎勵（SBC）對營業現金流的侵蝕比例、5 年股本稀釋速度與「庫藏股幻象」（帳面大買庫藏股，實則被更龐大的員工配股發新股抵銷）、自由現金流未覆蓋股利，以及債務再融資懸崖。
   * **依產業自動門控：** 根據 SIC 產業代碼自動識別銀行/保險與 REITs，絕不把一般企業的自由現金流或 Beneish 公式硬套在金融股與不動產投資信託帳面上。
   * **逆向 DCF 與年報風險措辭硬化：** 反推目前股價隱含的 10 年成長門檻（以 10% 與 12% 要求報酬率測算），並逐段比對前後兩期 10-K/10-Q 風險章節，揪出「措辭硬化」——也就是套話裡的*「可能面臨（may/could）」*悄悄改成*「已經發生（has/experienced）」*。
2. **經營層真金白銀的動作（SEC Form 4）：** 嚴格區分高階主管與董事的**自主公開市場買進**、**預先排程的 `10b5-1` 計畫賣出**、選擇權行使/抵稅交易以及 `10%` 大股東異動，並在 90 天內多名內部人同步買賣時觸發群聚警報。
3. **放空交投熱度（FINRA）：** 將場外放空成交佔比與該股自身的歷史基準線對比（至少累積滿 20 個交易日才輸出前/後 10% 的極端分位標記）。
4. **真金白銀的事件賠率（Polymarket 與 Kalshi）：** 取得你關聯到個股或總經催化劑的即時合約機率、盤口買賣價差警訊以及單週賠率異動。
5. **公眾與散戶熱度（維基百科、新聞增速與 ApeWisdom）：** 對比 7 天維基百科瀏覽量與 90 天基準線（自動剔除訃聞或非金融類破圈流量），追蹤 90 天去重新聞增速中的統計異常脈衝，並讀取 Reddit/4chan 散戶提及排名。

此外也會彙整近期的 **SEC 重大突發申報**（`8-K`、激進投資人 `13D`、Form 144）。在總經層面，`cvc macro` 將 Polymarket/Kalshi 的利率、衰退與通膨賠率，與 **CFTC COT** 期貨投機部位（標記 ≥15 個百分點的多空分歧）、**美國財政部**殖利率與 ACM 期限溢酬，以及涵蓋信用利差、薩姆規則就業趨勢、NFCI 金融狀況與聯準會/TGA 淨流動性的 **28 項 FRED 經濟序列**擺在同一張桌面上對照。

### 內建資料防坑檢查

每個資料區塊都附有品質徽章，絕不讓樣本不足或髒資料偽裝成投資訊號：

* **`ok`** — 歷史樣本充足、資料乾淨，可直接用於判斷。
* **`thin`** — 歷史太短（例如剛上市的新股或新聞不足 30 天）；自動隱藏百分位，避免小樣本誤導。
* **`suspect`** — 資料異常（例如維基百科詞條重名錯配或 IPO 首日內部人賣股），並直接用白話說明原因。
* **`missing`** — 暫無資料或尚未設定（例如未關聯預測市場合約或財報缺少對應會計標籤）。

當你過幾天再看同一檔股票時，`cvc` 會自動標出**自上次查看以來變了什麼**；你也可以隨時用 `cvc diff` 或 `cvc scan --diff` 離線檢視過去一天、一週或一個月的變化。

---

## 快速上手（3 步驟）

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

> **Windows 提示：** 若提示缺少 C 編譯器，請安裝 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)（或安裝 MinGW 後執行 `rustup toolchain install stable-x86_64-pc-windows-gnu` 與 `cargo +stable-x86_64-pc-windows-gnu install --path .`）。

### 步驟 2：填入聯絡信箱（免費，SEC 官方公開介面要求）

打開安裝腳本產生的 `~/.crowd-vs-cash/.env`，把佔位信箱換成你自己的信箱（SEC EDGAR 與維基媒體皆要求請求標頭附帶真實聯絡信箱才開放免費讀取）：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 可選（於 https://finnhub.io/register 免費註冊）：
# 補充即時報價、估值倍數、華爾街共識評級與財報驚喜紀錄。
# FINNHUB_API_KEY=""

# 可選（於 https://fred.stlouisfed.org/docs/api/api_key.html 免費申請）：
# 為 cvc macro 解鎖 28 項信用利差、通膨、薩姆規則就業、金融狀況與淨流動性指標。
# FRED_API_KEY=""
```

### 步驟 3：建立自選股並開始研究

```powershell
cvc status              # 檢查本機環境與金鑰狀態
cvc add NVDA AAPL MSFT  # 把關注的股票加入自選股
cvc sync                # 一次性抓取 SEC 財報、部位與總經資料
cvc analyze NVDA        # 檢視輝達完整會計排雷與預期檔案
cvc scan --diff         # 依觸發警報數量替自選股排序，並查看近期異動
cvc briefing            # 產生自選股異動 + 美國總經狀態晨間簡報
cvc macro               # 查看降息/衰退賠率、CFTC 期貨部位與淨流動性
```

---

## 連接到你的 AI 助理

安裝腳本已自動為 **Antigravity** 完成註冊。其他 AI 助理只需一行設定：

| AI 工具 | 設定指令 |
|---|---|
| **Antigravity** | 安裝腳本自動完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 將 `mcp.json` 中的項目複製到 `~/.cursor/mcp.json` |

---

## CLI 指令指南

所有指令預設輸出排版清楚的純文字表格與摘要；需要串接腳本處理時，加上 `--json` 即可輸出結構化 JSON。

### 常用指令總覽（15 個指令）

| 指令 | 用途 |
|---|---|
| `cvc sync [SYMBOLS...]` | 從上游更新自選股財報、市場部位與總經資料 |
| `cvc analyze <SYMBOL>` | 個股深度檔案：會計排雷、逆向 DCF、內部人買賣、放空熱度、輿論與逆向狀態 |
| `cvc scan` | 依警報數、內部人買進、放空分位、本益比（P/E）或自由現金流殖利率篩選自選股 |
| `cvc diff <SYMBOL>` | 離線對比個股最新快照與歷史日期的差異 |
| `cvc briefing` | 一頁彙整自選股重要異動與目前美國總經背景的晨間簡報 |
| `cvc macro` | 美國總經看板：Polymarket/Kalshi 賠率、CFTC 期貨部位、財政部殖利率與 FRED 序列 |
| `cvc add <SYMBOL>` | 新增股票到自選股（`cvc watch add` 的快捷指令） |
| `cvc remove <SYMBOL>` | 從自選股移除股票及其本機歷史（`cvc watch remove` 的快捷指令） |
| `cvc list` | 列出所有追蹤中的自選股（`cvc watch list` 的快捷指令） |
| `cvc watch <add\|remove\|list>` | 完整自選股管理指令群 |
| `cvc search-markets <QUERY>` | 依關鍵字、成交量、價差或 24h 波動搜尋 Polymarket 與 Kalshi 即時合約 |
| `cvc link <SYMBOL> <CONTRACT_ID>` | 將某個預測市場合約綁定到指定股票檔案中 |
| `cvc unlink <SYMBOL> <CONTRACT_ID>` | 解除股票上的預測市場合約綁定 |
| `cvc status` | 離線檢視本機資料健康度、各資料來源同步時間與已啟用金鑰 |
| `cvc mcp` | 啟動 MCP 伺服器（由 AI 助理在背景自動呼叫） |

---

### 個股與總經研究

#### `cvc analyze <SYMBOL>`
輸出單一美股的完整事實檔案：報價與估值倍數、逆向 DCF 隱含成長預期、15 項依產業門控的 XBRL 會計排雷指標、10-K/10-Q 風險措辭硬化、華爾街評級擁擠度、EPS 預估修正、財報驚喜紀錄、Form 4 內部人交易分類、FINRA 放空分位、維基百科/新聞/ApeWisdom 熱度、綁定預測市場、突發 SEC 申報（`8-K`/`13D`）、逆向市場狀態歸類（如*被冷落的體質股 `Neglect`* vs. *擁擠價值陷阱 `CrowdedValueTrap`*），以及自上次查看以來的變化。

* `--refresh` — 忽略本機快取時效，先從上游抓取最新資料。
* `--urls` / `--no-urls` — 在文字報告中顯示或隱藏 EDGAR 原文、新聞與合約連結（預設隱藏；`--json` 中始終包含）。
* `--json` — 輸出結構化 JSON。

```bash
cvc analyze NVDA
cvc analyze NVDA --urls
cvc analyze NVDA --refresh
```

#### `cvc scan`
用一張精簡表格橫向比較整份自選股，顯示觸發的經驗標記、逆向狀態/立場、輿論與放空百分位、90 天高階主管自主買進筆數、分析師買進佔比，以及過去 12 個月 P/E 或自由現金流殖利率。

* `--sort-by <METRIC>` — 排序維度：預設 `flag_count`（別名 `flag-count`），支援 `insider_buys_desc`、`fcf_yield_desc`、`pe_asc`、`short_pct_desc`、`wiki_pct_desc`、`news_vel_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`。
* `--limit <N>` — 顯示列數，`1`–`100`（預設 `25`）。
* `--diff` — 在排行榜上方先列出自 `--since` 以來各股的關鍵變動分診。
* `--since <BASELINE>` — `--diff` 的對比週期：`last`（預設）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。

```bash
cvc scan
cvc scan --diff --since 7d
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by fcf_yield_desc
```

#### `cvc diff <SYMBOL>`
離線檢視某檔股票與歷史快照相比到底變了什麼：新增或解除的會計/部位標記、新揭露的 Form 4 / 10-Q / 10-K、風險章節措辭變化，以及估值、內部人淨買進、關注度或關聯賠率的顯著異動（自動依幅度分級為 `actionable`、`minor` 或 `unchanged`）。

* `--since <BASELINE>` — `last`（預設）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。

```bash
cvc diff NVDA
cvc diff NVDA --since 30d
```

#### `cvc briefing`
產出一份適合盤前閱讀的彙整簡報，把自選股中的市場狀態切換、新觸發的會計排雷或經營層買賣訊號、突發 SEC 申報、預測市場大幅波動與當日美國總經背景整合在一起。

```bash
cvc briefing
```

#### `cvc macro`
把 Polymarket 與 Kalshi 上的總經真金白銀賠率，跟 CFTC 交易員持倉報告（COT）投機淨部位（淨合約數、佔未平倉比例、4 週變化、52 週百分位及 ≥15 個百分點的分歧警報）、美國財政部 ACM 殖利率、總經新聞與狀態標記並排呈現。設定 `FRED_API_KEY` 後，還會納入涵蓋利率、信用利差、通膨、薩姆規則就業拆解、NFCI 金融狀況與聯準會淨流動性在內的 28 項經濟序列。

* `--refresh` — 強制重新連線抓取總經資料。
* `--diff <WINDOW>` — 對比 `7d` 或 `30d` 前的變化。
* `--section <SECTION>` — 單獨檢視某一區塊：`odds`、`cot`、`fred`、`news` 或 `flags`。
* `--compact` — 僅印出核心狀態橫幅與極端背離警報。
* `--urls` / `--no-urls` — 顯示或隱藏預測市場連結。

```bash
cvc macro
cvc macro --compact
cvc macro --diff 7d --section fred
```

---

### 自選股與預測市場

#### `cvc add`、`cvc remove`、`cvc list`（或 `cvc watch <add|remove|list>`）
管理你的本機自選股清單。

* `cvc add <SYMBOL> [--wiki-slug <SLUG>]` — 新增股票。如果公司名稱在維基百科有重名歧義（如 Apple），可用 `--wiki-slug Apple_Inc.` 手動鎖定詞條。
* `cvc remove <SYMBOL> [--yes]` — 移除股票並清空其本機歷史快取（`--yes` 略過確認提示）。
* `cvc list` — 列出所有已追蹤代號及其對應的 SEC CIK 與維基百科詞條。

```bash
cvc add AAPL --wiki-slug Apple_Inc.
cvc list
cvc remove AAPL --yes
```

#### `cvc search-markets <QUERY>`
在 Polymarket 與 Kalshi 上搜尋即時事件合約，看看真金白銀對財報、產品發表、監管裁決或聯準會利率決策是怎麼定價的。回傳合約 ID、`YES` 機率、24 小時成交量、24 小時機率變化、盤口價差過大提醒以及距結算天數。

* `--venue <VENUE>` — `all`（預設）、`polymarket` 或 `kalshi`。
* `--sort <FIELD>` — `volume`（預設）、`volume-24h`、`price-change-24h` 或 `close-time`。
* `--limit <N>` — `1`–`30`（預設 `10`）。
* `--max-per-event <N>` — 同一事件下最多顯示幾條子合約（預設 `1`）。
* `--min-move-24h <PROB>` / `--extreme <PROB>` / `--max-spread <PROB>` — 依 24 小時波動幅度（如 `0.05`）、極端尾部分布（`0`–`0.5`）或緊密買賣價差（如 `0.05`）過濾雜訊合約。
* `--min-volume <AMT>` / `--min-volume-24h <AMT>` / `--max-days <DAYS>` — 依流動性門檻與到期時間過濾。
* `--no-cache` / `--urls` — 強制即時查詢或輸出合約連結。

```bash
cvc search-markets "Nvidia" --venue polymarket --limit 5
cvc search-markets "Fed rate cut" --sort price-change-24h --min-volume-24h 5000 --max-spread 0.05
```

#### `cvc link <SYMBOL> <CONTRACT_ID>` 與 `cvc unlink <SYMBOL> <CONTRACT_ID>`
把某個預測市場合約釘在股票上，之後每次執行 `cvc analyze`、`cvc sync` 或 `cvc briefing` 都會自動追蹤它的賠率變化。

* `--relation <RELATION>`（用於 `link`） — 標記該合約 `YES` 結果對該股屬於 `bullish`（看多）、`bearish`（看空）還是 `macro`（總經關聯，預設）。

```bash
cvc link NVDA <CONTRACT_ID> --relation bullish
cvc unlink NVDA <CONTRACT_ID>
```

#### `cvc sync [SYMBOLS...]` 與 `cvc status`
* `cvc sync [SYMBOLS...]` — 批次更新整份自選股與總經背景（或僅更新指定股票），並儲存當日快照供後續 `diff` 對比。非常適合設為每日開盤前的排程任務。*（提示：同步未追蹤的代號會順便將其加入自選股；如果只是臨時看一眼，用完執行 `cvc remove <SYMBOL>` 即可。）*
* `cvc status` — 純離線自我檢查，檢視資料庫位置、自選股數量、各資料來源最近一次成功同步時間及已啟用的 API 金鑰。

---

<details>
<summary><strong>技術參考：系統架構、SQLite 儲存層、量化排雷門檻與底層設定</strong></summary>

### 1. 六層離線優先架構
`cvc` 是基於 Rust 2024 建構的單一原生執行檔，編譯期強制開啟 `unsafe_code = "forbid"`、`unwrap_used = "deny"` 與 `expect_used = "deny"`。同一套核心函式庫同時驅動 `clap` 命令列與 `rmcp` 3.12 stdio MCP 伺服器：

* **L0 · 上游介面卡層（`src/sources/`）：** 11 個資料來源模組（`edgar`、`finnhub`、`finra`、`fred`、`treasury`、`cftc`、`kalshi`、`polymarket`、`apewisdom`、`social` RSS、`wikipedia`），底層基於 `reqwest`（`rustls` + `gzip`）、依網域限流的 `governor` 速率控制器，以及共用的 HTML/Unicode 文字正規化管線。
* **L1 · 同步與容錯引擎（`src/service/sync/`）：** 全系統**唯一允許發起網路連線**的模組。支援最多 4 檔股票同時同步（`SYNC_TICKER_CONCURRENCY = 4`），並將任務隔離為兩條通道：
  * **核心通道（Core，90 秒逾時，永不熔斷）：** SEC EDGAR（提交紀錄、申報原文、XBRL `companyfacts`、Form 4）、FINRA、FRED、美國財政部、CFTC COT、Finnhub 財報日曆。
  * **輿論/散戶通道（Crowd，25 秒逾時，支援熔斷）：** ApeWisdom、RSS/社群、維基百科、Kalshi、Polymarket。連續失敗達 `CIRCUIT_OPEN_THRESHOLD = 2` 次即開啟熔斷略過抓取，並自動回退至 SQLite 中最近一次有效資料。
  * **確定性重試：** 僅對 HTTP `429`/`5xx` 最多重試 2 次，退避抖動由 `blake3` 派生以確保測試可重現；錯誤統一歸類為 `Timeout`、`RateLimited`、`UpstreamHttpError`、`SchemaOrParseError`、`NetworkError`、`CircuitOpen` 或 `Other`。
* **L2 · 本機 SQLite WAL 儲存層（`src/db/`）：** 內建捆綁版 `rusqlite`，啟用 `journal_mode = WAL`、`synchronous = NORMAL`、`foreign_keys = ON` 與 `busy_timeout = 5000` ms。由兩個遷移腳本（`0001_initial.sql` + `0002_high_precision_monitor.sql`）維護 **24 張持久化資料表**，核心資料表包含：
  * `sec_xbrl_quarters`：51 欄季度/年度財務表（含租賃負債、SBC、債務到期分布，以及逐科目 `fact_provenance_json`——每個數字都能精確回溯至對應的 EDGAR Accession 編號、表單類型、申報日期與 XBRL 概念標籤）。
  * `insider_transactions_v2`：支援 `10b5-1` 三態識別（`true`/`false`/`unknown`）、區分公司高階主管與 `10%` 大股東、直接/間接持股、交易前後股數、更正申報（Amendment）及申報人 CIK。
  * `edgar_filing_text_diffs`、`sec_acute_events`、`form_144_filings`、`text_evidence`。
  * `macro_series_observations`、`macro_release_calendar`、`cftc_cot_reports`、`prediction_snapshots`（跨平台合併 Kalshi 與 Polymarket）。
  * `raw_http_cache`（`blake3` 請求→回應內容指紋）、`api_quota_ledger` 與 `source_sync_health`。
* **L3 · 純函式統計與排雷引擎（`src/stats/`，零 I/O）：** 所有指標與標記皆在記憶體資料庫紀錄上以純函式即時派生，不寫死過時標記。
* **L4 · 檔案組裝與新鮮度門控（`src/service/dossier.rs`、`markets.rs`）：** 檢驗市場與 SEC 快取時效、合成逆向狀態，並執行位元組預算裁剪。
* **L5 · 雙介面層（`src/cli.rs`、`src/cli_output/`、`src/mcp.rs`、`skills/`）：** 終端機/Markdown/HTML 渲染器、stdio JSON-RPC 伺服器，以及代理人分析框架（`skills/expectations-audit/SKILL.md`、`skills/macro-regime/SKILL.md`、`rules/AGENTS.md`）。

### 2. 會計排雷與統計引擎精確門檻
產業門控依 SIC 代碼將 `6000–6499` 映射為 `BankOrInsurer`（銀行/保險）、`6798` 映射為 `Reit`（不動產投資信託）、其餘映射為 `GeneralCorporate`（一般企業）。產業不適用的指標回傳結構化 `NotApplicable`，缺少 XBRL 標籤則回傳 `Unavailable { missing_inputs }`。

| 引擎 / 訊號 | 確定性公式與觸發門檻 |
|---|---|
| **Sloan 應計利潤率** | `(net_income − ocf) / avg_total_assets` · `≥ 0.10` 高風險 · `≥ 0.05` 偏高 · `< 0.05` 正常 |
| **Beneish M-Score** | 8 變數模型（僅限 `GeneralCorporate`）· `> −1.49` 操縱高危視窗 · `> −1.78` 灰色地帶 · `≤ −1.78` 乾淨 |
| **Piotroski F-Score** | 9 項二元財務檢驗；完整或悲觀可用性下 `score ≤ 3` 判定為體質脆弱 |
| **SBC 侵蝕與股本稀釋** | `sbc_ttm / ocf_ttm ≥ 50%` 或 `sbc_ttm / revenue ≥ 15%` 觸發 `HighSbcBurn`；計算 5 年稀釋股本年複合成長率（`≤ 0%` 縮股，持續高增觸發 `chronic_dilution`） |
| **庫藏股幻象（Buyback Mirage）** | `gross_buybacks > 0` 且（`稀釋股數年增率 ≥ 0` 或 `sbc_ttm ≥ 0.75 × gross_buybacks`） |
| **未覆蓋股利** | `cash_dividends > 0` 且（`adj_fcf ≤ 0` 或 `dividends > adj_fcf`）；REITs 自動切換為 FFO 口徑 |
| **再融資懸崖** | 過去利息保障倍數 `≥ 2.5×` 依重定價測算跌破 `< 1.75×`，或再融資利息增量侵蝕 `> 25%` 自由現金流（淨現金 ≥ 總債務時自動略過） |
| **ROIC / ROIIC** | `NOPAT = EBIT × (1 − 0.21)`（投入資本剔除 ASC 842 營業租賃負債，以嚴格對齊 GAAP EBIT 口徑） |
| **逆向 DCF 預期** | 10 年期反推模型，涵蓋 `[10%, 12%]` 折現率網格；終值採用 `12×` / `18×` 出場倍數及 `2.5%` 永續成長率 |
| **10-K/10-Q 措辭硬化** | 偵測風險章節情態動詞從或然（*may/could*）硬化為既成事實（*has/experienced*）；`priority_score = top + 10×modal_hardening + 5×risk_keywords` |
| **新聞增速（News Velocity）** | 去重 `[H#]` 頭條流的卜瓦松尾部 p 值 + `log-MAD` 穩健 z-score（要求至少 `30` 天樣本，詞簇 `≥ 3`） |
| **FINRA 放空分位** | 歷史百分位 `≥ 90` 頂部分位 · `≤ 10` 底部分位（最低樣本門檻 `FINRA_MIN_SAMPLE_DAYS = 20`） |
| **維基百科關注度** | 90 天百分位 `≥ 90` 或 `7日均值 / 90日中位數 ≥ 1.75×`（命中訃聞或非金融文化事件脈絡時自動抑制） |
| **賣方與期貨擁擠度** | 分析師買進佔比 `≥ 85%` 極度看多 / `≤ 25%` 極度看空 · CFTC COT 投機部位 `21` 天內分歧 `≥ 15.0 個百分點` |
| **逆向市場狀態機** | 讀取時動態重算 **40 種 `EmpiricalFlag`** → 歸入 **7 種 `ContrarianRegime`**（如估值壓縮 + 散戶冷清 + 財報健康 → `Neglect`；估值壓縮 + 散戶擁擠 + 基本面證偽 → `CrowdedValueTrap`）與 **3 種立場** |

### 3. 快取 TTL 與總經序列新鮮度門控
* **上游快取週期：** Polymarket（24h 排序 `60 秒`，一般搜尋 `10 分鐘`，合約報價 `15 分鐘`）· 維基百科詞條檢索（`7 天`）· 總經預測市場賠率（`7 天`）· FINRA（`30 天`，含國定假日負快取）· 總經發布日曆（`30 天`）· EPS 預估快照保留 `120 天` 後自動清理。
* **FRED 分序列新鮮度門控：** 預設 `14 天` · 週度及央行資產負債表序列（`ICSA`、`CCSA`、`NFCI`、`WALCL`、`WTREGEN`、`DERIVED_NET_LIQUIDITY`）為 `28 天` · `SAHMREALTIME` 為 `75 天`。

### 4. MCP 協定契約與用戶端清單檔
`cvc mcp` 透過 stdio JSON-RPC（`stdout` 僅輸出純淨協定封包，日誌全部走 `stderr`）公開 **5 個工具**，並由 `enforce_dossier_budget` / `enforce_macro_budget` 強制執行 `MAX_SUMMARY_PAYLOAD_BYTES = 5800` 位元組上限，避免撐爆大型語言模型上下文視窗：
* **唯讀離線工具**（標註 `read_only_hint = true`、`idempotent_hint = true`、`open_world_hint = false`）：`scan`、`get_dossier`、`get_filings`、`get_macro`（傳入 `allow_stale = true` 可在不連線的情況下讀取超期快取）。
* **連線同步工具：** `sync_ticker`（唯一的網路寫入入口；總經狀態掛在保留代號 `__MACRO__` 下統一管理）。

**儲存庫內建用戶端清單檔**（皆指向本機 `cvc mcp`）：
* `.mcp.json`（Claude Code 專案層級自動探索）· `mcp.json`（Antigravity / Cursor）· `plugin.json`（Antigravity 外掛中繼資料）· `.claude-plugin/plugin.json`（Claude Code 外掛登錄檔）· `gemini-extension.json`（Gemini CLI 擴充功能）。

### 5. 環境變數、腳本串接與結束代碼
**腳本重新導向行為：** `link`、`add`/`watch add` 與 `remove`/`watch remove` 在 `stdout` 被管線或檔案重新導向時自動輸出 JSON，在互動式終端機中則輸出可讀文字（除非明確傳入 `--json`）。新聞條目統一格式化為 `[H01] YYYY-MM-DD [Publisher] <Clean Headline>`。

**結束代碼（Exit codes）：** `0` 成功（含非核心散戶來源熔斷後平滑回退至本機有效快取的情況）· `1` 參數驗證、代號查詢或快取超期錯誤 · `2` CLI 語法錯誤或 `sync` 本機 SQLite 寫入失敗 · `3` 上游全部無法連線且本機無任何基準快取。

| 變數名稱 | 預設值 | 用途 |
|---|---|---|
| `SEC_USER_AGENT` | 內建備援值 | SEC EDGAR 要求的聯絡標頭（`Name/Ver (you@domain)`） |
| `WIKI_USER_AGENT` | 內建備援值 | Wikimedia API 要求的聯絡標頭 |
| `FINNHUB_API_KEY` | 未設定 | 可選 Finnhub 金鑰（報價、估值倍數、賣方評級、財報驚喜） |
| `FRED_API_KEY` | 未設定 | 可選 FRED 金鑰（28 項實體經濟與淨流動性序列） |
| `CVC_DATA_DIR` | `~/.crowd-vs-cash` | `.env` 與預設 `data.db` 所在目錄 |
| `CVC_DB_PATH` | `$CVC_DATA_DIR/data.db` | 覆寫本機 SQLite 資料庫路徑 |
| `CVC_MAX_CACHE_AGE_HOURS` | `24` | 市場/總經快取新鮮度門控小時數（`0` 強制過期） |
| `CVC_MAX_SEC_CACHE_AGE_HOURS` | `168` | SEC EDGAR 快取新鮮度門控小時數（`0` 強制過期） |
| `CVC_LOG` | `warn` | `stderr` 診斷日誌等級（`error`、`warn`、`info`、`debug`） |
| `CVC_NO_BANNER` | 未設定 | 設為 `1` 隱藏互動式啟動橫幅 |
| `NO_COLOR` | 未設定 | 設為 `1`（或任意非空值）停用 ANSI 色彩（優先權高於 `CLICOLOR*`） |
| `CLICOLOR` / `CLICOLOR_FORCE` | 未設定 | 標準終端機色彩開關 |
| `COLUMNS` | `116` | 終端機表格排版寬度覆寫（限制在 `40..=116`） |

</details>