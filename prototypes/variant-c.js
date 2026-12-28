/* 方案 C · 瑞士极简画册与命令台 (Swiss Editorial & ⌘K) — 8 模块水平导航 + 专页双栏编排室 + 全局 ⌘K */
(function () {
  'use strict';

  const D = () => window.HBProto;
  const I = () => window.HBIcons;
  const F = () => window.HBForms;

  const ui = {
    tab: 'overview',
    studio: null, // { type: 'channel'|'template'|'task'|'task-test'|'heartbeat'|'log-detail', title, draft?, taskId?, testState?, logId? }
    cmdOpen: false,
    cmdQuery: '',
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
        theme_color: s.site.theme_color || '#1d4ed8',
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

  function openStudio(type, data) {
    if (type === 'channel') ui.studio = { type, title: data ? `编辑渠道 · ${data.name}` : '新增渠道', draft: F().makeChannelDraft(data) };
    else if (type === 'template') ui.studio = { type, title: data ? `编辑模板 · ${data.name}` : '新增模板', draft: F().makeTemplateDraft(data) };
    else if (type === 'task') ui.studio = { type, title: data ? `编辑任务 · ${data.name}` : '新增任务', draft: F().makeTaskDraft(data) };
    else if (type === 'task-test') {
      ui.studio = {
        type, title: `测试任务 · ${data.name}`, taskId: data.id,
        testState: { template_id: data.bindings[0]?.template_id || null, vars: {}, results: null },
      };
    } else if (type === 'heartbeat') ui.studio = { type, title: data ? `编辑失联告警 · ${data.name}` : '新增失联告警', draft: F().makeHbDraft(data) };
    else if (type === 'log-detail') ui.studio = { type, title: `推送日志详情 · #${data.id}`, logId: data.id };
    render(hostRef);
  }

  function buildCommands(s) {
    const cmds = D().NAV_ITEMS.map(([id, label]) => ({
      label: `前往：${label}`, hint: '导航',
      run: () => { ui.tab = id; ui.studio = null; if (id === 'settings') ui.stDraft = null; },
    }));
    cmds.push(
      { label: '新增渠道（13 类协议）', hint: '新建', run: () => { ui.tab = 'channels'; openStudio('channel', null); } },
      { label: '新增模板（含预设与预览）', hint: '新建', run: () => { ui.tab = 'templates'; openStudio('template', null); } },
      { label: '新增任务（主备路由与降噪）', hint: '新建', run: () => { ui.tab = 'tasks'; openStudio('task', null); } },
      { label: '新增失联告警（Heartbeat）', hint: '新建', run: () => { ui.tab = 'heartbeats'; openStudio('heartbeat', null); } },
      { label: '立即触发队列 Drain', hint: '运维', run: () => D().drainQueue() },
      { label: s.maintenance.active ? '关闭全局维护模式' : '开启全局维护模式（defer）', hint: '维护', run: () => D().setMaintenance(s.maintenance.active ? 'off' : 'defer', 60) },
      { label: '导出配置 JSON（脱敏）', hint: '灾备', run: () => D().exportConfigJson(false) },
      { label: '下载 SQLite 在线热备份 (.db)', hint: '灾备', run: () => D().downloadHotBackup() }
    );
    return cmds;
  }

  function renderStudio(s) {
    const esc = D().escHtml;
    const st = ui.studio;
    if (st.type === 'task') {
      const curl = `curl -X POST http://${s.site.host}/api/push \\\n  -H "Authorization: Bearer <任务token>" \\\n  -H "Content-Type: application/json" \\\n  -d '{"template":"${F().tplName(st.draft.bindings[0]?.template_id)}","variables":{"key":"value"}}'`;
      return `
        <div class="c-page-head">
          <h1>${esc(st.title)}</h1>
          <button class="hb-btn" data-c-act="close-studio">${I().arrowLeft('', 14)} 返回列表</button>
        </div>
        <div class="c-studio-grid">
          <div>${F().renderTaskForm(st.draft)}</div>
          <aside class="c-contract-aside">
            <h3>实时自然语言路由契约</h3>
            <p class="c-contract-prose hb-contract-live">${esc(F().buildContractSummary(st.draft))}</p>
            <div class="hb-muted">保存后将按上述契约生成或更新任务；左侧每修改一项绑定或策略，本段自动校对。</div>
            <pre class="hb-pre" style="background:var(--c-paper);">${esc(curl)}</pre>
          </aside>
        </div>
      `;
    }

    let body = '';
    if (st.type === 'channel') body = F().renderChannelForm(st.draft);
    else if (st.type === 'template') body = F().renderTemplateForm(st.draft);
    else if (st.type === 'task-test') {
      const t = D().getTask(st.taskId);
      body = t ? F().renderTaskTest(t, st.testState) : '';
    } else if (st.type === 'heartbeat') body = F().renderHbForm(st.draft);
    else if (st.type === 'log-detail') {
      const l = s.logs.find((x) => x.id === st.logId);
      body = l ? `
        <div class="hb-form" style="max-width:760px;">
          <div class="hb-form-grid">
            <div class="hb-muted">任务：<strong style="color:var(--c-ink)">${esc(F().taskName(l.task_id))}</strong></div>
            <div class="hb-muted">渠道：<strong style="color:var(--c-ink)">${esc(F().chName(l.channel_id))}</strong></div>
            <div class="hb-muted">状态：<span class="${l.status === 'ok' ? 'hb-ok' : 'hb-err'}">${l.status}</span>（重试 ${l.retries} 次，${l.cost_ms}ms）</div>
            <div class="hb-muted">时间：${esc(l.created_at)}</div>
          </div>
          <div class="hb-subbox"><div class="hb-muted">标题</div><strong style="font-size:16px;">${esc(l.title)}</strong></div>
          <div><div class="hb-muted" style="margin-bottom:6px;">完整正文</div><pre class="hb-pre">${esc(l.content)}</pre></div>
          ${l.error ? `<div class="hb-subbox" style="border-left-color:var(--c-err);background:var(--c-err-bg);"><div class="hb-err">错误：${esc(l.error)}</div></div>` : ''}
          <div><button class="hb-btn primary" data-c-act="replay-log" data-id="${l.id}">${I().refresh('', 13)} 一键重发</button></div>
        </div>
      ` : '';
    }

    return `
      <div class="c-page-head">
        <h1>${esc(st.title)}</h1>
        <button class="hb-btn" data-c-act="close-studio">${I().arrowLeft('', 14)} 返回列表</button>
      </div>
      <div style="max-width:${st.type === 'template' ? '100%' : '820px'};">${body}</div>
    `;
  }

  function renderMain(s) {
    if (ui.studio) return renderStudio(s);
    const esc = D().escHtml;
    const ic = I();
    const sum = D().computeSummary();

    if (ui.tab === 'overview') {
      const ov = F().renderOverviewCharts(s, '#1d4ed8');
      return `
        <div class="c-page-head">
          <h1>概览 <span>数据口径 UTC</span></h1>
          <div class="hb-row">
            <button class="hb-btn sm" data-c-new="channel">${ic.plus('', 13)} 新增渠道</button>
            <button class="hb-btn sm primary" data-c-new="task">${ic.plus('', 13)} 新增任务</button>
          </div>
        </div>
        ${ov.statsHtml}
        ${ov.chartsHtml}
        ${ov.quickStartHtml}
      `;
    }

    if (ui.tab === 'channels') {
      return `
        <div class="c-page-head">
          <h1>渠道 <span>共 ${s.channels.length} 个</span></h1>
          <button class="hb-btn primary" data-c-new="channel">${ic.plus('', 14)} 新增渠道</button>
        </div>
        <div class="hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>名称</th><th>类型</th><th>限频</th><th>代理</th><th>状态</th><th style="text-align:right">操作</th></tr></thead>
            <tbody>
              ${s.channels.map((c) => `
                <tr>
                  <td><strong>${esc(c.name)}</strong>${c.simulatedFail ? ' <span class="hb-badge err">模拟故障</span>' : ''}</td>
                  <td>${esc(D().CHANNEL_TYPE_LABELS[c.type] || c.type)}</td>
                  <td class="hb-muted">${c.rate_limit_per_min ? `${c.rate_limit_per_min}/min` : '—'}</td>
                  <td class="hb-muted">${c.proxy ? '经代理' : '—'}</td>
                  <td><span class="hb-badge ${c.enabled ? 'ok' : ''}">${c.enabled ? '启用' : '停用'}</span></td>
                  <td style="text-align:right;white-space:nowrap;">
                    <div class="hb-row" style="justify-content:flex-end;">
                      <button class="hb-btn sm" data-c-act="test-ch" data-id="${c.id}">测试</button>
                      <button class="hb-btn sm" data-c-act="sim-ch" data-id="${c.id}">${c.simulatedFail ? '恢复' : '模拟故障'}</button>
                      <button class="hb-btn sm" data-c-act="edit-ch" data-id="${c.id}">编辑</button>
                      <button class="hb-btn sm danger" data-c-act="del-ch" data-id="${c.id}">删除</button>
                    </div>
                  </td>
                </tr>
              `).join('')}
            </tbody>
          </table>
        </div>
      `;
    }

    if (ui.tab === 'templates') {
      return `
        <div class="c-page-head">
          <h1>模板 <span>共 ${s.templates.length} 份</span></h1>
          <button class="hb-btn primary" data-c-new="template">${ic.plus('', 14)} 新增模板</button>
        </div>
        <div class="hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>名称</th><th>格式</th><th>标题表达式</th><th>正文摘要</th><th>变量</th><th style="text-align:right">操作</th></tr></thead>
            <tbody>
              ${s.templates.map((t) => `
                <tr>
                  <td><strong>${esc(t.name)}</strong></td>
                  <td><span class="hb-badge ${t.format === 'markdown' ? 'ok' : ''}">${esc(t.format)}</span></td>
                  <td><code>${esc(t.title_tpl)}</code></td>
                  <td class="hb-muted" style="max-width:220px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(t.body_tpl)}</td>
                  <td>${t.variables?.length ? t.variables.map((v) => `<span class="hb-badge">${esc(v.key)}</span>`).join(' ') : '—'}</td>
                  <td style="text-align:right;white-space:nowrap;">
                    <div class="hb-row" style="justify-content:flex-end;">
                      <button class="hb-btn sm" data-c-act="edit-tpl" data-id="${t.id}">编辑 / 预览</button>
                      <button class="hb-btn sm danger" data-c-act="del-tpl" data-id="${t.id}">删除</button>
                    </div>
                  </td>
                </tr>
              `).join('')}
            </tbody>
          </table>
        </div>
      `;
    }

    if (ui.tab === 'tasks') {
      return `
        <div class="c-page-head">
          <h1>任务 <span>共 ${s.tasks.length} 份路由契约</span></h1>
          <button class="hb-btn primary" data-c-new="task">${ic.plus('', 14)} 新增任务</button>
        </div>
        <div class="hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>任务</th><th>启用</th><th>token 前缀</th><th>绑定（主 / 备）</th><th>降噪与重试</th><th style="text-align:right">操作</th></tr></thead>
            <tbody>
              ${s.tasks.map((t) => `
                <tr>
                  <td><strong>${esc(t.name)}</strong></td>
                  <td><label class="c-switch"><input type="checkbox" ${t.enabled ? 'checked' : ''} data-c-act="toggle-task" data-id="${t.id}" /><i></i></label></td>
                  <td><code>${esc(t.token_prefix)}…</code></td>
                  <td class="hb-muted" style="line-height:1.7;">
                    ${t.bindings.map((b) => `${esc(F().tplName(b.template_id))} → ${b.channel_ids.map(F().chName).join('、')}${b.fallback_channel_ids?.length ? `（备：${b.fallback_channel_ids.map(F().chName).join('、')}）` : ''}`).join('<br>')}
                  </td>
                  <td class="hb-muted">${t.policy.cooldown_secs ? `冷却 ${t.policy.cooldown_secs}s` : '无冷却'}${t.policy.quiet_hours ? ` · ${t.policy.quiet_hours.start}-${t.policy.quiet_hours.end} ${t.policy.quiet_hours.action}` : ''}<br>${t.retry.enabled ? `${t.retry.mode} 重试${t.retry.max}次` : '不重试'}</td>
                  <td style="text-align:right;white-space:nowrap;">
                    <div class="hb-row" style="justify-content:flex-end;">
                      <button class="hb-btn sm" data-c-act="test-task" data-id="${t.id}">测试</button>
                      <button class="hb-btn sm" data-c-act="regen-task" data-id="${t.id}">重置 token</button>
                      <button class="hb-btn sm" data-c-act="edit-task" data-id="${t.id}">编辑</button>
                      <button class="hb-btn sm danger" data-c-act="del-task" data-id="${t.id}">删除</button>
                    </div>
                  </td>
                </tr>
              `).join('')}
            </tbody>
          </table>
        </div>
      `;
    }

    if (ui.tab === 'heartbeats') {
      return `
        <div class="c-page-head">
          <h1>失联告警 <span>共 ${s.heartbeats.length} 个 · 失联 ${sum.downCount} 个</span></h1>
          <button class="hb-btn primary" data-c-new="heartbeat">${ic.plus('', 14)} 新增心跳</button>
        </div>
        <div class="hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>名称</th><th>启用</th><th>状态</th><th>令牌前缀</th><th>任务 / 模板</th><th>周期 + 宽限</th><th>最近上报</th><th style="text-align:right">操作</th></tr></thead>
            <tbody>
              ${s.heartbeats.map((h) => `
                <tr>
                  <td><strong>${esc(h.name)}</strong></td>
                  <td><label class="c-switch"><input type="checkbox" ${h.enabled ? 'checked' : ''} data-c-act="toggle-hb" data-id="${h.id}" /><i></i></label></td>
                  <td><span class="hb-badge ${h.status === 'up' ? 'ok' : h.status === 'down' ? 'err' : ''}">${esc(h.status)}${h.overdue_min ? ` (${h.overdue_min}m)` : ''}</span></td>
                  <td><code>${esc(h.token_prefix)}…</code></td>
                  <td class="hb-muted">${esc(F().taskName(h.task_id))} / ${esc(F().tplName(h.template_id))}</td>
                  <td class="hb-muted">${h.interval_secs}s + ${h.grace_secs}s</td>
                  <td class="hb-muted" style="white-space:nowrap;">${esc(h.last_ping_at || '从未上报')}</td>
                  <td style="text-align:right;white-space:nowrap;">
                    <div class="hb-row" style="justify-content:flex-end;">
                      <button class="hb-btn sm" data-c-act="ping-hb" data-id="${h.id}">模拟上报</button>
                      <button class="hb-btn sm" data-c-act="regen-hb" data-id="${h.id}">重置令牌</button>
                      <button class="hb-btn sm" data-c-act="edit-hb" data-id="${h.id}">编辑</button>
                      <button class="hb-btn sm danger" data-c-act="del-hb" data-id="${h.id}">删除</button>
                    </div>
                  </td>
                </tr>
              `).join('')}
            </tbody>
          </table>
        </div>
      `;
    }

    if (ui.tab === 'queue') {
      return `
        <div class="c-page-head">
          <h1>待处理队列 <span>共 ${s.queue.length} 条</span></h1>
          <div class="hb-row">
            <button class="hb-btn" data-c-act="refresh-q">${ic.refresh('', 13)} 刷新</button>
            <button class="hb-btn primary" data-c-act="drain-q">立即触发 Drain</button>
          </div>
        </div>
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
                  <td style="text-align:right;"><button class="hb-btn sm danger" data-c-act="del-q" data-id="${q.id}">取消</button></td>
                </tr>
              `).join('') || `<tr><td colspan="9" class="hb-muted" style="text-align:center;padding:28px;">当前没有待重试或延迟投递条目</td></tr>`}
            </tbody>
          </table>
        </div>
      `;
    }

    if (ui.tab === 'logs') {
      const res = D().queryLogs(Object.assign({}, ui.logFilter, { pageSize: 8 }));
      ui.logFilter.page = res.page;
      return `
        <div class="c-page-head">
          <h1>推送日志 <span>共 ${res.total} 条 · 成功率 ${res.okRate}%</span></h1>
          <div class="c-filter-bar">
            <select class="hb-select" data-c-lf="task">
              <option value="">全部任务</option>
              ${s.tasks.map((t) => `<option value="${t.id}" ${String(ui.logFilter.task) === String(t.id) ? 'selected' : ''}>${esc(t.name)}</option>`).join('')}
            </select>
            <select class="hb-select" data-c-lf="channel">
              <option value="">全部渠道</option>
              ${s.channels.map((c) => `<option value="${c.id}" ${String(ui.logFilter.channel) === String(c.id) ? 'selected' : ''}>${esc(c.name)}</option>`).join('')}
            </select>
            <select class="hb-select" data-c-lf="status">
              <option value="">全部状态</option>
              <option value="ok" ${ui.logFilter.status === 'ok' ? 'selected' : ''}>成功</option>
              <option value="failed" ${ui.logFilter.status === 'failed' ? 'selected' : ''}>失败</option>
            </select>
            <input class="hb-input" data-c-lf="q" value="${esc(ui.logFilter.q)}" placeholder="搜索标题/正文/错误" />
            <button class="hb-btn sm" data-c-act="log-query">查询</button>
            <button class="hb-btn sm" data-c-act="log-reset">重置</button>
          </div>
        </div>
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
                  <td class="hb-err" style="max-width:180px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">${esc(l.error || '—')}</td>
                  <td style="text-align:right;"><button class="hb-btn sm" data-c-act="log-detail" data-id="${l.id}">详情</button></td>
                </tr>
              `).join('')}
            </tbody>
          </table>
        </div>
        <div class="c-pager">
          <span>第 ${res.page} / ${res.totalPages} 页（共 ${res.total} 条）</span>
          <div class="hb-row">
            <button class="hb-btn sm" ${res.page <= 1 ? 'disabled' : ''} data-c-act="log-prev">上一页</button>
            <button class="hb-btn sm" ${res.page >= res.totalPages ? 'disabled' : ''} data-c-act="log-next">下一页</button>
          </div>
        </div>
      `;
    }

    ensureSettingsDraft(s);
    const st = F().renderSettingsSections(s, ui.stDraft);
    return `
      <div class="c-page-head">
        <h1>站点与系统设置 <span>${esc(s.site.version)} · ${esc(s.site.schema)}</span></h1>
      </div>
      <div class="c-settings-stack">
        ${st.siteCard}
        ${st.maintCard}
        ${st.sessionsCard}
        ${st.pwCard}
        ${st.migrateCard}
        ${st.backupCard}
      </div>
    `;
  }

  function renderCmdPalette(s) {
    if (!ui.cmdOpen) return '';
    const esc = D().escHtml;
    const q = ui.cmdQuery.trim().toLowerCase();
    const list = buildCommands(s).filter((c) => !q || c.label.toLowerCase().includes(q) || c.hint.toLowerCase().includes(q));
    return `
      <div class="c-cmd-bg" data-c-act="cmd-bg">
        <div class="c-cmd-box" role="dialog" aria-label="全局快速指令">
          <div class="c-cmd-inp-row">
            ${I().search('', 16)}
            <input class="c-cmd-inp" placeholder="跳页、新建渠道/模板/任务、Drain 或下载备份…" value="${esc(ui.cmdQuery)}" />
            <button class="hb-btn sm" data-c-act="close-cmd">Esc</button>
          </div>
          <div class="c-cmd-list">
            ${list.map((it, i) => `<button class="c-cmd-item" data-c-cmd="${i}"><span>${esc(it.label)}</span><small>${esc(it.hint)}</small></button>`).join('') || `<div class="hb-muted" style="padding:18px;text-align:center;">未匹配到指令</div>`}
          </div>
        </div>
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
      container.innerHTML = `<div class="proto-c">${F().renderLoginView(s)}</div>`;
      F().bindLoginView(container);
      return;
    }
    const sum = D().computeSummary();

    container.innerHTML = `
      <div class="proto-c">
        <header class="c-head">
          <div class="c-head-inner">
            <span class="c-brand">${ic.bird('', 18)} ${esc(s.site.title)}</span>
            <nav class="c-nav" aria-label="主导航">
              ${D().NAV_ITEMS.map(([id, label]) => `
                <button class="c-nav-link ${ui.tab === id ? 'active' : ''}" data-c-tab="${id}">
                  ${id === 'settings' ? '设置' : label}${id === 'heartbeats' && sum.downCount ? '<span class="c-dot-err" aria-label="有失联告警"></span>' : ''}
                </button>
              `).join('')}
            </nav>
            <div class="c-head-actions">
              <button class="c-cmd-btn" data-c-act="open-cmd">${ic.search('', 13)} 指令 <span class="c-kbd">⌘K</span></button>
              <button class="hb-btn sm" data-c-act="logout" title="退出登录">${ic.logOut('', 13)}</button>
            </div>
          </div>
        </header>

        <div class="c-mobile-nav">
          <select data-c-act="mobile-nav" aria-label="切换页面">
            ${D().NAV_ITEMS.map(([id, label]) => `<option value="${id}" ${ui.tab === id ? 'selected' : ''}>${esc(label)}</option>`).join('')}
          </select>
        </div>

        <main class="c-page">
          ${F().renderMaintBanner(s)}
          ${F().renderIssuedSecret(s)}
          ${ui.confirm ? `
            <div class="c-confirm-bar" role="alertdialog">
              <span>${ic.alert('', 14)} ${esc(ui.confirm.message)}</span>
              <div class="hb-row">
                <button class="hb-btn sm" data-c-act="confirm-cancel">取消</button>
                <button class="hb-btn sm danger" data-c-act="confirm-ok">确认</button>
              </div>
            </div>` : ''}
          ${renderMain(s)}
        </main>
        ${renderCmdPalette(s)}
      </div>
    `;

    bindEvents(container, s);
    if (ui.cmdOpen) {
      const inp = container.querySelector('.c-cmd-inp');
      if (inp) { inp.focus(); inp.setSelectionRange(inp.value.length, inp.value.length); }
    }
  }

  function bindEvents(root, s) {
    const rerender = () => render(root);
    F().bindGlobalBanners(root, (jump) => {
      if (jump === 'new-channel') { ui.tab = 'channels'; openStudio('channel', null); }
      else if (jump === 'new-template') { ui.tab = 'templates'; openStudio('template', null); }
      else if (jump === 'new-task') { ui.tab = 'tasks'; openStudio('task', null); }
    });
    root.querySelectorAll('[data-c-tab]').forEach((el) => {
      el.addEventListener('click', () => {
        ui.tab = el.getAttribute('data-c-tab'); ui.studio = null;
        if (ui.tab === 'settings') ui.stDraft = null;
        render(root);
      });
    });
    const mNav = root.querySelector('[data-c-act="mobile-nav"]');
    if (mNav) mNav.addEventListener('change', () => { ui.tab = mNav.value; ui.studio = null; if (ui.tab === 'settings') ui.stDraft = null; render(root); });
    root.querySelectorAll('[data-c-new]').forEach((el) => {
      el.addEventListener('click', () => {
        const w = el.getAttribute('data-c-new');
        ui.tab = w === 'channel' ? 'channels' : w === 'template' ? 'templates' : w === 'task' ? 'tasks' : 'heartbeats';
        openStudio(w, null);
      });
    });
    const cmdInp = root.querySelector('.c-cmd-inp');
    if (cmdInp) cmdInp.addEventListener('input', () => { ui.cmdQuery = cmdInp.value; render(root); });
    const q = ui.cmdQuery.trim().toLowerCase();
    const list = buildCommands(s).filter((c) => !q || c.label.toLowerCase().includes(q) || c.hint.toLowerCase().includes(q));
    root.querySelectorAll('[data-c-cmd]').forEach((el) => {
      el.addEventListener('click', () => {
        const item = list[Number(el.getAttribute('data-c-cmd'))];
        ui.cmdOpen = false; ui.cmdQuery = '';
        if (item) item.run();
        render(root);
      });
    });
    root.querySelectorAll('[data-c-lf]').forEach((el) => {
      const k = el.getAttribute('data-c-lf');
      if (k === 'q') {
        el.addEventListener('input', () => { ui.logFilter.q = el.value; });
        el.addEventListener('keydown', (e) => { if (e.key === 'Enter') { ui.logFilter.page = 1; render(root); } });
      } else el.addEventListener('change', () => { ui.logFilter[k] = el.value; ui.logFilter.page = 1; render(root); });
    });
    root.querySelectorAll('[data-c-act]').forEach((el) => {
      const act = el.getAttribute('data-c-act');
      if (act === 'mobile-nav') return;
      if (act === 'toggle-task') { el.addEventListener('change', () => D().toggleTask(el.getAttribute('data-id'))); return; }
      if (act === 'toggle-hb') { el.addEventListener('change', () => D().toggleHeartbeat(el.getAttribute('data-id'))); return; }
      el.addEventListener('click', (e) => {
        if (act === 'cmd-bg' && e.target !== el) return;
        const id = el.getAttribute('data-id');
        if (act === 'logout') D().logout();
        else if (act === 'open-cmd') { ui.cmdOpen = true; ui.cmdQuery = ''; render(root); }
        else if (act === 'close-cmd' || act === 'cmd-bg') { ui.cmdOpen = false; render(root); }
        else if (act === 'close-studio') { ui.studio = null; render(root); }
        else if (act === 'confirm-cancel') { ui.confirm = null; render(root); }
        else if (act === 'confirm-ok') { const fn = ui.confirm?.onOk; ui.confirm = null; if (fn) fn(); render(root); }
        else if (act === 'test-ch') D().testChannel(id);
        else if (act === 'sim-ch') D().toggleChannelFailSim(id);
        else if (act === 'edit-ch') openStudio('channel', D().getChannel(id));
        else if (act === 'del-ch') { ui.confirm = { message: `确定删除渠道「${D().getChannel(id)?.name}」？若被引用将返回 409。`, onOk: () => D().deleteChannel(id) }; render(root); }
        else if (act === 'edit-tpl') openStudio('template', D().getTemplate(id));
        else if (act === 'del-tpl') { ui.confirm = { message: `确定删除模板「${D().getTemplate(id)?.name}」？`, onOk: () => D().deleteTemplate(id) }; render(root); }
        else if (act === 'test-task') openStudio('task-test', D().getTask(id));
        else if (act === 'edit-task') openStudio('task', D().getTask(id));
        else if (act === 'regen-task') { ui.confirm = { message: `重置任务「${D().getTask(id)?.name}」token？`, onOk: () => D().regenTaskToken(id) }; render(root); }
        else if (act === 'del-task') { ui.confirm = { message: `确定删除任务「${D().getTask(id)?.name}」？`, onOk: () => D().deleteTask(id) }; render(root); }
        else if (act === 'ping-hb') D().pingHeartbeat(id);
        else if (act === 'edit-hb') openStudio('heartbeat', D().getHeartbeat(id));
        else if (act === 'regen-hb') { ui.confirm = { message: `重置心跳「${D().getHeartbeat(id)?.name}」令牌？`, onOk: () => D().regenHeartbeatToken(id) }; render(root); }
        else if (act === 'del-hb') { ui.confirm = { message: `确定删除心跳「${D().getHeartbeat(id)?.name}」？`, onOk: () => D().deleteHeartbeat(id) }; render(root); }
        else if (act === 'refresh-q') { D().notify('队列已刷新'); render(root); }
        else if (act === 'drain-q') D().drainQueue();
        else if (act === 'del-q') { ui.confirm = { message: `确定取消队列条目 #${id}？`, onOk: () => D().cancelQueueItem(id) }; render(root); }
        else if (act === 'log-query') { ui.logFilter.page = 1; render(root); }
        else if (act === 'log-reset') { ui.logFilter = { task: '', channel: '', status: '', q: '', page: 1 }; render(root); }
        else if (act === 'log-prev') { ui.logFilter.page = Math.max(1, ui.logFilter.page - 1); render(root); }
        else if (act === 'log-next') { ui.logFilter.page += 1; render(root); }
        else if (act === 'log-detail') { const l = s.logs.find((x) => x.id === Number(id)); if (l) openStudio('log-detail', l); }
        else if (act === 'replay-log') { D().replayLog(id); ui.studio = null; render(root); }
      });
    });

    if (ui.studio) {
      if (ui.studio.type === 'channel') F().bindChannelForm(root, ui.studio.draft, rerender, () => { ui.studio = null; render(root); }, () => { ui.studio = null; render(root); });
      else if (ui.studio.type === 'template') F().bindTemplateForm(root, ui.studio.draft, rerender, () => { ui.studio = null; render(root); }, () => { ui.studio = null; render(root); });
      else if (ui.studio.type === 'task') F().bindTaskForm(root, ui.studio.draft, rerender, () => { ui.studio = null; render(root); }, () => { ui.studio = null; render(root); });
      else if (ui.studio.type === 'task-test') {
        const t = D().getTask(ui.studio.taskId);
        if (t) F().bindTaskTest(root, t, ui.studio.testState, rerender, () => { ui.studio = null; render(root); });
      } else if (ui.studio.type === 'heartbeat') F().bindHbForm(root, ui.studio.draft, rerender, () => { ui.studio = null; render(root); }, () => { ui.studio = null; render(root); });
    }
    if (ui.tab === 'settings' && !ui.studio && ui.stDraft) F().bindSettingsEvents(root, ui.stDraft, rerender);
  }

  function onKey(e) {
    if (!hostRef) return;
    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
      e.preventDefault(); ui.cmdOpen = !ui.cmdOpen; ui.cmdQuery = ''; render(hostRef); return;
    }
    if (e.key === 'Escape') {
      if (ui.cmdOpen) { e.preventDefault(); ui.cmdOpen = false; render(hostRef); }
      else if (ui.confirm) { e.preventDefault(); ui.confirm = null; render(hostRef); }
    }
  }

  window.HBVariants = window.HBVariants || {};
  window.HBVariants.c = {
    key: 'c',
    name: '瑞士极简画册与命令台',
    enName: 'Swiss Editorial & Command',
    summary: '档案棉纸日光无框排印 + 顶部 8 模块水平导航 + 全局 ⌘K 命令面板；新增/编辑任务时进入宽幅双栏编排专页，右栏实时生成自然语言路由契约校验书与 curl 示例。',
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
