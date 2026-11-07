# 工程文档

最新共享功能、Windows 验证和 Mac 接续见 [本轮核对](maintenance/public-parity-20261107.md)。

模型目录的算法优化、资料失效规则和大量模型实测见 [模型目录索引优化验收](model-catalog-index-acceptance.md)。

2026-10-27 Windows 最新本地候选见 [备份与交互验收](backup-history-windows-acceptance.md)。制品已验证，尚未发布。

使用说明从 [快速开始](getting-started.md) 阅读。
本文按用途组织源码维护文档。

## 产品与架构

- [产品范围](product.md)
- [交互与设计约定](ux-product-requirements.md)
- [运行架构](architecture.md)
- [仓库与隐私边界](repository-boundary.md)
- [开发说明](development.md)

## 开发与验证

- [开发与测试流程](development-testing-workflow.md)
- [功能与测试清单](core-functional-acceptance-checklist.md)
- [测试策略](testing-strategy.md)
- [Trace 状态矩阵](maintenance/trace-state-acceptance.md)
- [脚本入口映射](test-coverage-map.md)
- [中文写作准则](documentation-style-guide.md)
- [发布流程](github-release.md)

## 技术专题

- [VS Code Copilot 模型接入](vscode-copilot-models.md)
- [配置、目录与路由](provider-setup-and-routing.md)
- [模型能力维护](model-capability-maintenance.md)
- [通用客户端接入](universal-trace-gateway.md)
- [会话路由](session-routing.md)
- [Trace 捕获与恢复](trace-capture-session-recovery.md)
- [Codex 第三方模型网关](codex-desktop-third-party-model-gateway.md)
- [Codex 上下文可移植性](codex-context-compaction-portability.md)
- [Codex 接入 Anthropic Messages](codex-claude-anthropic-messages-integration.md)

## 维护记录

[维护记录索引](maintenance/README.md) 汇总当前验收状态与专项记录。
每份记录只代表其中注明的源码、平台、制品和检查范围。
