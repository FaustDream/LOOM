# AI Manager → 全能工作台 v1 需求与迁移计划

技术路线：Rust + GPUI Kit（GPUI 1.x / gpui-kit 1.1）单二进制原生桌面应用，Windows 10/11，无浏览器、无 WebView、无 HTTP 服务、无 Node/前端构建链。参考 Argus / Arke 的分层与性能做法。

## 1. 定位与边界

从「AI 账号管理器」转型为「本地个人数据与媒体工作台」。只保留非账号能力，全部账号相关功能下线。

**首版包含（5 个能力）**

| 能力 | 需求要点 | 复用现有后端 |
| --- | --- | --- |
| 订单归集 | 京东 / 淘宝 / 拼多多登录与抓取；总览统计（月度/平台/品类）；明细虚拟表格（排序、筛选、搜索）；导出 Excel/CSV；清空缓存 | `app/orders/`（store、fetch、adapters、export） |
| 媒体资料库 | 多源采集（B站/腾讯/爱奇艺/优酷/MGTV/Netflix/global/supplemental）；发行日历（日/周/年）；作品详情与跨源合并；收藏与追剧进度（已看/已播/待补）；只看待补；来源开关与密钥；失败重试与任务进度 | `app/catalog/`（sources、store、聚合、follow） |
| 媒体下载 | yt-dlp 链接解析与格式选择（合流/纯画面/纯音频/封面）；任务队列（并行、暂停、取消、重试、进度）；yt-dlp/Python 路径配置 | `app/downloader/`（engine、store、tasks） |
| 日志 | v2 trace_id / labels；按模块、级别、时间、标签、链路筛选；保存视图；异常趋势；详情与上下文；导出与清空 | `app/log.rs` + `capabilities/logs` 视图模型 |
| 设置 | 外观（主题/字号/桌面通知）；定时任务（增删改查、立即执行、运行记录）；空间与回收站；健康自检与诊断包；关于 | `app/schedule/`、`app/maintenance.rs`、`app/health.rs`、`app/config.rs` |

**首版明确不做**

账号中心、账号配置、登录态扫描/切换/凭据/刷新/轮换、每日签到、猫猫旅行、积分与额度查询、会话库、技能与 MCP 分发、滴答清单、zcode / qoder / codebuddy 相关逻辑；服务器 `checkin-server` 与 `/checkin/` 一同下线。

**运行期数据红线**

- `data/` 与 `data/backups/` 一律不删除、不清空、不上传；旧表保留不迁移、不 drop。
- 新代码只读取订单、媒体库、日志、配置、调度相关表；账号/会话/签到旧表原样留存。
- 服务器签到中心停服务、禁用自启、撤 nginx `/checkin/` 反代，保留服务器 `data/` 不删。

## 2. 架构分层（按 Argus 模式）

```
crates/
  workbench-core/    纯 Rust 业务与数据访问，不依赖 GPUI；可独立 cargo test
  workbench-ui/      GPUI Kit 界面：主题、导航、虚拟表格、Dock、图表、对话框
  workbench-app/     装配、托盘、全局快捷键、定时调度、单实例与退出
```

- UI 线程只消费 `Arc<Snapshot>`、只做绘制；目录列举、网络请求、数据库、文件操作、yt-dlp 子进程全部进 tokio / blocking 线程。
- 列表用 `DataTable` / `VirtualList` 虚拟化；图表用 `TimePlot` / tiny-skia；主题用语义 token；窗口/面板/列宽偏好持久化到 `data/preferences.json`。
- 进程天然单实例，不依赖锁文件；托盘隐藏时释放 GPU 图集与解码缓存。
- 界面弹出确认/提示一律用应用内组件，不用系统原生弹窗。

## 3. 迁移顺序

1. **基线固化**：确认当前工作区 193 处未提交改动的归属，形成可回退的基线提交（不覆盖、不混入无关改动）。
2. **搭 GPUI Kit 空壳**：workspace 骨架 + 窗口/托盘/主题/侧边导航 + 偏好持久化，空跑并验证单 exe 体积、冷启动、空闲内存。
3. **逐模块迁入**（按依赖从轻到重，每步可独立编译测试）：
   - 日志（含筛选视图、trace/labels）
   - 订单归集（含导出与总览）
   - 媒体资料库（含日历、追剧进度、跨源合并）
   - 媒体下载（含 yt-dlp 队列）
   - 设置与定时任务（含空间、健康、诊断包）
4. **断腕清理**：移除账号/会话/签到/旅行/积分/providers/CDP/凭据相关源码与依赖（DPAPI、AES、CBC、WS、ts-rs 等），下线 `checkin-server` bin、HTTP 壳 `desktop/web.rs`、旧 `src/` 前端、`launcher/` 旧逻辑；更新 `AGENTS.md` 中的旧架构约束、README、CHANGELOG。
5. **服务器签到中心下线**：停 `ai-manager-checkin.service`、禁用自启、撤 `/checkin/` 反代，保留 `data/`。
6. **验收**：`cargo test`、`cargo clippy`；真实 `data/` 只读回归；单 exe 体积、冷启动耗时、空闲内存、10 万行日志/订单表格滚动帧率；打包发布。

## 4. 首版之后的联动需求（v1.1，不做在首版）

- 追剧日历 / 待补 → 桌面通知提醒。
- 订单归集 → 月度支出趋势、分类预算与异常提醒。
- 日志异常趋势 → 通知。
- 统一全量导出 / 定期备份（订单、媒体库、日志、配置一次打包）。
