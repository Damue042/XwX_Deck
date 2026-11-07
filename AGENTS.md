# XwX Deck 开发约定

修改前阅读 [产品范围](docs/product.md)、[仓库边界](docs/repository-boundary.md) 和 [交互与设计约定](docs/ux-product-requirements.md)。

- 保持应用身份、数据目录与发布渠道稳定。新安装没有 API 连接。
- 不引入配置同步、Excel 转换、默认连接或专用 Provider 别名。
- 用户最后一次明确选择必须保留；配置写入不依赖远端目录健康。明确选择直接覆盖相关冲突字段，保留无关外部配置，不要求二次接管。
- Trace 新配置默认上限 1 GB 并开启超出上限自动清理；已有明确容量与清理选择必须保留。手动删除与索引修复仅由用户发起。对话诊断只读 SQLite 元数据和 JSONL 第一条 session_meta，不读取对话正文。
- 验证使用隔离的配置目录和本地测试服务。界面变更需要真实渲染与交互检查；模型/Gateway 变更需要实际请求回归。
- 常规检查：`npm run compile`、`npm run test:built`、`npm run test:upstream`、`npm run check:public-boundary`、`npm run check:workflows`。发布或安装遵循用户当次明确范围。

## 唯一运行架构与文档

后端只维护 Rust/Tauri。
产品代码位于 `src-native`、`src/renderer` 和 `src/shared`。
默认构建不得引入第二套后端或桌面运行时。
Toast 高于应用内所有弹窗、菜单和引导层。
修改后执行 `npm run check:runtime-boundary`。

中文技术文档遵循阮一峰的写作规范。
界面、组件说明和状态文案不使用间隔号作为分隔符，优先使用布局、空隙、括号或完整短句。
执行要求见 [写作准则](docs/documentation-style-guide.md)。
当前结果以 [整合验收](docs/maintenance/integration-acceptance.md) 为准。

## 开发与测试范围

按 [开发流程](docs/development-testing-workflow.md) 定义状态与断言。
Trace 改动按 [状态矩阵](docs/maintenance/trace-state-acceptance.md) 选测。
当前版本没有旧发行版本兼容需求。
不得添加其他产品的目录、凭据或更新源迁移。
正常重启保留本版数据，未来原生更新仍分平台验收。

## 用户操作必须执行

- 配置写入完成后立即释放操作锁。统计刷新等展示依赖不得继续占锁、吞掉下次点击或覆盖后续选择；回归须延迟刷新并执行下一次可见操作。

- 修复执行路径时复用既有控件。未经用户要求，不新增 Trace 过渡标签、状态区或反向操作按钮；原开关在切换期间继续接受最新意图。

- 服务、模型和官方订阅的明确选择本身就是目标字段的写入授权。清除冲突的路由、认证和模型目录字段。格式损坏的可写配置先备份再重建。
- 恢复运行、Trace 开关和退出使用相同规则。关闭和退出直接中断活动请求及工具等待，不用外部修改、旧恢复记录或活动请求拒绝操作。
- 保留无关字段、其他服务、登录和历史。独立动作分别执行，失败不回滚最新选择；实际系统调用失败如实报告，停止和退出仍须完成。
- 运行操作意图、主页面和多客户端回归，核对文件、监听和进程结果。禁止重新加入冲突拒绝、活动请求阻断和二次接管逻辑。
