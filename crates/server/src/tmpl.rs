// 模板引擎：自实现 {{var}} 占位符替换（设计 §2 —— 不引 tera/handlebars 的极致路线）。
// 深化后统一承载默认值提取、变量合并（defaults < caller vars）、OutMessage 组装与 64KB 上限校验（#c6）。
//
// 语法：
//   {{host}}            —— 用 variables["host"] 替换；未提供或非字符串值时替换为空串
//   文本中的 {{ 与 }} 之外的字符原样保留

use crate::channels::OutMessage;
use serde_json::{json, Map, Value};

pub const MAX_MESSAGE_BYTES: usize = 64 * 1024;

/// 把模板文本中的 {{key}} 替换为 vars 里对应的值（缺失或非字符串则替换为空串）
pub fn render(template: &str, vars: &Value) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(start) = rest.find("{{") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        match after.find("}}") {
            Some(end) => {
                let key = after[..end].trim();
                out.push_str(vars[key].as_str().unwrap_or(""));
                rest = &after[end + 2..];
            }
            // 没有闭合 }}：剩下的内容原样输出
            None => {
                out.push_str(&rest[start..]);
                return out;
            }
        }
    }
    out.push_str(rest);
    out
}

/// 从模板 variables_json（[{key,desc,default}]）提取字符串默认值映射表
pub fn extract_defaults(vars_json: &str) -> Map<String, Value> {
    let arr: Vec<Value> = serde_json::from_str(vars_json).unwrap_or_default();
    let mut out = Map::new();
    for v in arr {
        if let (Some(key), Some(default)) = (v["key"].as_str(), v["default"].as_str()) {
            out.insert(key.to_string(), json!(default));
        }
    }
    out
}

/// 变量合并：模板默认值 < 调用方变量
pub fn merge_vars(vars_json: &str, caller_vars: &Value) -> Value {
    let mut out = extract_defaults(vars_json);
    if let Some(extra) = caller_vars.as_object() {
        for (k, v) in extra {
            out.insert(k.clone(), v.clone());
        }
    }
    Value::Object(out)
}

/// 合并变量并渲染标题与正文为 OutMessage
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn replaces_known_vars() {
        let vars = json!({"host": "pi", "status": "ok"});
        assert_eq!(render("{{host}} is {{status}}", &vars), "pi is ok");
    }

    #[test]
    fn missing_var_becomes_empty() {
        assert_eq!(render("[{{missing}}]", &json!({})), "[]");
    }

    #[test]
    fn no_vars_keeps_text() {
        assert_eq!(render("plain text", &json!({})), "plain text");
    }

    #[test]
    fn multiple_occurrences() {
        assert_eq!(render("{{a}}+{{a}}", &json!({"a": "1"})), "1+1");
    }

    #[test]
    fn unclosed_brace_left_as_is() {
        assert_eq!(render("{{a} text", &json!({})), "{{a} text");
    }

    #[test]
    fn trims_key_whitespace() {
        assert_eq!(render("{{  a  }}", &json!({"a": "x"})), "x");
    }

    #[test]
    fn non_string_values_ignored() {
        // 数字等非字符串变量按空串处理（调用方应传字符串）
        assert_eq!(render("{{n}}", &json!({"n": 42})), "");
        assert_eq!(render("{{n}}-{{flag}}", &json!({"n": 42, "flag": true})), "-");
    }

    #[test]
    fn adjacent_placeholders() {
        assert_eq!(render("{{a}}{{b}}", &json!({"a": "x", "b": "y"})), "xy");
    }

    #[test]
    fn extract_defaults_handles_normal_empty_bad_and_non_string() {
        assert!(extract_defaults("not json").is_empty());
        assert!(extract_defaults("[]").is_empty());
        let vars = r#"[{"key":"host","default":"pi"},{"key":"n","default":5},{"key":"status","default":"ok"}]"#;
        let map = extract_defaults(vars);
        assert_eq!(map.get("host"), Some(&json!("pi")));
        assert_eq!(map.get("status"), Some(&json!("ok")));
        assert!(!map.contains_key("n"));
    }

    #[test]
    fn merge_and_render_message_prefers_caller_vars() {
        let defs = r#"[{"key":"host","default":"pi"},{"key":"status","default":"ok"}]"#;
        let msg = render_message(
            "巡检:{{host}}",
            "主机 {{host}} 状态 {{status}}",
            defs,
            &json!({"host": "mac"}),
        );
        assert_eq!(msg.title, "巡检:mac");
        assert_eq!(msg.body, "主机 mac 状态 ok");
    }

    #[test]
    fn validate_size_boundary() {
        let ok_msg = OutMessage {
            title: "a".repeat(100),
            body: "b".repeat(MAX_MESSAGE_BYTES - 100),
        };
        assert!(validate_size(&ok_msg).is_ok());

        let too_big = OutMessage {
            title: "a".repeat(100),
            body: "b".repeat(MAX_MESSAGE_BYTES - 99),
        };
        assert_eq!(validate_size(&too_big), Err("message exceeds 64KB"));
    }
}
