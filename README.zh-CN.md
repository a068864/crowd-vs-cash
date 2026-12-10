# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <b>简体中文</b> | <a href="README.zh-TW.md">繁體中文</a>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**直接在你的 AI 助手里，把市场炒作和真金白银的持仓摆在一起对照。**

当所有人都在为一只股票狂热（或恐慌）时，你很难判断利好利空是不是早就计入价格，还是内部人和交易员正在悄悄做对手盘。**Crowd vs. Cash** 从官方公告、交易场所和新闻源抓取免费公开数据，整理成一份干净的档案，让你的 AI 助手（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）给你做一次有据可查的“情绪 vs. 现实”核查。

* **无需付费订阅：** 核心数据源 100% 免费，不需要任何 API Key。
* **没有黑箱“买卖评分”：** 只给真实数据、大白话的数据质量警告，绝不编造评级。
* **本地运行、保护隐私：** 所有数据都存在你本机的单个数据库文件里。

> **注意：** Crowd vs. Cash 是研究工具，不构成投资建议。

---

## 你可以怎么问你的 AI 助手？

装好之后，直接用自然语言提问就行：

* *“帮我对 **NVDA** 做一次逆向扫描——新闻满天飞的时候，内部人是在买还是在卖？”*
* *“扫一下我的自选股，看看哪些股票出现了异常关注度或内部人买入。”*
* *“现在美国宏观市场对美联储、通胀和衰退的情绪怎么样？”*

---

## 它到底查什么

对于任意一只美股，`cvc` 会把事实拆成五个维度：

1. **公众关注度：** 将维基百科页面浏览量与该股过去 90 天的基线做对比，并自动过滤非金融类突发流量。
2. **新闻、热度增速与社区讨论：** 抓取近期头条（Yahoo Finance、Seeking Alpha、Google News 及可选 Finnhub）、去重后的 90 天新闻增速（`log-MAD z`、泊松尾部、催化剂分类），以及 Reddit/4chan 提及排名（ApeWisdom），清洗干净后交给 AI 识别炒作、恐慌或反讽。
3. **公司内部人交易（SEC Form 4）：** 看高管和董事怎么动自己的钱，明确区分**自主公开市场买入**、**预先排期的（`10b5-1`）卖出**以及**其他卖出**，并在多名内部人同步动作时给出标记。
4. **卖空活动（FINRA）：** 将每日场外卖空成交量与该股过去 90 天的历史做对比。
5. **真金白银的预测市场：** 从 **Polymarket** 和 **Kalshi** 获取与个股或宏观主题关联事件的实时赔率及周度变化。

它还会直接从 SEC 官方财报拉取**营收和 EPS**，并附上近期的**重大公告**（`8-K`、激进投资者 `13D`）。在宏观层面，`cvc macro` 将 Polymarket/Kalshi 上关于利率、衰退、通胀、就业和增长的赔率，与 **CFTC COT** 期货持仓数据以及可选的 **FRED** 指标（涵盖利率、信用、通胀、就业、金融状况与流动性）结合在一起。

### 内置数据安全检查

你不用自己猜某个数字靠不靠谱。每个板块都带有状态徽章：

* **`ok`** — 历史样本充足、数据干净，可以放心解读。
* **`thin`** — 历史样本太少（比如刚 IPO 的公司）；分位数会被隐藏，避免误导。
* **`suspect`** — 数据看着不太对劲（比如维基百科链接失效，或 IPO 当天的内部人卖出）；会直接说明原因。
* **`missing`** — 暂无数据或未配置（比如未能解析 SEC CIK，或尚未关联预测市场）。

当你改天再次查看同一只股票时，`cvc` 会自动标出**自上次扫描以来发生了哪些变化**——你也可以随时通过 `cvc diff` 或 `cvc scan --diff` 离线查询每日快照变动。

---

## 快速上手（3 步）

### 第 1 步：安装 `cvc`

确保已安装 [Rust (`cargo`)](https://rustup.rs/)，然后运行安装脚本：

**Windows (PowerShell)：**
```powershell
.\scripts\install.ps1
```

**macOS / Linux：**
```bash
./scripts/install.sh
```

> **Windows 提示：** 如果安装脚本提示缺少 C 编译器，请安装 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)，或者安装 MinGW 并运行 `rustup toolchain install stable-x86_64-pc-windows-gnu`，随后执行 `cargo +stable-x86_64-pc-windows-gnu install --path .`。

### 第 2 步：填写联系邮箱（免费，SEC 与维基百科强制要求）

安装脚本会在 `~/.crowd-vs-cash/.env` 生成配置文件。打开它，把占位邮箱换成你自己的——SEC 和维基百科要求在 `User-Agent` 请求头里提供联系邮箱，才允许免费公开访问：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 可选（在 https://finnhub.io/register 免费注册）：
# 增加实时股价、华尔街分析师评级、财报日期及业绩超预期数据。
# FINNHUB_API_KEY=""

# 可选（在 https://fred.stlouisfed.org/docs/api/api_key.html 免费申请）：
# 为 cvc macro 增加利率、信用、通胀、就业、金融状况和流动性指标。
# FRED_API_KEY=""
```

### 第 3 步：试跑一下

在终端里跑几条命令确认一下，或者直接切回你的 AI 助手：

```powershell
cvc status              # 确认本地配置是否正常
cvc analyze NVDA        # 获取英伟达的完整纯文本分析摘要
cvc watch add AAPL      # 将股票加入个人自选股列表
cvc scan                # 按异常活跃度给自选股排序
cvc macro               # 查看美联储 / 衰退 / 通胀赔率
```

---

## 连接到你的 AI 助手

安装脚本会自动为 **Antigravity** 注册插件。其他 AI 工具的配置方式如下：

| AI 工具 | 配置命令 |
|---|---|
| **Antigravity** | 安装脚本自动完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 将 `mcp.json` 中的条目复制到 `~/.cursor/mcp.json` |

---

## CLI 命令参考

以下所有命令都可以直接在终端运行。研究类命令默认输出易读的纯文本；加上 `--json` 即可输出结构化 JSON。

为了方便脚本调用，`link`、`watch add` 和 `watch remove` 在 `stdout` 被重定向时会自动输出 JSON，在交互式终端里则默认输出人类可读文本（除非显式传入 `--json`）。设置 `NO_COLOR=1` 可关闭终端配色。CLI 报错会附带排查步骤；设置 `CVC_LOG=debug` 可查看底层技术日志。MCP 的错误返回结构保持不变。

CLI 新闻区块（`analyze` 与 `macro`）统一采用去重后的标准格式：`[H01] YYYY-MM-DD [Publisher] <Clean Headline>`（无日期时显示 `unknown-date`，仅展示出版方标签），直接整合 Yahoo Finance、Seeking Alpha、Google News 以及已配置的 Finnhub 新闻。

### 命令总览

| 命令 | 用途 |
|---|---|
| `cvc analyze <SYMBOL>` | 获取并展示某只美股的完整逆向研究档案 |
| `cvc scan` | 按客观指标对本地缓存的自选股进行排序（可选 `--diff` 快照变动分诊） |
| `cvc diff <SYMBOL>` | 离线对比个股最新每日快照与历史基线的变动 |
| `cvc macro` | 查看美国宏观预测市场赔率、CFTC COT 持仓、FRED 指标及宏观头条 |
| `cvc watch <add\|remove\|list>` | 管理本地 SQLite 自选股列表 |
| `cvc search-markets <QUERY>` | 搜索 Polymarket 和 Kalshi 上的实时预测市场 |
| `cvc link <SYMBOL> ...` | 将 Polymarket 或 Kalshi 合约关联到指定股票 |
| `cvc sync [SYMBOLS...]` | 批量刷新自选股（或指定代码）的缓存数据 |
| `cvc status` | 离线检查本地数据库路径、缓存统计及已配置的请求头/密钥 |
| `cvc mcp` | 为 AI 助手启动 stdio MCP 服务 |

### 客户端清单文件

以下每个清单文件都指向同一个本地 `cvc mcp` stdio 命令，仅用于满足各客户端约定的文件名和 Schema：

| 文件 | 适用客户端 |
|---|---|
| `.mcp.json` | Claude Code 项目级 MCP 自动发现 |
| `mcp.json` | Antigravity / agent-plugins.org（`$schema`）与 Cursor（`~/.cursor/mcp.json`） |
| `plugin.json` | Antigravity / agent-plugins.org 插件元数据 |
| `.claude-plugin/plugin.json` | Claude Code 插件注册表（`claude plugin add`） |
| `gemini-extension.json` | Gemini CLI 扩展（`gemini extensions link`） |

---

### 个股与宏观研究

#### `cvc analyze <SYMBOL>`
为一只美股生成事实档案：行情、估值倍数、分析师评级、EPS 预期修正、财报超预期记录、SEC XBRL 实际财务数据、维基百科关注度、新闻增速、ApeWisdom 散户讨论、FINRA 卖空量、SEC Form 4 内部人交易分类、关联预测市场、近期 SEC 公告、新闻头条，以及自上次扫描以来的变化。公告、头条和关联市场在 `--json` 输出中保留原始链接，文本模式下传入 `--urls` 时显示。注意：FINRA 数据衡量的是每日卖空成交占比，而非空头持仓（Short Interest）。

* `--refresh` — 绕过本地缓存，直接从上游拉取最新数据。
* `--urls` / `--no-urls` — 在文本输出中显示或隐藏来源 URL（默认隐藏）。
* `--json` — 输出结构化 JSON 报告（`cvc.ticker_dossier`）。

```bash
cvc analyze NVDA
cvc analyze NVDA --urls
cvc analyze NVDA --refresh
cvc analyze NVDA --json
```

#### `cvc scan`
以紧凑表格对所有已缓存的自选股进行筛选排序，展示触发的经验标记、维基百科/新闻/卖空分位数、90 天自主内部人买入、分析师买入评级占比以及滚动市盈率（Trailing P/E）。

* `--sort-by <METRIC>` — 排序方式（默认：`flag_count`；别名 `flag-count`）。还支持：`wiki_pct_desc`、`news_vel_desc`、`short_pct_desc`、`insider_buys_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`、`pe_asc`、`fcf_yield_desc`。
* `--limit <N>` — 最大返回行数，范围 1 到 100（默认：`25`）。
* `--diff` — 在扫描表格前输出本地每日快照的变动分诊（配合 `--json` 时输出 `{"scan": [...], "diff": [...]}`）。
* `--since <BASELINE>` — `--diff` 的对比基线：`last`（默认）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。需配合 `--diff` 使用。
* `--json` — 以 JSON 格式输出排序结果（启用 `--diff` 时输出 `{scan, diff}`）。

```bash
cvc scan
cvc scan --diff --since 7d
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by flag-count --json
```

#### `cvc diff <SYMBOL>`
完全离线、只读地将某只股票的最新每日快照与历史基线做对比（不发起网络请求），展示新增或消除的经验标记、最新 Form 4 / 10-Q / 10-K 公告，以及达到阈值的估值、内部人净额、关注度 z-score 与预测市场赔率变动（`actionable`、`minor` 或 `unchanged`）。

* `--since <BASELINE>` — 对比基线：`last`（默认）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。
* `--json` — 以 JSON 格式输出结构化快照对比报告。

```bash
cvc diff NVDA
cvc diff NVDA --since 7d
cvc diff NVDA --since 2026-01-01 --json
```

#### `cvc macro`
展示 Polymarket 和 Kalshi 上高成交量的美国宏观事件概率，并列呈现 CFTC 交易员持仓报告（COT）投机仓位（净合约数、占未平仓合约比例、4 周变化及 52 周分位数）、宏观头条（Google News 与 Seeking Alpha 市场新闻）以及宏观状态综述。如果配置了 `FRED_API_KEY`，还会展示 9 项涵盖利率、信用、通胀、就业、金融状况和流动性的指标及其近期变化与 52 周分位数；未配置密钥时会跳过 FRED 并给出非致命警告。

* `--refresh` — 强制拉取最新数据，不读取缓存。
* `--diff <WINDOW>` — 与先前的快照比较：`7d` 或 `30d`。
* `--section <SECTION>` — 仅显示一个部分：`odds`、`cot`、`fred`、`news` 或 `flags`。
* `--compact` — 仅显示 Regime/Divergence Banner 和极端信号。
* `--urls` / `--no-urls` — 在文本输出中显示或隐藏预测市场 URL（默认隐藏）。
* `--json` — 以 JSON 格式输出完整宏观报告。

```bash
cvc macro
cvc macro --refresh
cvc macro --json
```

---

### 自选股与预测市场

#### `cvc watch <add|remove|list>`
管理保存在本地 SQLite 数据库中的股票代码。

* `cvc watch add <SYMBOL> [--wiki-slug <SLUG>] [--json]` — 添加或更新股票。当公司名称在维基百科上有歧义时，可用 `--wiki-slug` 手动指定词条。
* `cvc watch remove <SYMBOL> [--yes] [--json]` — 永久删除该股票及其本地指标、散户讨论、EPS 预期快照、档案历史、市场关联和快照。交互式终端会要求确认；传入 `--yes` 可跳过确认，`--json` 模式下绝不弹出提示。
* `cvc watch list [--json]` — 列出所有已追踪的股票及其 SEC CIK 和维基百科词条。

```bash
cvc watch add ANT --wiki-slug Anthropic
cvc watch list
cvc watch remove ANT
cvc watch remove ANT --yes
```

#### `cvc search-markets <QUERY>`
搜索 Polymarket 和 Kalshi 上的实时预测市场，返回合约 ID、当前 `YES` 概率以及客观市场信号（24 小时成交量、24 小时概率变动、买卖价差过宽警告、距离收盘天数及省略的同事件合约数量），支持按事件去重、排序与筛选。

* `--venue <VENUE>` — 按平台筛选：`all`、`polymarket` 或 `kalshi`（默认：`all`）。
* `--limit <N>` — 最大结果数，范围 1 到 30（默认：`10`）。
* `--sort <FIELD>` — 排序字段：`volume`（默认）、`volume-24h`、`price-change-24h` 或 `close-time`。
* `--max-per-event <N>` — 每个事件最多显示的合约数，至少为 1（默认：`1`）。
* `--extreme <PROBABILITY>` — 仅保留距离 `0` 或 `1` 在该阈值内的概率（`0`–`0.5`）。
* `--min-move-24h <PROBABILITY>` — 24 小时概率绝对变动的最小值（例如 `0.05`）。
* `--max-days <DAYS>` — 距离合约结算的最大天数。
* `--min-volume <AMOUNT>` — 历史累计成交量下限。
* `--min-volume-24h <AMOUNT>` — 24 小时成交量下限。
* `--max-spread <PROBABILITY>` — YES 盘口买卖价差上限（`0`–`1`，例如 `0.05`）。
* `--no-cache` — 绕过搜索结果缓存（24 小时排序默认 60 秒 TTL，其余 10 分钟）。
* `--urls` / `--no-urls` — 在文本输出中显示或隐藏市场 URL（默认隐藏）。
* `--json` — 以 JSON 格式输出市场列表及数据源警告。

```bash
cvc search-markets "Fed"
cvc search-markets "Nvidia" --venue polymarket --limit 5
cvc search-markets "Fed rate cut" --sort price-change-24h --min-volume-24h 5000 --max-spread 0.05
```

#### `cvc link <SYMBOL> <CONTRACT_ID>`
将 Polymarket 或 Kalshi 合约关联到某只股票，使其出现在后续的 `cvc analyze` 报告中。平台与市场标题会根据 `<CONTRACT_ID>` 自动解析，并在保存前先拉取一次初始报价；若拉取失败则不会保存，你可以直接重试 `cvc link`。一旦保存成功，后续刷新失败也不会破坏关联关系或已缓存的快照——运行 `cvc analyze <SYMBOL> --refresh` 即可重试。

* `--relation <RELATION>` — 合约与该股票的关联方向：`bullish`（看多）、`bearish`（看空）或 `macro`（宏观，默认）。
* `--json` — 输出 `link`、`initial_snapshot` 和 `source_errors`。

```bash
cvc link NVDA <CONTRACT_ID> --relation bullish
```

---

### 维护与集成

#### `cvc sync [SYMBOLS...]`
批量刷新所有自选股（或仅限你指定的股票）的缓存数据，并记录当日快照（含关联预测市场报价），非常适合配合每日 cron 或定时任务为 `cvc diff` 与 `cvc scan --diff` 积累历史基线。注意：传入尚未追踪的股票代码会将其永久加入自选股；如果只是临时刷新一次，事后请运行 `cvc watch remove <SYMBOL>`。

* `[SYMBOLS...]` — 可选，指定要同步的股票代码列表（省略则同步整个自选股列表）。
* `--json` — 以 JSON 格式输出同步摘要。

人类可读输出会清晰区分“完全成功”与“带有数据源警告的更新”，发生非致命拉取失败时也会保留原有缓存。`cvc sync` 遵循缓存 TTL；如需强制绕过缓存，请使用 `analyze --refresh` 或 `macro --refresh`。它还会清理过期的 HTTP 缓存条目和超过 120 天的 EPS 预期快照。

```bash
cvc sync
cvc sync NVDA AAPL MSFT
cvc sync --json
```

#### `cvc status`
打印本地 SQLite 数据库路径、已追踪股票数、有效/总缓存条目数、是否已配置自定义 SEC/维基百科 User-Agent，以及哪些可选数据源处于启用状态。全程**完全离线、不发起任何网络请求**——只检查本地存储与配置，不测试上游连通性。

* `--json` — 以 JSON 格式输出状态详情。

```bash
cvc status
cvc status --json
```

#### `cvc mcp`
以 `stdio` 模式启动 Model Context Protocol (MCP) 服务供 AI 助手调用。日志输出到 `stderr`（通过 `CVC_LOG` 控制，默认 `warn`），确保 `stdout` 保持纯净的 JSON-RPC 通信。

```bash
cvc mcp
```

---

<details>
<summary><strong>开发者参考：架构与 Schema 概览</strong></summary>

![Crowd vs. Cash architecture](cvc_architecture.png)

* **单一确定性 Rust 二进制文件（`cvc`）：** 同时作为 CLI（`clap`）和 stdio MCP 服务端（`rmcp`，提供 9 个工具，包含 `get_ticker_diff` 与 `get_watchlist_diff`，日志走 `stderr`）。
* **本地 SQLite WAL 数据库：** 位于 `~/.crowd-vs-cash/data.db`，采用 `STRICT` 表、带 TTL 的 HTTP 缓存（包含 FINRA 节假日负缓存）、Finnhub API 配额账本，以及基于内容哈希的每日快照表 `ticker_snapshots`（支撑 `changes_since_last_scan`、`cvc diff` 与 `cvc scan --diff`）。
* **对 LLM 友好的 Schema（`cvc.ticker_dossier`）：** 每个字段均带有 `#[schemars(description = ...)]` 说明；统一 `0..100` 标度且受样本量保护的可空分位数；估值倍数与 5 年分位数；90 天去重新闻增速；ApeWisdom 散户讨论；经发行人校验的 Form 4 分类（独立拆出 `10%-owner` 与 `10b5-1`）；列式 `CompactTable` 数组（`columns` + `rows`）；以及末尾去除 HTML 和 URL、带 `H#` 编号的 `untrusted_text` 区块。
* **Agent 指导文件：** `skills/expectations-audit/SKILL.md`（个股与自选股预期审计工作流）、`skills/macro-regime/SKILL.md`（美国宏观状态诊断工作流）与 `rules/AGENTS.md`（数据完整性护栏与 `docs/YYYY-MM-DD/<report-slug>.md` Markdown 报告落盘规范）。

</details>