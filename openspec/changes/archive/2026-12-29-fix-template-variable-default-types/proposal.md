# Proposal

## Why

管理台模板表单的"默认值"是纯文本输入框（`web/src/components/forms/TemplateForm.vue` 的 `<input v-model="v.default">`），入库一律是 JSON 字符串，用户填 `0` 存的是 `"0"`；而 minijinja 2.x 的比较运算对类型不同的值**按 `ValueKind` 排序**（`Undefined < None < Bool < Number < String`，类型不同直接返回类型序、不做数值转换），所以任何字符串都"大于"任何数字：`{% if bad > 0 %}` 在 `bad` 取字符串默认值 `"0"` 时为**真**。结果是凡走到默认值的路径——心跳失联/恢复通知（只注入 5 个变量，其余全落默认值）、脚本漏传变量的推送、模板预览——条件分支全部走反。实测（v0.4.0）：一个心跳绑定标题为 `【{{ model }}】服务状态{% if bad > 0 %} · {{ bad }} 个异常{% endif %}`、正文含 `{% if bad > 0 %}**⚠️ 请关注异常服务**` 的模板，`bad` 默认值填 `0`，飞书收到的告警同时写着"**0 个异常**"和"**⚠️ 请关注异常服务**"。Jinja2 对该表达式会抛 `TypeError`，minijinja 却静默为真，错误无法在保存与语法校验阶段暴露。

## What Changes

- **模板默认值标量类型化（渲染入口统一收口）**：`tmpl::extract_defaults` 在提取默认值时，把"恰好是 JSON 数字或布尔字面量"的字符串默认值转换为真实 JSON 类型（`"0"` → `0`、`"1.5"` → `1.5`、`"true"` → `true`），其余字符串保持原样（`"007"`、`"1e3"`、`"+1"`、`"-0"`、`"null"`、`"树莓派 3B+"`、空串等均不变）；已是数字/布尔/数组/对象的默认值与 `null` 跳过逻辑保持不变。该函数是推送、模板预览、任务测试与心跳通知共用的**唯一**合并入口，一处修复全覆盖；存量模板无需迁移、无需重新保存即生效。
- **管理台预览去遮蔽**：`web/src/shells/MatrixShell.vue` 查看态模板只读预览（`selectRow`）与 `web/src/components/forms/TemplateForm.vue` 编辑已保存模板时的初始 `sampleJson`（`hydrate(t)`）不再把 `v.default` 复制成字符串调用方变量遮蔽服务端转型，统一默认传 `{}` 交由服务端 `extract_defaults` 渲染（保留新建空白模板与三套预设 `applyPreset` 的示例 JSON），同步重新构建 `web/dist`。
- **BREAKING（边缘写法）**：
  1. 数字字面量字符串比较（如 `{% if bad == "0" %}`）在默认值 `"0"` 下结果由真变假（`bad` 现在是数字 `0`），需改写为 `{% if bad == 0 %}` 或 `{% if bad|string == "0" %}`；
  2. 布尔字面量字符串比较（如旧版为绕过 `"false"` 非空恒真而写的 `{% if flag == "true" %}` / `{% if flag == "false" %}`）在默认值路径上结果改变，需改写为 `{% if flag %}` / `{% if not flag %}`（或 `{% if flag == true %}`）；
  3. 直接插值输出布尔默认值（`{{ flag }}`）时，输出由旧版字符串小写 `true`/`false` 变为 Jinja2 规范的 `True`/`False`。
- **调用方变量不做任何转换**：调用方传什么类型就是什么类型，传字符串 `"0"` 的行为不变（与 Jinja2 一致，跨类型比较由模板作者负责，可用 `|int` 显式转换）。
- **不改**前端默认值输入控件（不新增类型选择器）、表结构、导入导出格式与任何 API 协议。
- **文档**：`docs/自研消息网关设计文档.md`、`README.md` 与 `README.en.md` 同步补齐默认值类型规则、布尔默认值边缘差异、minijinja 2 跨类型比较 semantics 及 `GET /push/<token>?k=v` 查询参数恒为字符串需 `|int` 的注记。

## Non-goals

- 不在前端增加类型选择器，也不在创建/更新/导入时改写 `variables_json`：存量数据仍需渲染期修正，且会把同一条规则复制到三处写入路径。
- 不对调用方传入的变量做数值猜测。
- 不处理心跳"按设备注入自定义变量"（独立议题，另起 change），不处理 `push_logs` 缺触发来源标记。

## Capabilities

### New Capabilities

（无）

### Modified Capabilities

- `template-rendering`: 「统一的默认值提取与变量合并」要求中"从模板 `variables_json` 中提取字符串默认值"改为"提取标量类型化默认值"——数字/布尔字面量的字符串默认值以真实 JSON 类型进入合并，使 `{% if bad > 0 %}` 一类条件在默认值路径上得到正确结果。

## Impact

- **后端代码**：`crates/server/src/tmpl.rs`（`extract_defaults` / `typed_scalar` 实现与 `clippy` 零警告细节优化 + 单测）与 `crates/server/src/api_admin.rs`（`templates_preview` 单测）。零新增 Cargo 依赖。
- **前端与内嵌产物**：`web/src/shells/MatrixShell.vue`、`web/src/components/forms/TemplateForm.vue` 及重新构建后的入库 `web/dist`（不新增控件或前端依赖）。
- **行为影响面**：`push.rs`（`/api/push`、`/push/:token`、心跳 `trigger_internal_push`）、`api_admin.rs`（`templates_preview`、`tasks_test`、模板渲染）四条渲染路径全部经由 `merge_vars` → `extract_defaults`，自动受益；管理台查看态与编辑态默认预览同样走服务端 `extract_defaults`，不再被前端自拼的字符串默认值遮蔽；API 与表结构不变。
- **兼容性**：存量模板中"数字或布尔字面量字符串默认值 + 以字符串字面量比较"（如 `{% if bad == "0" %}`、`{% if flag == "true" %}`）的边缘写法及直接插值 `{{ flag }}`（由 `true`/`false` 变为 `True`/`False`）会受影响，内置三套模板预设与现有测试均不含上述写法。
- **文档**：`docs/自研消息网关设计文档.md`、`README.md`、`README.en.md`（中英同步）。
- **资源预算**：零新增依赖，release 二进制与常态 RSS 无可测变化。
