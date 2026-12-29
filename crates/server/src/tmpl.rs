// 模板引擎：纯同步 minijinja（禁用文件系统加载器，openspec expand-gateway-capabilities）。
// 支持完整 JSON 类型变量（字符串、数字、布尔、数组、嵌套对象）、if/for 与点路径取值；
// 缺失键仍静默渲染为空串（UndefinedBehavior::Chainable），兼容既有 {{host}} 写法。

use crate::channels::{MessageFormat, OutMessage};
use minijinja::{Environment, UndefinedBehavior};
use serde_json::{json, Map, Value};

pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;

fn build_env() -> Environment<'static> {
    let mut env = Environment::new();
    // 禁用加载器并允许链式未定义值静默转为空串，保持与既有 {{missing}} 行为兼容
    env.set_undefined_behavior(UndefinedBehavior::Chainable);
    env
}

/// 校验标题与正文模板语法；非法语法返回明确错误文案供 400 响应。
pub fn validate_syntax(title_tpl: &str, body_tpl: &str) -> Result<(), String> {
    let mut env = build_env();
    env.add_template("title", title_tpl)
        .map_err(|e| format!("invalid title template syntax: {e}"))?;
    env.add_template("body", body_tpl)
        .map_err(|e| format!("invalid body template syntax: {e}"))?;
    Ok(())
}

/// 渲染单个模板字符串；非法语法返回明确错误。
pub fn render_checked(template: &str, vars: &Value) -> Result<String, String> {
    let env = build_env();
    env.render_str(template, vars)
        .map_err(|e| format!("template render error: {e}"))
}

/// 宽松渲染入口（用于已入库模板快速渲染；语法异常返回空串并打日志）。
pub fn render(template: &str, vars: &Value) -> String {
    match render_checked(template, vars) {
        Ok(s) => s,
        Err(e) => {
            log::warn!("{e}");
            String::new()
        }
    }
}

/// 从模板 variables_json（[{key,desc,default}]）提取默认值映射表（保留非 null JSON 值）。
/// 管理台默认值控件是纯文本输入，"0"/"false" 入库为字符串；而 minijinja 2 按类型全序比较
/// （任意字符串恒大于任意数字、非空字符串恒为真），故恰为 JSON 数字/布尔字面量的字符串默认值
/// 在此转为真实类型（见 typed_scalar），其余字符串原样保留。
pub fn extract_defaults(vars_json: &str) -> Map<String, Value> {
    let arr: Vec<Value> = serde_json::from_str(vars_json).unwrap_or_default();
    let mut out = Map::new();
    for v in arr {
        let Value::Object(mut item) = v else {
            continue;
        };
        if let Some(Value::String(key)) = item.remove("key") {
            if let Some(default) = item.remove("default").filter(|d| !d.is_null()) {
                out.insert(key, typed_scalar(default));
            }
        }
    }
    out
}

/// 字符串默认值恰为 JSON 数字/布尔字面量且 to_string 精确回环时转为真实类型，否则原样返回
/// （"007"、"1e3"、"+1"、" 0"、"null" 等均保持字符串；serde_json 解析出的数字恒为有限值）
fn typed_scalar(default: Value) -> Value {
    let Value::String(s) = &default else {
        return default;
    };
    match serde_json::from_str::<Value>(s) {
        Ok(parsed @ (Value::Bool(_) | Value::Number(_)))
            if serde_json::to_string(&parsed).is_ok_and(|t| t == *s) =>
        {
            parsed
        }
        _ => default,
    }
}

/// 变量合并：模板默认值 < 调用方变量（完整保留 JSON 类型）
pub fn merge_vars(vars_json: &str, caller_vars: &Value) -> Value {
    let mut out = extract_defaults(vars_json);
    if let Some(extra) = caller_vars.as_object() {
        for (k, v) in extra {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// 合并变量并渲染为指定格式的 OutMessage
pub fn render_message_with_format(
    title_tpl: &str,
    body_tpl: &str,
    vars_json: &str,
    caller_vars: &Value,
    format: MessageFormat,
) -> Result<OutMessage, String> {
    let vars = merge_vars(vars_json, caller_vars);
    let title = render_checked(title_tpl, &vars)?;
    let body = render_checked(body_tpl, &vars)?;
    Ok(OutMessage { title, body, format })
}

/// 便捷渲染（默认 Text 格式）
pub fn render_message(
    title_tpl: &str,
    body_tpl: &str,
    vars_json: &str,
    caller_vars: &Value,
) -> OutMessage {
    let vars = merge_vars(vars_json, caller_vars);
    OutMessage {
        title: render(title_tpl, &vars),
        body: render(body_tpl, &vars),
        format: MessageFormat::Text,
    }
}

/// 渲染后消息字节上限校验（title + body ≤ 64KB）
pub fn validate_size(msg: &OutMessage) -> Result<(), &'static str> {
    if msg.title.len() + msg.body.len() > MAX_MESSAGE_BYTES {
        Err("message exceeds 64KB")
    } else {
        Ok(())
    }
}

/// 便于构造空变量对象（无测试依赖）
#[allow(dead_code)]
pub fn empty_vars() -> Value {
    json!({})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_known_vars_and_missing_is_empty() {
        let vars = json!({"host": "pi", "status": "ok"});
        assert_eq!(render("{{host}} is {{status}}", &vars), "pi is ok");
        assert_eq!(render("{{host}}-{{missing}}", &json!({"host": "pi"})), "pi-");
        assert_eq!(render("{{a.b.c}}", &json!({})), "");
        assert_eq!(render("plain text", &json!({})), "plain text");
        assert_eq!(render("{{a}}+{{a}}", &json!({"a": "1"})), "1+1");
        assert_eq!(render("{{  a  }}", &json!({"a": "x"})), "x");
        assert_eq!(render("{{a}}{{b}}", &json!({"a": "x", "b": "y"})), "xy");
    }

    #[test]
    fn renders_full_json_types_and_alertmanager_loop() {
        // minijinja 遵循 Jinja2 习惯输出布尔值为 True/False（数字直出）
        assert_eq!(render("{{n}}-{{flag}}", &json!({"n": 42, "flag": true})), "42-True");
        let tpl = "{% for a in alerts %}[{{ a.labels.severity }}] {{ a.labels.alertname }}{% endfor %} 共{{ count }}条";
        let payload = json!({
            "alerts": [{"labels": {"severity": "critical", "alertname": "DiskFull"}}],
            "count": 1
        });
        assert_eq!(render(tpl, &payload), "[critical] DiskFull 共1条");
        let cond = "{% if status == 'firing' %}告警{% else %}恢复{% endif %}";
        assert_eq!(render(cond, &json!({"status": "firing"})), "告警");
        assert_eq!(render(cond, &json!({"status": "resolved"})), "恢复");
    }

    #[test]
    fn invalid_syntax_is_rejected() {
        assert!(validate_syntax("ok {{host}}", "{% if x %}").is_err());
        assert!(validate_syntax("{{a} text", "body").is_err());
        assert!(render_checked("{% for x in arr %}", &json!({})).is_err());
    }

    #[test]
    fn extract_defaults_preserves_json_values() {
        assert!(extract_defaults("not json").is_empty());
        assert!(extract_defaults("[]").is_empty());
        let vars = r#"[{"key":"host","default":"pi"},{"key":"n","default":5},{"key":"empty","default":null}]"#;
        let map = extract_defaults(vars);
        assert_eq!(map.get("host"), Some(&json!("pi")));
        assert_eq!(map.get("n"), Some(&json!(5)));
        assert!(!map.contains_key("empty"));
    }

    #[test]
    fn numeric_string_default_compares_as_number() {
        // 管理台默认值是纯文本输入，"0"/"false" 入库为字符串；minijinja 2 按类型全序比较
        // （任意字符串恒大于任意数字、非空字符串恒为真），修复前下方标题渲染为"服务 · 0 个异常"。
        let defs = r#"[{"key":"bad","default":"0"},{"key":"warn","default":"false"},
                        {"key":"code","default":"007"},{"key":"note","default":"null"},{"key":"pad","default":" 0"}]"#;
        let msg = render_message_with_format(
            "服务{% if bad > 0 %} · {{ bad }} 个异常{% endif %}",
            "{% if warn %}告警{% endif %}|{{ warn }}|{{ code }}|{{ note }}|{{ pad }}",
            defs,
            &json!({}),
            MessageFormat::Text,
        )
        .unwrap();
        assert_eq!(msg.title, "服务");
        assert_eq!(msg.body, "|False|007|null| 0");

        // 调用方变量不做类型转换：传字符串 "3" 仍是字符串
        let msg = render_message_with_format(
            r#"{% if bad == "3" %}str{% endif %}"#,
            "",
            defs,
            &json!({"bad": "3"}),
            MessageFormat::Text,
        )
        .unwrap();
        assert_eq!(msg.title, "str");

        // 文档示例核验：边缘写法迁移为 {% if bad == 0 %}；调用方传字符串数字用 |int
        let msg = render_message_with_format(
            "{% if bad == 0 %}zero{% endif %}|{% if n|int > 0 %}pos{% endif %}",
            "",
            defs,
            &json!({"n": "3"}),
            MessageFormat::Text,
        )
        .unwrap();
        assert_eq!(msg.title, "zero|pos");

        // 转型表：恰好是 JSON 数字/布尔字面量（to_string 回环相等）才转型，其余保持字符串
        let map = extract_defaults(
            r#"[{"key":"a","default":"1.5"},{"key":"b","default":"1.0"},
            {"key":"c","default":"true"},{"key":"d","default":"1e3"},{"key":"e","default":"+1"},{"key":"f","default":"-0"}]"#,
        );
        assert_eq!(map.get("a"), Some(&json!(1.5)));
        assert_eq!(map.get("b"), Some(&json!(1.0)));
        assert_eq!(map.get("c"), Some(&json!(true)));
        assert_eq!(map.get("d"), Some(&json!("1e3")));
        assert_eq!(map.get("e"), Some(&json!("+1")));
        assert_eq!(map.get("f"), Some(&json!("-0")));
        assert_eq!(render("{{ b }}", &Value::Object(map)), "1.0");
    }

    #[test]
    fn merge_and_render_message_with_format() {
        let defs = r#"[{"key":"host","default":"pi"},{"key":"status","default":"ok"}]"#;
        let msg = render_message_with_format(
            "巡检:{{host}}",
            "**主机** {{host}} 状态 {{status}}",
            defs,
            &json!({"host": "mac"}),
            MessageFormat::Markdown,
        )
        .unwrap();
        assert_eq!(msg.title, "巡检:mac");
        assert_eq!(msg.body, "**主机** mac 状态 ok");
        assert_eq!(msg.format, MessageFormat::Markdown);
    }

    #[test]
    fn validate_size_boundary() {
        let ok_msg = OutMessage {
            title: "a".repeat(100),
            body: "b".repeat(MAX_MESSAGE_BYTES - 100),
            format: MessageFormat::Text,
        };
        assert!(validate_size(&ok_msg).is_ok());

        let too_big = OutMessage {
            title: "a".repeat(100),
            body: "b".repeat(MAX_MESSAGE_BYTES - 99),
            format: MessageFormat::Text,
        };
        assert_eq!(validate_size(&too_big), Err("message exceeds 64KB"));
    }
}
