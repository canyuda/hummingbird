// 任务聚合 module（#c2）：统一管理 Task、Binding 与 token 生命周期。
// 约束：create/update 在单事务内校验全部引用与重试策略，杜绝半成品写入与 UNIQUE/FK panic；
// token 仅存 SHA-256 哈希；绑定解析收敛为单一入口（多绑定省略模板返回 400）。

pub use crate::api_auth::DomainError as TaskError;
use crate::auth;
use crate::channels::MessageFormat;
use crate::db::{self, Db};
use crate::noise::TaskPolicy;
use crate::retry::RetryPolicy;
use rusqlite::{params, Transaction};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};

pub struct Task {
    pub id: i64,
    pub enabled: bool,
    pub retry: RetryPolicy,
    pub policy: TaskPolicy,
}

#[derive(Debug, Clone)]
pub struct BindingInput {
    pub template_id: i64,
    pub channel_ids: Vec<i64>,
    pub fallback_channel_ids: Vec<i64>,
}

#[derive(Debug, Clone)]
pub struct ResolvedBinding {
    pub template_id: i64,
    pub template_name: String,
    pub title_tpl: String,
    pub body_tpl: String,
    pub variables_json: String,
    pub format: MessageFormat,
    pub channel_ids: Vec<i64>,
    pub fallback_channel_ids: Vec<i64>,
}

pub struct TaskUpdate<'a> {
    pub name: Option<&'a str>,
    pub enabled: Option<bool>,
    pub retry: Option<&'a Value>,
    pub policy: Option<&'a Value>,
    pub bindings: Option<Vec<BindingInput>>,
}

pub fn parse_bindings_input(arr: &[Value]) -> Vec<BindingInput> {
    arr.iter()
        .map(|b| BindingInput {
            template_id: b["template_id"].as_i64().unwrap_or(0),
            channel_ids: parse_channel_ids_value(&b["channel_ids"]),
            fallback_channel_ids: parse_channel_ids_value(&b["fallback_channel_ids"]),
        })
        .collect()
}

fn parse_channel_ids_value(v: &Value) -> Vec<i64> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_i64).collect())
        .unwrap_or_default()
}

fn parse_channel_ids_json(s: &str) -> Vec<i64> {
    serde_json::from_str::<Value>(s)
        .map(|v| parse_channel_ids_value(&v))
        .unwrap_or_default()
}

fn validate_bindings(tx: &Transaction<'_>, bindings: &[BindingInput]) -> Result<(), TaskError> {
    let mut seen_tpls = HashSet::with_capacity(bindings.len());
    for b in bindings {
        if !seen_tpls.insert(b.template_id) {
            return Err(TaskError::BadRequest(format!(
                "duplicate template {} in bindings",
                b.template_id
            )));
        }
        let tpl_exists: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM templates WHERE id = ?1",
                params![b.template_id],
                |r| r.get(0),
            )
            .expect("check template exists");
        if tpl_exists == 0 {
            return Err(TaskError::BadRequest(format!(
                "template {} not found",
                b.template_id
            )));
        }
        for cid in b.channel_ids.iter().chain(b.fallback_channel_ids.iter()) {
            let ch_exists: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM channels WHERE id = ?1",
                    params![cid],
                    |r| r.get(0),
                )
                .expect("check channel exists");
            if ch_exists == 0 {
                return Err(TaskError::BadRequest(format!("channel {cid} not found")));
            }
        }
    }
    Ok(())
}

fn insert_bindings(tx: &Transaction<'_>, task_id: i64, bindings: &[BindingInput]) -> Result<(), TaskError> {
    for b in bindings {
        let cids_json = serde_json::to_string(&b.channel_ids).unwrap_or_else(|_| "[]".into());
        let fb_json = serde_json::to_string(&b.fallback_channel_ids).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "INSERT INTO task_bindings (task_id, template_id, channel_ids_json, fallback_channel_ids_json)
             VALUES (?1, ?2, ?3, ?4)",
            params![task_id, b.template_id, cids_json, fb_json],
        )
        .map_err(|e| {
            if db::is_constraint_err(&e) {
                TaskError::BadRequest(format!("invalid binding for template {}", b.template_id))
            } else {
                panic!("insert task_binding: {e}")
            }
        })?;
    }
    Ok(())
}

/// 列出全部任务（始终回传经 RetryPolicy 规范化后的 retry 对象与展开的 bindings）
pub fn list(db: &Db) -> Vec<Value> {
    db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT id, name, enabled, token_prefix, token_last_used_at,
                        created_at, updated_at, retry_json, policy_json
                 FROM tasks ORDER BY id",
            )
            .unwrap();
        let mut tasks: Vec<Value> = stmt
            .query_map([], |r| {
                let retry_raw: String = r.get(7)?;
                let policy_raw: String = r.get(8)?;
                Ok(json!({
                    "id": r.get::<_, i64>(0)?,
                    "name": r.get::<_, String>(1)?,
                    "enabled": r.get::<_, i64>(2)? != 0,
                    "token_prefix": r.get::<_, String>(3)?,
                    "token_last_used_at": r.get::<_, Option<String>>(4)?,
                    "created_at": r.get::<_, String>(5)?,
                    "updated_at": r.get::<_, String>(6)?,
                    "retry": RetryPolicy::from_stored(&retry_raw).to_json_value(),
                    "policy": TaskPolicy::from_stored(&policy_raw).to_json_value(),
                }))
            })
            .unwrap()
            .flatten()
            .collect();

        // 近 7 日按 task_id 聚合（命中 idx_push_logs_user_time 复合索引）
        let stats_7d: HashMap<i64, (i64, i64)> = conn
            .prepare(
                "SELECT task_id, COUNT(*), COALESCE(SUM(CASE WHEN status = 'ok' THEN 1 ELSE 0 END), 0)
                 FROM push_logs
                 WHERE user_id = 1 AND task_id IS NOT NULL
                   AND created_at >= date('now', '-6 days', 'start of day')
                 GROUP BY task_id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, (r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))))
            .unwrap()
            .flatten()
            .collect();

        for task in tasks.iter_mut() {
            let task_id = task["id"].as_i64().unwrap();
            let (total_7d, ok_7d) = stats_7d.get(&task_id).copied().unwrap_or((0, 0));
            task["total_7d"] = json!(total_7d);
            task["ok_7d"] = json!(ok_7d);
            let mut b = conn
                .prepare(
                    "SELECT b.template_id, t.name, b.channel_ids_json, b.fallback_channel_ids_json
                     FROM task_bindings b JOIN templates t ON t.id = b.template_id
                     WHERE b.task_id = ?1",
                )
                .unwrap();
            let bindings: Vec<Value> = b
                .query_map(params![task_id], |r| {
                    let cids_str: String = r.get(2)?;
                    let fb_str: String = r.get(3)?;
                    Ok(json!({
                        "template_id": r.get::<_, i64>(0)?,
                        "template_name": r.get::<_, String>(1)?,
                        "channel_ids": parse_channel_ids_json(&cids_str),
                        "fallback_channel_ids": parse_channel_ids_json(&fb_str),
                    }))
                })
                .unwrap()
                .flatten()
                .collect();
            task["bindings"] = json!(bindings);
        }
        tasks
    })
}

/// 在既有事务内校验并创建任务与绑定（供单资源 API 与配置快照原子导入共用）
pub fn create_in_tx(
    tx: &Transaction<'_>,
    name: &str,
    enabled: bool,
    bindings: &[BindingInput],
    retry_opt: Option<&Value>,
    policy_opt: Option<&Value>,
) -> Result<(i64, auth::IssuedToken), TaskError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(TaskError::BadRequest("name required".into()));
    }
    let retry_policy = match retry_opt {
        Some(v) => RetryPolicy::from_input(v).map_err(TaskError::BadRequest)?,
        None => RetryPolicy::default(),
    };
    let task_policy = match policy_opt {
        Some(v) => TaskPolicy::from_input(v).map_err(TaskError::BadRequest)?,
        None => TaskPolicy::default(),
    };
    let retry_json = retry_policy.to_json_string();
    let policy_json = task_policy.to_json_string();
    let issued = auth::issue_token();

    validate_bindings(tx, bindings)?;
    match tx.execute(
        "INSERT INTO tasks (user_id, name, enabled, token_hash, token_prefix, retry_json, policy_json)
         VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6)",
        params![name, enabled as i64, issued.hash, issued.prefix, retry_json, policy_json],
    ) {
        Ok(_) => {}
        Err(e) if db::is_constraint_err(&e) => {
            return Err(TaskError::Conflict("task name already exists".into()));
        }
        Err(e) => panic!("insert task: {e}"),
    }
    let task_id = tx.last_insert_rowid();
    insert_bindings(tx, task_id, bindings)?;
    Ok((task_id, issued))
}

/// 单事务创建任务与绑定，返回一次性明文 token
pub fn create(
    db: &Db,
    name: &str,
    bindings: &[BindingInput],
    retry_opt: Option<&Value>,
    policy_opt: Option<&Value>,
) -> Result<String, TaskError> {
    db.with_tx(|tx| {
        create_in_tx(tx, name, true, bindings, retry_opt, policy_opt)
            .map(|(_, issued)| issued.plaintext)
    })
}

/// 在既有事务内更新任务（先校验 retry、policy 与全部 bindings 引用，避免部分写入或 FK/UNIQUE panic）
pub fn update_in_tx(tx: &Transaction<'_>, id: i64, patch: TaskUpdate<'_>) -> Result<(), TaskError> {
    let retry_json = match patch.retry {
        Some(v) => Some(RetryPolicy::from_input(v).map_err(TaskError::BadRequest)?.to_json_string()),
        None => None,
    };
    let policy_json = match patch.policy {
        Some(v) => Some(TaskPolicy::from_input(v).map_err(TaskError::BadRequest)?.to_json_string()),
        None => None,
    };

    let exists: i64 = tx
        .query_row("SELECT COUNT(*) FROM tasks WHERE id = ?1", params![id], |r| r.get(0))
        .expect("check task exists");
    if exists == 0 {
        return Err(TaskError::NotFound("task not found".into()));
    }
    if let Some(bindings) = patch.bindings.as_deref() {
        validate_bindings(tx, bindings)?;
        let new_tpls: HashSet<i64> = bindings.iter().map(|b| b.template_id).collect();
        let mut stmt = tx
            .prepare("SELECT DISTINCT template_id FROM heartbeats WHERE task_id = ?1")
            .expect("query heartbeat templates");
        let hb_tpls: Vec<i64> = stmt
            .query_map(params![id], |r| r.get(0))
            .expect("map heartbeat templates")
            .flatten()
            .collect();
        if hb_tpls.iter().any(|tid| !new_tpls.contains(tid)) {
            return Err(TaskError::Conflict(
                "cannot unbind template still referenced by heartbeats".into(),
            ));
        }
    }
    if let Some(name_raw) = patch.name {
        let name = name_raw.trim();
        if name.is_empty() {
            return Err(TaskError::BadRequest("name required".into()));
        }
        match tx.execute(
            "UPDATE tasks SET name = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![name, id],
        ) {
            Ok(_) => {}
            Err(e) if db::is_constraint_err(&e) => {
                return Err(TaskError::Conflict("task name already exists".into()));
            }
            Err(e) => panic!("update task name: {e}"),
        }
    }
    if let Some(enabled) = patch.enabled {
        tx.execute(
            "UPDATE tasks SET enabled = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![enabled as i64, id],
        )
        .expect("update task enabled");
    }
    if let Some(ref rj) = retry_json {
        tx.execute(
            "UPDATE tasks SET retry_json = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![rj, id],
        )
        .expect("update task retry");
    }
    if let Some(ref pj) = policy_json {
        tx.execute(
            "UPDATE tasks SET policy_json = ?1, updated_at = datetime('now') WHERE id = ?2",
            params![pj, id],
        )
        .expect("update task policy");
    }
    if let Some(bindings) = patch.bindings.as_deref() {
        tx.execute("DELETE FROM task_bindings WHERE task_id = ?1", params![id])
            .expect("delete old bindings");
        insert_bindings(tx, id, bindings)?;
        tx.execute("UPDATE tasks SET updated_at = datetime('now') WHERE id = ?1", params![id])
            .expect("touch task updated_at");
    }
    Ok(())
}

/// 单事务更新任务
pub fn update(db: &Db, id: i64, patch: TaskUpdate<'_>) -> Result<(), TaskError> {
    db.with_tx(|tx| update_in_tx(tx, id, patch))
}

pub fn delete(db: &Db, id: i64) -> Result<(), TaskError> {
    db.with_tx(|tx| {
        let hb_refs: i64 = tx
            .query_row(
                "SELECT COUNT(*) FROM heartbeats WHERE task_id = ?1",
                params![id],
                |r| r.get(0),
            )
            .expect("count heartbeat refs");
        if hb_refs > 0 {
            return Err(TaskError::Conflict(
                "task is referenced by heartbeats; update or delete them first".into(),
            ));
        }
        tx.execute("DELETE FROM task_bindings WHERE task_id = ?1", params![id])
            .expect("delete task bindings");
        tx.execute("DELETE FROM tasks WHERE id = ?1", params![id])
            .expect("delete task");
        Ok(())
    })
}

/// token 重生成：旧 token 立即失效（hash 被覆盖）
pub fn regenerate_token(db: &Db, id: i64) -> Result<String, TaskError> {
    let issued = auth::issue_token();
    db.with_conn(|conn| {
        let n = conn
            .execute(
                "UPDATE tasks SET token_hash = ?1, token_prefix = ?2, updated_at = datetime('now') WHERE id = ?3",
                params![issued.hash, issued.prefix, id],
            )
            .expect("regenerate token");
        if n == 0 {
            Err(TaskError::NotFound("task not found".into()))
        } else {
            Ok(issued.plaintext)
        }
    })
}

/// 校验外部推送 token 并惰性更新 token_last_used_at
pub fn auth_token(db: &Db, raw_token: &str) -> Option<Task> {
    let hash = auth::sha256_hex(raw_token);
    db.with_conn(|conn| {
        let task = conn
            .query_row(
                "SELECT id, enabled, retry_json, policy_json FROM tasks WHERE token_hash = ?1",
                params![hash],
                |r| {
                    let retry_raw: String = r.get(2)?;
                    let policy_raw: String = r.get(3)?;
                    Ok(Task {
                        id: r.get(0)?,
                        enabled: r.get::<_, i64>(1)? != 0,
                        retry: RetryPolicy::from_stored(&retry_raw),
                        policy: TaskPolicy::from_stored(&policy_raw),
                    })
                },
            )
            .ok()?;
        let _ = conn.execute(
            "UPDATE tasks SET token_last_used_at = datetime('now') WHERE id = ?1",
            params![task.id],
        );
        Some(task)
    })
}

/// 按 task_id 加载任务配置（供心跳告警等内部触发路径复用）
pub fn load_by_id(db: &Db, task_id: i64) -> Option<Task> {
    db.with_conn(|conn| {
        conn.query_row(
            "SELECT id, enabled, retry_json, policy_json FROM tasks WHERE id = ?1",
            params![task_id],
            |r| {
                let retry_raw: String = r.get(2)?;
                let policy_raw: String = r.get(3)?;
                Ok(Task {
                    id: r.get(0)?,
                    enabled: r.get::<_, i64>(1)? != 0,
                    retry: RetryPolicy::from_stored(&retry_raw),
                    policy: TaskPolicy::from_stored(&policy_raw),
                })
            },
        )
        .ok()
    })
}

fn row_to_resolved_binding(r: &rusqlite::Row<'_>) -> rusqlite::Result<ResolvedBinding> {
    let cids_str: String = r.get(5)?;
    let fmt_str: String = r.get(6)?;
    let fb_str: String = r.get(7)?;
    Ok(ResolvedBinding {
        template_id: r.get(0)?,
        template_name: r.get(1)?,
        title_tpl: r.get(2)?,
        body_tpl: r.get(3)?,
        variables_json: r.get(4)?,
        format: MessageFormat::from_stored(&fmt_str),
        channel_ids: parse_channel_ids_json(&cids_str),
        fallback_channel_ids: parse_channel_ids_json(&fb_str),
    })
}

/// 统一绑定解析（单次查询取回模板 + 渠道组）：
/// - `template_ref` 为空且允许隐式解析时：恰有 1 条绑定则选中，>1 条返回 400，0 条返回 403；
/// - 否则按数字 id 或模板名查找，未绑定返回 403。
pub fn resolve_binding(
    db: &Db,
    task_id: i64,
    template_ref: &str,
    allow_implicit: bool,
) -> Result<ResolvedBinding, TaskError> {
    db.with_conn(|conn| {
        if template_ref.is_empty() && allow_implicit {
            let count: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM task_bindings WHERE task_id = ?1",
                    params![task_id],
                    |r| r.get(0),
                )
                .expect("count bindings");
            if count > 1 {
                return Err(TaskError::BadRequest(
                    "template required when task has multiple bindings".into(),
                ));
            }
            if count == 1 {
                return conn
                    .query_row(
                        "SELECT t.id, t.name, t.title_tpl, t.body_tpl, t.variables_json,
                                b.channel_ids_json, t.format, b.fallback_channel_ids_json
                         FROM task_bindings b JOIN templates t ON t.id = b.template_id
                         WHERE b.task_id = ?1 LIMIT 1",
                        params![task_id],
                        row_to_resolved_binding,
                    )
                    .map_err(|_| TaskError::Forbidden("template '' is not bound to this task".into()));
            }
            return Err(TaskError::Forbidden(
                "template '' is not bound to this task".into(),
            ));
        }

        let (cond, arg): (&str, String) = match template_ref.parse::<i64>() {
            Ok(id) => ("t.id = ?2", id.to_string()),
            Err(_) => ("t.name = ?2", template_ref.to_string()),
        };
        conn.query_row(
            &format!(
                "SELECT t.id, t.name, t.title_tpl, t.body_tpl, t.variables_json,
                        b.channel_ids_json, t.format, b.fallback_channel_ids_json
                 FROM task_bindings b JOIN templates t ON t.id = b.template_id
                 WHERE b.task_id = ?1 AND {cond}"
            ),
            params![task_id, arg],
            row_to_resolved_binding,
        )
        .map_err(|_| {
            TaskError::Forbidden(format!("template '{template_ref}' is not bound to this task"))
        })
    })
}

/// 加载任务测试所需的绑定列表（指定模板未绑定返回 403；整任务无绑定返回 400）
pub fn load_test_bindings(
    db: &Db,
    task_id: i64,
    filter_tpl: Option<i64>,
) -> Result<Vec<ResolvedBinding>, TaskError> {
    let rows = db.with_conn(|conn| {
        let mut stmt = conn
            .prepare(
                "SELECT t.id, t.name, t.title_tpl, t.body_tpl, t.variables_json,
                        b.channel_ids_json, t.format, b.fallback_channel_ids_json
                 FROM task_bindings b JOIN templates t ON t.id = b.template_id
                 WHERE b.task_id = ?1 AND (?2 IS NULL OR b.template_id = ?2)",
            )
            .unwrap();
        stmt.query_map(params![task_id, filter_tpl], row_to_resolved_binding)
            .unwrap()
            .flatten()
            .collect::<Vec<_>>()
    });
    if rows.is_empty() {
        return Err(if filter_tpl.is_some() {
            TaskError::Forbidden("template not bound to this task".into())
        } else {
            TaskError::BadRequest("task has no bindings".into())
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::TempDb;

    fn seed_refs(db: &Db) -> (i64, i64, i64) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, 'tpl1', 'T1:{{k}}', 'B1', '[]')",
                [],
            )
            .unwrap();
            let t1 = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO templates (user_id, name, title_tpl, body_tpl, variables_json)
                 VALUES (1, 'tpl2', 'T2', 'B2', '[]')",
                [],
            )
            .unwrap();
            let t2 = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO channels (user_id, type, name, config_json)
                 VALUES (1, 'webhook', 'c1', '{}')",
                [],
            )
            .unwrap();
            let c1 = conn.last_insert_rowid();
            (t1, t2, c1)
        })
    }

    #[test]
    fn create_and_list_returns_normalized_retry() {
        let tmp = TempDb::new("task-norm");
        let (t1, _, c1) = seed_refs(&tmp.db);
        let tok = create(
            &tmp.db,
            "ops",
            &[BindingInput { template_id: t1, channel_ids: vec![c1], fallback_channel_ids: vec![] }],
            None,
            None,
        )
        .unwrap();
        assert!(tok.starts_with("hb"));

        // 模拟库中存在损坏 retry_json 与 policy_json → list 仍回传完整规范化默认对象
        tmp.db.with_conn(|conn| {
            conn.execute("UPDATE tasks SET retry_json = 'broken', policy_json = 'bad'", [])
                .unwrap();
        });
        let items = list(&tmp.db);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["retry"], RetryPolicy::default().to_json_value());
        assert_eq!(items[0]["policy"], TaskPolicy::default().to_json_value());
    }

    #[test]
    fn update_rolls_back_on_invalid_refs_bad_retry_and_duplicate_name() {
        let tmp = TempDb::new("task-tx");
        let (t1, t2, c1) = seed_refs(&tmp.db);
        create(
            &tmp.db,
            "alpha",
            &[BindingInput { template_id: t1, channel_ids: vec![c1], fallback_channel_ids: vec![] }],
            None,
            None,
        )
        .unwrap();
        create(
            &tmp.db,
            "beta",
            &[BindingInput { template_id: t2, channel_ids: vec![c1], fallback_channel_ids: vec![] }],
            None,
            None,
        )
        .unwrap();

        // 坏 template_id → 400 且保留原名称与旧绑定
        let err = update(
            &tmp.db,
            1,
            TaskUpdate {
                name: Some("renamed"),
                enabled: None,
                retry: None,
                policy: None,
                bindings: Some(vec![BindingInput {
                    template_id: 999,
                    channel_ids: vec![c1],
                    fallback_channel_ids: vec![],
                }]),
            },
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::BadRequest(_)));
        let items = list(&tmp.db);
        assert_eq!(items[0]["name"], "alpha");
        assert_eq!(items[0]["bindings"][0]["template_id"], t1);

        // 坏 channel_id / fallback_channel_id → 400 且回滚
        let err = update(
            &tmp.db,
            1,
            TaskUpdate {
                name: None,
                enabled: None,
                retry: None,
                policy: None,
                bindings: Some(vec![BindingInput {
                    template_id: t1,
                    channel_ids: vec![888],
                    fallback_channel_ids: vec![],
                }]),
            },
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::BadRequest(_)));
        let err = update(
            &tmp.db,
            1,
            TaskUpdate {
                name: None,
                enabled: None,
                retry: None,
                policy: None,
                bindings: Some(vec![BindingInput {
                    template_id: t1,
                    channel_ids: vec![c1],
                    fallback_channel_ids: vec![777],
                }]),
            },
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::BadRequest(_)));

        // 越界 retry 或非法 policy 同时传 name → 400 且不部分写入 name
        let bad_retry = json!({"max": 11});
        let err = update(
            &tmp.db,
            1,
            TaskUpdate {
                name: Some("partial"),
                enabled: None,
                retry: Some(&bad_retry),
                policy: None,
                bindings: None,
            },
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::BadRequest(_)));
        let bad_policy = json!({"cooldown_secs": -5});
        let err = update(
            &tmp.db,
            1,
            TaskUpdate {
                name: Some("partial"),
                enabled: None,
                retry: None,
                policy: Some(&bad_policy),
                bindings: None,
            },
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::BadRequest(_)));
        assert_eq!(list(&tmp.db)[0]["name"], "alpha");

        // 重名冲突 → 409 不 panic
        let err = update(
            &tmp.db,
            1,
            TaskUpdate {
                name: Some("beta"),
                enabled: None,
                retry: None,
                policy: None,
                bindings: None,
            },
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::Conflict(_)));
    }

    #[test]
    fn token_rotation_invalidates_old_token() {
        let tmp = TempDb::new("task-tok");
        let (t1, _, c1) = seed_refs(&tmp.db);
        let old = create(
            &tmp.db,
            "ops",
            &[BindingInput { template_id: t1, channel_ids: vec![c1], fallback_channel_ids: vec![] }],
            None,
            None,
        )
        .unwrap();
        assert!(auth_token(&tmp.db, &old).is_some());
        let new = regenerate_token(&tmp.db, 1).unwrap();
        assert!(auth_token(&tmp.db, &old).is_none());
        assert!(auth_token(&tmp.db, &new).is_some());
    }

    #[test]
    fn resolve_binding_handles_single_multi_and_unbound() {
        let tmp = TempDb::new("task-bind");
        let (t1, t2, c1) = seed_refs(&tmp.db);
        create(
            &tmp.db,
            "single",
            &[BindingInput { template_id: t1, channel_ids: vec![c1], fallback_channel_ids: vec![] }],
            None,
            None,
        )
        .unwrap();
        // 单绑定省略 template → 自动选中
        let b = resolve_binding(&tmp.db, 1, "", true).unwrap();
        assert_eq!(b.template_id, t1);
        assert_eq!(b.channel_ids, vec![c1]);
        // 按 id 与按名字查找
        assert_eq!(resolve_binding(&tmp.db, 1, &t1.to_string(), false).unwrap().template_name, "tpl1");
        assert_eq!(resolve_binding(&tmp.db, 1, "tpl1", false).unwrap().template_id, t1);
        // 未绑定模板 → 403
        assert!(matches!(resolve_binding(&tmp.db, 1, "tpl2", false), Err(TaskError::Forbidden(_))));

        // 多绑定省略 template → 400（Q4a）
        create(
            &tmp.db,
            "multi",
            &[
                BindingInput { template_id: t1, channel_ids: vec![c1], fallback_channel_ids: vec![] },
                BindingInput { template_id: t2, channel_ids: vec![c1], fallback_channel_ids: vec![] },
            ],
            None,
            None,
        )
        .unwrap();
        assert!(matches!(resolve_binding(&tmp.db, 2, "", true), Err(TaskError::BadRequest(_))));
    }

    #[test]
    fn update_rejects_unbinding_template_referenced_by_heartbeat() {
        let tmp = TempDb::new("task-hb-ref");
        let (t1, t2, c1) = seed_refs(&tmp.db);
        create(
            &tmp.db,
            "ops",
            &[
                BindingInput { template_id: t1, channel_ids: vec![c1], fallback_channel_ids: vec![] },
                BindingInput { template_id: t2, channel_ids: vec![c1], fallback_channel_ids: vec![] },
            ],
            None,
            None,
        )
        .unwrap();
        tmp.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO heartbeats (user_id, name, token_hash, token_prefix, task_id, template_id, interval_secs, grace_secs)
                 VALUES (1, 'cron', 'h1', 'hb1', 1, ?1, 60, 10)",
                params![t2],
            )
            .unwrap();
        });

        let err = update(
            &tmp.db,
            1,
            TaskUpdate {
                name: None,
                enabled: None,
                retry: None,
                policy: None,
                bindings: Some(vec![BindingInput {
                    template_id: t1,
                    channel_ids: vec![c1],
                    fallback_channel_ids: vec![],
                }]),
            },
        )
        .unwrap_err();
        assert!(matches!(err, TaskError::Conflict(_)));

        // 原有两条绑定应完整保留
        assert!(resolve_binding(&tmp.db, 1, &t2.to_string(), false).is_ok());

        // 被心跳引用时禁止删除任务（409 Conflict），解除心跳引用后才允许删除
        assert!(matches!(delete(&tmp.db, 1), Err(TaskError::Conflict(_))));
        tmp.db.with_conn(|conn| {
            conn.execute("DELETE FROM heartbeats WHERE task_id = 1", []).unwrap();
        });
        assert!(delete(&tmp.db, 1).is_ok());
    }

    #[test]
    fn list_reports_7d_totals_and_ok_counts() {
        let tmp = TempDb::new("task-stats-7d");
        let (t1, _t2, c1) = seed_refs(&tmp.db);
        create(
            &tmp.db,
            "ops",
            &[BindingInput { template_id: t1, channel_ids: vec![c1], fallback_channel_ids: vec![] }],
            None,
            None,
        )
        .unwrap();
        tmp.db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO push_logs (user_id, task_id, template_id, channel_id, status, created_at)
                 VALUES (1, 1, ?1, ?2, 'ok', datetime('now'))",
                params![t1, c1],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (user_id, task_id, template_id, channel_id, status, created_at)
                 VALUES (1, 1, ?1, ?2, 'failed', datetime('now', '-2 days'))",
                params![t1, c1],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO push_logs (user_id, task_id, template_id, channel_id, status, created_at)
                 VALUES (1, 1, ?1, ?2, 'ok', datetime('now', '-10 days'))",
                params![t1, c1],
            )
            .unwrap();
        });
        let items = list(&tmp.db);
        assert_eq!(items[0]["total_7d"], 2);
        assert_eq!(items[0]["ok_7d"], 1);
    }
}
