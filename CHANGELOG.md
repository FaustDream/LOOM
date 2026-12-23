# 更新日志

## LOOM（重写）

- 名称由 AI Manager 改为 LOOM，架构切换为 Rust + GPUI Kit 单二进制原生窗口。
- 移除账号管理、会话库、签到/旅行/积分、模型额度与本机 HTTP/WebView/Node 前端链。
- 迁入日志、订单归集、媒体资料库、媒体下载、设置与定时任务。
- 单实例锁、设计令牌、偏好持久化；保留 `data/` 与 `data/backups/` 运行期数据兼容。
