# AGENTS.md

本文记录不随代码位置变化的全局架构约束与红线。动手修改前，必须先通过搜索确认当前代码的实际落点。

## 1. 技术栈与环境

- **技术栈**：Rust（GPUI Kit 单二进制原生窗口），无浏览器/WebView/Node/HTTP 服务。
- **目录**：`loom/` 为 Cargo workspace：`loom-core`（纯 Rust 业务）、`loom-ui`（GPUI Kit 界面）、`loom-app`（托盘/快捷键/调度装配）。
- **工具链**：`loom/rust-toolchain.toml` 固定 nightly；`loom/.cargo/config.toml` 设 `RUSTC_BOOTSTRAP=1`（gpui 0.3.0 使用 unstable `DropGuard`）；dev profile 关闭 debug info 与 debug assertions 规避 MSVC sqlite 编译问题。
- **Windows 工具链**：终端中 `cargo` 可能不在 PATH；用 `Get-Command cargo.exe` 定位，找不到时回退当前用户目录下的安装路径，禁止硬编码用户名。
- **测试临时目录**：本机子进程写 `%TEMP%` 会被沙箱拦，跑 `cargo test` 时把 `TMP`/`TEMP` 指到 `loom/target/test-tmp`。

## 2. 红线（绝对禁止）

1. **保护运行期数据**：严禁删除、清空或上传 `data/` 及其备份（真实数据与唯一回退依据）。
2. **测试数据隔离**：测试严禁触碰真实数据目录，一律使用 `tempfile` 创建独立临时目录。
3. **凭据安全**：严禁将 Token、密码等敏感凭据写入代码、日志、Git 提交或界面。
4. **最小改动范围**：仅修改当前任务涉及的调用链与函数邻域。范围外问题只记录位置、现象与影响，不自行顺手修复；若阻塞当前任务，先说明再继续。
5. **保护工作区**：动手前先检查 `git status` 与当前 `diff`，严禁覆盖、撤销或混入与任务无关的用户修改。

## 3. 架构与编码约束

- **UI 只消费快照**：`loom-ui` 只绘制，不直接做 SQL/I/O；查询经后台执行器或 `loom-core` 产生 `Arc` 快照。
- **单实例锁**：Windows 命名互斥体活到进程结束，双开被拒属于预期设计行为。
- **路径约定**：debug → 仓库根 `data/`；release → exe 同级 `data/`；`LOOM_DATA_DIR` 可覆盖。
- **旧数据兼容**：`data/app.db` 旧表一律不 drop；`schedules` 读时按 action 白名单过滤，不能因旧动作反序列化失败而重置。
- **禁用原生弹窗**：确认/提示统一用应用内组件。

## 4. 测试与验证

- `cargo test --workspace`（设 `TMP`/`TEMP` 到工作区内）
- `cargo clippy --all-targets`
- 真实 `data/` 只读回归：启动 `loom.exe`，确认五个能力页可正常加载、`data/` 未被改动。

## 5. 版本与发布

- 仅在用户明确确认发布时才升级版本号与执行发布流程，平时改动不主动升版。

## 6. Git 与提交

- 提交署名以当前仓库 Git 配置为准，不擅自修改。
- 执行 Git 提交任务时，需同时完成本地 `commit` 并同步 `push` 至远端仓库。

## 7. 交付报告

任务完成后简要汇报修改内容、涉及文件、测试结果、版本变化与遗留问题。
