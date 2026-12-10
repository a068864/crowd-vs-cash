# Crowd vs. Cash (`cvc`)

<p align="center">
  <a href="README.md">English</a> | <b>简体中文</b> | <a href="README.zh-TW.md">繁體中文</a>
</p>

![Crowd vs. Cash banner](cvc_banner.jpg)

**直接在你的 AI 助手里，用真金白银的持仓和 SEC 财报排雷去核验市场叙事。**

当一只股票铺天盖地都是新闻时，最难判断的不是故事本身，而是**当前股价已经计入了多少预期**，以及**真正押上真金白银的人在做什么**。**Crowd vs. Cash** 把 SEC 官方财报、预测市场、期货持仓和新闻源的免费公开数据拉取到你的本地电脑，按确定性的财务排雷与持仓规则算清底账，交给你的 AI 助手（Antigravity、Claude Code、Gemini CLI、Codex 或 Cursor）生成一份每项数据都有出处的研究档案。

* **零付费数据订阅：** 核心数据源（SEC EDGAR、FINRA、CFTC、美国财政部、Polymarket、Kalshi、维基百科、主流财经新闻源）100% 免费，无需任何 API Key。
* **拒绝黑箱“买卖评分”：** 真金白银的硬持仓与软性的舆论热度严格分开。只给真实数字、40 项规则透明的经验标记、大白话的数据质量提示，绝不编造综合评级。
* **本地私密、极速离线：** 你的自选股和历史数据完全保存在自己电脑上。同步完成后，日常筛选、财报措辞对比和个股深度分析全部离线秒开。

> **注意：** Crowd vs. Cash 是实证投研工具，不构成投资建议。

---

## 你可以怎么问你的 AI 助手？

装好之后，直接像问买方研究员一样提问：

* *“帮我对 **NVDA** 做一次预期审计——现在的估值隐含了未来十年多少自由现金流增长？新闻最热的时候，高管在公开市场是买还是卖？”*
* *“扫一下我的自选股，找找有哪些账面干净但无人问津的冷门股，或者散户扎堆但出现股权激励稀释和年报风险措辞硬化的价值陷阱。”*
* *“梳理一下当前的美国宏观状态：预测市场的降息赔率，跟 CFTC 期货头寸、萨姆规则就业指标和美联储净流动性对得上吗？”*

---

## 它到底查什么

针对任意一只美股，`cvc` 会把**市场嘴上在聊什么**和**资金与账面真实发生了什么**拆开对照：

1. **财务排雷与隐含预期（SEC XBRL 与 10-K/10-Q 措辞对比）：**
   * **盈利质量与现金流成色：** Sloan 应计利润率、Beneish M-Score 财务操纵检验、Piotroski F-Score（9 项基本面健康度）、营运资本背离（应收账款或存货增速异常跑赢营收/成本），以及 ROIC 与增量投资回报率（ROIIC）。
   * **资本配置与资产负债表隐患：** 股权激励（SBC）对经营现金流的吞噬比例、5 年股本稀释速度与“回购幻象”（表面大额回购，实则被更猛烈的股权激励发新股抵消）、自由现金流未覆盖分红，以及债务再融资悬崖。
   * **按行业自动门控：** 根据 SIC 行业代码自动识别银行/保险与 REITs，绝不把一般工商企业的自由现金流或 Beneish 公式硬套在金融股和房地产信托账面上。
   * **逆向 DCF 与年报风险措辞硬化：** 反推当前股价隐含的 10 年增长门槛（按 10% 与 12% 要求回报率测算），并逐段比对前后两期 10-K/10-Q 风险章节，捕捉“措辞硬化”——即套话里的*“可能面临（may/could）”*悄悄改成*“已经发生（has/experienced）”*。
2. **高管真金白银的动作（SEC Form 4）：** 严格区分高管与董事的**自主公开市场买入**、**预先排期的 `10b5-1` 计划卖出**、期权行权/抵税交易以及 `10%` 大股东变动，并在 90 天内多名内部人同步买卖时触发集群警报。
3. **卖空交投热度（FINRA）：** 将场外卖空成交占比与该股自身的历史基线做对比（至少满 20 个交易日才输出前/后 10% 的极端分位标记）。
4. **真金白银的事件赔率（Polymarket 与 Kalshi）：** 获取你关联到个股或宏观催化剂的实时合约概率、盘口买卖价差警告以及单周赔率异动。
5. **公众与散户热度（维基百科、新闻增速与 ApeWisdom）：** 对比 7 天维基百科浏览量与 90 天基线（自动剔除讣告或非金融类破圈流量），追踪 90 天去重新闻增速中的统计异常脉冲，并读取 Reddit/4chan 散户提及排名。

此外还会汇总近期的 **SEC 重大突发公告**（`8-K`、激进投资者 `13D`、Form 144）。在宏观层面，`cvc macro` 将 Polymarket/Kalshi 的利率、衰退与通胀赔率，与 **CFTC COT** 期货投机头寸（标记 ≥15 个百分点的多空分歧）、**美国财政部**收益率与 ACM 期限溢价，以及涵盖信用利差、萨姆规则就业趋势、NFCI 金融状况和美联储/TGA 净流动性的 **28 项 FRED 经济序列**放在同一张桌面上对比。

### 内置数据防坑检查

每个数据板块都附有质量徽章，绝不让样本不足或脏数据伪装成投资信号：

* **`ok`** — 历史样本充足、数据干净，可直接用于判断。
* **`thin`** — 历史太短（例如刚上市的新股或新闻不足 30 天）；自动隐藏分位数，避免小样本误导。
* **`suspect`** — 数据异常（例如维基百科词条重名错配或 IPO 首日内部人减持），并直接用白话说明原因。
* **`missing`** — 暂无数据或未配置（例如未关联预测市场合约或财报缺失对应会计标签）。

当你过几天再看同一只股票时，`cvc` 会自动标出**自上次查看以来变了什么**；你也可以随时用 `cvc diff` 或 `cvc scan --diff` 离线复盘过去一天、一周或一个月的变化。

---

## 快速上手（3 步）

### 第 1 步：安装 `cvc`

确认电脑已安装 [Rust (`cargo`)](https://rustup.rs/)，然后运行安装脚本：

**Windows (PowerShell)：**
```powershell
.\scripts\install.ps1
```

**macOS / Linux：**
```bash
./scripts/install.sh
```

> **Windows 提示：** 若提示缺少 C 编译器，请安装 [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/)（或安装 MinGW 后执行 `rustup toolchain install stable-x86_64-pc-windows-gnu` 与 `cargo +stable-x86_64-pc-windows-gnu install --path .`）。

### 第 2 步：填写联系邮箱（免费，SEC 官方公开接口要求）

打开安装脚本生成的 `~/.crowd-vs-cash/.env`，把占位邮箱改成你自己的邮箱（SEC EDGAR 与维基媒体均要求请求头附带真实联系邮箱才开放免费读取）：

```env
SEC_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"
WIKI_USER_AGENT="CrowdVsCash/0.1 (you@example.com)"

# 可选（在 https://finnhub.io/register 免费注册）：
# 补充实时报价、估值倍数、华尔街一致预期评级与财报超预期记录。
# FINNHUB_API_KEY=""

# 可选（在 https://fred.stlouisfed.org/docs/api/api_key.html 免费申请）：
# 为 cvc macro 解锁 28 项信用利差、通胀、萨姆规则就业、金融状况与净流动性指标。
# FRED_API_KEY=""
```

### 第 3 步：建立自选股并开始研究

```powershell
cvc status              # 检查本地环境与密钥状态
cvc add NVDA AAPL MSFT  # 把关注的股票加入自选股
cvc sync                # 一次性拉取 SEC 财报、持仓与宏观数据
cvc analyze NVDA        # 查看英伟达完整财务排雷与预期档案
cvc scan --diff         # 按触发警报数量给自选股排序，并查看近期异动
cvc briefing            # 生成自选股异动 + 美国宏观状态晨间简报
cvc macro               # 查看降息/衰退赔率、CFTC 期货头寸与净流动性
```

---

## 连接到你的 AI 助手

安装脚本已自动为 **Antigravity** 完成注册。其他 AI 助手只需一行配置：

| AI 工具 | 配置命令 |
|---|---|
| **Antigravity** | 安装脚本自动完成（`~/.gemini/config/plugins/crowd-vs-cash`） |
| **Claude Code** | `claude plugin add "/path/to/crowd-vs-cash"` |
| **Gemini CLI** | `gemini extensions link "/path/to/crowd-vs-cash"` |
| **OpenAI Codex** | `codex mcp add crowd-vs-cash -- cvc mcp` |
| **Cursor** | 将 `mcp.json` 中的条目复制到 `~/.cursor/mcp.json` |

---

## CLI 命令指南

所有命令默认输出排版清晰的纯文本表格与摘要；需要喂给脚本处理时，加上 `--json` 即可输出结构化 JSON。

### 常用命令总览（15 个命令）

| 命令 | 用途 |
|---|---|
| `cvc sync [SYMBOLS...]` | 从上游刷新自选股财报、市场持仓与宏观数据 |
| `cvc analyze <SYMBOL>` | 个股深度档案：财务排雷、逆向 DCF、内部人买卖、卖空热度、舆论与逆向状态 |
| `cvc scan` | 按警报数、内部人买入、卖空分位、市盈率（P/E）或自由现金流收益率筛选自选股 |
| `cvc diff <SYMBOL>` | 离线对比个股最新快照与历史日期的差异 |
| `cvc briefing` | 一屏汇总自选股重要异动与当前美国宏观背景的晨会简报 |
| `cvc macro` | 美国宏观看板：Polymarket/Kalshi 赔率、CFTC 期货持仓、财政部收益率与 FRED 序列 |
| `cvc add <SYMBOL>` | 添加股票到自选股（`cvc watch add` 的快捷方式） |
| `cvc remove <SYMBOL>` | 从自选股移除股票及其本地历史（`cvc watch remove` 的快捷方式） |
| `cvc list` | 查看所有追踪中的自选股（`cvc watch list` 的快捷方式） |
| `cvc watch <add\|remove\|list>` | 完整自选股管理命令组 |
| `cvc search-markets <QUERY>` | 按关键词、成交量、价差或 24h 波动搜索 Polymarket 与 Kalshi 实时合约 |
| `cvc link <SYMBOL> <CONTRACT_ID>` | 将某个预测市场合约绑定到指定股票档案中 |
| `cvc unlink <SYMBOL> <CONTRACT_ID>` | 解除股票上的预测市场合约绑定 |
| `cvc status` | 离线查看本地数据健康度、各数据源同步时间与已启用密钥 |
| `cvc mcp` | 启动 MCP 服务（由 AI 助手在后台自动调用） |

---

### 个股与宏观研究

#### `cvc analyze <SYMBOL>`
输出单只美股的完整事实档案：报价与估值倍数、逆向 DCF 隐含增长预期、15 项按行业门控的 XBRL 财务排雷指标、10-K/10-Q 风险措辞硬化、华尔街评级拥挤度、EPS 预期修正、财报超预期历史、Form 4 内部人交易分类、FINRA 卖空分位、维基百科/新闻/ApeWisdom 热度、绑定预测市场、突发 SEC 公告（`8-K`/`13D`）、逆向市场状态归类（如*被冷落的优质股 `Neglect`* vs. *拥挤价值陷阱 `CrowdedValueTrap`*），以及自上次查看以来的变化。

* `--refresh` — 忽略本地缓存时效，先从上游抓取最新数据。
* `--urls` / `--no-urls` — 在文本报告中显示或隐藏 EDGAR 原文、新闻和合约链接（默认隐藏；`--json` 中始终包含）。
* `--json` — 输出结构化 JSON。

```bash
cvc analyze NVDA
cvc analyze NVDA --urls
cvc analyze NVDA --refresh
```

#### `cvc scan`
用一张紧凑表格横评整份自选股，展示触发的经验标记、逆向状态/立场、舆论与卖空分位数、90 天高管自主买入笔数、分析师买入占比，以及滚动 P/E 或自由现金流收益率。

* `--sort-by <METRIC>` — 排序维度：默认 `flag_count`（别名 `flag-count`），支持 `insider_buys_desc`、`fcf_yield_desc`、`pe_asc`、`short_pct_desc`、`wiki_pct_desc`、`news_vel_desc`、`odds_move_desc`、`analyst_buy_desc`、`analyst_buy_asc`。
* `--limit <N>` — 显示行数，`1`–`100`（默认 `25`）。
* `--diff` — 在排行榜上方先列出自 `--since` 以来各股的关键变动分诊。
* `--since <BASELINE>` — `--diff` 的对比周期：`last`（默认）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。

```bash
cvc scan
cvc scan --diff --since 7d
cvc scan --sort-by insider_buys_desc --limit 10
cvc scan --sort-by fcf_yield_desc
```

#### `cvc diff <SYMBOL>`
离线复盘某只股票与历史快照相比到底变了什么：新增或解除的财务/持仓标记、新披露的 Form 4 / 10-Q / 10-K、风险章节措辞变化，以及估值、内部人净买入、关注度或关联赔率的显著异动（自动按幅度分级为 `actionable`、`minor` 或 `unchanged`）。

* `--since <BASELINE>` — `last`（默认）、`7d`、`30d`（或任意 `<N>d`）或 `YYYY-MM-DD`。

```bash
cvc diff NVDA
cvc diff NVDA --since 30d
```

#### `cvc briefing`
生成一份适合盘前阅读的汇总简报，把自选股中的市场状态切换、新触发的财务排雷或高管买卖信号、突发 SEC 公告、预测市场大幅波动与当日美国宏观背景整合在一处。

```bash
cvc briefing
```

#### `cvc macro`
把 Polymarket 与 Kalshi 上的宏观真金白银赔率，跟 CFTC 交易员持仓报告（COT）投机净头寸（净合约数、占未平仓比例、4 周变化、52 周分位及 ≥15 个百分点的分歧警报）、美国财政部 ACM 收益率、宏观新闻及状态标记并排展示。配置 `FRED_API_KEY` 后，还会纳入涵盖利率、信用利差、通胀、萨姆规则就业拆解、NFCI 金融状况与美联储净流动性在内的 28 项经济序列。

* `--refresh` — 强制重新联网拉取宏观数据。
* `--diff <WINDOW>` — 对比 `7d` 或 `30d` 前的变化。
* `--section <SECTION>` — 单独查看某一板块：`odds`、`cot`、`fred`、`news` 或 `flags`。
* `--compact` — 仅打印核心状态横幅与极端背离警报。
* `--urls` / `--no-urls` — 显示或隐藏预测市场链接。

```bash
cvc macro
cvc macro --compact
cvc macro --diff 7d --section fred
```

---

### 自选股与预测市场

#### `cvc add`、`cvc remove`、`cvc list`（或 `cvc watch <add|remove|list>`）
管理你的本地自选股池。

* `cvc add <SYMBOL> [--wiki-slug <SLUG>]` — 添加股票。如果公司名在维基百科有重名歧义（如 Apple），可用 `--wiki-slug Apple_Inc.` 手动锁定词条。
* `cvc remove <SYMBOL> [--yes]` — 移除股票并清空其本地历史缓存（`--yes` 跳过确认提示）。
* `cvc list` — 列出所有已追踪代码及其对应的 SEC CIK 与维基百科词条。

```bash
cvc add AAPL --wiki-slug Apple_Inc.
cvc list
cvc remove AAPL --yes
```

#### `cvc search-markets <QUERY>`
在 Polymarket 和 Kalshi 上搜索实时事件合约，看看真金白银对财报、产品发布、监管裁决或美联储议息是怎么定价的。返回合约 ID、`YES` 概率、24 小时成交量、24 小时概率变化、盘口价差过宽提醒以及距结算天数。

* `--venue <VENUE>` — `all`（默认）、`polymarket` 或 `kalshi`。
* `--sort <FIELD>` — `volume`（默认）、`volume-24h`、`price-change-24h` 或 `close-time`。
* `--limit <N>` — `1`–`30`（默认 `10`）。
* `--max-per-event <N>` — 同一事件下最多展示几条子合约（默认 `1`）。
* `--min-move-24h <PROB>` / `--extreme <PROB>` / `--max-spread <PROB>` — 按 24 小时波动幅度（如 `0.05`）、极端尾部分布（`0`–`0.5`）或紧买卖价差（如 `0.05`）过滤噪音合约。
* `--min-volume <AMT>` / `--min-volume-24h <AMT>` / `--max-days <DAYS>` — 按流动性门槛与到期时间过滤。
* `--no-cache` / `--urls` — 强制实时查询或输出合约链接。

```bash
cvc search-markets "Nvidia" --venue polymarket --limit 5
cvc search-markets "Fed rate cut" --sort price-change-24h --min-volume-24h 5000 --max-spread 0.05
```

#### `cvc link <SYMBOL> <CONTRACT_ID>` 与 `cvc unlink <SYMBOL> <CONTRACT_ID>`
把某个预测市场合约钉在股票上，之后每次运行 `cvc analyze`、`cvc sync` 或 `cvc briefing` 都会自动跟踪它的赔率变化。

* `--relation <RELATION>`（用于 `link`） — 标记该合约 `YES` 结果对该股属于 `bullish`（利多）、`bearish`（利空）还是 `macro`（宏观关联，默认）。

```bash
cvc link NVDA <CONTRACT_ID> --relation bullish
cvc unlink NVDA <CONTRACT_ID>
```

#### `cvc sync [SYMBOLS...]` 与 `cvc status`
* `cvc sync [SYMBOLS...]` — 批量更新整份自选股与宏观背景（或仅更新指定股票），并保存当日快照供后续 `diff` 对比。适合设为每日盘前定时任务。*（提示：同步未追踪的代码会顺便将其加入自选股；如果只是临时看一眼，用完执行 `cvc remove <SYMBOL>` 即可。）*
* `cvc status` — 纯离线自检，查看数据库位置、自选股数量、各数据源最近一次成功同步时间及已激活的 API 密钥。

---

<details>
<summary><strong>技术参考：系统架构、SQLite 存储、量化排雷阈值与底层配置</strong></summary>

### 1. 六层离线优先架构
`cvc` 是基于 Rust 2024 构建的单一原生二进制程序，编译期强制开启 `unsafe_code = "forbid"`、`unwrap_used = "deny"` 与 `expect_used = "deny"`。同一套核心库同时驱动 `clap` 命令行与 `rmcp` 3.12 stdio MCP 服务端：

* **L0 · 上游适配器层（`src/sources/`）：** 11 个数据源模块（`edgar`、`finnhub`、`finra`、`fred`、`treasury`、`cftc`、`kalshi`、`polymarket`、`apewisdom`、`social` RSS、`wikipedia`），底层基于 `reqwest`（`rustls` + `gzip`）、按域名限流的 `governor` 速率控制器以及统一的 HTML/Unicode 文本清洗管线。
* **L1 · 同步与容错引擎（`src/service/sync/`）：** 全系统**唯一允许发起网络连接**的模块。支持最多 4 只股票并发同步（`SYNC_TICKER_CONCURRENCY = 4`），并将任务隔离为两条通道：
  * **核心通道（Core，90 秒超时，永不熔断）：** SEC EDGAR（提交记录、公告原文、XBRL `companyfacts`、Form 4）、FINRA、FRED、美国财政部、CFTC COT、Finnhub 财报日历。
  * **舆论/散户通道（Crowd，25 秒超时，支持熔断）：** ApeWisdom、RSS/社区、维基百科、Kalshi、Polymarket。连续失败达 `CIRCUIT_OPEN_THRESHOLD = 2` 次即开启熔断跳过抓取，并自动回退至 SQLite 中最近一次有效数据。
  * **确定性重试：** 仅对 HTTP `429`/`5xx` 最多重试 2 次，退避抖动由 `blake3` 派生以保证测试可复现；错误统一归类为 `Timeout`、`RateLimited`、`UpstreamHttpError`、`SchemaOrParseError`、`NetworkError`、`CircuitOpen` 或 `Other`。
* **L2 · 本地 SQLite WAL 存储层（`src/db/`）：** 内置捆绑版 `rusqlite`，启用 `journal_mode = WAL`、`synchronous = NORMAL`、`foreign_keys = ON` 与 `busy_timeout = 5000` ms。由两个迁移脚本（`0001_initial.sql` + `0002_high_precision_monitor.sql`）维护 **24 张持久化表**，核心表包括：
  * `sec_xbrl_quarters`：51 列季度/年度财务表（含租赁负债、SBC、债务到期分布，以及逐科目 `fact_provenance_json`——每个数字都能精确回溯到对应的 EDGAR Accession 编号、表单类型、披露日期和 XBRL 标签）。
  * `insider_transactions_v2`：支持 `10b5-1` 三态识别（`true`/`false`/`unknown`）、区分公司高管与 `10%` 大股东、直接/间接持股、交易前后股数、更正申报（Amendment）及申报人 CIK。
  * `edgar_filing_text_diffs`、`sec_acute_events`、`form_144_filings`、`text_evidence`。
  * `macro_series_observations`、`macro_release_calendar`、`cftc_cot_reports`、`prediction_snapshots`（跨平台合并 Kalshi 与 Polymarket）。
  * `raw_http_cache`（`blake3` 请求→响应内容指纹）、`api_quota_ledger` 与 `source_sync_health`。
* **L3 · 纯函数统计与排雷引擎（`src/stats/`，零 I/O）：** 所有指标与标记均在内存数据库记录上按纯函数实时派生，不落盘固化陈旧标记。
* **L4 · 档案组装与新鲜度门控（`src/service/dossier.rs`、`markets.rs`）：** 校验市场与 SEC 缓存时效、合成逆向状态，并执行字节预算裁剪。
* **L5 · 双接口层（`src/cli.rs`、`src/cli_output/`、`src/mcp.rs`、`skills/`）：** 终端/Markdown/HTML 渲染器、stdio JSON-RPC 服务，以及智能体分析框架（`skills/expectations-audit/SKILL.md`、`skills/macro-regime/SKILL.md`、`rules/AGENTS.md`）。

### 2. 财务排雷与统计引擎精确阈值
行业门控按 SIC 代码将 `6000–6499` 映射为 `BankOrInsurer`（银行/保险）、`6798` 映射为 `Reit`（房地产信托）、其余映射为 `GeneralCorporate`（一般工商企业）。行业不适用的指标返回结构化 `NotApplicable`，缺失 XBRL 标签返回 `Unavailable { missing_inputs }`。

| 引擎 / 信号 | 确定性公式与触发阈值 |
|---|---|
| **Sloan 应计利润率** | `(net_income − ocf) / avg_total_assets` · `≥ 0.10` 高风险 · `≥ 0.05` 偏高 · `< 0.05` 正常 |
| **Beneish M-Score** | 8 变量模型（仅限 `GeneralCorporate`）· `> −1.49` 操纵高危窗口 · `> −1.78` 灰色地带 · `≤ −1.78` 干净 |
| **Piotroski F-Score** | 9 项二元财务检验；完整或悲观可用性下 `score ≤ 3` 判定为基本面脆弱 |
| **SBC 吞噬与股本稀释** | `sbc_ttm / ocf_ttm ≥ 50%` 或 `sbc_ttm / revenue ≥ 15%` 触发 `HighSbcBurn`；计算 5 年摊薄股本复合增速（`≤ 0%` 缩股，持续高增触发 `chronic_dilution`） |
| **回购幻象（Buyback Mirage）** | `gross_buybacks > 0` 且（`摊薄股数同比变动 ≥ 0` 或 `sbc_ttm ≥ 0.75 × gross_buybacks`） |
| **未覆盖分红** | `cash_dividends > 0` 且（`adj_fcf ≤ 0` 或 `dividends > adj_fcf`）；REITs 自动切换为 FFO 口径 |
| **再融资悬崖** | 过去利息保障倍数 `≥ 2.5×` 按重定价测算跌破 `< 1.75×`，或再融资利息增量吞噬 `> 25%` 自由现金流（净现金 ≥ 总债务时自动跳过） |
| **ROIC / ROIIC** | `NOPAT = EBIT × (1 − 0.21)`（投入资本剔除 ASC 842 经营租赁负债，以严格匹配 GAAP EBIT 口径） |
| **逆向 DCF 预期** | 10 年期反推模型，覆盖 `[10%, 12%]` 贴现率网格；终值采用 `12×` / `18×` 退出倍数及 `2.5%` 永续增长率 |
| **10-K/10-Q 措辞硬化** | 检测风险章节情态动词从或然（*may/could*）硬化为既成事实（*has/experienced*）；`priority_score = top + 10×modal_hardening + 5×risk_keywords` |
| **新闻增速（News Velocity）** | 去重 `[H#]` 头条流的泊松尾部 p 值 + `log-MAD` 稳健 z-score（要求至少 `30` 天样本，词簇 `≥ 3`） |
| **FINRA 卖空分位** | 历史分位 `≥ 90` 顶部分位 · `≤ 10` 底部分位（最低样本门槛 `FINRA_MIN_SAMPLE_DAYS = 20`） |
| **维基百科关注度** | 90 天分位 `≥ 90` 或 `7日均值 / 90日中位数 ≥ 1.75×`（命中讣告或非金融文化事件上下文时自动抑制） |
| **卖方与期货拥挤度** | 分析师买入占比 `≥ 85%` 极度看多 / `≤ 25%` 极度看空 · CFTC COT 投机头寸 `21` 天内分歧 `≥ 15.0 个百分点` |
| **逆向市场状态机** | 读取时动态重算 **40 种 `EmpiricalFlag`** → 归入 **7 种 `ContrarianRegime`**（如估值压缩 + 散户冷清 + 财务健康 → `Neglect`；估值压缩 + 散户扎堆 + 基本面证伪 → `CrowdedValueTrap`）与 **3 种立场** |

### 3. 缓存 TTL 与宏观序列新鲜度门控
* **上游缓存周期：** Polymarket（24h 排序 `60 秒`，常规搜索 `10 分钟`，合约报价 `15 分钟`）· 维基百科词条检索（`7 天`）· 宏观预测市场赔率（`7 天`）· FINRA（`30 天`，含节假日负缓存）· 宏观发布日历（`30 天`）· EPS 预期快照保留 `120 天` 后自动清理。
* **FRED 分序列新鲜度门控：** 默认 `14 天` · 周度及央行资产负债表序列（`ICSA`、`CCSA`、`NFCI`、`WALCL`、`WTREGEN`、`DERIVED_NET_LIQUIDITY`）为 `28 天` · `SAHMREALTIME` 为 `75 天`。

### 4. MCP 协议契约与客户端清单文件
`cvc mcp` 通过 stdio JSON-RPC（`stdout` 仅输出纯净协议包，日志全部走 `stderr`）暴露 **5 个工具**，并由 `enforce_dossier_budget` / `enforce_macro_budget` 强制执行 `MAX_SUMMARY_PAYLOAD_BYTES = 5800` 字节上限，避免撑爆大模型上下文：
* **只读离线工具**（标注 `read_only_hint = true`、`idempotent_hint = true`、`open_world_hint = false`）：`scan`、`get_dossier`、`get_filings`、`get_macro`（传入 `allow_stale = true` 可在不联网的情况下读取超期缓存）。
* **联网同步工具：** `sync_ticker`（唯一的网络写入口；宏观状态挂在保留符号 `__MACRO__` 下统一管理）。

**仓库内置客户端清单**（均指向本地 `cvc mcp`）：
* `.mcp.json`（Claude Code 项目级自动发现）· `mcp.json`（Antigravity / Cursor）· `plugin.json`（Antigravity 插件元数据）· `.claude-plugin/plugin.json`（Claude Code 插件注册表）· `gemini-extension.json`（Gemini CLI 扩展）。

### 5. 环境变量、脚本调用与退出码
**脚本重定向行为：** `link`、`add`/`watch add` 和 `remove`/`watch remove` 在 `stdout` 被管道或文件重定向时自动输出 JSON，在交互式终端中输出可读文本（除非显式传入 `--json`）。新闻条目统一格式化为 `[H01] YYYY-MM-DD [Publisher] <Clean Headline>`。

**退出码：** `0` 成功（含非核心散户源熔断后平滑回退至本地有效缓存的情况）· `1` 参数校验、代码查询或缓存超期错误 · `2` CLI 语法错误或 `sync` 本地 SQLite 写入失败 · `3` 上游全部不可用且本地无任何基线缓存。

| 变量名 | 默认值 | 用途 |
|---|---|---|
| `SEC_USER_AGENT` | 内置回退值 | SEC EDGAR 要求的联系请求头（`Name/Ver (you@domain)`） |
| `WIKI_USER_AGENT` | 内置回退值 | Wikimedia API 要求的联系请求头 |
| `FINNHUB_API_KEY` | 未设置 | 可选 Finnhub 密钥（报价、估值倍数、卖方评级、业绩超预期） |
| `FRED_API_KEY` | 未设置 | 可选 FRED 密钥（28 项实体经济与净流动性序列） |
| `CVC_DATA_DIR` | `~/.crowd-vs-cash` | `.env` 与默认 `data.db` 所在目录 |
| `CVC_DB_PATH` | `$CVC_DATA_DIR/data.db` | 覆盖本地 SQLite 数据库路径 |
| `CVC_MAX_CACHE_AGE_HOURS` | `24` | 市场/宏观缓存新鲜度门控小时数（`0` 强制过期） |
| `CVC_MAX_SEC_CACHE_AGE_HOURS` | `168` | SEC EDGAR 缓存新鲜度门控小时数（`0` 强制过期） |
| `CVC_LOG` | `warn` | `stderr` 诊断日志级别（`error`、`warn`、`info`、`debug`） |
| `CVC_NO_BANNER` | 未设置 | 设为 `1` 隐藏交互式启动横幅 |
| `NO_COLOR` | 未设置 | 设为 `1`（或任意非空值）禁用 ANSI 颜色（优先级高于 `CLICOLOR*`） |
| `CLICOLOR` / `CLICOLOR_FORCE` | 未设置 | 标准终端色彩开关 |
| `COLUMNS` | `116` | 终端表格排版宽度覆盖（限制在 `40..=116`） |

</details>