/* 方案 D · 暗夜高密双屏矩阵 (Nocturne Split-Matrix) — 1-8 快捷键 Switchboard + 常驻 58/42 主从双屏 */
(function () {
  'use strict';

  const D = () => window.HBProto;
  const I = () => window.HBIcons;
  const F = () => window.HBForms;

  const TAB_ORDER = [
    ['overview', '1', '概览'],
    ['channels', '2', '渠道'],
    ['templates', '3', '模板'],
    ['tasks', '4', '任务'],
    ['heartbeats', '5', '失联'],
    ['queue', '6', '队列'],
    ['logs', '7', '日志'],
    ['settings', '8', '设置'],
  ];

  const ui = {
    tab: 'overview',
    filter: '',
    selIdx: 0,
    rightMode: 'view', // 'view' | 'create' | 'edit' | 'test'
    draft: null,
    testState: null,
    confirm: null,
    logFilter: { task: '', channel: '', status: '', q: '', page: 1 },
    stDraft: null,
  };

  let hostRef = null;
  let keyHandler = null;

  function ensureSettingsDraft(s) {
    if (!ui.stDraft) {
      ui.stDraft = {
        site_title: s.site.title,
        site_slogan: s.site.slogan,
        theme_color: s.site.theme_color || '#1f6feb',
        log_retention_days: String(s.site.log_retention_days),
        maint_mode: s.maintenance.mode || 'off',
        maint_until: s.maintenance.until || '',
        old_pw: '', new_pw: '',
        include_secrets: false, import_text: '',
      };
    }
  }

  function getRows(s) {
    const q = ui.filter.trim().toLowerCase();
    if (ui.tab === 'channels') return s.channels.filter((c) => !q || c.name.toLowerCase().includes(q) || c.type.toLowerCase().includes(q));
    if (ui.tab === 'templates') return s.templates.filter((t) => !q || t.name.toLowerCase().includes(q) || t.title_tpl.toLowerCase().includes(q));
    if (ui.tab === 'tasks') return s.tasks.filter((t) => !q || t.name.toLowerCase().includes(q) || t.token_prefix.toLowerCase().includes(q));
    if (ui.tab === 'heartbeats') return s.heartbeats.filter((h) => !q || h.name.toLowerCase().includes(q) || h.status.toLowerCase().includes(q));
    if (ui.tab === 'queue') return s.queue.filter((x) => !q || x.title.toLowerCase().includes(q) || x.last_error.toLowerCase().includes(q));
    if (ui.tab === 'logs') return D().queryLogs(Object.assign({}, ui.logFilter, { q: ui.filter || ui.logFilter.q, pageSize: 8 }));
    return [];
  }

  function startCreate() {
    if (ui.tab === 'channels') ui.draft = F().makeChannelDraft(null);
    else if (ui.tab === 'templates') ui.draft = F().makeTemplateDraft(null);
    else if (ui.tab === 'tasks') ui.draft = F().makeTaskDraft(null);
    else if (ui.tab === 'heartbeats') ui.draft = F().makeHbDraft(null);
    else return;
    ui.rightMode = 'create';
    render(hostRef);
  }

  function startEdit(item) {
    if (!item) return;
    if (ui.tab === 'channels') ui.draft = F().makeChannelDraft(item);
    else if (ui.tab === 'templates') ui.draft = F().makeTemplateDraft(item);
    else if (ui.tab === 'tasks') ui.draft = F().makeTaskDraft(item);
    else if (ui.tab === 'heartbeats') ui.draft = F().makeHbDraft(item);
    else return;
    ui.rightMode = 'edit';
    render(hostRef);
  }

  function renderOverview(s) {
    const ov = F().renderOverviewCharts(s, '#388bfd');
    const esc = D().escHtml;
    return `
      <div class="d-overview">
        ${ov.statsHtml}
        ${ov.chartsHtml}
        <div class="d-mini-split">
          <div class="hb-panel">
            <div class="hb-panel-head"><h3>在途队列监控（${s.queue.length}）</h3><button class="hb-btn sm primary" data-d-act="drain-q">立即 Drain [d]</button></div>
            ${s.queue.slice(0, 3).map((q) => `<div class="d-kv"><span>#${q.id} ${esc(q.title)}</span><strong class="${q.frozen ? 'hb-warn' : 'hb-muted'}">${q.frozen ? '冻结' : q.kind} · ${esc(q.next_retry_at.slice(11))}</strong></div>`).join('') || `<div class="hb-muted">队列为空</div>`}
          </div>
          <div class="hb-panel">
            <div class="hb-panel-head"><h3>失联告警状态</h3><button class="hb-btn sm" data-d-tab="heartbeats">查看全部 [5]</button></div>
            ${s.heartbeats.map((h) => `<div class="d-kv"><span>${esc(h.name)}</span><strong class="${h.status === 'down' ? 'hb-err' : h.status === 'up' ? 'hb-ok' : 'hb-muted'}">${h.status}${h.overdue_min ? ` (${h.overdue_min}m)` : ''}</strong></div>`).join('')}
          </div>
        </div>
        ${ov.quickStartHtml}
      </div>
    `;
  }

  function renderLeftMatrix(s, rowsOrLog) {
    const esc = D().escHtml;
    const rows = ui.tab === 'logs' ? rowsOrLog.rows : rowsOrLog;
    if (ui.tab === 'channels') {
      return `
        <table class="d-ledger">
          <thead><tr><th>名称</th><th>类型</th><th>限频</th><th>代理</th><th data-num>7日送达</th><th>状态</th></tr></thead>
          <tbody>
            ${rows.map((c, i) => `
              <tr data-d-row="${i}" class="${i === ui.selIdx ? 'selected' : ''}">
                <td><strong>${esc(c.name)}</strong>${c.simulatedFail ? ' <span class="hb-badge err">故障</span>' : ''}</td>
                <td class="hb-mono">${esc(c.type)}</td>
                <td>${c.rate_limit_per_min ? `${c.rate_limit_per_min}/m` : '—'}</td>
                <td>${c.proxy ? '代理' : '—'}</td>
                <td data-num>${c.sent7d}</td>
                <td><span class="hb-badge ${c.enabled ? 'ok' : ''}">${c.enabled ? '启用' : '停用'}</span></td>
              </tr>`).join('')}
          </tbody>
        </table>`;
    }
    if (ui.tab === 'templates') {
      return `
        <table class="d-ledger">
          <thead><tr><th>模板名</th><th>格式</th><th>标题表达式</th><th>变量数</th></tr></thead>
          <tbody>
            ${rows.map((t, i) => `
              <tr data-d-row="${i}" class="${i === ui.selIdx ? 'selected' : ''}">
                <td><strong>${esc(t.name)}</strong></td>
                <td><span class="hb-badge ${t.format === 'markdown' ? 'ok' : ''}">${esc(t.format)}</span></td>
                <td class="hb-mono">${esc(t.title_tpl)}</td>
                <td data-num>${t.variables?.length || 0}</td>
              </tr>`).join('')}
          </tbody>
        </table>`;
    }
    if (ui.tab === 'tasks') {
      return `
        <table class="d-ledger">
          <thead><tr><th>任务</th><th>启用</th><th>token</th><th>主 → 备</th><th>降噪与重试</th><th data-num>7日送达</th></tr></thead>
          <tbody>
            ${rows.map((t, i) => {
              const b0 = t.bindings[0];
              return `<tr data-d-row="${i}" class="${i === ui.selIdx ? 'selected' : ''}">
                <td><strong>${esc(t.name)}</strong></td>
                <td><label class="d-switch"><input type="checkbox" ${t.enabled ? 'checked' : ''} data-d-act="toggle-task" data-id="${t.id}" /><i></i></label></td>
                <td class="hb-mono">${esc(t.token_prefix)}…</td>
                <td>${b0 ? b0.channel_ids.map(F().chName).join(',') : '—'}${b0?.fallback_channel_ids?.length ? ` → 备:${b0.fallback_channel_ids.map(F().chName).join(',')}` : ''}</td>
                <td>${t.policy.cooldown_secs ? `${t.policy.cooldown_secs}s ` : ''}${t.policy.quiet_hours ? `${t.policy.quiet_hours.action} ` : ''}${t.retry.enabled ? `${t.retry.mode}/${t.retry.max}` : '关'}</td>
                <td data-num>${t.ok_rate_7d.toFixed(1)}%</td>
              </tr>`;
            }).join('')}
          </tbody>
        </table>`;
    }
    if (ui.tab === 'heartbeats') {
      return `
        <table class="d-ledger">
          <thead><tr><th>名称</th><th>启用</th><th>状态</th><th>令牌前缀</th><th>任务 / 模板</th><th data-num>周期+宽限</th></tr></thead>
          <tbody>
            ${rows.map((h, i) => `
              <tr data-d-row="${i}" class="${i === ui.selIdx ? 'selected' : ''}">
                <td><strong>${esc(h.name)}</strong></td>
                <td><label class="d-switch"><input type="checkbox" ${h.enabled ? 'checked' : ''} data-d-act="toggle-hb" data-id="${h.id}" /><i></i></label></td>
                <td><span class="hb-badge ${h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : ''}">${h.status}${h.overdue_min ? `(${h.overdue_min}m)` : ''}</span></td>
                <td class="hb-mono">${esc(h.token_prefix)}…</td>
                <td>${esc(F().taskName(h.task_id))} / ${esc(F().tplName(h.template_id))}</td>
                <td data-num>${h.interval_secs}s+${h.grace_secs}s</td>
              </tr>`).join('')}
          </tbody>
        </table>`;
    }
    if (ui.tab === 'queue') {
      return `
        <table class="d-ledger">
          <thead><tr><th>ID</th><th>类型</th><th>标题</th><th>任务 / 渠道</th><th data-num>尝试</th><th>触发 (UTC)</th></tr></thead>
          <tbody>
            ${rows.map((q, i) => `
              <tr data-d-row="${i}" class="${i === ui.selIdx ? 'selected' : ''}">
                <td class="hb-mono">#${q.id}</td>
                <td><span class="hb-badge ${q.frozen ? 'warn' : q.kind === 'retry' ? 'err' : ''}">${q.frozen ? '冻结' : q.kind}</span></td>
                <td>${esc(q.title)}</td>
                <td>${esc(F().taskName(q.task_id))} / ${esc(F().chName(q.channel_id))}</td>
                <td data-num>${q.attempts}/${q.max_retries}</td>
                <td class="hb-mono">${esc(q.next_retry_at.slice(5))}</td>
              </tr>`).join('') || `<tr><td colspan="6" class="hb-muted" style="text-align:center;padding:24px;">队列为空</td></tr>`}
          </tbody>
        </table>`;
    }
    return `
      <table class="d-ledger">
        <thead><tr><th>时间</th><th>任务 / 渠道</th><th>标题</th><th>状态</th><th data-num>耗时</th><th>错误摘要</th></tr></thead>
        <tbody>
          ${rows.map((l, i) => `
            <tr data-d-row="${i}" class="${i === ui.selIdx ? 'selected' : ''}">
              <td class="hb-mono">${esc(l.created_at.slice(5))}</td>
              <td>${esc(F().taskName(l.task_id))} → ${esc(F().chName(l.channel_id))}${l.is_fallback ? ' <span class="hb-badge warn">备</span>' : ''}</td>
              <td>${esc(l.title)}</td>
              <td><span class="hb-badge ${l.status === 'ok' ? 'ok' : 'err'}">${l.status}${l.retries ? ` r${l.retries}` : ''}</span></td>
              <td data-num>${l.cost_ms}ms</td>
              <td class="hb-err" style="max-width:170px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(l.error || '—')}</td>
            </tr>`).join('') || `<tr><td colspan="6" class="hb-muted" style="text-align:center;padding:24px;">无匹配日志</td></tr>`}
        </tbody>
      </table>`;
  }

  function renderRightPane(s, item) {
    const esc = D().escHtml;
    const ic = I();

    if (ui.rightMode === 'create' || ui.rightMode === 'edit') {
      const label = ui.rightMode === 'create' ? '新增' : '编辑';
      let formHtml = '';
      if (ui.tab === 'channels') formHtml = F().renderChannelForm(ui.draft);
      else if (ui.tab === 'templates') formHtml = F().renderTemplateForm(ui.draft);
      else if (ui.tab === 'tasks') formHtml = F().renderTaskForm(ui.draft);
      else if (ui.tab === 'heartbeats') formHtml = F().renderHbForm(ui.draft);
      return `
        <div class="d-right-head">
          <h2>${label} · ${ui.tab === 'channels' ? '渠道' : ui.tab === 'templates' ? '模板' : ui.tab === 'tasks' ? '任务' : '失联告警'}</h2>
          <button class="hb-btn sm" data-d-act="cancel-right">返回详情</button>
        </div>
        <div class="d-right-body">${formHtml}</div>
      `;
    }

    if (ui.rightMode === 'test' && ui.tab === 'tasks' && item) {
      return `
        <div class="d-right-head">
          <h2>测试任务 · ${esc(item.name)}</h2>
          <button class="hb-btn sm" data-d-act="cancel-right">返回详情</button>
        </div>
        <div class="d-right-body">${F().renderTaskTest(item, ui.testState)}</div>
      `;
    }

    if (!item) {
      return `<div class="d-right-body"><span class="hb-muted">未选中条目，点击左侧行或按 n 新增。</span></div>`;
    }

    if (ui.tab === 'channels') {
      return `
        <div class="d-right-head">
          <h2>${esc(item.name)}</h2>
          <div class="hb-row">
            <button class="hb-btn sm primary" data-d-act="test-ch" data-id="${item.id}">测试 [r]</button>
            <button class="hb-btn sm" data-d-act="edit-cur">编辑 [e]</button>
            <button class="hb-btn sm danger" data-d-act="del-ch" data-id="${item.id}">删除</button>
          </div>
        </div>
        <div class="d-right-body">
          <div class="hb-panel">
            <div class="d-kv"><span>类型</span><strong>${esc(D().CHANNEL_TYPE_LABELS[item.type] || item.type)}（${esc(item.type)}）</strong></div>
            <div class="d-kv"><span>状态</span><strong class="${item.enabled ? 'hb-ok' : 'hb-muted'}">${item.enabled ? '启用' : '停用'}${item.simulatedFail ? '（模拟故障）' : ''}</strong></div>
            <div class="d-kv"><span>限频</span><strong>${item.rate_limit_per_min ? `${item.rate_limit_per_min}/min` : '不限频'}</strong></div>
            <div class="d-kv"><span>出站代理</span><strong class="hb-mono">${esc(item.proxy || '直连')}</strong></div>
            <div class="d-kv"><span>近 7 日送达 / 失败</span><strong>${item.sent7d} / ${item.fail7d}</strong></div>
            <div class="d-kv"><span>最近成功</span><strong class="hb-mono">${esc(item.last_ok_at || '—')}</strong></div>
          </div>
          <div class="hb-row"><button class="hb-btn sm" data-d-act="sim-ch" data-id="${item.id}">${item.simulatedFail ? '解除模拟故障' : '模拟渠道故障（测试主备降级）'}</button></div>
        </div>
      `;
    }

    if (ui.tab === 'templates') {
      let parsed = {}; try { parsed = JSON.parse(item.sampleJson || '{}'); } catch {}
      return `
        <div class="d-right-head">
          <h2>${esc(item.name)}</h2>
          <div class="hb-row">
            <button class="hb-btn sm primary" data-d-act="edit-cur">编辑 / 预览 [e]</button>
            <button class="hb-btn sm danger" data-d-act="del-tpl" data-id="${item.id}">删除</button>
          </div>
        </div>
        <div class="d-right-body">
          <div class="hb-panel"><div class="hb-muted" style="margin-bottom:4px;">标题模板（${esc(item.format)}）</div><code>${esc(item.title_tpl)}</code></div>
          <div class="hb-panel"><div class="hb-muted" style="margin-bottom:6px;">正文模板</div><pre class="hb-pre">${esc(item.body_tpl)}</pre></div>
          <div class="hb-panel"><div class="hb-muted" style="margin-bottom:6px;">示例实时渲染结果</div><strong>${esc(D().renderJinja(item.title_tpl, parsed))}</strong><pre class="hb-pre" style="margin-top:6px;">${esc(D().renderJinja(item.body_tpl, parsed))}</pre></div>
        </div>
      `;
    }

    if (ui.tab === 'tasks') {
      return `
        <div class="d-right-head">
          <h2>${esc(item.name)}</h2>
          <div class="hb-row">
            <button class="hb-btn sm primary" data-d-act="test-task" data-id="${item.id}">${ic.play('', 11)} 测试 [r]</button>
            <button class="hb-btn sm" data-d-act="regen-task" data-id="${item.id}">重置 token</button>
            <button class="hb-btn sm" data-d-act="edit-cur">编辑 [e]</button>
            <button class="hb-btn sm danger" data-d-act="del-task" data-id="${item.id}">删除</button>
          </div>
        </div>
        <div class="d-right-body">
          <div class="hb-panel">
            <div class="d-kv"><span>token 前缀</span><strong class="hb-mono">${esc(item.token_prefix)}…</strong></div>
            <div class="d-kv"><span>最近调用</span><strong class="hb-mono">${esc(item.token_last_used_at)}</strong></div>
            <div class="d-kv"><span>去重冷却</span><strong>${item.policy.cooldown_secs ? `${item.policy.cooldown_secs}s` : '关闭'}</strong></div>
            <div class="d-kv"><span>静默时段</span><strong>${item.policy.quiet_hours ? `${item.policy.quiet_hours.start}–${item.policy.quiet_hours.end} (${item.policy.quiet_hours.action})` : '未开启'}</strong></div>
            <div class="d-kv"><span>失败重试</span><strong>${item.retry.enabled ? `${item.retry.mode} · max ${item.retry.max} · ${item.retry.base_ms}ms` : '关闭'}</strong></div>
          </div>
          <div class="hb-panel">
            <div class="hb-muted" style="margin-bottom:6px;">绑定明细（主 / 备）</div>
            ${item.bindings.map((b) => `<div style="padding:5px 0;border-bottom:1px solid var(--d-grid);font-size:12.5px;"><strong>${esc(F().tplName(b.template_id))}</strong> → ${b.channel_ids.map(F().chName).join('、')}${b.fallback_channel_ids?.length ? ` <span class="hb-warn">（备：${b.fallback_channel_ids.map(F().chName).join('、')}）</span>` : ''}</div>`).join('')}
          </div>
        </div>
      `;
    }

    if (ui.tab === 'heartbeats') {
      return `
        <div class="d-right-head">
          <h2>${esc(item.name)}</h2>
          <div class="hb-row">
            <button class="hb-btn sm primary" data-d-act="ping-hb" data-id="${item.id}">模拟上报 [r]</button>
            <button class="hb-btn sm" data-d-act="regen-hb" data-id="${item.id}">重置令牌</button>
            <button class="hb-btn sm" data-d-act="edit-cur">编辑 [e]</button>
            <button class="hb-btn sm danger" data-d-act="del-hb" data-id="${item.id}">删除</button>
          </div>
        </div>
        <div class="d-right-body">
          <div class="hb-panel">
            <div class="d-kv"><span>状态</span><strong class="${item.status === 'down' ? 'hb-err' : item.status === 'up' ? 'hb-ok' : 'hb-muted'}">${item.status}</strong></div>
            <div class="d-kv"><span>关联任务 / 模板</span><strong>${esc(F().taskName(item.task_id))} / ${esc(F().tplName(item.template_id))}</strong></div>
            <div class="d-kv"><span>期望周期 / 宽限</span><strong>${item.interval_secs}s + ${item.grace_secs}s</strong></div>
            <div class="d-kv"><span>最近上报</span><strong class="hb-mono">${esc(item.last_ping_at || '从未上报')}</strong></div>
          </div>
          <pre class="hb-pre">curl -fsS http://${esc(s.site.host)}/hb/${esc(item.token_prefix)}_xxxxxxxx</pre>
        </div>
      `;
    }

    if (ui.tab === 'queue') {
      return `
        <div class="d-right-head">
          <h2>队列条目 #${item.id}</h2>
          <button class="hb-btn sm danger" data-d-act="del-q" data-id="${item.id}">取消条目</button>
        </div>
        <div class="d-right-body">
          <div class="hb-panel">
            <div class="d-kv"><span>类型</span><strong>${item.frozen ? '维护冻结' : esc(item.kind)}</strong></div>
            <div class="d-kv"><span>尝试</span><strong>${item.attempts} / ${item.max_retries}</strong></div>
            <div class="d-kv"><span>下次触发</span><strong class="hb-mono">${esc(item.next_retry_at)}</strong></div>
          </div>
          <div class="hb-panel"><div class="hb-muted" style="margin-bottom:4px;">挂起原因</div><pre class="hb-pre">${esc(item.last_error)}</pre></div>
          <div class="hb-panel"><div class="hb-muted" style="margin-bottom:4px;">待投递内容</div><pre class="hb-pre">${esc(item.content)}</pre></div>
        </div>
      `;
    }

    return `
      <div class="d-right-head">
        <h2>日志 #${item.id}</h2>
        <button class="hb-btn sm primary" data-d-act="replay-log" data-id="${item.id}">${ic.refresh('', 12)} 一键重发 [r]</button>
      </div>
      <div class="d-right-body">
        <div class="hb-panel">
          <div class="d-kv"><span>批次</span><strong class="hb-mono">${esc(item.batch_id)}</strong></div>
          <div class="d-kv"><span>任务 / 渠道</span><strong>${esc(F().taskName(item.task_id))} → ${esc(F().chName(item.channel_id))}</strong></div>
          <div class="d-kv"><span>状态 / 耗时</span><strong class="${item.status === 'ok' ? 'hb-ok' : 'hb-err'}">${item.status}（重试${item.retries}次 · ${item.cost_ms}ms）</strong></div>
          <div class="d-kv"><span>时间</span><strong class="hb-mono">${esc(item.created_at)}</strong></div>
        </div>
        <div class="hb-panel"><div class="hb-muted" style="margin-bottom:4px;">标题</div><strong>${esc(item.title)}</strong></div>
        <div class="hb-panel"><div class="hb-muted" style="margin-bottom:4px;">完整正文</div><pre class="hb-pre">${esc(item.content)}</pre></div>
        ${item.error ? `<div class="hb-panel" style="border-color:rgba(248,81,73,.5);background:var(--d-err-bg);"><div class="hb-err" style="margin-bottom:4px;">错误信息</div><pre class="hb-pre">${esc(item.error)}</pre></div>` : ''}
      </div>
    `;
  }

  function render(container) {
    if (!container) return;
    hostRef = container;
    const s = D().getState();
    const esc = D().escHtml;
    const ic = I();

    if (!s.auth.loggedIn || s.auth.mustChangePassword) {
      container.innerHTML = `<div class="proto-d">${F().renderLoginView(s)}</div>`;
      F().bindLoginView(container);
      return;
    }

    let content = '';
    let activeItem = null;

    if (ui.tab === 'overview') {
      content = renderOverview(s);
    } else if (ui.tab === 'settings') {
      ensureSettingsDraft(s);
      const st = F().renderSettingsSections(s, ui.stDraft);
      content = `
        <div class="d-split">
          <div class="d-left d-set-left">
            ${st.siteCard}
            ${st.maintCard}
            ${st.sessionsCard}
            ${st.pwCard}
          </div>
          <div class="d-right d-set-right">
            ${st.migrateCard}
            ${st.backupCard}
          </div>
        </div>
      `;
    } else {
      const rowsData = getRows(s);
      const rows = ui.tab === 'logs' ? rowsData.rows : rowsData;
      if (ui.selIdx >= rows.length) ui.selIdx = Math.max(0, rows.length - 1);
      activeItem = rows[ui.selIdx];
      const newLabels = { channels: '＋ 新增渠道 [n]', templates: '＋ 新增模板 [n]', tasks: '＋ 新增任务 [n]', heartbeats: '＋ 新增心跳 [n]' };
      const titleMap = { channels: '渠道矩阵', templates: '模板矩阵', tasks: '任务路由矩阵', heartbeats: '失联告警矩阵', queue: '待处理队列', logs: '推送日志流水' };
      const reconcile = ui.tab === 'logs'
        ? `<span>匹配 <strong>${rowsData.total}</strong> 条 · 成功 <strong>${rowsData.okCount}</strong> · 失败 <strong>${rowsData.failCount}</strong> · 成功率 <strong>${rowsData.okRate}%</strong> · 均值 <strong>${rowsData.avgCost}ms</strong></span>
           <div class="hb-row"><span>${rowsData.page}/${rowsData.totalPages}页</span><button class="hb-btn sm" ${rowsData.page <= 1 ? 'disabled' : ''} data-d-act="log-prev">上一页</button><button class="hb-btn sm" ${rowsData.page >= rowsData.totalPages ? 'disabled' : ''} data-d-act="log-next">下一页</button></div>`
        : `<span>当前可见 <strong>${rows.length}</strong> 项</span><span>RSS ${s.telemetry.rss_mb}/${s.telemetry.rss_budget_mb}MB · SQLite ${s.telemetry.sqlite_kb}KB</span>`;

      content = `
        <div class="d-split">
          <section class="d-left">
            <div class="d-subbar">
              <h1>${titleMap[ui.tab]}</h1>
              <div class="hb-row">
                ${ui.tab === 'logs' ? `
                  <select class="hb-select" data-d-lf="task"><option value="">全部任务</option>${s.tasks.map((t) => `<option value="${t.id}" ${String(ui.logFilter.task) === String(t.id) ? 'selected' : ''}>${esc(t.name)}</option>`).join('')}</select>
                  <select class="hb-select" data-d-lf="channel"><option value="">全部渠道</option>${s.channels.map((c) => `<option value="${c.id}" ${String(ui.logFilter.channel) === String(c.id) ? 'selected' : ''}>${esc(c.name)}</option>`).join('')}</select>
                  <select class="hb-select" data-d-lf="status"><option value="">全部状态</option><option value="ok" ${ui.logFilter.status === 'ok' ? 'selected' : ''}>成功</option><option value="failed" ${ui.logFilter.status === 'failed' ? 'selected' : ''}>失败</option></select>
                ` : ''}
                ${ui.tab === 'queue' ? `<button class="hb-btn sm primary" data-d-act="drain-q">立即触发 Drain [d]</button>` : ''}
                ${newLabels[ui.tab] ? `<button class="hb-btn sm primary" data-d-act="start-create">${newLabels[ui.tab]}</button>` : ''}
              </div>
            </div>
            <div class="d-table-wrap">${renderLeftMatrix(s, rowsData)}</div>
            <div class="d-reconcile">${reconcile}</div>
            <div class="d-keys-hint">
              <span><span class="d-key">1–8</span> 切模块</span>
              <span><span class="d-key">j/k</span> 移焦</span>
              <span><span class="d-key">n</span> 新增</span>
              <span><span class="d-key">e</span> 编辑</span>
              <span><span class="d-key">r</span> 测试/重发/恢复</span>
              <span><span class="d-key">d</span> Drain</span>
              <span><span class="d-key">/</span> 筛选</span>
            </div>
          </section>
          <aside class="d-right">${renderRightPane(s, activeItem)}</aside>
        </div>
      `;
    }

    container.innerHTML = `
      <div class="proto-d">
        <header class="d-bar">
          <div class="d-bar-left">
            <span class="d-brand">${ic.bird('', 16)} ${esc(s.site.title)}</span>
            <nav class="d-tabs" aria-label="矩阵导航">
              ${TAB_ORDER.map(([id, key, label]) => `<button class="d-tab ${ui.tab === id ? 'active' : ''}" data-d-tab="${id}"><span class="d-key">${key}</span>${label}</button>`).join('')}
            </nav>
          </div>
          <div class="d-bar-right">
            <label class="d-filter" aria-label="筛选">${ic.search('', 12)}<input id="d-filter-inp" value="${esc(ui.filter)}" placeholder="筛选…" /><span class="d-key">/</span></label>
            <button class="hb-btn sm ${s.maintenance.active ? 'danger' : ''}" data-d-act="toggle-maint">${s.maintenance.active ? `维护:${s.maintenance.mode}` : '维护关'}</button>
            <button class="hb-btn sm" data-d-act="logout" title="退出登录">${ic.logOut('', 12)}</button>
          </div>
        </header>

        ${(s.maintenance.active || s.issuedSecret || ui.confirm) ? `
          <div class="d-banners">
            ${F().renderMaintBanner(s)}
            ${F().renderIssuedSecret(s)}
            ${ui.confirm ? `<div class="d-confirm-bar"><span>${ic.alert('', 13)} ${esc(ui.confirm.message)}</span><div class="hb-row"><button class="hb-btn sm" data-d-act="confirm-cancel">取消</button><button class="hb-btn sm danger" data-d-act="confirm-ok">确认</button></div></div>` : ''}
          </div>` : ''}

        ${content}
      </div>
    `;

    bindEvents(container, activeItem);
  }

  function bindEvents(root, activeItem) {
    const rerender = () => render(root);
    F().bindGlobalBanners(root, (jump) => {
      if (jump === 'new-channel') { ui.tab = 'channels'; startCreate(); }
      else if (jump === 'new-template') { ui.tab = 'templates'; startCreate(); }
      else if (jump === 'new-task') { ui.tab = 'tasks'; startCreate(); }
    });
    root.querySelectorAll('[data-d-tab]').forEach((el) => {
      el.addEventListener('click', () => {
        ui.tab = el.getAttribute('data-d-tab'); ui.selIdx = 0; ui.rightMode = 'view'; ui.draft = null;
        if (ui.tab === 'settings') ui.stDraft = null;
        render(root);
      });
    });
    root.querySelectorAll('[data-d-row]').forEach((el) => {
      el.addEventListener('click', (e) => {
        if (e.target.closest('label.d-switch') || e.target.closest('input')) return;
        ui.selIdx = Number(el.getAttribute('data-d-row'));
        ui.rightMode = 'view';
        render(root);
      });
    });
    const fInp = root.querySelector('#d-filter-inp');
    if (fInp) fInp.addEventListener('input', () => {
      const pos = fInp.selectionStart;
      ui.filter = fInp.value; ui.selIdx = 0; ui.logFilter.page = 1;
      render(root);
      const nx = root.querySelector('#d-filter-inp');
      if (nx) { nx.focus(); nx.setSelectionRange(pos, pos); }
    });
    root.querySelectorAll('[data-d-lf]').forEach((el) => {
      el.addEventListener('change', () => { ui.logFilter[el.getAttribute('data-d-lf')] = el.value; ui.logFilter.page = 1; ui.selIdx = 0; render(root); });
    });
    root.querySelectorAll('[data-d-act]').forEach((el) => {
      const act = el.getAttribute('data-d-act');
      if (act === 'toggle-task') { el.addEventListener('change', () => D().toggleTask(el.getAttribute('data-id'))); return; }
      if (act === 'toggle-hb') { el.addEventListener('change', () => D().toggleHeartbeat(el.getAttribute('data-id'))); return; }
      el.addEventListener('click', () => {
        const id = el.getAttribute('data-id');
        if (act === 'logout') D().logout();
        else if (act === 'toggle-maint') D().setMaintenance(D().getState().maintenance.active ? 'off' : 'defer', 60);
        else if (act === 'start-create') startCreate();
        else if (act === 'edit-cur') startEdit(activeItem);
        else if (act === 'cancel-right') { ui.rightMode = 'view'; ui.draft = null; render(root); }
        else if (act === 'confirm-cancel') { ui.confirm = null; render(root); }
        else if (act === 'confirm-ok') { const fn = ui.confirm?.onOk; ui.confirm = null; if (fn) fn(); render(root); }
        else if (act === 'test-ch') D().testChannel(id);
        else if (act === 'sim-ch') D().toggleChannelFailSim(id);
        else if (act === 'del-ch') { ui.confirm = { message: `确定删除渠道「${D().getChannel(id)?.name}」？`, onOk: () => D().deleteChannel(id) }; render(root); }
        else if (act === 'del-tpl') { ui.confirm = { message: `确定删除模板「${D().getTemplate(id)?.name}」？`, onOk: () => D().deleteTemplate(id) }; render(root); }
        else if (act === 'test-task') { const t = D().getTask(id); if (t) { ui.testState = { template_id: t.bindings[0]?.template_id || null, vars: {}, results: null }; ui.rightMode = 'test'; render(root); } }
        else if (act === 'regen-task') { ui.confirm = { message: `重置任务「${D().getTask(id)?.name}」token？`, onOk: () => D().regenTaskToken(id) }; render(root); }
        else if (act === 'del-task') { ui.confirm = { message: `确定删除任务「${D().getTask(id)?.name}」？`, onOk: () => D().deleteTask(id) }; render(root); }
        else if (act === 'ping-hb') D().pingHeartbeat(id);
        else if (act === 'regen-hb') { ui.confirm = { message: `重置心跳「${D().getHeartbeat(id)?.name}」令牌？`, onOk: () => D().regenHeartbeatToken(id) }; render(root); }
        else if (act === 'del-hb') { ui.confirm = { message: `确定删除心跳「${D().getHeartbeat(id)?.name}」？`, onOk: () => D().deleteHeartbeat(id) }; render(root); }
        else if (act === 'drain-q') D().drainQueue();
        else if (act === 'del-q') { ui.confirm = { message: `取消队列条目 #${id}？`, onOk: () => D().cancelQueueItem(id) }; render(root); }
        else if (act === 'replay-log') D().replayLog(id);
        else if (act === 'log-prev') { ui.logFilter.page = Math.max(1, ui.logFilter.page - 1); ui.selIdx = 0; render(root); }
        else if (act === 'log-next') { ui.logFilter.page += 1; ui.selIdx = 0; render(root); }
      });
    });

    if (ui.rightMode === 'create' || ui.rightMode === 'edit') {
      const done = () => { ui.rightMode = 'view'; ui.draft = null; render(root); };
      if (ui.tab === 'channels') F().bindChannelForm(root, ui.draft, rerender, done, done);
      else if (ui.tab === 'templates') F().bindTemplateForm(root, ui.draft, rerender, done, done);
      else if (ui.tab === 'tasks') F().bindTaskForm(root, ui.draft, rerender, done, done);
      else if (ui.tab === 'heartbeats') F().bindHbForm(root, ui.draft, rerender, done, done);
    } else if (ui.rightMode === 'test' && ui.tab === 'tasks' && activeItem) {
      F().bindTaskTest(root, activeItem, ui.testState, rerender, () => { ui.rightMode = 'view'; render(root); });
    }
    if (ui.tab === 'settings' && ui.stDraft) F().bindSettingsEvents(root, ui.stDraft, rerender);
  }

  function onKey(e) {
    if (!hostRef) return;
    const tag = (document.activeElement?.tagName || '').toLowerCase();
    if (tag === 'input' || tag === 'textarea' || tag === 'select') {
      if (e.key === 'Escape') document.activeElement.blur();
      return;
    }
    const found = TAB_ORDER.find(([, k]) => k === e.key);
    if (found) {
      ui.tab = found[0]; ui.selIdx = 0; ui.rightMode = 'view'; ui.draft = null;
      if (ui.tab === 'settings') ui.stDraft = null;
      render(hostRef); return;
    }
    if (e.key === '/') { e.preventDefault(); hostRef.querySelector('#d-filter-inp')?.focus(); return; }
    if (e.key === 'd') { D().drainQueue(); return; }
    if (e.key === 'n') { startCreate(); return; }
    const s = D().getState();
    const rd = getRows(s);
    const rows = ui.tab === 'logs' ? rd.rows : rd;
    const item = rows?.[ui.selIdx];
    if (e.key === 'j' || e.key === 'ArrowDown') {
      if (!rows?.length) return; e.preventDefault(); ui.selIdx = Math.min(rows.length - 1, ui.selIdx + 1); ui.rightMode = 'view'; render(hostRef);
    } else if (e.key === 'k' || e.key === 'ArrowUp') {
      if (!rows?.length) return; e.preventDefault(); ui.selIdx = Math.max(0, ui.selIdx - 1); ui.rightMode = 'view'; render(hostRef);
    } else if (e.key === 'e' && item) { startEdit(item); }
    else if (e.key === 'r' && item) {
      if (ui.tab === 'channels') D().testChannel(item.id);
      else if (ui.tab === 'logs') D().replayLog(item.id);
      else if (ui.tab === 'heartbeats') D().pingHeartbeat(item.id);
      else if (ui.tab === 'tasks') { ui.testState = { template_id: item.bindings[0]?.template_id || null, vars: {}, results: null }; ui.rightMode = 'test'; render(hostRef); }
    }
  }

  window.HBVariants = window.HBVariants || {};
  window.HBVariants.d = {
    key: 'd',
    name: '暗夜高密双屏矩阵',
    enName: 'Nocturne Split-Matrix',
    summary: '顶部 1–8 键盘秒切 Switchboard；2–7 模块采用常驻 58/42 主从双屏（首列粘性固定、表尾实时对账汇总、右屏常驻承接新增/编辑/测试/详情），支持 n/e/j/k/r/d 全键盘操作。',
    mount: (container) => {
      if (keyHandler) window.removeEventListener('keydown', keyHandler);
      keyHandler = onKey;
      window.addEventListener('keydown', keyHandler);
      render(container);
    },
    unmount: () => {
      if (keyHandler) { window.removeEventListener('keydown', keyHandler); keyHandler = null; }
      hostRef = null;
    },
  };
})();
