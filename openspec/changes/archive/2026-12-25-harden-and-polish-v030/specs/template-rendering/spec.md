# Spec Delta

## ADDED Requirements

### Requirement: 免保存模板草稿渲染预览

管理 API SHALL 提供 `POST /api/templates/preview`（受会话与 CSRF 守卫），接受 `title_tpl`、`body_tpl`、`variables`（默认值定义，可选）、`format`（默认 `text`）与 `sample_vars`（测试 JSON 变量），在不写入数据库的前提下执行语法校验并返回渲染结果；语法非法或 `format` 非法 SHALL 返回 400。

#### Scenario: 预览未保存模板草稿

- **WHEN** 管理员调用 `POST /api/templates/preview` 传入 Jinja2 `for` 循环草稿与样例 Alertmanager JSON
- **THEN** 返回 200 及渲染后的 `title`、`body` 与 `format`，且数据库模板列表不变

#### Scenario: 草稿语法错误返回 400

- **WHEN** 管理员调用 `POST /api/templates/preview` 传入未闭合标签 `{% if x %}`
- **THEN** 返回 400 与明确语法错误提示
