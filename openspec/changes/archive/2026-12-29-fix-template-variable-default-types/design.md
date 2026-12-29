# Design

## Context

动机见 proposal.md「Why」。与方案相关的现状与约束：

- **唯一合并入口**：全部渲染路径——`push.rs` 的 `do_push`（`/api/push`、`/push/:token`、心跳 `trigger_internal_push`）与 `api_admin.rs` 的 `templates_preview` / `tasks_test` / 模板渲染——都经由 `tmpl::render_message_with_format` → `merge_vars` → `extract_defaults`。`render_message`（纯文本便捷入口）在 crate 内无外部调用方。
- **现状实现**：`extract_defaults` 解析 `[{key,desc,default}]`，对非 `null` 的 `default` 原样 `clone()`；数据模型本身已支持数字/布尔/数组/对象默认值（单测 `extract_defaults_preserves_json_values`），但管理台 `TemplateForm.vue` 的默认值控件是纯文本 `<input v-model>`，**只能产出字符串**。
- **minijinja 2.24.0 比较 semantics**：`impl Ord for Value` 先比较 `ValueKind`，不同类型直接返回类型序不做数值转换；`PartialOrd` 即该全序。`ValueKind` 声明顺序为 `Undefined < None < Bool < Number < String < Bytes < Seq < Map…`，故任意字符串 `>` 任意数字；非空字符串（含 `"false"`）为真值。Jinja2 对 `"0" > 0` 抛 `TypeError`，minijinja 静默为真，语法校验无法拦截。
- **存量测试与预设**：内置三套模板预设、`crates/` 与 `tests/` 下的测试均不含"数字字面量字符串默认值"，无既有行为依赖。
- **约束**：零新增 Cargo 依赖、零 Schema 变更、最小 diff；零新增前端依赖与控件，重编内嵌 `web/dist` 保持体积与预算基线不变。

## Goals / Non-Goals

**Goals:**

- 在唯一入口 `extract_defaults` 一处修复，使存量模板无需迁移即生效，并让推送 / 预览 / 任务测试 / 心跳通知四条路径行为一致，管理台查看与编辑预览同样体现类型化默认值、不受前端字符串遮蔽。
- 规则可预测：**"恰好是 JSON 数字或布尔字面量"才转型**，用户在文本框里看到什么就存什么，类型规则只在读取时统一施加。
- 回归测试在修复前必红。

**Non-Goals:**

- 不改前端输入控件（类型选择器 / 数字输入），不在 JS 侧复制类型转换规则，不改 `variables_json` 的存储形态与导入导出格式。
- 不在创建 / 更新 / 导入时改写默认值。
- 不对调用方变量做类型猜测。
- 不处理心跳按设备注入变量、`push_logs` 触发来源标记（见 proposal Non-goals）。

## Decisions

### D1：在渲染期 `extract_defaults` 转型，而非保存期或前端

| 方案 | 存量模板 | 覆盖路径 | 代价 |
|---|---|---|---|
| (a) 前端类型选择器 | 仍需重存 | 仅新建模板 | 新增 UI 概念与校验；规则散落前后端 |
| (b) 保存期归一化（create / update / import） | 仍需重存 | 三处写入路径 | 同一规则复制三份；API 直接写入仍可绕过 |
| **(c) 渲染期 `extract_defaults`** | **自动生效** | **全部渲染路径** | 存储仍是 `"0"`；每次渲染多一次微不足道的短串解析 |

选 (c)。存储形态保留"用户原样输入"是对齐现有导出 / 导入的最小选择；`extract_defaults` 已是全部路径的公共收敛点（`merge_vars` 的唯一前置）。

### D2：转型规则 = JSON 标量字面量且精确回环

对字符串默认值 `s`：`serde_json::from_str::<Value>(s)` 成功、结果为有限 `Number` 或 `Bool`，且 `serde_json::to_string(&v) == s` 时取 `v`，否则保留字符串。

| 输入 | 结果 |
|---|---|
| `"0"`、`"42"`、`"-3"` | 整数 |
| `"1.5"`、`"1.0"` | 浮点（minijinja 对整值浮点强制输出 `.0`，显示不变） |
| `"true"`、`"false"` | 布尔（直接插值按 Jinja2 输出 `True`/`False`） |
| `"007"`、`"1e3"`、`"+1"`、`"-0"`、`" 0"` | 保持字符串（不回环或非 JSON 字面量） |
| `"null"`、`"NaN"`、空串、任意普通文本 | 保持字符串（非数字 / 布尔，`"null"` 不得变成被跳过的 `null`） |

实现细节：`extract_defaults` 直接消费反序列化后的 `Value::Object` 键值免去冗余 `.clone()`，`typed_scalar` 使用 `.is_ok_and(|t| t == *s)` 保持 `cargo clippy` 零警告。

备选 Rust `str::parse::<i64>()` / `parse::<f64>()` 更宽松（`"+1"` → `1`、`"007"` → `7`），会悄悄改变可见输出；JSON 规则更严格，且与变量说明里已普遍使用的 JSON 记法（如"服务列表 [{name,status,detail}]"）一致。

### D3：调用方变量原样覆盖，不转型

调用方 JSON 的类型是调用方的契约，与 Jinja2 一致；若模板需要宽松处理，由作者显式写 `|int`（`builtins` 已启用）。`merge_vars` 的"默认值 < 调用方变量"顺序不变，因此调用方传 `"3"`（字符串）时仍是字符串。

### D4：无迁移、无数据改写

规则施加在读取侧，`templates.variables_json` 一个字节不动。回滚即回退二进制。

### D5：管理台预览默认传空覆盖对象 `{}`，保持类型规则单一真源

`MatrixShell.vue` 查看态 `selectRow`（调 `POST /api/templates/:id/render`）与 `TemplateForm.vue` 编辑已保存模板 `hydrate(t)`（预填 `sampleJson` 调 `POST /api/templates/preview`）原先都把 `v.default ?? ''` 复制为纯字符串调用方变量，导致 `caller_vars` 直接覆盖服务端 `extract_defaults`、在查看态和"保存后重开预览"中 100% 复现旧 bug，且编辑默认值后点预览被旧 `sampleJson` 遮蔽。

修复：`MatrixShell.vue` `selectRow` 改为传 `{}`，`TemplateForm.vue` 编辑已保存模板 `hydrate(t)` 将 `sampleJson` 初始化为 `'{}'`（保留新建空白模板的示例 JSON 与 `TEMPLATE_PRESETS` 中 `applyPreset` 的 `p.sampleJson` 不变），让服务端 `extract_defaults` 成为唯一真源，不在 JS 侧复制任何类型转换逻辑。

### D6：验证层次

- `tmpl.rs` 单测：`extract_defaults` 转型表（含全部"保持字符串"样例）；回归渲染 `{% if bad > 0 %}` 在默认值 `"0"` 下走 else 分支；`"false"` 默认值为假且 `{{ warn }}` 输出 `False`；整值浮点 `"1.0"` 渲染输出 `"1.0"`；调用方传字符串不被转型。
- `api_admin.rs` 单测：`POST /api/templates/preview` 携带 `variables: [{"key":"bad","default":"0"}]` 与条件分支，证明 HTTP 层经同一入口生效。
- 静态检查与构建：`cargo clippy -p hummingbird --all-targets -- -D clippy::unnecessary_map_or` 零报错且 `tmpl.rs` 0 clippy 警告；`cd web && npm run build` 更新内嵌 `web/dist` 后执行 `cargo build --release -p hummingbird`。
- 心跳路径复用 `do_push`，由上述入口级测试覆盖，不另起心跳专用测试。

## Risks / Trade-offs

- **[BREAKING 边缘写法]** 模板用字符串字面量比较数字或布尔样默认值，结果会发生变化：① `{% if bad == "0" %}` 在默认值 `"0"` 转为数字后由真变假，需改为 `{% if bad == 0 %}` 或 `{% if bad|string == "0" %}`；② 旧版为绕过 `"false"` 非空恒真而写的 `{% if flag == "true" %}` / `{% if flag == "false" %}` 在默认值转为布尔后结果改变，需改为 `{% if flag %}` / `{% if not flag %}`（或 `{% if flag == true %}`）；③ 直接插值 `{{ flag }}` 输出由小写 `true`/`false` 变为 Jinja2 规范的 `True`/`False` → 内置预设、测试与 `examples/` 均不含上述写法；在 proposal、设计文档与中英 README 变更说明中标注。
- **[字符串 `>=` 数字的其他写法]** 本修复只覆盖默认值；调用方传字符串数字（含 `GET /push/<token>?k=v` 一行流端点的查询串参数，其参数恒作为字符串进入调用方变量）的跨类型比较仍静默为真 → 与 Jinja2 一致，属模板作者责任；设计文档与中英 README 补 minijinja 2 比较 semantics 注记提醒用 `|int`。
- **[每次渲染多一次解析]** 每个变量一次 ≤ 数十字符的 `serde_json` 解析 → 可忽略，不引入分配之外的开销。
