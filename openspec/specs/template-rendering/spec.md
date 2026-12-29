# template-rendering Specification

## Purpose

统一模板默认值提取、变量合并、标题/正文消息渲染与 64KB 体积校验语义，保证推送、模板预览与任务测试遵循同一渲染行为并保留既有的纯字符串变量契约。

## Requirements

### Requirement: 统一的默认值提取与变量合并

模板渲染、推送发送与任务测试 SHALL 统一使用 `defaults < caller variables` 的合并规则：先从模板 `variables_json` 中提取默认值，其中**恰好构成 JSON 数字或布尔字面量的字符串默认值 SHALL 以对应的 JSON 数字/布尔类型进入合并**（如 `"0"` → `0`、`"1.5"` → `1.5`、`"true"` → `true`），其余字符串、已是非字符串的 JSON 值与 `null` 的既有处理保持不变；再用调用方提供的变量原样覆盖（不对调用方变量做任何类型转换）。任何渲染路径（含失联告警内部触发的推送）均不得丢弃合法默认值或出现冗余不一致。

#### Scenario: 未传变量时回退模板默认值

- **WHEN** 模板定义 `host` 默认值为 `"pi"`、`status` 默认值为 `"ok"`，调用方仅传 `{"host": "mac"}`
- **THEN** 渲染预览、推送与任务测试均得到 `host = "mac"`、`status = "ok"`

#### Scenario: 数字字面量字符串默认值按数值参与比较

- **WHEN** 模板定义 `bad` 默认值为 `"0"`，模板含 `{% if bad > 0 %}异常{% else %}正常{% endif %}`，调用方未传 `bad`
- **THEN** 渲染输出 `正常`（`bad` 以数字 `0` 参与比较，而非字符串 `"0"`）

#### Scenario: 布尔字面量字符串默认值按布尔参与条件

- **WHEN** 模板定义 `warn` 默认值为 `"false"`，模板含 `{% if warn %}告警{% endif %}|{{ warn }}`，调用方未传 `warn`
- **THEN** 条件分支判定为假且直接插值按 Jinja2 布尔格式输出，渲染结果为 `|False`（而非将非空字符串 `"false"` 判为真或输出小写 `false`）

#### Scenario: 非字面量字符串默认值保持字符串

- **WHEN** 模板定义 `code` 默认值为 `"007"`、`host` 默认值为 `"pi3b"`、`note` 默认值为 `"null"`、`pad` 默认值为 `" 0"`，调用方均未传
- **THEN** 四者仍以字符串进入合并，`{{ code }}` 渲染 `007`，`{{ note }}` 渲染 `null`（不会被当作数字或跳过）

#### Scenario: 调用方传入的变量不做类型转换

- **WHEN** 模板定义 `bad` 默认值为 `"0"`，调用方传入 `{"bad": "3"}`（字符串）
- **THEN** `bad` 在渲染中保持调用方给的字符串 `"3"`，默认值类型规则不作用于调用方变量

#### Scenario: 存量模板无需重新保存即生效

- **WHEN** 对变更前已入库、默认值为 `"0"` 的模板直接发起推送且不传该变量
- **THEN** 条件判定与新建模板一致（按数字 `0`），无需迁移、重新保存或重新导入

#### Scenario: 失联告警通知走默认值路径时分支正确

- **WHEN** 失联告警触发通知，其绑定模板定义 `bad` 默认值为 `"0"`，标题含 `{% if bad > 0 %} · {{ bad }} 个异常{% endif %}`、正文含 `{% if bad > 0 %}**⚠️ 请关注异常服务**{% endif %}`，且通知仅注入心跳变量
- **THEN** 渲染出的标题不含"个异常"、正文不含"请关注异常服务"

#### Scenario: 管理台查看与编辑模板预览默认走服务端类型化默认值

- **WHEN** 管理员在管理台查看已保存模板详情预览（调用 `POST /api/templates/:id/render`）或打开已保存模板编辑表单未填写覆盖变量直接执行草稿预览（调用 `POST /api/templates/preview`），且模板定义 `bad` 默认值为 `"0"`、标题含 `{% if bad > 0 %}异常{% else %}正常{% endif %}`
- **THEN** 前端不将模板默认值作为字符串调用方变量回传遮蔽，预览渲染输出 `正常`，与无参真实推送一致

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

### Requirement: 统一的渲染后 64KB 体积上限判定

渲染后的完整消息（`title` 与 `body` 字节长度之和）超过 `64 * 1024` 字节时，推送流程 SHALL 在发送前判定为确定性失败（`message exceeds 64KB`），不发起发送也不触发重试。

#### Scenario: 渲染结果超限拦截

- **WHEN** 模板渲染后的 `title.len() + body.len() > 65536`
- **THEN** 该条推送结果返回 `status: "failed"`、`retries: 0`、`error: "message exceeds 64KB"`，不调用出站发送

### Requirement: 免保存模板草稿渲染预览

管理 API SHALL 提供 `POST /api/templates/preview`（受会话与 CSRF 守卫），接受 `title_tpl`、`body_tpl`、`variables`（默认值定义，可选）、`format`（默认 `text`）与 `sample_vars`（测试 JSON 变量），在不写入数据库的前提下执行语法校验并返回渲染结果；语法非法或 `format` 非法 SHALL 返回 400。

#### Scenario: 预览未保存模板草稿

- **WHEN** 管理员调用 `POST /api/templates/preview` 传入 Jinja2 `for` 循环草稿与样例 Alertmanager JSON
- **THEN** 返回 200 及渲染后的 `title`、`body` 与 `format`，且数据库模板列表不变

#### Scenario: 草稿语法错误返回 400

- **WHEN** 管理员调用 `POST /api/templates/preview` 传入未闭合标签 `{% if x %}`
- **THEN** 返回 400 与明确语法错误提示
