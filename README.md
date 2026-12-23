# LOOM

把订单、媒体资料库、下载与日志织成一张工作台。Rust + GPUI Kit 单二进制原生应用，无浏览器、无 WebView、无本机 HTTP 服务、无 Node 前端链。

## 能力

- 日志：读取 `data/logs/app.jsonl`（v2 协议），关键词/级别筛选、labels、保存视图、统计
- 订单归集：只读 `data/orders.db`，按交易成功口径统计金额、平台与状态筛选、明细表
- 媒体资料库：来源状态、条目计数、后台采集
- 媒体下载：任务队列与 yt-dlp 配置状态
- 设置：大字号、桌面通知、资料库采集定时任务

## 构建

需要 Rust nightly（见 `loom/rust-toolchain.toml`）：

```powershell
cd loom
cargo test --workspace
cargo build --release --bin loom
```

产物：`loom/target/release/loom.exe`（单 exe，约 15 MB）。

## 路径与数据

- debug：仓库根 `data/`；release：exe 同级 `data/`；`LOOM_DATA_DIR` 可覆盖。
- `data/` 与 `data/backups/` 为运行期数据，只读使用，不删除、不清空、不上传。
- 单实例锁活到进程结束，双开直接退出。

详见 [docs/loom-rewrite-plan.md](docs/loom-rewrite-plan.md) 与 [AGENTS.md](AGENTS.md)。
