# Claude Auto 协议转换诊断

2026-11-13。

## 已确认的问题

Claude Code 2.1.322 的 Opus 请求可携带 `safeguards`。原生 Messages 转发保留它及 `safeguard_results`，Messages 转 Responses 的字段重建不支持这项检查。主模型为 Opus 不代表这条链路支持 Auto 检查。

## 本次处理

Gateway 按实际选定协议判断。带有安全检查的 Messages 请求需要转换时，返回 HTTP 400 和明确原因，不发送上游请求。提示用户选择支持该检查的原生 Messages 连接。缺失、null 或空列表不视为检查请求。

不改 Auto、Bypass、分类模型或客户端设置。不伪造检查结果，不把未执行的检查标为通过，也不替用户改用本地分类器。原生 Messages 继续透传；透传成功不证明第三方上游真正执行了安全检查。

## 回归入口

- Rust 单元测试：`safeguard_detection_preserves_empty_requests_and_rejects_unknown_shapes`。
- Gateway 回归：`node tools/native/claude-safeguards-test.mjs`，已加入后端测试集合。
- 既有普通协议转换：`node tools/native/protocol-test.mjs`。

测试使用隔离配置与本机合成上游，不连接真实服务，不执行工具。合成返回值仅验证透传，不作为真实 Auto 权限判定验收。本次不改变原生 Messages 上游不支持检查时的行为。

## 本次验证结果

独立调试构建通过。Rust 全量测试与严格 Clippy 通过；新增 Gateway 8 项、既有协议回归 29 项通过。文档检查及运行时边界检查通过。未替换正式程序，未发布；真实 Claude 会话与第三方服务端检查仍待验收。

## 集成验证

已本地合入，303 项共享源码及基线一致。本仓库 Rust 350 项通过、3 项忽略。严格 Clippy、新增安全检查 8 项、原有协议回归 25 项、文档与运行时边界检查通过。新构建二进制的独立边界回归通过。

本次使用调试构建。未替换正式程序、未推送、未发布，未完成真实服务端 Auto 判定验收。既有全量测试和历史审计问题不属于本次修复范围，不能据以上专项结果声称全量验收通过。
