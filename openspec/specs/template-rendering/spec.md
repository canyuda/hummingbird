# template-rendering Specification

## Purpose

统一模板默认值提取、变量合并、标题/正文消息渲染与 64KB 体积校验语义，保证推送、模板预览与任务测试遵循同一渲染行为并保留既有的纯字符串变量契约。

## Requirements

### Requirement: 统一的默认值提取与变量合并

模板渲染、推送发送与任务测试 SHALL 统一使用 `defaults < caller variables` 的合并规则（从模板 `variables_json` 中提取字符串默认值，再用调用方提供的变量覆盖），且不得丢弃合法字符串默认值或出现冗余不一致。

#### Scenario: 未传变量时回退模板默认值

- **WHEN** 模板定义 `host` 默认值为 `"pi"`、`status` 默认值为 `"ok"`，调用方仅传 `{"host": "mac"}`
- **THEN** 渲染预览、推送与任务测试均得到 `host = "mac"`、`status = "ok"`

### Requirement: 保留纯字符串变量渲染契约

模板占位符 `{{key}}` SHALL 仅替换字符串类型的值；缺失键或非字符串 JSON 值（如数字、布尔值）SHALL 继续渲染为空串，未闭合 `{{` 保持原样。

#### Scenario: 非字符串变量渲染为空串

- **WHEN** 调用方传入 `{"n": 42, "flag": true}` 渲染 `"{{n}}-{{flag}}"`
- **THEN** 输出 `"-"`，保持现有字符串变量契约不变

### Requirement: 统一的渲染后 64KB 体积上限判定

渲染后的完整消息（`title` 与 `body` 字节长度之和）超过 `64 * 1024` 字节时，推送流程 SHALL 在发送前判定为确定性失败（`message exceeds 64KB`），不发起发送也不触发重试。

#### Scenario: 渲染结果超限拦截

- **WHEN** 模板渲染后的 `title.len() + body.len() > 65536`
- **THEN** 该条推送结果返回 `status: "failed"`、`retries: 0`、`error: "message exceeds 64KB"`，不调用出站发送
