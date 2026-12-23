# Security Policy

LOOM 是纯本机单二进制应用，不提供本机 HTTP 服务，不上传运行期数据。

- 运行期数据（含备份）只存于本机 `data/`，不入库、不上传。
- 数据源密钥使用 Windows DPAPI 加密，绑定当前 Windows 用户。
- 请勿将 Token、密码等凭据写入代码、日志或 Git 提交。
- 发现安全问题请通过 GitHub 私有漏洞报告提交，不要在公开 Issue 中附凭据或数据。
