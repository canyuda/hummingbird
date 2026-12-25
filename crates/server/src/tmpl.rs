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

/// 从模板 variables_json（[{key,desc,default}]）提取默认值映射表（保留非 null JSON 值）
pub fn extract_defaults(vars_json: &str) -> Map<String, Value> {
    let arr: Vec<Value> = serde_json::from_str(vars_json).unwrap_or_default();
    let mut out = Map::new();
    for v in arr {
        if let Some(key) = v["key"].as_str() {
            if let Some(default) = v.get("default").filter(|d| !d.is_null()) {
                out.insert(key.to_string(), default.clone());
            }
        }
    }
    out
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
