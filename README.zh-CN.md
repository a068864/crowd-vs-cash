# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <b>简体中文</b> | <a href="README.zh-TW.md">繁體中文</a>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**直接在你的 AI 助手中，对比市场炒作情绪与真金白银的持仓动向。**

当所有人都对某只股票狂热（或恐慌）时，你很难判断利好/利空是否已经充分定价，也很难看清内部人士和专业交易员是否在悄悄反向操作。**Crowd vs. Cash** 从官方监管文件、交易市场和新闻源拉取免费的公开数据，整合为一份清晰的研究报告，让你的 AI 助手（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）为你提供有据可依的“情绪 vs. 现实”交叉核验。

* **无需付费订阅：** 核心数据源 100% 免费，无需任何 API 密钥。
* **拒绝黑箱“买入/卖出”评分：** 只提供真实数据、通俗易懂的数据质量警告，绝不编造主观评级。
* **本地化与隐私保护：** 所有数据均保存在你本机的单个数据库文件中。

> **免责声明：** Crowd vs. Cash 仅作为研究工具使用，不构成任何投资建议。

---

## 你可以向 AI 助手提问什么？

安装完成后，直接用自然语言提问即可：

* *“帮我对 **NVDA** 做一次逆向扫描——在新闻铺天盖地的时候，公司内部人士是在买入还是卖出？”*
* *“扫描我的自选股列表，看看哪些股票出现了异常关注度或内部人士买入。”*
* *“目前美国市场对美联储、通胀和经济衰退的宏观情绪如何？”*

---

## 核心监测维度（通俗说明）

对于任意美股，`cvc` 会将客观事实整理为五个清晰的维度：

1. **公众关注度：** 统计该公司维基百科页面的访问量并与过去 90 天进行对比（内置自动过滤机制，排除非金融事件引发的流量异常）。
2. **新闻、传播速度与社区讨论：** 聚合近期头条新闻（Yahoo Finance、Google News、Finnhub 及可选的 Seeking Alpha），结合去重后的 90 天新闻传播速度（`log-MAD z`、泊松尾部概率、催化剂分类）以及 Reddit/4chan 提及热度排名（ApeWisdom），并经过清洗处理，方便 AI 识别狂热、恐慌或反讽情绪。
3. **公司内部人士交易（SEC Form 4）：** 追踪高管和董事用自有资金进行的交易——自动区分为**自主公开市场买入**、**常规预设交易计划（`10b5-1`）卖出**以及**其他卖出**，并标记是否存在多名内部人士集中同步交易（集群行为）。
4. **做空活动（FINRA）：** 将每日场外做空成交量与该股票过去 90 天的历史数据进行对比。
5. **真金白银的预测市场：** 获取 **Polymarket** 和 **Kalshi** 上与个股或宏观主题关联事件的实时赔率及周度变化。

此外，`cvc` 还会直接从 SEC 官方文件提取**公司营收与每股收益（EPS）**以及近期**重大 SEC 公告**（`8-K`、激进投资者 `13D`），并通过 `cvc macro` 整合**美国宏观共识**，将 Polymarket/Kalshi 的美联储/衰退/通胀赔率与 **CFTC COT** 期货持仓数据（标普 500、10 年期美债、黄金、原油）结合分析。

### 内置数据安全检查

你无需猜测某项指标是否可靠。每个数据模块都会附带一个清晰的状态标签：

* **`ok`** — 历史数据充足且干净，可供正常解读。
* **`thin`** — 历史数据过少（例如刚上市的新股）；此时会隐藏分位数以免误导判断。
* **`suspect`** — 数据存在异常（例如维基百科链接失效或 IPO 当日的内部人士卖出）；系统会明确说明原因。
* **`missing`** — 数据不可用或未配置（例如未能解析 SEC CIK，或尚未关联预测市场合约）。

当你日后再次查询同一只股票时，`cvc` 会自动高亮显示**自上次扫描以来的变化**。

---

## 快速开始（3 步完成）

### 第 1 步：安装 `cvc`

请先确保你的电脑已安装 [Rust (`cargo`)](https://rustup.rs/)，然后运行安装脚本：

**Windows (PowerShell):**
```powershell
.\scripts\install.ps1
```

**macOS / Linux:**
```bash
./scripts/install.sh
```

> **Windows 提示：** 如果安装脚本提示缺少 C 编译器，请安装 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)，或安装 MinGW + `rustup toolchain install stable-x86_64-pc-windows-gnu`，然后运行 `cargo +stable-x86_64-pc-windows-gnu install --path .`。

### 第 2 步：填写联系邮箱（免费，SEC / 维基百科接口必需）

安装脚本会在 `~/.crowd-vs-cash/.env` 生成配置文件。用任意文本编辑器打开该文件，将示例邮箱替换为你自己的邮箱（SEC 和维基百科要求免费公开访问时在请求头中附带联系邮箱）：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 可选（在 https://finnhub.io/register 免费注册）：
# 启用后可获取实时股价、华尔街分析师评级以及财报日期/超预期数据。
# FINNHUB_API_KEY=""

# 可选 RSS 订阅源：
# CVC_ENABLE_SEEKING_ALPHA=1
```

### 第 3 步：立即体验

在终端中运行快速检查，或直接在你的 AI 助手中开始使用：

```powershell
cvc status              # 检查本地配置是否正常
cvc analyze NVDA        # 获取英伟达的完整纯文本研究报告
cvc watch add AAPL      # 将股票添加到个人自选股列表
cvc scan                # 按异常活动对自选股进行排序
cvc macro               # 查看美联储 / 经济衰退 / 通胀预测赔率
```

---

## 连接到你的 AI 助手

安装脚本会自动为 **Antigravity** 注册插件。其他 AI 工具的接入方式如下：

| AI 工具 | 配置命令 / 方式 |
|---|---|
| **Antigravity** | 安装脚本自动完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 将 `mcp.json` 中的配置项复制到 `~/.cursor/mcp.json` |

---

## CLI 命令参考

以下所有命令均可直接在终端中运行。大多数数据命令均支持 `--json` 参数以输出结构化数据。

### 命令概览

| 命令 | 用途 |
|---|---|
| `cvc analyze <SYMBOL>` | 获取并展示单只美股的完整逆向研究档案 |
| `cvc scan` | 按指定客观指标对所有已缓存的自选股进行排序 |
| `cvc macro` | 查看美国宏观预测市场赔率、CFTC COT 持仓及宏观新闻 |
| `cvc watch <add\|remove\|list>` | 管理本地 SQLite 数据库中的自选股列表 |
| `cvc search-markets <QUERY>` | 搜索 Polymarket 和 Kalshi 上的实时预测市场 |
| `cvc link <SYMBOL> ...` | 将 Polymarket 或 Kalshi 合约关联到指定股票 |
| `cvc sync [SYMBOLS...]` | 批量刷新自选股（或指定股票代码）的本地缓存数据 |
| `cvc status` | 离线查看本地数据库文件名、缓存统计及已配置的请求头/密钥 |
| `cvc mcp` | 启动供 AI 助手调用的 stdio MCP 服务器 |

### 客户端清单文件

以下清单文件均指向同一个本地 `cvc mcp` stdio 命令，仅用于适配各自客户端生态所需的文件名与 Schema：

| 文件 | 适用客户端 |
|---|---|
| `.mcp.json` | Claude Code 项目级 MCP 自动发现 |
| `mcp.json` | Antigravity / agent-plugins.org（`$schema`）及 Cursor（`~/.cursor/mcp.json`） |
| `plugin.json` | Antigravity / agent-plugins.org 插件元数据 |
| `.claude-plugin/plugin.json` | Claude Code 插件注册表（`claude plugin add`） |
| `gemini-extension.json` | Gemini CLI 扩展（`gemini extensions link`） |

---

### 个股与宏观研究

#### `cvc analyze <SYMBOL>`
为指定美股生成完整的客观事实档案——包含实时报价、估值倍数、分析师评级、EPS 预期修正、财报超预期表现、SEC XBRL 财务实绩、维基百科关注度、新闻传播速度、ApeWisdom 散户讨论度、FINRA 做空成交量、SEC Form 4 内部人士交易分类、已关联或候选的预测市场、近期 SEC 公告、新闻头条以及自上次扫描以来的变化。

* `--refresh` — 绕过本地缓存，直接从上游数据源拉取最新数据。
* `--json` — 输出完整的结构化 JSON 报告（`cvc.ticker_dossier`）。

```bash
cvc analyze NVDA
cvc analyze NVDA --refresh --json
```

#### `cvc scan`
以紧凑表格的形式对所有已缓存的自选股进行筛选排序，展示触发的经验信号数量、维基百科/新闻/做空分位数、90 天内部人士自主买入次数、分析师买入评级占比以及滚动市盈率（Trailing P/E）。

* `--sort-by <METRIC>` — 排序依据（默认：`flag_count`）。同时支持：`wiki_pct_desc`、`news_vel_desc`、`short_pct_desc`、`insider_buys_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`、`pe_asc`、`fcf_yield_desc`。
* `--limit <N>` — 最多显示的行数（默认：`25`）。
* `--json` — 以 JSON 格式输出排序结果。

```bash
cvc scan
cvc scan --sort-by insider_buys_desc --limit 10
```

#### `cvc macro`
展示 Polymarket 和 Kalshi 当前的美国宏观事件概率，以及 CFTC 交易商持仓报告（COT）的投机性持仓数据（净合约数、未平仓合约占比、4 周变化及 52 周分位数）。

* `--refresh` — 强制拉取最新数据，不读取缓存。
* `--json` — 以 JSON 格式输出完整的宏观报告。

```bash
cvc macro
cvc macro --refresh
```

---

### 自选股与预测市场

#### `cvc watch <add|remove|list>`
管理保存在本地 SQLite 数据库中的自选股列表。

* `cvc watch add <SYMBOL> [--wiki-slug <SLUG>]` — 添加或更新股票。如果公司名称存在歧义，可使用 `--wiki-slug` 手动指定维基百科页面标识。
* `cvc watch remove <SYMBOL>` — 从自选股列表中移除股票。
* `cvc watch list [--json]` — 列出所有追踪中的股票及其 SEC CIK 和维基百科页面标识。

```bash
cvc watch add ANT --wiki-slug Anthropic
cvc watch list
cvc watch remove ANT
```

#### `cvc search-markets <QUERY>`
在 Polymarket 和 Kalshi 中搜索实时预测市场，获取合约 ID 及当前的 `YES` 概率。

* `--venue <VENUE>` — 按平台筛选（默认：`all`；可选 `polymarket`、`kalshi`）。
* `--limit <N>` — 最多返回的结果数（默认：`10`）。
* `--json` — 以 JSON 格式输出市场列表及数据源警告信息。

```bash
cvc search-markets "Fed"
cvc search-markets "Nvidia" --venue polymarket --limit 5
```

#### `cvc link <SYMBOL> <VENUE> <EXTERNAL_ID> <TITLE>`
将 Polymarket 或 Kalshi 合约关联到指定股票，使其出现在后续的 `cvc analyze` 报告中，并立即记录初始赔率快照。

* `--relation <RELATION>` — 合约与股票的关联方向（默认：`macro`；可选 `bullish`、`bearish`、`macro`）。

```bash
cvc link NVDA polymarket <ID> "<Title>" --relation bullish
```

---

### 维护与集成

#### `cvc sync [SYMBOLS...]`

传入尚未在自选股中的股票代码会将其永久加入自选股列表。如果仅需临时刷新，请在同步后执行 `cvc watch remove <SYMBOL>`。
批量刷新所有自选股（或指定股票代码）的本地缓存数据，非常适合搭配 cron 定时任务或计划更新使用。

* `[SYMBOLS...]` — 可选的股票代码列表（留空则同步整个自选股列表）。
* `--json` — 以 JSON 格式输出同步摘要。

```bash
cvc sync
cvc sync NVDA AAPL MSFT
```

#### `cvc status`
输出本地 SQLite 数据库文件名、追踪股票数量、有效/总缓存条目数、是否已配置自定义 SEC/维基百科 User-Agent，以及当前启用的可选数据源。此命令**不发起任何网络请求**。

* `--json` — 以 JSON 格式输出状态详情。

```bash
cvc status
```

#### `cvc mcp`
以 Model Context Protocol (MCP) 服务器模式通过 `stdio` 运行 `cvc`，供 AI 助手调用。日志始终输出至 `stderr`（可通过环境变量 `CVC_LOG` 控制级别，默认为 `warn`），确保 `stdout` 保持纯净的 JSON-RPC 通信。

```bash
cvc mcp
```

---

<details>
<summary><strong>开发者参考：架构与 Schema 概览</strong></summary>

* **单一确定性 Rust 二进制文件（`cvc`）：** 同时作为 CLI 工具（`clap`）和 stdio MCP 服务器（`rmcp`，提供 7 个工具，日志输出至 `stderr`）。
* **本地 SQLite WAL 数据库**（`~/.crowd-vs-cash/data.db`）：采用 `STRICT` 表结构，内置带 TTL 的 HTTP 缓存（包含 FINRA 节假日负缓存）、Finnhub API 配额账本，以及用于纵向差异对比（`changes_since_last_scan`）的 `dossier_snapshots` 表。
* **面向 LLM 优化的 Schema（`cvc.ticker_dossier`）：** 每个字段均带有 `#[schemars(description = ...)]` 说明，统一 `0..100` 区间且带样本量保护的可空分位数、估值倍数及 5 年分位数、90 天去重新闻传播速度、ApeWisdom 散户讨论度、经发行人核验的 Form 4 交易分类（分离 `10%-owner` 与 `10b5-1`）、列式 `CompactTable` 数组（`columns` + `rows`），以及末尾剥离了 HTML 与 URL 并带有 `H#` 编号的 `untrusted_text` 文本块。
* **Agent 指导文件：** `skills/contrarian-scan/SKILL.md`（分析工作流）与 `rules/AGENTS.md`（数据完整性护栏）。

</details>