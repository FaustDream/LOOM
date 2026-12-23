# LOOM 重写方案（全量代码审计结论）

项目改名：**LOOM**（4 个字母，取「把订单、媒体、下载、日志等多源数据织成一张工作台」之意）。二进制 `loom.exe`，workspace 位于 `loom/`，crate：`loom-core`（纯 Rust 业务）、`loom-ui`（GPUI Kit 界面）、`loom-app`（托盘/快捷键/调度装配）。

技术路线：**Rust + GPUI Kit 1.1 + 单二进制原生窗口**，无浏览器、无 WebView、无 HTTP 服务、无 Node 前端构建链。已实测：`gpui 0.3.0` 使用 `std::mem::DropGuard` 与 `trim_prefix`，本机 stable 1.97.1 编译失败，须用 nightly 工具链（在 `loom/rust-toolchain.toml` 固定）。

## 一、全量代码审计结论

现状规模：`src-tauri` 61,533 行 Rust；`src/` 24,525 行 TS/TSX + 796 行 CSS，29 个单测文件；实际注册 6 个能力页；`cmd.ts` 共 145 条命令，其中 74 条属于保留业务、71 条属于账号/会话/签到域。

### 1. 保留并可复用（约 14,800 行 Rust）

| 模块 | 行数 | 职责 |
| --- | --- | --- |
| `app/catalog/` | 9,332 | 多源元数据、去重合并、关注与追剧进度、发行日历、采集任务、评分归一 |
| `app/orders/`（除 login/session） | ~4,350 | JD/PDD/淘宝订单解析、抓取、总览统计、Excel/CSV 导出 |
| `app/log.rs` | 2,043 | app.log/app.jsonl 双落盘、轮转、查询、导出、trace/labels 实时广播 |
| `app/downloader/` | 1,562 | yt-dlp 解析与下载队列、进度、设置 |
| `app/net.rs` | 626 | Http trait + reqwest 实现 + 系统代理探测 |
| `app/maintenance.rs` | 219 | 空间统计、回收站批次 |
| `app/config_history.rs` | 208 | 配置快照与回滚 |
| `app/process.rs` 子集 | ~200 | 单实例锁、子进程、打开外链、注册表读取 |
| `app/secret.rs` 子集 | ~50 | DPAPI protect/unprotect（仅供 catalog 数据源密钥） |
| `app/schedule/mod.rs` 规则引擎 | ~400 | due/next_run/normalize/save/take_due + kv 持久化 |
| 通用基础设施 | ~400 | clock、events、progress、timeutil、paths、error、fsx、update |

### 2. 需改造后复用

- `app/db.rs`：保留 schema v6 与 `kv`/`schema_meta` 及 `catalog::store::bootstrap(conn)`；**严禁 drop 旧表或删除 `data/`**，只删测试中对 `accounts`/`checkin` 的引用。
- `app/config.rs`：裁掉 `CheckinConfig`/`ActivityConfig`/`SessionsConfig`/`AccountsConfig`/`CodebuddyConfig`/`WindowConfig`/`FeatureOverrides`；保留 `NetworkConfig`/`CatalogConfig`/`OrdersConfig` 与 config.toml 唯一真源语义。
- `app/schedule/mod.rs`：砍掉 10 个 `ScheduleAction` 中的 8 个账号类动作、`merge_account_tasks`、`sync_travel_prefs`；**迁移前先扩展 `parse_schedules` 过滤名单**，否则存量旧动作会让 `serde_json` 反序列化失败并 `seed()` 重置、连带丢失 `catalog_sync` 规则。
- `app/process.rs`：保留 `SingleInstance`/`acquire_single_instance`（AGENTS §3 单实例锁红线）、`kill_pid`、`spawn_with_args`、`open_url`、`reg_read_*`；删 `process_running`/`kill_by_name`/`focus_window` 等账号档案相关函数。
- `app/fsx.rs`：保留 `write_atomic`/`dir_size`/`remove_path`/`copy_dir_merge`，删 Chromium 缓存目录与档案拷贝。
- `app/cdp.rs` + `orders/login.rs` + `orders/session.rs`：电商扫码登录与持久 Cookie profile 依赖 CDP/WebSocket；**保留**（订单归集需要抓取），但剥离豆包浏览器登录分支。

### 3. 整体删除（约 46,000 行 Rust + 全部前端）

- 业务域：`app/accounts/`（21 文件）、`app/providers/`（12）、`app/sessions/`（15）、`app/checkin/`（2）、`app/activity/`（3）；单文件 `model_quota.rs`、`usage.rs`、`session_files.rs`、`products.rs`、`platform.rs`、`capability.rs`、`features.rs`、`health.rs`（改为重写精简版）、`selfcheck.rs`（改为重写精简版）、`browser.rs`、`clients.rs`、`contracts.rs`、`types/mod.rs`、`bin/checkin-server.rs`。
- 壳层：`desktop/web.rs`、`desktop/background.rs`、`desktop/mod.rs`、`desktop/commands/`（14 文件）、`bin/ai-manager.rs`（由 `loom-app` 替代）、`app/paths.rs::web_dist()`。
- 前端与构建：`src/`、`index.html`、`package.json`、`package-lock.json`、`vite.config.ts`、`vitest.config.ts`、`public/`、`assets/`、`dist/`、`launcher/`、`start.cmd`、`tools/pack.ps1`、`tools/dev-run.ps1`、`tools/build-release.ps1` 按单 exe 重写。
- 依赖：`axum`、`tokio-stream`、`ts-rs`、`aes-gcm`、`sha2`、`cbc`、`tokio-tungstenite`（若保留订单登录则留）；Windows feature 删 `Win32_Security_Credentials`、`Win32_System_Console`、`Win32_System_Diagnostics_ToolHelp`。

### 4. 反向断链点（已核对）

`downloader/mod.rs:281,315,330` 与 `maintenance.rs:185`、`net.rs:16,236` 依赖 `process` 子集；`catalog/mod.rs:67,118` 依赖 `secret::protect/unprotect`；`db.rs:495-539` 测试引用 `checkin`/`accounts`；`schedule/mod.rs:17,552-560` 引用 `activity::store`；这些在保留子集后均不断链。

## 二、运行期数据与红线

- **完全保留** `data/` 与 `data/backups/**`，不删、不清空、不上传、不 drop 表。`app.db`（229MB+167MB WAL）中账号/签到/会话旧表原样留存，新代码只读 `kv`、`schema_meta`、`catalog*` 相关表；`orders.db`、`downloader.db`、`config.toml`、`logs/`、`trash/`、`exports/`、`orders/profiles/` 均继续沿用。
- 路径解析保持「debug → 仓库根 `data/`；release → exe 同级 `data/`；`LOOM_DATA_DIR` 可覆盖」，避免换名后误判数据丢失。
- `data_sources.key_blob` 由 DPAPI 加密并绑定当前 Windows 用户，同机同用户可解密；换机需重新录入数据源密钥。
- 单实例锁必须活到进程结束，防止双开并发写库。
- 测试继续使用 `tempfile` 隔离，不触碰真实 `data/`。

## 三、需要移植的前端资产

12 个非账号域单测文件作为 Rust 黄金用例：`orders/{stats,overview-model,login-hint,export-state}`、`catalog/helpers`、`logs/{alerts,observability,saved-views}`、`lib/{format,num,sort,ui-state,capabilities,cmd}`。核心纯函数：
- 订单：五态顺序与金额口径、月度柱图/趋势/平台矩阵、轴刻度档位、淘宝 `bizType=5000` 与京东外卖判定、导出目标计数。
- 媒体库：日期 UTC 计算、评分归一、14 来源安全 URL 白名单、追剧更新 diff、来源可见性。
- 下载：状态机 `isTerminal/canCancel/canRetry`、进度钳制、时长/格式文案。
- 日志：异常水位 `shouldAlert`、labels/trace 解析与 12 桶趋势、保存视图 CRUD、筛选与关键词多字段匹配。
- 通用：`fmtSize/fmtAmount` 等数字格式化、三态排序（空值沉底 + 中文 numeric）、`ui_prefs.json` 解析与坏值回落。

设计令牌（从 `src/index.css` 原值移植到 GPUI Kit 主题）：
- 中性：canvas `#fff`、bg `oklch(99% 0.001 286.375)`、card `#fff`、sunken `oklch(97% …)`、fg `oklch(14.1% …)`、muted `oklch(47% …)`、line `oklch(93% …)`。
- 主色：accent `oklch(52% 0.17 258)`；语义 ok `155` / warn `70` / bad `20` / info `190`。
- 字号阶梯：12/13/14/18/20/24/28px（大档 13/15/16/20/24/28/32）；间距 4px 网格；圆角 8/20/24px。
- 动效：120/180/240/400ms 四档，reduced-motion 压到 1ms；焦点环 2px accent + 2px offset。

保留的用户价值：Ctrl+K 命令面板（多词 AND、页面+动作两组）、数字键直达能力页、日志保存视图与两个排障预设、桌面通知（追剧新发行、日志异常水位）、应用内确认弹窗（不用 OS MessageBox）、统一错误指引与操作留痕。

## 四、执行顺序与验收

1. **nightly 工具链 + LOOM 空壳**：`rust-toolchain.toml` 固定 nightly；窗口、托盘、主题令牌、左侧导航、偏好持久化、单实例锁；跑通 `cargo build --release`。
2. **日志**：先迁 2,043 行 `log.rs` 与筛选/保存视图/趋势/上下文，作为后续所有模块的排障底座。
3. **订单归集**：迁 store/fetch/export + 总览/趋势/对比/虚拟表格/Excel 导出。
4. **媒体资料库**：迁 catalog 9,332 行 + 五页签、日历、追剧进度、跨源合并、采集管理。
5. **媒体下载**：迁 yt-dlp 队列与进度、格式选择、设置。
6. **设置与调度**：主题/字号/通知、定时任务（新动作集）、空间/回收站、配置快照、健康/诊断、更新检查。
7. **断腕与清理**：删旧源码/前端/launcher/start.cmd/CI 前端 job，改 `AGENTS.md`、`README*`、`CHANGELOG.md`、`LICENSE`、NSIS 脚本；服务器 `ai-manager-checkin.service` 停服禁用、撤 `/checkin/` 反代、保留服务器 `data/`。
8. **验收**：`cargo test`、`cargo clippy`；真实 `data/` 只读回归；单 exe 体积、冷启动、空闲内存、大表格滚动帧率；生成 `SHA256SUMS.txt` 发布。

## 五、服务器签到中心下线清单

`ssh cloudletter`：停并禁用 `ai-manager-checkin.service`；撤 `/etc/nginx/sites-enabled/arcade` 的 `location ^~ /checkin/` 并 reload nginx；**保留** `/opt/ai-manager-checkin/data/` 不删。
