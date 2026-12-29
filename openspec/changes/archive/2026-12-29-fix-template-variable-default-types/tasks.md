# Tasks

> 按依赖顺序分 3 组推进；修 bug 先写复现测试再修（AGENTS.md），零新增 Cargo 依赖、零 Schema 变更、前端预览修复同步重编入库 `web/dist`，每个任务自带验证。

## 1. 复现测试先行（修复前必红）

- [x] 1.1 在 `crates/server/src/tmpl.rs` 的 `tests` 新增 `numeric_string_default_compares_as_number`：用 `render_message_with_format` 渲染标题 `服务{% if bad > 0 %} · {{ bad }} 个异常{% endif %}`、默认值 `[{"key":"bad","default":"0"}]`、调用方变量 `{}`，断言标题为 `服务`；同一测试覆盖 `"false"` 默认值在 `{% if warn %}告警{% endif %}` 下为空串、`"007"`/`"null"`/`" 0"` 默认值保持字符串（`{{ code }}` 渲染 `007`、`{{ note }}` 渲染 `null`、`{{ pad }}` 渲染 ` 0`）、调用方传 `{"bad":"3"}` 时 `{% if bad == "3" %}str{% endif %}` 渲染 `str`（证明未被转型为数字）；运行 `cargo test -p hummingbird tmpl::` 确认新测试**在修复前失败**（标题为 `服务 · 0 个异常`）
- [x] 1.2 在 `crates/server/src/api_admin.rs` 的 `tests` 为 `templates_preview` 补一例 HTTP 层复现：`variables: [{"key":"bad","default":"0"}]`、`title_tpl: "告警{% if bad > 0 %} · {{ bad }} 个异常{% endif %}"`、不传 `sample_vars`，断言 `body["title"] == "告警"`；运行 `cargo test -p hummingbird api_admin::tests::templates_preview` 确认修复前失败

## 2. 修复实现

- [x] 2.1 在 `crates/server/src/tmpl.rs` 的 `extract_defaults` 实现 design D2 规则：字符串默认值经 `serde_json::from_str::<Value>` 解析为有限 `Number` 或 `Bool`、且 `serde_json::to_string(&v)` 与原串精确相等时取转型值，否则保留原字符串；非字符串默认值与 `null` 的既有分支不变；同步更新函数文档注释（中文：说明转型规则，以及 minijinja 2 按 `ValueKind` 全序比较、任意字符串恒大于任意数字的背景）；运行 `cargo test -p hummingbird tmpl::` 确认 1.1 转为通过且既有 `extract_defaults_preserves_json_values`、`merge_and_render_message_with_format` 不回归，再运行 `cargo test -p hummingbird api_admin::tests::templates_preview` 确认 1.2 转为通过
- [x] 2.2 在 `crates/server/src/tmpl.rs` 优化 `extract_defaults` / `typed_scalar` 细节：直接消费 `Value::Object` 键值避免冗余 `.clone()`，用 `.is_ok_and(|t| t == *s)` 替代 `.map_or(false, ...)` 消除 `clippy::unnecessary_map_or`；在单测补充布尔默认值 `{{ warn }}` 输出 `False` 与整值浮点 `"1.0"` 渲染输出 `"1.0"` 的断言；运行 `cargo clippy -p hummingbird --all-targets -- -D clippy::unnecessary_map_or`（并确认 `tmpl.rs` 0 clippy 警告）与 `cargo test -p hummingbird tmpl::` 确认 0 警告通过
- [x] 2.3 消除管理台模板预览对默认值的字符串遮蔽：`web/src/shells/MatrixShell.vue` 查看态 `selectRow` 改为 `act.renderTemplateSample(item, {})`；`web/src/components/forms/TemplateForm.vue` 编辑已保存模板 `hydrate(t)` 时将 `sampleJson` 初始化为 `'{}'`（保留新建空白模板与 `applyPreset` 预设的示例 JSON 不变）；运行 `cd web && npm run build` 更新入库产物 `web/dist`

## 3. 全量回归、文档与预算核验

- [x] 3.1 运行 `cargo clippy -p hummingbird --all-targets -- -D clippy::unnecessary_map_or`（并确认 `tmpl.rs` 0 clippy 警告）与 `cargo test -p hummingbird` 确认单元与 `http_e2e` 集成测试全部通过且 0 警告；运行 `cargo build --release -p hummingbird` 确认内嵌新 `web/dist` 后 0 警告且 `target/release/hummingbird.exe` 体积相对基线（`4.4 MB`）符合预算
- [x] 3.2 在 `docs/自研消息网关设计文档.md`（v0.16 修订条目与 §4 `variables_json` 注记）、`README.md` 与 `README.en.md` 同步补齐：① 布尔默认值边缘破坏性说明（`{% if flag == "true" %}` 需改为 `{% if flag %}`，直接插值 `{{ flag }}` 按 Jinja2 输出 `True`/`False`）；② `GET /push/<token>?k=v` 查询参数恒为字符串调用方变量、数值比较需用 `|int`（中英保持同步）
