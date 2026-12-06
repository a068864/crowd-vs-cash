# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <b>简体中文</b> | <a href="README.zh-TW.md">繁體中文</a>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**在你的 AI 助手里，直接把市场炒作与真金白银的仓位摆在一起看。**

当所有人都在为一只股票狂热（或恐慌）时，很难判断故事是不是已经充分定价，还是说公司内部人和交易员正在悄悄反向操作。**Crowd vs. Cash** 从官方披露文件、交易场所和新闻源抓取免费公开数据，整理成一份干净的报告，让你的 AI 助手（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）帮你做一次脚踏实地的“情绪 vs. 现实”核查。

* **无需付费订阅：** 核心数据源 100% 免费，不需要任何 API Key。
* **没有黑箱“买卖评分”：** 只提供真实数据、通俗易懂的数据质量提示，绝不编造评级。
* **本地私密运行：** 所有数据都保存在你电脑上的单个数据库文件中。

> **免责声明：** Crowd vs. Cash 是研究工具，不构成任何投资建议。

---

## 你可以怎么问 AI 助手？

安装完成后，直接用自然语言提问即可：

* *“帮我反向扫描一下 **NVDA** —— 最近新闻这么热，公司内部人是在买还是在卖？”*
* *“扫描我的自选股，看看哪些股票出现了异常关注度或内部人买入。”*
* *“目前美国宏观市场对美联储、通胀和衰退的情绪怎么样？”*

---

## 它会检查什么（大白话版）

对于任意一只美股，`cvc` 会把事实归纳为五个维度：

1. **公众关注度：** 将该公司的维基百科浏览量与过去 90 天的基线对比，并自动过滤非金融类突发事件带来的噪音。
2. **新闻热度、增速与社区讨论：** 汇总近期新闻标题（Yahoo Finance、Google News、Finnhub，可选 Seeking Alpha）、去重后的 90 天新闻增速（`log-MAD z`、泊松尾部、催化剂分类）以及 Reddit/4chan 提及排名（ApeWisdom），清洗文本以帮助 AI 识别炒作、恐慌或反讽。
3. **公司内部人交易（SEC Form 4）：** 高管和董事如何用自己的真金白银下注——自动区分为**自主公开市场买入**、**预先排期（`10b5-1`）卖出**和**其他卖出**，并在多位内部人集中行动时给出标记。
4. **做空活动（FINRA）：** 每日场外做空成交量占比，并与该股自身 90 天历史数据对比。
5. **真金白银的预测市场：** 来自 **Polymarket** 和 **Kalshi** 的实时赔率与周度变化，覆盖你关联到个股或宏观主题的预测事件。

此外，它还会直接从 SEC 官方文件提取**营收与 EPS** 以及近期**重大公告**（`8-K`、激进投资者 `13D`）。在宏观层面，`cvc macro` 将 Polymarket/Kalshi 上关于美联储、衰退和通胀的赔率与 **CFTC COT** 期货持仓（标普 500、10 年期美债、黄金、原油）结合展示。

### 内置数据安全检查

你不需要自己猜某个数字靠不靠谱。每个板块都带有清晰的状态标记：

* **`ok`** — 历史数据充足、质量干净，可以直接解读。
* **`thin`** — 历史样本太少（例如刚上市的新股）；分位数会被隐藏，避免误导。
* **`suspect`** — 数据看起来有异常（例如维基百科词条匹配错误或 IPO 当日的内部人减持）；系统会说明具体原因。
* **`missing`** — 数据不可用或未配置（例如未解析到 SEC CIK，或尚未关联预测市场）。

以后再次查看同一只股票时，`cvc` 会自动高亮显示**自上次扫描以来的变化**。

---

## 快速配置（3 步）

### 第 1 步：安装 `cvc`

确保电脑已安装 [Rust (`cargo`)](https://rustup.rs/)，然后运行安装脚本：

**Windows (PowerShell)：**
```powershell
.\scripts\install.ps1
```

**macOS / Linux：**
```bash
./scripts/install.sh
```

> **Windows 提示：** 如果安装过程提示缺少 C 编译器，请安装 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)，或者安装 MinGW 并运行 `rustup toolchain install stable-x86_64-pc-windows-gnu`，随后执行 `cargo +stable-x86_64-pc-windows-gnu install --path .`。

### 第 2 步：填写联系邮箱（免费，SEC / 维基百科强制要求）

安装脚本会在 `~/.crowd-vs-cash/.env` 生成配置文件。用任意文本编辑器打开它，将示例邮箱替换为你的真实邮箱——SEC 和维基百科要求在 User-Agent 请求头中包含联系邮箱，才能免费访问公开接口：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 可选（在 https://finnhub.io/register 免费注册）：
# 增加实时股价、华尔街分析师评级，以及财报日期/业绩超预期数据。
# FINNHUB_API_KEY=""

# 可选开启的 RSS 订阅源：
# CVC_ENABLE_SEEKING_ALPHA=1
```

### 第 3 步：开始体验

在终端里跑几个命令试试，或者直接切回你的 AI 助手：

```powershell
cvc status              # 确认本地配置正常
cvc analyze NVDA        # 获取英伟达的完整纯文本分析报告
cvc watch add AAPL      # 将股票加入个人自选列表
cvc scan                # 按异常活跃度对自选股排序
cvc macro               # 查看美国美联储 / 衰退 / 通胀赔率
```

---

## 接入你的 AI 助手

安装脚本会自动为 **Antigravity** 注册插件。其他 AI 工具的接入方式如下：

| AI 工具 | 配置命令 |
|---|---|
| **Antigravity** | 安装脚本自动完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 将 `mcp.json` 中的条目复制到 `~/.cursor/mcp.json` |

---

## CLI 命令参考

以下所有命令均可直接在终端运行。研究类命令默认输出易读的纯文本；加上 `--json` 即可输出结构化 JSON。

为了兼容脚本管道，当 stdout 被重定向时，`link`、`watch add` 和 `watch remove` 会输出 JSON；在交互式终端中默认输出人类可读文本，除非显式传入 `--json`。设置 `NO_COLOR=1` 可关闭颜色输出。CLI 报错会附带恢复指引；设置 `CVC_LOG=debug` 可查看技术诊断日志。

### 命令总览

| 命令 | 用途 |
|---|---|
| `cvc analyze <SYMBOL>` | 获取并展示单只美股的完整反向研究档案 |
| `cvc scan` | 按客观指标对所有已缓存的自选股进行排序 |
| `cvc macro` | 查看美国宏观预测市场赔率、CFTC COT 持仓及宏观新闻 |
| `cvc watch <add\|remove\|list>` | 管理本地 SQLite 自选股列表 |
| `cvc search-markets <QUERY>` | 搜索 Polymarket 和 Kalshi 上的实时预测市场 |
| `cvc link <SYMBOL> ...` | 将 Polymarket 或 Kalshi 合约关联到指定股票 |
| `cvc sync [SYMBOLS...]` | 批量刷新自选股（或指定代码）的缓存数据 |
| `cvc status` | 离线检查本地数据库路径、缓存统计及已配置的请求头/密钥 |
| `cvc mcp` | 启动面向 AI 助手的 stdio MCP 服务器 |

### 客户端清单文件

以下清单文件全部指向同一个本地 `cvc mcp` stdio 命令，仅用于满足各客户端生态的文件名与 Schema 要求：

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
为单只美股生成完整的事实档案：报价、估值倍数、分析师评级、EPS 预期修正、财报超预期记录、SEC XBRL 实际财报数据、维基百科关注度、新闻增速、ApeWisdom 散户讨论度、FINRA 做空成交量、SEC Form 4 内部人交易分类、已关联或候选预测市场、近期 SEC 公告、新闻标题，以及自上次扫描以来的变化。公告、新闻和已关联预测市场均在可用时附带原始来源链接。注意：FINRA 数据衡量的是每日做空成交量占比，而非空头持仓（short interest）。

* `--refresh` — 绕过本地缓存，直接从上游数据源拉取最新数据。
* `--json` — 输出结构化 JSON 报告（`cvc.ticker_dossier`）。

```bash
cvc analyze NVDA
cvc analyze NVDA --refresh
cvc analyze NVDA --json
```

#### `cvc scan`
以紧凑表格汇总所有已缓存的自选股，展示触发的经验标记、维基百科/新闻/做空分位数、90 天自主内部人买入笔数、分析师买入评级占比及滚动市盈率（TTM P/E）。

* `--sort-by <METRIC>` — 排序指标（默认：`flag_count`；别名 `flag-count`）。还支持：`wiki_pct_desc`、`news_vel_desc`、`short_pct_desc`、`insider_buys_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`、`pe_asc`、`fcf_yield_desc`。
* `--limit <N>` — 最大返回行数，范围 1 到 100（默认：`25`）。
* `--json` — 以 JSON 格式输出排序结果。

```bash
cvc scan
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by flag-count --json
```

#### `cvc macro`
展示 Polymarket 和 Kalshi 上当前的美国宏观事件概率，并附带 CFTC 交易员持仓报告（COT）的投机持仓数据（净合约数、未平仓合约占比、4 周变化及 52 周分位数）。

* `--refresh` — 强制拉取最新数据，不读取缓存。
* `--json` — 以 JSON 格式输出完整宏观报告。

```bash
cvc macro
cvc macro --refresh
cvc macro --json
```

---

### 自选股与预测市场

#### `cvc watch <add|remove|list>`
管理保存在本地 SQLite 数据库中的自选股代码。

* `cvc watch add <SYMBOL> [--wiki-slug <SLUG>] [--json]` — 添加或更新股票代码。如果公司维基百科词条存在歧义，可用 `--wiki-slug` 手动指定词条名称。
* `cvc watch remove <SYMBOL> [--yes] [--json]` — 永久删除股票及其本地指标、历史档案、市场关联和快照。交互式终端会要求确认；传入 `--yes` 可跳过确认，传入 `--json` 不会弹窗提示。
* `cvc watch list [--json]` — 列出所有跟踪中的股票代码及其 SEC CIK 和维基百科词条名。

```bash
cvc watch add ANT --wiki-slug Anthropic
cvc watch list
cvc watch remove ANT
cvc watch remove ANT --yes
```

#### `cvc search-markets <QUERY>`
搜索 Polymarket 和 Kalshi 上的实时预测市场，查找合约 ID 及当前 `YES` 概率。

* `--venue <VENUE>` — 按平台筛选：`all`、`polymarket` 或 `kalshi`（默认：`all`）。
* `--limit <N>` — 最大结果数，范围 1 到 30（默认：`10`）。
* `--json` — 以 JSON 格式输出市场列表及数据源警告。

```bash
cvc search-markets "Fed"
cvc search-markets "Nvidia" --venue polymarket --limit 5
```

#### `cvc link <SYMBOL> <VENUE> <EXTERNAL_ID> <TITLE>`
将 Polymarket 或 Kalshi 合约关联到指定股票，使其出现在后续的 `cvc analyze` 报告中。保存前会先拉取一次初始报价；若拉取失败，则不会保存关联，可重新运行 `cvc link`。保存成功后，如果日后刷新失败，系统会保留该关联及已缓存的快照，届时可运行 `cvc analyze <SYMBOL> --refresh` 重试。

* `--relation <RELATION>` — 合约与股票的关系：`bullish`、`bearish` 或 `macro`（默认：`macro`）。
* `--json` — 输出 `link`、`initial_snapshot` 和 `source_errors`。

```bash
cvc link NVDA polymarket <ID> "<Title>" --relation bullish
```

---

### 维护与集成

#### `cvc sync [SYMBOLS...]`
批量刷新所有自选股（或你指定的股票代码）的缓存数据，适合配合 cron 或定时任务使用。注意：传入尚未跟踪的股票代码会将其永久加入自选股列表；如果只是想临时刷新一次，事后请运行 `cvc watch remove <SYMBOL>`。

* `[SYMBOLS...]` — 可选的股票代码列表（省略则同步整个自选股列表）。
* `--json` — 以 JSON 格式输出同步摘要。

人类可读输出会清晰区分“完全成功”与“包含数据源警告”的更新；遇到非致命数据源错误时，系统会保留既有缓存值。`cvc sync` 会遵循缓存 TTL；如需强制绕过缓存，请使用 `analyze --refresh` 或 `macro --refresh`。

```bash
cvc sync
cvc sync NVDA AAPL MSFT
cvc sync --json
```

#### `cvc status`
打印本地 SQLite 数据库路径、跟踪股票数量、有效/总计缓存条目数、是否已设置自定义 SEC/维基百科 User-Agent，以及哪些可选数据源已启用。完全离线运行，**不发起任何网络请求**。

* `--json` — 以 JSON 格式输出状态详情。

```bash
cvc status
cvc status --json
```

#### `cvc mcp`
通过 `stdio` 将 `cvc` 作为 Model Context Protocol (MCP) 服务器运行，供 AI 助手调用。日志固定输出到 `stderr`（通过 `CVC_LOG` 环境变量控制，默认为 `warn`），确保 `stdout` 保持纯净的 JSON-RPC 通信。

```bash
cvc mcp
```

---

<details>
<summary><strong>开发者指南：架构与 Schema 概览</strong></summary>

* **单一确定性 Rust 二进制文件（`cvc`）：** 同时作为 CLI（`clap`）和 stdio MCP 服务器（`rmcp`，7 个工具，日志输出至 `stderr`）。
* **本地 SQLite WAL 数据库（`~/.crowd-vs-cash/data.db`）：** 使用 `STRICT` 表结构、TTL HTTP 缓存（包含 FINRA 节假日负缓存）、Finnhub API 配额账本，以及用于纵向对比（`changes_since_last_scan`）的 `dossier_snapshots`。
* **面向 LLM 优化的 Schema（`cvc.ticker_dossier`）：** 每个字段均带有 `#[schemars(description = ...)]` 描述、统一 `0..100` 尺度且带样本量保护的可空分位数、估值倍数及 5 年分位数、90 天去重新闻增速、ApeWisdom 散户讨论度、经发行人校验的 Form 4 分类（区分 `10%-owner` 与 `10b5-1`）、列式 `CompactTable` 数组（`columns` + `rows`），以及末尾剥离了 HTML 和 URL、带 `H#` 编号的 `untrusted_text` 区块。
* **Agent 指导文件：** `skills/contrarian-scan/SKILL.md`（分析工作流）与 `rules/AGENTS.md`（数据完整性护栏）。

</details>