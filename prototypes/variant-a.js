/* 方案 A · 工作台右抽屉流 (Studio Split-Drawer) — 完整 8 模块 + 任务流向卡 + 右侧 560px 工作台抽屉 */
(function () {
  'use strict';

  const D = () => window.HBProto;
  const I = () => window.HBIcons;
  const F = () => window.HBForms;

  const ui = {
    tab: 'overview',
    drawer: null, // { type: 'channel'|'template'|'task'|'task-test'|'heartbeat'|'log-detail', draft?, testState?, logId? }
    confirm: null, // { message, onOk }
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
        theme_color: s.site.theme_color || '#10b981',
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

  function openDrawer(type, data) {
    if (type === 'channel') ui.drawer = { type, title: data ? `编辑渠道 · ${data.name}` : '新增渠道', draft: F().makeChannelDraft(data) };
    else if (type === 'template') ui.drawer = { type, title: data ? `编辑模板 · ${data.name}` : '新增模板', draft: F().makeTemplateDraft(data) };
    else if (type === 'task') ui.drawer = { type, title: data ? `编辑任务 · ${data.name}` : '新增任务', draft: F().makeTaskDraft(data) };
    else if (type === 'task-test') {
      ui.drawer = {
        type, title: `测试任务 · ${data.name}`, taskId: data.id,
        testState: { template_id: data.bindings[0]?.template_id || null, vars: {}, results: null },
      };
    } else if (type === 'heartbeat') {
      ui.drawer = { type, title: data ? `编辑失联告警 · ${data.name}` : '新增失联告警', draft: F().makeHbDraft(data) };
    } else if (type === 'log-detail') {
      ui.drawer = { type, title: `日志详情 · #${data.id}`, logId: data.id };
    }
    render(hostRef);
  }

  function closeDrawer() {
    ui.drawer = null;
    render(hostRef);
  }

  function askConfirm(message, onOk) {
    ui.confirm = { message, onOk };
    render(hostRef);
  }

  function renderMainContent(s) {
    const esc = D().escHtml;
    const ic = I();
    const sum = D().computeSummary();

    if (ui.tab === 'overview') {
      const ov = F().renderOverviewCharts(s, s.site.theme_color);
      return `
        <div class="a-page-head">
          <h1>概览 <span>数据口径 UTC</span></h1>
          <div class="hb-row">
            <button class="hb-btn sm" data-a-open="new-channel">${ic.plus('', 13)} 新增渠道</button>
            <button class="hb-btn sm primary" data-a-open="new-task">${ic.plus('', 13)} 新增任务</button>
          </div>
        </div>
        ${ov.statsHtml}
        ${ov.chartsHtml}
        ${ov.quickStartHtml}
      `;
    }

    if (ui.tab === 'channels') {
      return `
        <div class="a-page-head">
          <h1>渠道 <span>共 ${s.channels.length} 个</span></h1>
          <button class="hb-btn primary" data-a-open="new-channel">${ic.plus('', 14)} 新增渠道</button>
        </div>
        <div class="hb-panel">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>名称</th><th>类型</th><th>限频</th><th>代理</th><th>状态</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.channels.map((c) => `
                  <tr>
                    <td><strong>${esc(c.name)}</strong>${c.simulatedFail ? ' <span class="hb-badge err">模拟故障</span>' : ''}</td>
                    <td><span class="hb-badge">${esc(D().CHANNEL_TYPE_LABELS[c.type] || c.type)}</span></td>
                    <td class="hb-muted">${c.rate_limit_per_min ? `${c.rate_limit_per_min}/min` : '—'}</td>
                    <td class="hb-muted">${c.proxy ? '经代理' : '—'}</td>
                    <td><span class="hb-badge ${c.enabled ? 'ok' : ''}">${c.enabled ? '启用' : '停用'}</span></td>
                    <td style="text-align:right;white-space:nowrap;">
                      <div class="hb-row" style="justify-content:flex-end;">
                        <button class="hb-btn sm" data-a-act="test-ch" data-id="${c.id}">测试</button>
                        <button class="hb-btn sm" data-a-act="sim-ch" data-id="${c.id}">${c.simulatedFail ? '恢复' : '模拟故障'}</button>
                        <button class="hb-btn sm" data-a-act="edit-ch" data-id="${c.id}">编辑</button>
                        <button class="hb-btn sm danger" data-a-act="del-ch" data-id="${c.id}">删除</button>
                      </div>
                    </td>
                  </tr>
                `).join('') || `<tr><td colspan="6" class="hb-muted" style="text-align:center;padding:28px;">暂无渠道，点击右上角「新增渠道」创建</td></tr>`}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'templates') {
      return `
        <div class="a-page-head">
          <h1>模板 <span>共 ${s.templates.length} 个</span></h1>
          <button class="hb-btn primary" data-a-open="new-template">${ic.plus('', 14)} 新增模板</button>
        </div>
        <div class="hb-panel">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>名称</th><th>格式</th><th>标题模板</th><th>正文摘要</th><th>变量</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.templates.map((t) => `
                  <tr>
                    <td><strong>${esc(t.name)}</strong></td>
                    <td><span class="hb-badge ${t.format === 'markdown' ? 'ok' : ''}">${esc(t.format)}</span></td>
                    <td><code>${esc(t.title_tpl)}</code></td>
                    <td class="hb-muted" style="max-width:210px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(t.body_tpl)}</td>
                    <td>${t.variables?.length ? t.variables.map((v) => `<span class="hb-badge">${esc(v.key)}</span>`).join(' ') : '<span class="hb-muted">—</span>'}</td>
                    <td style="text-align:right;white-space:nowrap;">
                      <div class="hb-row" style="justify-content:flex-end;">
                        <button class="hb-btn sm" data-a-act="edit-tpl" data-id="${t.id}">编辑 / 预览</button>
                        <button class="hb-btn sm danger" data-a-act="del-tpl" data-id="${t.id}">删除</button>
                      </div>
                    </td>
                  </tr>
                `).join('') || `<tr><td colspan="6" class="hb-muted" style="text-align:center;padding:28px;">暂无模板</td></tr>`}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'tasks') {
      return `
        <div class="a-page-head">
          <h1>任务 <span>共 ${s.tasks.length} 个 · 可视化路由流</span></h1>
          <button class="hb-btn primary" data-a-open="new-task">${ic.plus('', 14)} 新增任务</button>
        </div>
        <div class="a-flow-grid">
          ${s.tasks.map((t) => `
            <article class="a-flow-card ${t.enabled ? '' : 'is-off'}">
              <div class="a-flow-top">
                <div>
                  <div class="a-flow-title">${esc(t.name)}</div>
                  <div class="hb-muted" style="margin-top:2px;"><code>${esc(t.token_prefix)}…</code> · 7日送达 ${t.ok_rate_7d}%</div>
                </div>
                <label class="a-switch" title="${t.enabled ? '停用任务' : '启用任务'}">
                  <input type="checkbox" ${t.enabled ? 'checked' : ''} data-a-act="toggle-task" data-id="${t.id}" /><i></i>
                </label>
              </div>
              <div class="a-pipe">
                ${t.bindings.map((b) => `
                  <div class="a-pipe-row">
                    <span class="a-pipe-tpl" title="${esc(F().tplName(b.template_id))}">${esc(F().tplName(b.template_id))}</span>
                    <span class="a-pipe-arrow">→</span>
                    <div class="a-pipe-chs">
                      ${(b.channel_ids || []).map((cid) => {
                        const c = D().getChannel(cid);
                        return `<span class="a-ch-tag ${c?.simulatedFail ? 'fail' : ''}">${esc(F().chName(cid))}</span>`;
                      }).join('')}
                      ${(b.fallback_channel_ids || []).map((cid) => `<span class="a-ch-tag fb">备:${esc(F().chName(cid))}</span>`).join('')}
                    </div>
                  </div>
                `).join('')}
              </div>
              <div class="a-flow-meta">
                <span>${t.policy.cooldown_secs ? `去重冷却 ${t.policy.cooldown_secs}s` : '无去重'}</span>
                <span>${t.policy.quiet_hours ? `静默 ${t.policy.quiet_hours.start}–${t.policy.quiet_hours.end} (${t.policy.quiet_hours.action})` : '无静默时段'}</span>
                <span>${t.retry.enabled ? `重试 ${t.retry.mode} ${t.retry.max}次` : '不重试'}</span>
              </div>
              <div class="a-flow-actions">
                <button class="hb-btn sm primary" data-a-act="test-task" data-id="${t.id}">${ic.play('', 12)} 测试</button>
                <button class="hb-btn sm" data-a-act="regen-task" data-id="${t.id}">${ic.key('', 12)} 重置 token</button>
                <button class="hb-btn sm" data-a-act="edit-task" data-id="${t.id}">编辑</button>
                <button class="hb-btn sm danger" style="margin-left:auto;" data-a-act="del-task" data-id="${t.id}">删除</button>
              </div>
            </article>
          `).join('')}
        </div>
      `;
    }

    if (ui.tab === 'heartbeats') {
      return `
        <div class="a-page-head">
          <h1>失联告警 <span>共 ${s.heartbeats.length} 个 · 失联 ${sum.downCount} 个</span></h1>
          <button class="hb-btn primary" data-a-open="new-heartbeat">${ic.plus('', 14)} 新增心跳</button>
        </div>
        <div class="hb-panel">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>名称</th><th>启用</th><th>状态</th><th>令牌前缀</th><th>任务 / 模板</th><th>周期 + 宽限</th><th>最近上报</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.heartbeats.map((h) => `
                  <tr>
                    <td><strong>${esc(h.name)}</strong></td>
                    <td><label class="a-switch"><input type="checkbox" ${h.enabled ? 'checked' : ''} data-a-act="toggle-hb" data-id="${h.id}" /><i></i></label></td>
                    <td><span class="hb-badge ${h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : ''}">${esc(h.status)}${h.overdue_min ? ` (${h.overdue_min}m)` : ''}</span></td>
                    <td><code>${esc(h.token_prefix)}…</code></td>
                    <td class="hb-muted">${esc(F().taskName(h.task_id))} / ${esc(F().tplName(h.template_id))}</td>
                    <td class="hb-muted">${h.interval_secs}s + ${h.grace_secs}s</td>
                    <td class="hb-muted" style="white-space:nowrap;">${esc(h.last_ping_at || '从未上报')}</td>
                    <td style="text-align:right;white-space:nowrap;">
                      <div class="hb-row" style="justify-content:flex-end;">
                        <button class="hb-btn sm" data-a-act="ping-hb" data-id="${h.id}">模拟上报</button>
                        <button class="hb-btn sm" data-a-act="regen-hb" data-id="${h.id}">重置令牌</button>
                        <button class="hb-btn sm" data-a-act="edit-hb" data-id="${h.id}">编辑</button>
                        <button class="hb-btn sm danger" data-a-act="del-hb" data-id="${h.id}">删除</button>
                      </div>
                    </td>
                  </tr>
                `).join('')}
              </tbody>
            </table>
          </div>
        </div>
      `;
    }

    if (ui.tab === 'queue') {
      return `
        <div class="a-page-head">
          <h1>待处理队列 <span>共 ${s.queue.length} 条</span></h1>
          <div class="hb-row">
            <button class="hb-btn" data-a-act="refresh-q">${ic.refresh('', 13)} 刷新</button>
            <button class="hb-btn primary" data-a-act="drain-q">${ic.zap('', 13)} 立即触发 Drain</button>
          </div>
        </div>
        <div class="hb-panel">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>ID</th><th>类型</th><th>任务</th><th>渠道</th><th>标题</th><th>尝试次数</th><th>下次触发 (UTC)</th><th>最近原因</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${s.queue.map((q) => `
                  <tr>
                    <td class="hb-muted">#${q.id}</td>
                    <td><span class="hb-badge ${q.frozen ? 'warn' : q.kind === 'retry' ? 'err' : ''}">${q.frozen ? '冻结' : esc(q.kind)}</span></td>
                    <td>${esc(F().taskName(q.task_id))}</td>
                    <td>${esc(F().chName(q.channel_id))}</td>
                    <td>${esc(q.title)}</td>
                    <td class="hb-muted">${q.attempts} / ${q.max_retries}</td>
                    <td class="hb-muted" style="white-space:nowrap;">${esc(q.next_retry_at)}</td>
                    <td class="hb-muted" style="max-width:200px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;" title="${esc(q.last_error)}">${esc(q.last_error)}</td>
                    <td style="text-align:right;"><button class="hb-btn sm danger" data-a-act="del-q" data-id="${q.id}">取消</button></td>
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
        <div class="a-page-head">
          <h1>推送日志 <span>共 ${res.total} 条 · 成功率 ${res.okRate}%</span></h1>
          <div class="a-filter-bar">
            <select class="hb-select" data-a-lf="task">
              <option value="">全部任务</option>
              ${s.tasks.map((t) => `<option value="${t.id}" ${String(ui.logFilter.task) === String(t.id) ? 'selected' : ''}>${esc(t.name)}</option>`).join('')}
            </select>
            <select class="hb-select" data-a-lf="channel">
              <option value="">全部渠道</option>
              ${s.channels.map((c) => `<option value="${c.id}" ${String(ui.logFilter.channel) === String(c.id) ? 'selected' : ''}>${esc(c.name)}</option>`).join('')}
            </select>
            <select class="hb-select" data-a-lf="status">
              <option value="">全部状态</option>
              <option value="ok" ${ui.logFilter.status === 'ok' ? 'selected' : ''}>成功</option>
              <option value="failed" ${ui.logFilter.status === 'failed' ? 'selected' : ''}>失败</option>
            </select>
            <input class="hb-input" data-a-lf="q" value="${esc(ui.logFilter.q)}" placeholder="搜索标题/正文/错误" />
            <button class="hb-btn sm" data-a-act="log-query">查询</button>
            <button class="hb-btn sm" data-a-act="log-reset">重置</button>
          </div>
        </div>
        <div class="hb-panel">
          <div class="hb-table-wrap">
            <table class="hb-table">
              <thead><tr><th>时间 (UTC)</th><th>任务</th><th>渠道</th><th>标题</th><th>状态</th><th>耗时</th><th>错误</th><th style="text-align:right">操作</th></tr></thead>
              <tbody>
                ${res.rows.map((l) => `
                  <tr>
                    <td class="hb-muted" style="white-space:nowrap;">${esc(l.created_at.slice(5))}</td>
                    <td>${esc(F().taskName(l.task_id))}</td>
                    <td>${esc(F().chName(l.channel_id))}${l.is_fallback ? ' <span class="hb-badge warn">备</span>' : ''}</td>
                    <td>${esc(l.title)}</td>
                    <td><span class="hb-badge ${l.status === 'ok' ? 'ok' : 'err'}">${l.status}${l.retries ? ` · 重试${l.retries}` : ''}</span></td>
                    <td>${l.cost_ms}ms</td>
                    <td class="hb-err" style="max-width:170px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;" title="${esc(l.error)}">${esc(l.error || '—')}</td>
                    <td style="text-align:right;"><button class="hb-btn sm" data-a-act="log-detail" data-id="${l.id}">详情</button></td>
                  </tr>
                `).join('') || `<tr><td colspan="8" class="hb-muted" style="text-align:center;padding:28px;">暂无匹配日志</td></tr>`}
              </tbody>
            </table>
          </div>
          <div class="a-pager">
            <span>第 ${res.page} / ${res.totalPages} 页（共 ${res.total} 条）</span>
            <div class="hb-row">
              <button class="hb-btn sm" ${res.page <= 1 ? 'disabled' : ''} data-a-act="log-prev">上一页</button>
              <button class="hb-btn sm" ${res.page >= res.totalPages ? 'disabled' : ''} data-a-act="log-next">下一页</button>
            </div>
          </div>
        </div>
      `;
    }

    ensureSettingsDraft(s);
    const st = F().renderSettingsSections(s, ui.stDraft);
    return `
      <div class="a-page-head">
        <h1>站点与系统设置 <span>${esc(s.site.version)} · ${esc(s.site.schema)}</span></h1>
      </div>
      <div class="a-settings-grid">
        ${st.siteCard}
        ${st.maintCard}
        ${st.migrateCard}
        ${st.backupCard}
        ${st.pwCard}
      </div>
      ${st.sessionsCard}
    `;
  }

  function renderDrawer(s) {
    if (!ui.drawer) return '';
    const esc = D().escHtml;
    let body = '';
    if (ui.drawer.type === 'channel') body = F().renderChannelForm(ui.drawer.draft);
    else if (ui.drawer.type === 'template') body = F().renderTemplateForm(ui.drawer.draft);
    else if (ui.drawer.type === 'task') body = F().renderTaskForm(ui.drawer.draft);
    else if (ui.drawer.type === 'task-test') {
      const task = D().getTask(ui.drawer.taskId);
      if (!task) { ui.drawer = null; return ''; }
      body = F().renderTaskTest(task, ui.drawer.testState);
    } else if (ui.drawer.type === 'heartbeat') body = F().renderHbForm(ui.drawer.draft);
    else if (ui.drawer.type === 'log-detail') {
      const l = s.logs.find((x) => x.id === ui.drawer.logId);
      if (!l) { ui.drawer = null; return ''; }
      body = `
        <div class="hb-form">
          <div class="hb-form-grid">
            <div class="hb-muted">任务：<strong style="color:var(--a-text)">${esc(F().taskName(l.task_id))}</strong></div>
            <div class="hb-muted">渠道：<strong style="color:var(--a-text)">${esc(F().chName(l.channel_id))}</strong></div>
            <div class="hb-muted">状态：<span class="${l.status === 'ok' ? 'hb-ok' : 'hb-err'}">${l.status}</span>（重试 ${l.retries} 次，${l.cost_ms}ms）</div>
            <div class="hb-muted">时间：${esc(l.created_at)}</div>
          </div>
          <div class="hb-subbox">
            <div class="hb-muted" style="margin-bottom:4px;">标题</div>
            <strong>${esc(l.title)}</strong>
          </div>
          <div class="hb-subbox">
            <div class="hb-muted" style="margin-bottom:6px;">完整正文</div>
            <pre class="hb-pre">${esc(l.content)}</pre>
          </div>
          ${l.error ? `<div class="hb-subbox" style="border-color:rgba(229,72,77,.5);background:var(--a-err-bg);"><div class="hb-err" style="margin-bottom:4px;">错误信息</div><pre class="hb-pre">${esc(l.error)}</pre></div>` : ''}
          <div class="hb-row" style="justify-content:flex-end;">
            <button class="hb-btn" data-a-act="close-drawer">关闭</button>
            <button class="hb-btn primary" data-a-act="replay-log" data-id="${l.id}">${I().refresh('', 13)} 一键重发</button>
          </div>
        </div>
      `;
    }
    return `
      <div class="a-drawer-backdrop" data-a-act="drawer-bg">
        <aside class="a-drawer" role="dialog" aria-label="${esc(ui.drawer.title)}">
          <div class="a-drawer-head">
            <h2>${esc(ui.drawer.title)}</h2>
            <button class="hb-btn sm" data-a-act="close-drawer">${I().close('', 14)} 关闭</button>
          </div>
          <div class="a-drawer-body">${body}</div>
        </aside>
      </div>
    `;
  }

  function render(container) {
    if (!container) return;
    hostRef = container;
    const s = D().getState();
    const esc = D().escHtml;
    const ic = I();
    const accent = /^#[0-9a-fA-F]{6}$/.test(s.site.theme_color || '') ? s.site.theme_color : '#10b981';

    if (!s.auth.loggedIn || s.auth.mustChangePassword) {
      container.innerHTML = `<div class="proto-a" style="--a-accent:${accent}">${F().renderLoginView(s)}</div>`;
      F().bindLoginView(container);
      return;
    }

    const sum = D().computeSummary();
    const navGroups = [
      ['态势', [['overview', '概览', 'overview', '']]],
      ['路由编排', [
        ['channels', '渠道', 'channels', String(sum.channelsCount)],
        ['templates', '模板', 'templates', String(s.templates.length)],
        ['tasks', '任务', 'tasks', String(sum.tasksCount)],
      ]],
      ['运行与系统', [
        ['heartbeats', '失联告警', 'heartbeat', sum.downCount ? `${sum.downCount} 失联` : String(sum.heartbeatTotal), sum.downCount ? 'err' : ''],
        ['queue', '队列', 'queue', String(sum.queueCount), sum.queueCount ? 'warn' : ''],
        ['logs', '推送日志', 'logs', String(s.logs.length)],
        ['settings', '站点与系统设置', 'settings', ''],
      ]],
    ];

    container.innerHTML = `
      <div class="proto-a" style="--a-accent:${accent}">
        <div class="a-mobile-bar">
          <span style="display:inline-flex;align-items:center;gap:7px;font-weight:700;white-space:nowrap;">${ic.bird('', 18)} 蜂鸟</span>
          <select data-a-act="mobile-nav" aria-label="切换模块">
            ${D().NAV_ITEMS.map(([id, label]) => `<option value="${id}" ${ui.tab === id ? 'selected' : ''}>${esc(label)}</option>`).join('')}
          </select>
          <button class="hb-btn sm" data-a-act="logout" title="退出登录">${ic.logOut('', 14)}</button>
        </div>

        <div class="a-shell">
          <aside class="a-sidebar" aria-label="主导航">
            <div class="a-brand">
              <span class="a-brand-mark">${ic.bird('', 18)}</span>
              <div style="min-width:0;">
                <div class="a-brand-title" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(s.site.title)}</div>
                <div class="a-brand-sub">RSS ${s.telemetry.rss_mb}/${s.telemetry.rss_budget_mb}MB</div>
              </div>
            </div>
            ${navGroups.map(([title, items]) => `
              <div class="a-nav-group">
                <div class="a-nav-label">${title}</div>
                ${items.map(([id, label, iconKey, badge, bTone]) => `
                  <button class="a-nav-btn ${ui.tab === id ? 'active' : ''}" data-a-tab="${id}">
                    ${ic[iconKey]('', 15)}
                    <span>${label}</span>
                    ${badge ? `<span class="a-nav-badge ${bTone || ''}">${badge}</span>` : ''}
                  </button>
                `).join('')}
              </div>
            `).join('')}
            <div class="a-side-foot">
              <button class="a-nav-btn" data-a-act="logout">${ic.logOut('', 15)} <span>退出登录</span></button>
            </div>
          </aside>

          <main class="a-main">
            ${F().renderMaintBanner(s)}
            ${F().renderIssuedSecret(s)}
            ${ui.confirm ? `
              <div class="a-confirm-bar" role="alertdialog">
                <span>${ic.alert('', 15)} ${esc(ui.confirm.message)}</span>
                <div class="hb-row">
                  <button class="hb-btn sm" data-a-act="confirm-cancel">取消</button>
                  <button class="hb-btn sm danger" data-a-act="confirm-ok">确认执行</button>
                </div>
              </div>` : ''}
            ${renderMainContent(s)}
          </main>
        </div>

        ${renderDrawer(s)}
      </div>
    `;

    bindEvents(container, s);
  }

  function bindEvents(root, s) {
    F().bindGlobalBanners(root, (jump) => {
      if (jump === 'new-channel') { ui.tab = 'channels'; openDrawer('channel', null); }
      else if (jump === 'new-template') { ui.tab = 'templates'; openDrawer('template', null); }
      else if (jump === 'new-task') { ui.tab = 'tasks'; openDrawer('task', null); }
    });

    root.querySelectorAll('[data-a-tab]').forEach((el) => {
      el.addEventListener('click', () => {
        ui.tab = el.getAttribute('data-a-tab');
        if (ui.tab === 'settings') ui.stDraft = null;
        render(root);
      });
    });
    const mNav = root.querySelector('[data-a-act="mobile-nav"]');
    if (mNav) mNav.addEventListener('change', () => {
      ui.tab = mNav.value;
      if (ui.tab === 'settings') ui.stDraft = null;
      render(root);
    });

    root.querySelectorAll('[data-a-open]').forEach((el) => {
      el.addEventListener('click', () => {
        const w = el.getAttribute('data-a-open');
        if (w === 'new-channel') openDrawer('channel', null);
        else if (w === 'new-template') openDrawer('template', null);
        else if (w === 'new-task') openDrawer('task', null);
        else if (w === 'new-heartbeat') openDrawer('heartbeat', null);
      });
    });

    root.querySelectorAll('[data-a-lf]').forEach((el) => {
      const k = el.getAttribute('data-a-lf');
      if (k === 'q') {
        el.addEventListener('input', () => { ui.logFilter.q = el.value; });
        el.addEventListener('keydown', (e) => { if (e.key === 'Enter') { ui.logFilter.page = 1; render(root); } });
      } else {
        el.addEventListener('change', () => { ui.logFilter[k] = el.value; ui.logFilter.page = 1; render(root); });
      }
    });

    root.querySelectorAll('[data-a-act]').forEach((el) => {
      const act = el.getAttribute('data-a-act');
      if (act === 'mobile-nav') return;
      if (act === 'toggle-task') { el.addEventListener('change', () => D().toggleTask(el.getAttribute('data-id'))); return; }
      if (act === 'toggle-hb') { el.addEventListener('change', () => D().toggleHeartbeat(el.getAttribute('data-id'))); return; }
      el.addEventListener('click', (e) => {
        if (act === 'drawer-bg' && e.target !== el) return;
        const id = el.getAttribute('data-id');
        if (act === 'logout') D().logout();
        else if (act === 'close-drawer' || act === 'drawer-bg') closeDrawer();
        else if (act === 'confirm-cancel') { ui.confirm = null; render(root); }
        else if (act === 'confirm-ok') { const fn = ui.confirm?.onOk; ui.confirm = null; if (fn) fn(); render(root); }
        else if (act === 'test-ch') D().testChannel(id);
        else if (act === 'sim-ch') D().toggleChannelFailSim(id);
        else if (act === 'edit-ch') openDrawer('channel', D().getChannel(id));
        else if (act === 'del-ch') { const c = D().getChannel(id); askConfirm(`确定删除渠道「${c?.name}」？若被任务引用将被 409 拒绝。`, () => D().deleteChannel(id)); }
        else if (act === 'edit-tpl') openDrawer('template', D().getTemplate(id));
        else if (act === 'del-tpl') { const t = D().getTemplate(id); askConfirm(`确定删除模板「${t?.name}」？`, () => D().deleteTemplate(id)); }
        else if (act === 'test-task') openDrawer('task-test', D().getTask(id));
        else if (act === 'edit-task') openDrawer('task', D().getTask(id));
        else if (act === 'regen-task') { const t = D().getTask(id); askConfirm(`重置任务「${t?.name}」的 token？旧 token 将立即失效。`, () => D().regenTaskToken(id)); }
        else if (act === 'del-task') { const t = D().getTask(id); askConfirm(`确定删除任务「${t?.name}」？`, () => D().deleteTask(id)); }
        else if (act === 'ping-hb') D().pingHeartbeat(id);
        else if (act === 'edit-hb') openDrawer('heartbeat', D().getHeartbeat(id));
        else if (act === 'regen-hb') { const h = D().getHeartbeat(id); askConfirm(`重置心跳「${h?.name}」的上报令牌？`, () => D().regenHeartbeatToken(id)); }
        else if (act === 'del-hb') { const h = D().getHeartbeat(id); askConfirm(`确定删除失联告警「${h?.name}」？`, () => D().deleteHeartbeat(id)); }
        else if (act === 'refresh-q') { D().notify('队列状态已刷新'); render(root); }
        else if (act === 'drain-q') D().drainQueue();
        else if (act === 'del-q') askConfirm(`确定取消队列条目 #${id}？`, () => D().cancelQueueItem(id));
        else if (act === 'log-query') { ui.logFilter.page = 1; render(root); }
        else if (act === 'log-reset') { ui.logFilter = { task: '', channel: '', status: '', q: '', page: 1 }; render(root); }
        else if (act === 'log-prev') { ui.logFilter.page = Math.max(1, ui.logFilter.page - 1); render(root); }
        else if (act === 'log-next') { ui.logFilter.page += 1; render(root); }
        else if (act === 'log-detail') { const l = s.logs.find((x) => x.id === Number(id)); if (l) openDrawer('log-detail', l); }
        else if (act === 'replay-log') { D().replayLog(id); closeDrawer(); }
      });
    });

    if (ui.tab === 'settings' && ui.stDraft) {
      F().bindSettingsEvents(root, ui.stDraft, () => render(root));
    }
    if (ui.drawer) {
      const rerender = () => render(root);
      if (ui.drawer.type === 'channel') F().bindChannelForm(root, ui.drawer.draft, rerender, () => closeDrawer(), closeDrawer);
      else if (ui.drawer.type === 'template') F().bindTemplateForm(root, ui.drawer.draft, rerender, () => closeDrawer(), closeDrawer);
      else if (ui.drawer.type === 'task') F().bindTaskForm(root, ui.drawer.draft, rerender, () => closeDrawer(), closeDrawer);
      else if (ui.drawer.type === 'task-test') {
        const task = D().getTask(ui.drawer.taskId);
        if (task) F().bindTaskTest(root, task, ui.drawer.testState, rerender, closeDrawer);
      } else if (ui.drawer.type === 'heartbeat') F().bindHbForm(root, ui.drawer.draft, rerender, () => closeDrawer(), closeDrawer);
    }
  }

  function onKey(e) {
    if (e.key === 'Escape' && hostRef) {
      if (ui.drawer) { e.preventDefault(); closeDrawer(); }
      else if (ui.confirm) { e.preventDefault(); ui.confirm = null; render(hostRef); }
    }
  }

  window.HBVariants = window.HBVariants || {};
  window.HBVariants.a = {
    key: 'a',
    name: '工作台右抽屉流',
    enName: 'Studio Split-Drawer',
    summary: '保留完整 8 大模块与全部 CRUD / 设置入口；以深石墨工作室材质 + 任务可视化信号流卡片取代传统表格，所有新增、编辑、测试与日志详情通过右侧 560px 滑出抽屉完成，告别多层弹窗嵌套。',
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
