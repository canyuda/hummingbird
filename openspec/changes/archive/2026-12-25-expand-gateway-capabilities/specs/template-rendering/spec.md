# Spec Delta

## REMOVED Requirements

### Requirement: 保留纯字符串变量渲染契约
**Reason**: 为直接兼容 Prometheus Alertmanager、Grafana、Uptime Kuma 等监控工具的原始 JSON 载荷，模板渲染升级为支持完整 JSON 类型与 Jinja2 语法的模板引擎，不再把数字或布尔变量静默渲染为空串。
**Migration**: 既有 `{{host}}` 字符串占位符与缺失键渲染为空串的行为保持兼容；仅此前依赖“传入数字/布尔值输出空串”的调用方需改为显式传入空串或使用模板条件表达式。

## ADDED Requirements

### Requirement: Jinja2 完整 JSON 变量渲染与语法支持

模板渲染 SHALL 支持完整 JSON 类型变量（字符串、数字、布尔值、数组与嵌套对象）以及 Jinja2 语法（点路径取值、条件分支 `if` 与循环 `for`）；缺失键仍渲染为空串，既有 `{{var}}` 写法保持兼容，非法模板语法 SHALL 返回明确错误（400）。

#### Scenario: 渲染 Alertmanager 风格数组与数字变量

- **WHEN** 模板包含 `{% for a in alerts %}[{{ a.labels.severity }}] {{ a.labels.alertname }}{% endfor %} 共{{ count }}条`，传入 `{"alerts": [{"labels": {"severity": "critical", "alertname": "DiskFull"}}], "count": 1}`
- **THEN** 渲染输出 `[critical] DiskFull 共1条`

#### Scenario: 缺失变量与既有简单模板兼容

- **WHEN** 模板为 `{{host}}-{{missing}}` 且变量仅含 `{"host": "pi"}`
- **THEN** 渲染输出 `pi-`，缺失键仍为空串

#### Scenario: 创建或更新非法语法模板被拒

- **WHEN** 提交包含未闭合语法标签（如 `{% if x %}`）的模板进行保存或预览
- **THEN** 返回 400 与明确语法错误提示

### Requirement: 模板格式（text / markdown）

模板 SHALL 支持 `format` 字段（`text` | `markdown`，默认 `text`），并在创建、更新、列表与投递渲染结果中透传该格式供渠道选择原生协议或优雅降级。

#### Scenario: 创建并读取 Markdown 模板

- **WHEN** 调用 `POST /api/templates` 创建 `format: "markdown"` 的模板并查询 `GET /api/templates`
- **THEN** 模板列表回传 `format: "markdown"`，未显式传入时默认 `"text"`
