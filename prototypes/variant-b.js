/* 方案 B · 工业硬件电传台 (Pi Hardware Console) — 顶部刻度铭牌 + 8 寄存器 + 全站零弹窗原位手风琴 */
(function () {
  'use strict';

  const D = () => window.HBProto;
  const I = () => window.HBIcons;
  const F = () => window.HBForms;

  const ui = {
    tab: 'overview',
    creating: null, // 'channel' | 'template' | 'task' | 'heartbeat' | null
    createDraft: null,
    expanded: null, // { kind: 'channel'|'template'|'task'|'task-test'|'heartbeat'|'log', id, draft?, testState? }
    confirm: null,
    logFilter: { task: '', channel: '', status: '', q: '', page: 1 },
    stDraft: null,
  };

  function ensureSettingsDraft(s) {
    if (!ui.stDraft) {
      ui.stDraft = {
        site_title: s.site.title,
        site_slogan: s.site.slogan,
        theme_color: s.site.theme_color || '#1b6246',
        log_retention_days: String(s.site.log_retention_days),
        maint_mode: s.maintenance.mode || 'off',
        maint_until: s.maintenance.until || '',
        old_pw: '',
        new_pw: '',
        include_secrets: false,
        import_text: '',
      };
    }
  }

  function renderGauge(label, text, pct, isWarn) {
    const filled = Math.round((Math.max(0, Math.min(100, pct)) / 100) * 12);
    let cells = '';
    for (let i = 0; i < 12; i++) cells += `<i class="${i < filled ? (isWarn ? 'warn' : 'on') : ''}"></i>`;
    return `<div class="b-gauge"><div class="b-gauge-top"><span>${label}</span><strong>${text}</strong></div><div class="b-meter">${cells}</div></div>`;
  }

  function openCreate(kind, root) {
    ui.expanded = null;
    ui.creating = kind;
    if (kind === 'channel') ui.createDraft = F().makeChannelDraft(null);
    else if (kind === 'template') ui.createDraft = F().makeTemplateDraft(null);
    else if (kind === 'task') ui.createDraft = F().makeTaskDraft(null);
    else if (kind === 'heartbeat') ui.createDraft = F().makeHbDraft(null);
    render(root);
  }

  function toggleRow(kind, obj, root) {
    ui.creating = null;
    if (ui.expanded && ui.expanded.kind === kind && ui.expanded.id === obj.id) {
      ui.expanded = null;
    } else if (kind === 'channel') {
      ui.expanded = { kind, id: obj.id, draft: F().makeChannelDraft(obj) };
    } else if (kind === 'template') {
      ui.expanded = { kind, id: obj.id, draft: F().makeTemplateDraft(obj) };
    } else if (kind === 'task') {
      ui.expanded = { kind, id: obj.id, draft: F().makeTaskDraft(obj) };
    } else if (kind === 'task-test') {
      ui.expanded = { kind, id: obj.id, testState: { template_id: obj.bindings[0]?.template_id || null, vars: {}, results: null } };
    } else if (kind === 'heartbeat') {
      ui.expanded = { kind, id: obj.id, draft: F().makeHbDraft(obj) };
    } else if (kind === 'log') {
      ui.expanded = { kind, id: obj.id };
    }
    render(root);
  }

  function renderMain(s) {
    const esc = D().escHtml;
    const ic = I();
    const sum = D().computeSummary();

    if (ui.tab === 'overview') {
      const ov = F().renderOverviewCharts(s, '#1b6246');
      const downHb = s.heartbeats.find((h) => h.status === 'down');
      return `
        <div class="b-head">
          <h1>系统概览 <span>UTC 口径 · 零弹窗原位展开</span></h1>
          <div class="hb-row">
            <button class="hb-btn sm" data-b-jump-new="channel">${ic.plus('', 12)} 新增渠道</button>
            <button class="hb-btn sm" data-b-jump-new="template">${ic.plus('', 12)} 新增模板</button>
            <button class="hb-btn sm primary" data-b-jump-new="task">${ic.plus('', 12)} 新增任务</button>
          </div>
        </div>
        ${downHb || sum.queueCount ? `
          <div class="b-triage-strip">
            <span><strong>待处置异常：</strong>${downHb ? `心跳「${esc(downHb.name)}」已失联 ${downHb.overdue_min} 分钟` : ''}${downHb && sum.queueCount ? '；' : ''}${sum.queueCount ? `待处理队列 ${sum.queueCount} 条` : ''}</span>
            <div class="hb-row">
              ${downHb ? `<button class="hb-btn sm" data-b-act="ping-hb" data-id="${downHb.id}">模拟心跳恢复</button>` : ''}
              ${sum.queueCount ? `<button class="hb-btn sm primary" data-b-act="drain-q">立即 Drain 队列</button>` : ''}
            </div>
          </div>` : ''}
        ${ov.statsHtml}
        ${ov.chartsHtml}
        ${ov.quickStartHtml}
      `;
    }

    if (ui.tab === 'channels') {
      const createPanel = ui.creating === 'channel'
        ? `<div class="b-drawer-inline"><div class="b-drawer-inline-head"><h3>新增渠道（原位录入，支持 13 类协议）</h3><button class="hb-btn sm" data-b-act="close-create">收起</button></div>${F().renderChannelForm(ui.createDraft)}</div>`
        : '';
      return `
        <div class="b-head">
          <h1>渠道台账 <span>共 ${s.channels.length} 个</span></h1>
          <button class="hb-btn primary" data-b-new="channel">${ic.plus('', 13)} 新增渠道</button>
        </div>
        ${createPanel}
        <div class="hb-panel" style="padding:0;">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>名称</th><th>类型</th><th>限频</th><th>代理</th><th>状态</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.channels.map((c) => {
                  const isOpen = ui.expanded?.kind === 'channel' && ui.expanded.id === c.id;
                  return `
                    <tr>
                      <td><strong>${esc(c.name)}</strong>${c.simulatedFail ? ' <span class="hb-badge err">模拟故障</span>' : ''}</td>
                      <td><span class="hb-badge">${esc(D().CHANNEL_TYPE_LABELS[c.type] || c.type)}</span></td>
                      <td class="hb-muted">${c.rate_limit_per_min ? `${c.rate_limit_per_min}/min` : '—'}</td>
                      <td class="hb-muted">${c.proxy ? '经代理' : '—'}</td>
                      <td><span class="hb-badge ${c.enabled ? 'ok' : ''}">${c.enabled ? '启用' : '停用'}</span></td>
                      <td style="text-align:right;white-space:nowrap;">
                        <div class="hb-row" style="justify-content:flex-end;">
                          <button class="hb-btn sm" data-b-act="test-ch" data-id="${c.id}">测试</button>
                          <button class="hb-btn sm" data-b-act="sim-ch" data-id="${c.id}">${c.simulatedFail ? '恢复' : '演练故障'}</button>
                          <button class="hb-btn sm ${isOpen ? 'primary' : ''}" data-b-act="edit-ch" data-id="${c.id}">${isOpen ? '收起' : '编辑'}</button>
                          <button class="hb-btn sm danger" data-b-act="del-ch" data-id="${c.id}">删除</button>
                        </div>
                      </td>
                    </tr>
                    ${isOpen ? `<tr class="b-row-detail"><td colspan="6">${F().renderChannelForm(ui.expanded.draft)}</td></tr>` : ''}
                  `;
                }).join('')}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'templates') {
      const createPanel = ui.creating === 'template'
        ? `<div class="b-drawer-inline"><div class="b-drawer-inline-head"><h3>新增模板（含预设与同屏草稿预览）</h3><button class="hb-btn sm" data-b-act="close-create">收起</button></div>${F().renderTemplateForm(ui.createDraft)}</div>`
        : '';
      return `
        <div class="b-head">
          <h1>模板原稿库 <span>共 ${s.templates.length} 份</span></h1>
          <button class="hb-btn primary" data-b-new="template">${ic.plus('', 13)} 新增模板</button>
        </div>
        ${createPanel}
        <div class="hb-panel" style="padding:0;">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>名称</th><th>格式</th><th>标题</th><th>正文摘要</th><th>变量</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.templates.map((t) => {
                  const isOpen = ui.expanded?.kind === 'template' && ui.expanded.id === t.id;
                  return `
                    <tr>
                      <td><strong>${esc(t.name)}</strong></td>
                      <td><span class="hb-badge ${t.format === 'markdown' ? 'ok' : ''}">${esc(t.format)}</span></td>
                      <td><code>${esc(t.title_tpl)}</code></td>
                      <td class="hb-muted" style="max-width:200px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(t.body_tpl)}</td>
                      <td>${t.variables?.length ? t.variables.map((v) => `<span class="hb-badge">${esc(v.key)}</span>`).join(' ') : '—'}</td>
                      <td style="text-align:right;white-space:nowrap;">
                        <div class="hb-row" style="justify-content:flex-end;">
                          <button class="hb-btn sm ${isOpen ? 'primary' : ''}" data-b-act="edit-tpl" data-id="${t.id}">${isOpen ? '收起' : '编辑 / 预览'}</button>
                          <button class="hb-btn sm danger" data-b-act="del-tpl" data-id="${t.id}">删除</button>
                        </div>
                      </td>
                    </tr>
                    ${isOpen ? `<tr class="b-row-detail"><td colspan="6">${F().renderTemplateForm(ui.expanded.draft)}</td></tr>` : ''}
                  `;
                }).join('')}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'tasks') {
      const createPanel = ui.creating === 'task'
        ? `<div class="b-drawer-inline"><div class="b-drawer-inline-head"><h3>新增任务（原位配置绑定、降噪与重试）</h3><button class="hb-btn sm" data-b-act="close-create">收起</button></div>${F().renderTaskForm(ui.createDraft)}</div>`
        : '';
      return `
        <div class="b-head">
          <h1>任务与路由 <span>共 ${s.tasks.length} 个</span></h1>
          <button class="hb-btn primary" data-b-new="task">${ic.plus('', 13)} 新增任务</button>
        </div>
        ${createPanel}
        <div class="hb-panel" style="padding:0;">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>任务</th><th>启用</th><th>token 前缀</th><th>绑定（主 / 备）</th><th>降噪与重试</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.tasks.map((t) => {
                  const openEdit = ui.expanded?.kind === 'task' && ui.expanded.id === t.id;
                  const openTest = ui.expanded?.kind === 'task-test' && ui.expanded.id === t.id;
                  return `
                    <tr>
                      <td><strong>${esc(t.name)}</strong></td>
                      <td><label class="b-switch"><input type="checkbox" ${t.enabled ? 'checked' : ''} data-b-act="toggle-task" data-id="${t.id}" /><i></i></label></td>
                      <td><code>${esc(t.token_prefix)}…</code></td>
                      <td class="hb-muted" style="line-height:1.7;">
                        ${t.bindings.map((b) => `${esc(F().tplName(b.template_id))} → ${b.channel_ids.map(F().chName).join('、')}${b.fallback_channel_ids?.length ? `（备：${b.fallback_channel_ids.map(F().chName).join('、')}）` : ''}`).join('<br>')}
                      </td>
                      <td class="hb-muted">
                        ${t.policy.cooldown_secs ? `冷却 ${t.policy.cooldown_secs}s` : '无冷却'}
                        ${t.policy.quiet_hours ? ` · ${t.policy.quiet_hours.start}-${t.policy.quiet_hours.end} ${t.policy.quiet_hours.action}` : ''}
                        <br>${t.retry.enabled ? `${t.retry.mode} 重试${t.retry.max}次` : '不重试'}
                      </td>
                      <td style="text-align:right;white-space:nowrap;">
                        <div class="hb-row" style="justify-content:flex-end;">
                          <button class="hb-btn sm ${openTest ? 'primary' : ''}" data-b-act="test-task" data-id="${t.id}">${openTest ? '收起测试' : '测试'}</button>
                          <button class="hb-btn sm" data-b-act="regen-task" data-id="${t.id}">重置 token</button>
                          <button class="hb-btn sm ${openEdit ? 'primary' : ''}" data-b-act="edit-task" data-id="${t.id}">${openEdit ? '收起' : '编辑'}</button>
                          <button class="hb-btn sm danger" data-b-act="del-task" data-id="${t.id}">删除</button>
                        </div>
                      </td>
                    </tr>
                    ${openEdit ? `<tr class="b-row-detail"><td colspan="6">${F().renderTaskForm(ui.expanded.draft)}</td></tr>` : ''}
                    ${openTest ? `<tr class="b-row-detail"><td colspan="6">${F().renderTaskTest(t, ui.expanded.testState)}</td></tr>` : ''}
                  `;
                }).join('')}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'heartbeats') {
      const createPanel = ui.creating === 'heartbeat'
        ? `<div class="b-drawer-inline"><div class="b-drawer-inline-head"><h3>新增失联告警（Heartbeat）</h3><button class="hb-btn sm" data-b-act="close-create">收起</button></div>${F().renderHbForm(ui.createDraft)}</div>`
        : '';
      return `
        <div class="b-head">
          <h1>失联告警 <span>共 ${s.heartbeats.length} 个 · 失联 ${sum.downCount} 个</span></h1>
          <button class="hb-btn primary" data-b-new="heartbeat">${ic.plus('', 13)} 新增心跳</button>
        </div>
        ${createPanel}
        <div class="hb-panel" style="padding:0;">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>名称</th><th>启用</th><th>状态</th><th>令牌前缀</th><th>任务 / 模板</th><th>周期 + 宽限</th><th>最近上报</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.heartbeats.map((h) => {
                  const openEdit = ui.expanded?.kind === 'heartbeat' && ui.expanded.id === h.id;
                  return `
                    <tr>
                      <td><strong>${esc(h.name)}</strong></td>
                      <td><label class="b-switch"><input type="checkbox" ${h.enabled ? 'checked' : ''} data-b-act="toggle-hb" data-id="${h.id}" /><i></i></label></td>
                      <td><span class="hb-badge ${h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : ''}">${esc(h.status)}${h.overdue_min ? ` (${h.overdue_min}m)` : ''}</span></td>
                      <td><code>${esc(h.token_prefix)}…</code></td>
                      <td class="hb-muted">${esc(F().taskName(h.task_id))} / ${esc(F().tplName(h.template_id))}</td>
                      <td class="hb-muted">${h.interval_secs}s + ${h.grace_secs}s</td>
                      <td class="hb-muted" style="white-space:nowrap;">${esc(h.last_ping_at || '从未上报')}</td>
                      <td style="text-align:right;white-space:nowrap;">
                        <div class="hb-row" style="justify-content:flex-end;">
                          <button class="hb-btn sm" data-b-act="ping-hb" data-id="${h.id}">模拟上报</button>
                          <button class="hb-btn sm" data-b-act="regen-hb" data-id="${h.id}">重置令牌</button>
                          <button class="hb-btn sm ${openEdit ? 'primary' : ''}" data-b-act="edit-hb" data-id="${h.id}">${openEdit ? '收起' : '编辑'}</button>
                          <button class="hb-btn sm danger" data-b-act="del-hb" data-id="${h.id}">删除</button>
                        </div>
                      </td>
                    </tr>
                    ${openEdit ? `<tr class="b-row-detail"><td colspan="8">${F().renderHbForm(ui.expanded.draft)}</td></tr>` : ''}
                  `;
                }).join('')}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'queue') {
      return `
        <div class="b-head">
          <h1>待处理队列 <span>共 ${s.queue.length} 条</span></h1>
          <div class="hb-row">
            <button class="hb-btn" data-b-act="refresh-q">${ic.refresh('', 13)} 刷新</button>
            <button class="hb-btn primary" data-b-act="drain-q">${ic.zap('', 13)} 立即触发 Drain</button>
          </div>
        </div>
        <div class="hb-panel" style="padding:0;">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>ID</th><th>类型</th><th>任务</th><th>渠道</th><th>标题</th><th>尝试次数</th><th>下次触发 (UTC)</th><th>最近原因</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.queue.map((q) => `
                  <tr>
                    <td>#${q.id}</td>
                    <td><span class="hb-badge ${q.frozen ? 'warn' : q.kind === 'retry' ? 'err' : ''}">${q.frozen ? '冻结' : esc(q.kind)}</span></td>
                    <td>${esc(F().taskName(q.task_id))}</td>
                    <td>${esc(F().chName(q.channel_id))}</td>
                    <td>${esc(q.title)}</td>
                    <td>${q.attempts} / ${q.max_retries}</td>
                    <td style="white-space:nowrap;">${esc(q.next_retry_at)}</td>
                    <td class="hb-muted" style="max-width:200px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(q.last_error)}</td>
                    <td style="text-align:right;"><button class="hb-btn sm danger" data-b-act="del-q" data-id="${q.id}">取消</button></td>
                  </tr>
                `).join('') || `<tr><td colspan="9" class="hb-muted" style="text-align:center;padding:28px;">当前没有待重试或延迟投递条目</td></tr>`}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'logs') {
      const res = D().queryLogs(Object.assign({}, ui.logFilter, { pageSize: 8 }));
      ui.logFilter.page = res.page;
      return `
        <div class="b-head">
          <h1>推送日志 <span>共 ${res.total} 条 · 成功率 ${res.okRate}%</span></h1>
          <div class="b-filter-bar">
            <select class="hb-select" data-b-lf="task">
              <option value="">全部任务</option>
              ${s.tasks.map((t) => `<option value="${t.id}" ${String(ui.logFilter.task) === String(t.id) ? 'selected' : ''}>${esc(t.name)}</option>`).join('')}
            </select>
            <select class="hb-select" data-b-lf="channel">
              <option value="">全部渠道</option>
              ${s.channels.map((c) => `<option value="${c.id}" ${String(ui.logFilter.channel) === String(c.id) ? 'selected' : ''}>${esc(c.name)}</option>`).join('')}
            </select>
            <select class="hb-select" data-b-lf="status">
              <option value="">全部状态</option>
              <option value="ok" ${ui.logFilter.status === 'ok' ? 'selected' : ''}>成功</option>
              <option value="failed" ${ui.logFilter.status === 'failed' ? 'selected' : ''}>失败</option>
            </select>
            <input class="hb-input" data-b-lf="q" value="${esc(ui.logFilter.q)}" placeholder="搜索标题/正文/错误" />
            <button class="hb-btn sm" data-b-act="log-query">查询</button>
            <button class="hb-btn sm" data-b-act="log-reset">重置</button>
          </div>
        </div>
        <div class="hb-panel" style="padding:0 0 12px;">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>时间</th><th>任务</th><th>渠道</th><th>标题</th><th>状态</th><th>耗时</th><th>错误</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${res.rows.map((l) => {
                  const open = ui.expanded?.kind === 'log' && ui.expanded.id === l.id;
                  return `
                    <tr>
                      <td class="hb-muted" style="white-space:nowrap;">${esc(l.created_at.slice(5))}</td>
                      <td>${esc(F().taskName(l.task_id))}</td>
                      <td>${esc(F().chName(l.channel_id))}${l.is_fallback ? ' <span class="hb-badge warn">备</span>' : ''}</td>
                      <td>${esc(l.title)}</td>
                      <td><span class="hb-badge ${l.status === 'ok' ? 'ok' : 'err'}">${l.status}${l.retries ? ` · 重试${l.retries}` : ''}</span></td>
                      <td>${l.cost_ms}ms</td>
                      <td class="hb-err" style="max-width:170px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(l.error || '—')}</td>
                      <td style="text-align:right;"><button class="hb-btn sm ${open ? 'primary' : ''}" data-b-act="log-detail" data-id="${l.id}">${open ? '收起' : '详情'}</button></td>
                    </tr>
                    ${open ? `<tr class="b-row-detail"><td colspan="8">
                      <div class="hb-form">
                        <div class="hb-row" style="gap:18px;">
                          <span>批次：<code>${esc(l.batch_id)}</code></span>
                          <span>耗时：<strong>${l.cost_ms}ms</strong></span>
                          <span>代理：<strong>${l.via_proxy ? '经代理' : '直连'}</strong></span>
                        </div>
                        <pre class="hb-pre">${esc(l.content)}</pre>
                        ${l.error ? `<div class="hb-err" style="font-family:var(--b-mono);font-size:12px;">错误：${esc(l.error)}</div>` : ''}
                        <div><button class="hb-btn sm primary" data-b-act="replay-log" data-id="${l.id}">${ic.refresh('', 12)} 一键重发</button></div>
                      </div>
                    </td></tr>` : ''}
                  `;
                }).join('')}
              </tbody>
            </table>
          </div>
          <div class="b-pager" style="padding:12px 14px 0;">
            <span>第 ${res.page} / ${res.totalPages} 页（共 ${res.total} 条）</span>
            <div class="hb-row">
              <button class="hb-btn sm" ${res.page <= 1 ? 'disabled' : ''} data-b-act="log-prev">上一页</button>
              <button class="hb-btn sm" ${res.page >= res.totalPages ? 'disabled' : ''} data-b-act="log-next">下一页</button>
            </div>
          </div>
        </div>
      `;
    }

    ensureSettingsDraft(s);
    const st = F().renderSettingsSections(s, ui.stDraft);
    return `
      <div class="b-head">
        <h1>站点与系统设置 <span>${esc(s.site.version)} · RSS ${s.telemetry.rss_mb}MB · BIN ${s.telemetry.binary_mb}MB</span></h1>
      </div>
      <div class="b-settings-grid">
        ${st.siteCard}
        ${st.maintCard}
        ${st.migrateCard}
        ${st.backupCard}
        ${st.pwCard}
      </div>
      ${st.sessionsCard}
    `;
  }

  function render(container) {
    if (!container) return;
    const s = D().getState();
    const esc = D().escHtml;
    const ic = I();
    if (!s.auth.loggedIn || s.auth.mustChangePassword) {
      container.innerHTML = `<div class="proto-b">${F().renderLoginView(s)}</div>`;
      F().bindLoginView(container);
      return;
    }
    const sum = D().computeSummary();
    const rssPct = (s.telemetry.rss_mb / s.telemetry.rss_budget_mb) * 100;
    const okPct = sum.todayTotal ? (sum.todayOk / sum.todayTotal) * 100 : 100;
    const badges = {
      channels: [sum.channelsCount, false],
      templates: [s.templates.length, false],
      tasks: [sum.tasksCount, false],
      heartbeats: [sum.downCount ? `${sum.downCount} 失联` : sum.heartbeatTotal, sum.downCount > 0],
      queue: [sum.queueCount, sum.queueCount > 0],
      logs: [s.logs.length, false],
    };

    container.innerHTML = `
      <div class="proto-b">
        <header class="b-plate">
          <div class="b-wrap">
            <div class="b-plate-top">
              <div class="b-id">
                <span class="b-emblem">${ic.bird('', 18)}</span>
                <div>
                  <div class="b-title">${esc(s.site.title)}</div>
                  <div class="b-sub">${esc(s.site.version)} · ${esc(s.site.host)} · ${esc(s.site.schema)}</div>
                </div>
              </div>
              <div class="b-gauges">
                ${renderGauge('内存 RSS', `${s.telemetry.rss_mb}/${s.telemetry.rss_budget_mb}M`, rssPct, rssPct > 80)}
                ${renderGauge('今日送达', `${okPct.toFixed(1)}%`, okPct, okPct < 92)}
              </div>
              <div class="b-controls">
                <div class="b-lever" role="group" aria-label="全局维护模式拨杆">
                  <button class="${!s.maintenance.active ? 'active-run' : ''}" data-b-maint="off">正常</button>
                  <button class="${s.maintenance.active && s.maintenance.mode === 'defer' ? 'active-defer' : ''}" data-b-maint="defer">延后</button>
                  <button class="${s.maintenance.active && s.maintenance.mode === 'drop' ? 'active-drop' : ''}" data-b-maint="drop">丢弃</button>
                </div>
                <button class="hb-btn sm" data-b-act="logout">${ic.logOut('', 13)} 退出</button>
              </div>
            </div>
            <nav class="b-regs" aria-label="功能寄存器">
              ${D().NAV_ITEMS.map(([id, label]) => {
                const bg = badges[id];
                return `<button class="b-reg ${ui.tab === id ? 'active' : ''}" data-b-tab="${id}">
                  ${label}${bg ? ` <span class="b-count ${bg[1] ? 'alert' : ''}">${bg[0]}</span>` : ''}
                </button>`;
              }).join('')}
            </nav>
          </div>
        </header>

        <main class="b-wrap b-main">
          ${F().renderMaintBanner(s)}
          ${F().renderIssuedSecret(s)}
          ${ui.confirm ? `
            <div class="b-confirm-bar" role="alertdialog">
              <span>${ic.alert('', 14)} ${esc(ui.confirm.message)}</span>
              <div class="hb-row">
                <button class="hb-btn sm" data-b-act="confirm-cancel">取消</button>
                <button class="hb-btn sm danger" data-b-act="confirm-ok">确认</button>
              </div>
            </div>` : ''}
          ${renderMain(s)}
        </main>
      </div>
    `;

    bindEvents(container);
  }

  function bindEvents(root) {
    const rerender = () => render(root);
    F().bindGlobalBanners(root, (jump) => {
      if (jump === 'new-channel') { ui.tab = 'channels'; openCreate('channel', root); }
      else if (jump === 'new-template') { ui.tab = 'templates'; openCreate('template', root); }
      else if (jump === 'new-task') { ui.tab = 'tasks'; openCreate('task', root); }
    });

    root.querySelectorAll('[data-b-tab]').forEach((el) => {
      el.addEventListener('click', () => {
        ui.tab = el.getAttribute('data-b-tab');
        ui.creating = null; ui.expanded = null;
        if (ui.tab === 'settings') ui.stDraft = null;
        render(root);
      });
    });
    root.querySelectorAll('[data-b-maint]').forEach((el) => {
      el.addEventListener('click', () => D().setMaintenance(el.getAttribute('data-b-maint'), 60));
    });
    root.querySelectorAll('[data-b-new]').forEach((el) => {
      el.addEventListener('click', () => openCreate(el.getAttribute('data-b-new'), root));
    });
    root.querySelectorAll('[data-b-jump-new]').forEach((el) => {
      el.addEventListener('click', () => {
        const k = el.getAttribute('data-b-jump-new');
        ui.tab = k === 'channel' ? 'channels' : k === 'template' ? 'templates' : 'tasks';
        openCreate(k, root);
      });
    });
    root.querySelectorAll('[data-b-lf]').forEach((el) => {
      const k = el.getAttribute('data-b-lf');
      if (k === 'q') {
        el.addEventListener('input', () => { ui.logFilter.q = el.value; });
        el.addEventListener('keydown', (e) => { if (e.key === 'Enter') { ui.logFilter.page = 1; render(root); } });
      } else {
        el.addEventListener('change', () => { ui.logFilter[k] = el.value; ui.logFilter.page = 1; render(root); });
      }
    });
    root.querySelectorAll('[data-b-act]').forEach((el) => {
      const act = el.getAttribute('data-b-act');
      if (act === 'toggle-task') { el.addEventListener('change', () => D().toggleTask(el.getAttribute('data-id'))); return; }
      if (act === 'toggle-hb') { el.addEventListener('change', () => D().toggleHeartbeat(el.getAttribute('data-id'))); return; }
      el.addEventListener('click', () => {
        const id = el.getAttribute('data-id');
        if (act === 'logout') D().logout();
        else if (act === 'close-create') { ui.creating = null; render(root); }
        else if (act === 'confirm-cancel') { ui.confirm = null; render(root); }
        else if (act === 'confirm-ok') { const fn = ui.confirm?.onOk; ui.confirm = null; if (fn) fn(); render(root); }
        else if (act === 'test-ch') D().testChannel(id);
        else if (act === 'sim-ch') D().toggleChannelFailSim(id);
        else if (act === 'edit-ch') toggleRow('channel', D().getChannel(id), root);
        else if (act === 'del-ch') { ui.confirm = { message: `确定删除渠道「${D().getChannel(id)?.name}」？若被引用将返回 409。`, onOk: () => D().deleteChannel(id) }; render(root); }
        else if (act === 'edit-tpl') toggleRow('template', D().getTemplate(id), root);
        else if (act === 'del-tpl') { ui.confirm = { message: `确定删除模板「${D().getTemplate(id)?.name}」？`, onOk: () => D().deleteTemplate(id) }; render(root); }
        else if (act === 'test-task') toggleRow('task-test', D().getTask(id), root);
        else if (act === 'edit-task') toggleRow('task', D().getTask(id), root);
        else if (act === 'regen-task') { ui.confirm = { message: `重置任务「${D().getTask(id)?.name}」token？旧 token 立即失效。`, onOk: () => D().regenTaskToken(id) }; render(root); }
        else if (act === 'del-task') { ui.confirm = { message: `确定删除任务「${D().getTask(id)?.name}」？`, onOk: () => D().deleteTask(id) }; render(root); }
        else if (act === 'ping-hb') D().pingHeartbeat(id);
        else if (act === 'edit-hb') toggleRow('heartbeat', D().getHeartbeat(id), root);
        else if (act === 'regen-hb') { ui.confirm = { message: `重置心跳「${D().getHeartbeat(id)?.name}」上报令牌？`, onOk: () => D().regenHeartbeatToken(id) }; render(root); }
        else if (act === 'del-hb') { ui.confirm = { message: `确定删除失联告警「${D().getHeartbeat(id)?.name}」？`, onOk: () => D().deleteHeartbeat(id) }; render(root); }
        else if (act === 'refresh-q') { D().notify('队列已刷新'); render(root); }
        else if (act === 'drain-q') D().drainQueue();
        else if (act === 'del-q') { ui.confirm = { message: `确定取消队列条目 #${id}？`, onOk: () => D().cancelQueueItem(id) }; render(root); }
        else if (act === 'log-query') { ui.logFilter.page = 1; render(root); }
        else if (act === 'log-reset') { ui.logFilter = { task: '', channel: '', status: '', q: '', page: 1 }; render(root); }
        else if (act === 'log-prev') { ui.logFilter.page = Math.max(1, ui.logFilter.page - 1); render(root); }
        else if (act === 'log-next') { ui.logFilter.page += 1; render(root); }
        else if (act === 'log-detail') toggleRow('log', { id: Number(id) }, root);
        else if (act === 'replay-log') D().replayLog(id);
      });
    });

    if (ui.creating === 'channel') F().bindChannelForm(root, ui.createDraft, rerender, () => { ui.creating = null; render(root); }, () => { ui.creating = null; render(root); });
    else if (ui.creating === 'template') F().bindTemplateForm(root, ui.createDraft, rerender, () => { ui.creating = null; render(root); }, () => { ui.creating = null; render(root); });
    else if (ui.creating === 'task') F().bindTaskForm(root, ui.createDraft, rerender, () => { ui.creating = null; render(root); }, () => { ui.creating = null; render(root); });
    else if (ui.creating === 'heartbeat') F().bindHbForm(root, ui.createDraft, rerender, () => { ui.creating = null; render(root); }, () => { ui.creating = null; render(root); });

    if (ui.expanded) {
      if (ui.expanded.kind === 'channel') F().bindChannelForm(root, ui.expanded.draft, rerender, () => { ui.expanded = null; render(root); }, () => { ui.expanded = null; render(root); });
      else if (ui.expanded.kind === 'template') F().bindTemplateForm(root, ui.expanded.draft, rerender, () => { ui.expanded = null; render(root); }, () => { ui.expanded = null; render(root); });
      else if (ui.expanded.kind === 'task') F().bindTaskForm(root, ui.expanded.draft, rerender, () => { ui.expanded = null; render(root); }, () => { ui.expanded = null; render(root); });
      else if (ui.expanded.kind === 'task-test') {
        const task = D().getTask(ui.expanded.id);
        if (task) F().bindTaskTest(root, task, ui.expanded.testState, rerender, () => { ui.expanded = null; render(root); });
      } else if (ui.expanded.kind === 'heartbeat') F().bindHbForm(root, ui.expanded.draft, rerender, () => { ui.expanded = null; render(root); }, () => { ui.expanded = null; render(root); });
    }
    if (ui.tab === 'settings' && ui.stDraft) F().bindSettingsEvents(root, ui.stDraft, rerender);
  }

  window.HBVariants = window.HBVariants || {};
  window.HBVariants.b = {
    key: 'b',
    name: '工业硬件电传台',
    enName: 'Pi Hardware Console',
    summary: '无侧边栏的 Dieter Rams 暖矿石纸感仪表台：顶部硬件铭牌与三档机械维护拨杆 + 完整 8 寄存器标签栏；全站零弹窗、零侧抽屉，所有新增/编辑/测试/详情均在原位手风琴展开。',
    mount: render,
    unmount: () => {},
  };
})();
