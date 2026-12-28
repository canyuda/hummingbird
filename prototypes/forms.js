/* 蜂鸟原型 · 共享领域视图与动态表单控制器（语义类名 .hb-*，材质由各变体 CSS 独立定义） */
(function () {
  'use strict';

  const D = () => window.HBProto;
  const I = () => window.HBIcons;

  const chName = (id) => D().getChannel(id)?.name || `#${id}`;
  const tplName = (id) => D().getTemplate(id)?.name || `#${id}`;
  const taskName = (id) => D().getTask(id)?.name || `#${id}`;

  function renderMaintBanner(s) {
    if (!s.maintenance.active) return '';
    const esc = D().escHtml;
    return `
      <div class="hb-maint-banner" role="alert">
        <span class="hb-maint-text">${I().alert('', 15)} 当前处于全局维护模式（<strong>${s.maintenance.mode === 'drop' ? '丢弃推送 drop' : '延后投递 defer'}</strong>）${s.maintenance.until ? `，预计至 ${esc(s.maintenance.until)} UTC` : ''}</span>
        <button class="hb-btn sm" data-hb-act="disable-maint">关闭维护模式</button>
      </div>
    `;
  }

  function renderIssuedSecret(s) {
    if (!s.issuedSecret) return '';
    const esc = D().escHtml;
    const sec = s.issuedSecret;
    return `
      <div class="hb-secret-box" role="status">
        <div class="hb-secret-head">
          <strong>${I().key('', 15)} ${esc(sec.title)}</strong>
          <button class="hb-btn sm" data-hb-act="dismiss-secret">我已保存，关闭</button>
        </div>
        <p class="hb-muted">请立即保存到脚本或密码管理器，关闭后无法再次查看：</p>
        <code class="hb-secret-code">${esc(sec.token)}</code>
        <pre class="hb-pre">${esc(sec.curl)}</pre>
        <div class="hb-row">
          <button class="hb-btn sm" data-hb-act="copy-secret-token">${I().copy('', 13)} 复制 token</button>
          <button class="hb-btn sm" data-hb-act="copy-secret-curl">${I().copy('', 13)} 复制 curl</button>
        </div>
      </div>
    `;
  }

  function renderOverviewCharts(s, themeColor) {
    const sum = D().computeSummary();
    const esc = D().escHtml;
    const maxVal = Math.max(1, ...s.days7.map((d) => d.ok + d.failed));
    const accent = themeColor || s.site.theme_color || '#10b981';

    const bars = s.days7.map((d, i) => {
      const okH = (d.ok / maxVal) * 136;
      const failH = (d.failed / maxVal) * 136;
      const x = 44 + i * 94 + 24;
      return `
        <g>
          <title>${d.date}｜成功 ${d.ok}，失败 ${d.failed}</title>
          ${d.ok ? `<rect x="${x}" y="${168 - okH}" width="44" height="${okH}" rx="2" fill="${accent}" opacity="0.92" />` : ''}
          ${d.failed ? `<rect x="${x}" y="${168 - okH - failH}" width="44" height="${failH}" rx="2" fill="#e5484d" />` : ''}
          <text x="${x + 22}" y="${162 - okH - failH}" text-anchor="middle" font-size="10.5" fill="currentColor" opacity="0.7">${d.ok + d.failed}</text>
          <text x="${x + 22}" y="188" text-anchor="middle" font-size="11" fill="currentColor" opacity="0.65">${d.date.slice(5)}</text>
        </g>
      `;
    }).join('');

    const grid = [0, 0.25, 0.5, 0.75, 1].map((f) => {
      const y = 168 - f * 136;
      return `
        <g>
          <line x1="42" y1="${y}" x2="704" y2="${y}" stroke="currentColor" stroke-opacity="0.1" stroke-width="1" />
          <text x="36" y="${y + 4}" text-anchor="end" font-size="10.5" fill="currentColor" opacity="0.55">${Math.round(maxVal * f)}</text>
        </g>
      `;
    }).join('');

    const palette = [accent, '#3b82f6', '#d97706', '#0d9488', '#e5484d', '#64748b'];
    const total = sum.channels7.reduce((a, c) => a + c.count, 0);
    const C = 2 * Math.PI * 56;
    let acc = 0;
    const segs = sum.channels7.map((c, idx) => {
      const frac = total ? c.count / total : 0;
      const out = {
        name: c.name, count: c.count, pct: Math.round(frac * 100),
        color: palette[idx % palette.length],
        dasharray: `${(frac * C).toFixed(1)} ${C.toFixed(1)}`,
        dashoffset: (-acc * C).toFixed(1),
      };
      acc += frac;
      return out;
    });

    return {
      statsHtml: `
        <div class="hb-stat-grid">
          <div class="hb-stat"><span>今日推送</span><b>${sum.todayTotal}</b></div>
          <div class="hb-stat"><span>今日成功</span><b class="hb-ok">${sum.todayOk}</b></div>
          <div class="hb-stat"><span>今日失败</span><b class="hb-err">${sum.todayFailed}</b></div>
          <div class="hb-stat"><span>渠道数</span><b>${sum.channelsCount}</b></div>
          <div class="hb-stat"><span>任务数</span><b>${sum.tasksCount}</b></div>
          <div class="hb-stat"><span>失联告警</span><b class="${sum.downCount > 0 ? 'hb-err' : 'hb-ok'}">${sum.downCount} / ${sum.heartbeatTotal}</b></div>
          <div class="hb-stat"><span>待处理队列</span><b class="${sum.queueCount > 0 ? 'hb-warn' : ''}">${sum.queueCount}</b></div>
        </div>
      `,
      chartsHtml: `
        <div class="hb-chart-grid">
          <div class="hb-panel">
            <div class="hb-panel-head"><h3>近 7 天推送量</h3><span class="hb-muted">成功 / 失败（UTC）</span></div>
            <svg class="hb-chart-svg" viewBox="0 0 716 206" role="img" aria-label="近 7 天推送量柱状图">${grid}${bars}</svg>
          </div>
          <div class="hb-panel">
            <div class="hb-panel-head"><h3>渠道分布（近 7 天）</h3></div>
            <div class="hb-donut-wrap">
              <svg viewBox="0 0 160 160" width="144" height="144" aria-label="渠道分布环形图">
                <circle cx="80" cy="80" r="56" fill="none" stroke="currentColor" stroke-opacity="0.1" stroke-width="20" />
                ${segs.map((seg) => `<circle cx="80" cy="80" r="56" fill="none" stroke="${seg.color}" stroke-width="20" stroke-dasharray="${seg.dasharray}" stroke-dashoffset="${seg.dashoffset}" transform="rotate(-90 80 80)"><title>${esc(seg.name)}：${seg.count}（${seg.pct}%）</title></circle>`).join('')}
                <text x="80" y="76" text-anchor="middle" font-size="22" font-weight="700" fill="currentColor">${total}</text>
                <text x="80" y="94" text-anchor="middle" font-size="10.5" fill="currentColor" opacity="0.6">近 7 天推送</text>
              </svg>
              <div class="hb-legend">
                ${segs.map((seg) => `
                  <div class="hb-legend-row">
                    <span class="hb-legend-dot" style="background:${seg.color}"></span>
                    <span class="hb-legend-name">${esc(seg.name)}</span>
                    <span class="hb-muted">${seg.count} · ${seg.pct}%</span>
                  </div>
                `).join('')}
              </div>
            </div>
          </div>
        </div>
      `,
      quickStartHtml: `
        <div class="hb-panel">
          <div class="hb-panel-head"><h3>快速开始</h3><span class="hb-muted">点击步骤直达对应创建入口</span></div>
          <div class="hb-steps">
            <button class="hb-step" data-hb-jump="new-channel"><strong>1. 添加渠道</strong><span>支持 13 类协议与代理限频</span></button>
            <button class="hb-step" data-hb-jump="new-template"><strong>2. 编写模板</strong><span>minijinja 语法与草稿预览</span></button>
            <button class="hb-step" data-hb-jump="new-task"><strong>3. 创建任务</strong><span>绑定主备渠道与降噪重试</span></button>
            <button class="hb-step" data-hb-act="copy-demo-curl"><strong>4. 脚本调用</strong><span>复制 curl /api/push 示例</span></button>
          </div>
        </div>
      `,
    };
  }

  // ---- 渠道动态表单 ----
  function makeChannelDraft(existing) {
    if (existing) {
      return {
        id: existing.id, type: existing.type, name: existing.name,
        config: D().deepClone(existing.config || {}),
        headers: D().deepClone(existing.headers || []),
        proxy: existing.proxy || '', rate_limit_per_min: existing.rate_limit_per_min || '',
        enabled: existing.enabled,
      };
    }
    return {
      id: null, type: 'webhook', name: '', config: {}, headers: [],
      proxy: '', rate_limit_per_min: '', enabled: true,
    };
  }
  function renderChannelForm(draft) {
    const esc = D().escHtml;
    const fields = D().CHANNEL_FIELDS[draft.type] || [];
    const adv = D().CHANNEL_ADVANCED_FIELDS[draft.type] || [];
    return `
      <div class="hb-form" data-hb-form="channel">
        <div class="hb-form-grid">
          <label class="hb-field">类型
            <select class="hb-select" data-ch-bind="type" ${draft.id ? 'disabled' : ''}>
              ${D().CHANNEL_TYPES.map((t) => `<option value="${t}" ${draft.type === t ? 'selected' : ''}>${D().CHANNEL_TYPE_LABELS[t]}（${t}）</option>`).join('')}
            </select>
          </label>
          <label class="hb-field">名称
            <input class="hb-input" data-ch-bind="name" value="${esc(draft.name)}" placeholder="如：运维钉钉群" />
          </label>
          ${fields.map(([k, label, ph]) => `
            <label class="hb-field">
              ${esc(label)}
              <input class="hb-input" data-ch-cfg="${k}" value="${esc(draft.config[k] ?? '')}" placeholder="${esc(ph)}" />
            </label>
          `).join('')}
          <label class="hb-field">每分钟限频上限（可选，超额入队延后）
            <input class="hb-input" type="number" min="0" data-ch-bind="rate_limit_per_min" value="${esc(draft.rate_limit_per_min)}" placeholder="留空不限频" />
          </label>
          <label class="hb-field full">出站代理（可选，SMTP 不走 HTTP 代理）
            <input class="hb-input" data-ch-bind="proxy" value="${esc(draft.proxy)}" placeholder="http://127.0.0.1:7890 或 socks5://127.0.0.1:7890" />
          </label>
        </div>
        ${adv.length || draft.type === 'telegram' ? `
          <details class="hb-details">
            <summary>高级可选参数</summary>
            <div class="hb-form-grid">
              ${adv.map(([k, label, ph]) => `
                <label class="hb-field">${esc(label)}
                  <input class="hb-input" data-ch-cfg="${k}" value="${esc(draft.config[k] ?? '')}" placeholder="${esc(ph)}" />
                </label>
              `).join('')}
              ${draft.type === 'telegram' ? `
                <label class="hb-check full">
                  <input type="checkbox" data-ch-cfg-bool="disable_notification" ${draft.config.disable_notification ? 'checked' : ''} />
                  静默发送（disable_notification）
                </label>
              ` : ''}
            </div>
          </details>
        ` : ''}
        ${draft.type === 'webhook' ? `
          <div class="hb-subbox">
            <div class="hb-spread">
              <span class="hb-muted">自定义请求头（Authorization / X-Api-Key 等敏感头自动脱敏）</span>
              <button type="button" class="hb-btn sm" data-ch-act="add-header">${I().plus('', 12)} 请求头</button>
            </div>
            ${draft.headers.map((h, i) => `
              <div class="hb-header-row">
                <input class="hb-input" data-ch-hdr-k="${i}" value="${esc(h.key)}" placeholder="Header 名，如 X-Env" />
                <input class="hb-input" data-ch-hdr-v="${i}" value="${esc(h.value)}" placeholder="Header 值" />
                <button type="button" class="hb-btn sm" data-ch-act="del-header" data-idx="${i}">${I().close('', 12)}</button>
              </div>
            `).join('') || `<p class="hb-muted" style="margin:6px 0 0;">未设置自定义请求头</p>`}
          </div>
        ` : ''}
        ${draft.id ? `<p class="hb-muted" style="margin:0;">编辑时类型不可更改；保留 <code>***</code> 将维持原凭据与敏感请求头值。</p>` : ''}
        <div class="hb-spread">
          <label class="hb-check"><input type="checkbox" data-ch-bind-bool="enabled" ${draft.enabled ? 'checked' : ''} /> 启用该渠道</label>
          <div class="hb-row">
            <button type="button" class="hb-btn" data-ch-act="cancel">取消</button>
            <button type="button" class="hb-btn primary" data-ch-act="save">保存渠道</button>
          </div>
        </div>
      </div>
    `;
  }
  function bindChannelForm(root, draft, rerender, onSaved, onCancel) {
    root.querySelectorAll('[data-ch-bind]').forEach((el) => {
      const k = el.getAttribute('data-ch-bind');
      el.addEventListener(k === 'type' ? 'change' : 'input', () => {
        draft[k] = el.value;
        if (k === 'type') { draft.config = {}; rerender(); }
      });
    });
    root.querySelectorAll('[data-ch-bind-bool]').forEach((el) => {
      el.addEventListener('change', () => { draft[el.getAttribute('data-ch-bind-bool')] = el.checked; });
    });
    root.querySelectorAll('[data-ch-cfg]').forEach((el) => {
      el.addEventListener('input', () => { draft.config[el.getAttribute('data-ch-cfg')] = el.value; });
    });
    root.querySelectorAll('[data-ch-cfg-bool]').forEach((el) => {
      el.addEventListener('change', () => { draft.config[el.getAttribute('data-ch-cfg-bool')] = el.checked; });
    });
    root.querySelectorAll('[data-ch-hdr-k]').forEach((el) => {
      el.addEventListener('input', () => { draft.headers[Number(el.getAttribute('data-ch-hdr-k'))].key = el.value; });
    });
    root.querySelectorAll('[data-ch-hdr-v]').forEach((el) => {
      el.addEventListener('input', () => { draft.headers[Number(el.getAttribute('data-ch-hdr-v'))].value = el.value; });
    });
    root.querySelectorAll('[data-ch-act]').forEach((el) => {
      el.addEventListener('click', () => {
        const a = el.getAttribute('data-ch-act');
        if (a === 'add-header') { draft.headers.push({ key: '', value: '' }); rerender(); }
        else if (a === 'del-header') { draft.headers.splice(Number(el.getAttribute('data-idx')), 1); rerender(); }
        else if (a === 'cancel') onCancel();
        else if (a === 'save') {
          const saved = D().saveChannel(draft);
          if (saved && onSaved) onSaved(saved);
        }
      });
    });
  }

  // ---- 模板表单（同屏实时草稿预览） ----
  function makeTemplateDraft(existing) {
    if (existing) return D().deepClone(existing);
    return { id: null, name: '', format: 'markdown', title_tpl: '', body_tpl: '', variables: [], sampleJson: '{}' };
  }
  function renderTemplateForm(draft) {
    const esc = D().escHtml;
    let parsed = {}; let jsonErr = '';
    try { parsed = JSON.parse(draft.sampleJson || '{}'); } catch (e) { jsonErr = e.message; }
    return `
      <div class="hb-form" data-hb-form="template">
        <div class="hb-row">
          <span class="hb-muted">一键预设：</span>
          ${D().TEMPLATE_PRESETS.map((p, i) => `<button type="button" class="hb-btn sm" data-tpl-preset="${i}">${esc(p.label)}</button>`).join('')}
        </div>
        <div class="hb-form-grid">
          <label class="hb-field">模板名称
            <input class="hb-input" data-tpl-bind="name" value="${esc(draft.name)}" placeholder="如：巡检报告" />
          </label>
          <label class="hb-field">消息格式
            <select class="hb-select" data-tpl-bind="format">
              <option value="text" ${draft.format === 'text' ? 'selected' : ''}>text（纯文本）</option>
              <option value="markdown" ${draft.format === 'markdown' ? 'selected' : ''}>markdown（富文本，不支持自动降级）</option>
            </select>
          </label>
          <label class="hb-field full">标题模板
            <input class="hb-input hb-mono" data-tpl-bind="title_tpl" value="${esc(draft.title_tpl)}" placeholder="[{{ status }}] {{ host }}" />
          </label>
          <label class="hb-field full">正文模板（minijinja / Jinja2 语法）
            <textarea class="hb-textarea" rows="4" data-tpl-bind="body_tpl" placeholder="支持 {{key}}、{{a.b}}、{% for %}/{% if %}">${esc(draft.body_tpl)}</textarea>
          </label>
        </div>
        <div class="hb-subbox">
          <div class="hb-spread">
            <span class="hb-muted">变量默认值（可选；直接推送 Alertmanager/Grafana JSON 可留空）</span>
            <button type="button" class="hb-btn sm" data-tpl-act="add-var">${I().plus('', 12)} 变量</button>
          </div>
          ${draft.variables.map((v, i) => `
            <div class="hb-var-row">
              <input class="hb-input hb-mono" data-tpl-var="${i}:key" value="${esc(v.key)}" placeholder="变量名" />
              <input class="hb-input" data-tpl-var="${i}:desc" value="${esc(v.desc)}" placeholder="说明" />
              <input class="hb-input" data-tpl-var="${i}:default" value="${esc(v.default)}" placeholder="默认值" />
              <button type="button" class="hb-btn sm" data-tpl-act="del-var" data-idx="${i}">${I().close('', 12)}</button>
            </div>
          `).join('') || `<p class="hb-muted" style="margin:6px 0 0;">暂未声明变量默认值</p>`}
        </div>
        <div class="hb-preview-split">
          <label class="hb-field">草稿预览示例 JSON（sample_vars）
            <textarea class="hb-textarea" rows="5" data-tpl-bind="sampleJson">${esc(draft.sampleJson)}</textarea>
          </label>
          <div class="hb-preview-out">
            <div class="hb-muted" style="margin-bottom:6px;">实时渲染结果（不落库 · ${esc(draft.format)}）</div>
            <div class="hb-prev-title">${esc(jsonErr ? 'JSON 解析错误' : D().renderJinja(draft.title_tpl, parsed))}</div>
            <pre class="hb-pre hb-prev-body">${esc(jsonErr || D().renderJinja(draft.body_tpl, parsed))}</pre>
          </div>
        </div>
        <div class="hb-row" style="justify-content:flex-end;">
          <button type="button" class="hb-btn" data-tpl-act="cancel">取消</button>
          <button type="button" class="hb-btn primary" data-tpl-act="save">保存模板</button>
        </div>
      </div>
    `;
  }
  function bindTemplateForm(root, draft, rerender, onSaved, onCancel) {
    const syncPreview = () => {
      const pt = root.querySelector('.hb-prev-title');
      const pb = root.querySelector('.hb-prev-body');
      try {
        const p = JSON.parse(draft.sampleJson || '{}');
        if (pt) pt.textContent = D().renderJinja(draft.title_tpl, p);
        if (pb) pb.textContent = D().renderJinja(draft.body_tpl, p);
      } catch (e) {
        if (pt) pt.textContent = 'JSON 解析错误';
        if (pb) pb.textContent = e.message;
      }
    };
    root.querySelectorAll('[data-tpl-preset]').forEach((el) => {
      el.addEventListener('click', () => {
        const p = D().TEMPLATE_PRESETS[Number(el.getAttribute('data-tpl-preset'))];
        if (!p) return;
        if (!draft.id) draft.name = p.name;
        draft.format = p.format;
        draft.title_tpl = p.title_tpl;
        draft.body_tpl = p.body_tpl;
        draft.variables = D().deepClone(p.variables);
        draft.sampleJson = p.sampleJson;
        rerender();
      });
    });
    root.querySelectorAll('[data-tpl-bind]').forEach((el) => {
      const k = el.getAttribute('data-tpl-bind');
      el.addEventListener(k === 'format' ? 'change' : 'input', () => {
        draft[k] = el.value;
        syncPreview();
      });
    });
    root.querySelectorAll('[data-tpl-var]').forEach((el) => {
      const [idx, field] = el.getAttribute('data-tpl-var').split(':');
      el.addEventListener('input', () => { draft.variables[Number(idx)][field] = el.value; });
    });
    root.querySelectorAll('[data-tpl-act]').forEach((el) => {
      el.addEventListener('click', () => {
        const a = el.getAttribute('data-tpl-act');
        if (a === 'add-var') { draft.variables.push({ key: '', desc: '', default: '' }); rerender(); }
        else if (a === 'del-var') { draft.variables.splice(Number(el.getAttribute('data-idx')), 1); rerender(); }
        else if (a === 'cancel') onCancel();
        else if (a === 'save') {
          const saved = D().saveTemplate(draft);
          if (saved && onSaved) onSaved(saved);
        }
      });
    });
  }

  // ---- 任务完整表单 ----
  function makeTaskDraft(existing) {
    if (existing) {
      const qh = existing.policy?.quiet_hours;
      return {
        id: existing.id, name: existing.name,
        bindings: D().deepClone(existing.bindings || []),
        retry: D().deepClone(existing.retry || { enabled: true, max: 3, mode: 'sync', base_ms: 1000 }),
        cooldown_secs: existing.policy?.cooldown_secs || 0,
        quiet_enabled: Boolean(qh),
        quiet: qh ? D().deepClone(qh) : { start: '23:00', end: '07:00', tz_offset_min: 480, action: 'defer' },
      };
    }
    const firstTpl = D().getState().templates[0]?.id || '';
    return {
      id: null, name: '',
      bindings: [{ template_id: firstTpl, channel_ids: [], fallback_channel_ids: [] }],
      retry: { enabled: true, max: 3, mode: 'sync', base_ms: 1000 },
      cooldown_secs: 0, quiet_enabled: false,
      quiet: { start: '23:00', end: '07:00', tz_offset_min: 480, action: 'defer' },
    };
  }
  function buildContractSummary(draft) {
    const bindings = draft.bindings.filter((b) => b.template_id && b.channel_ids.length);
    const parts = [];
    parts.push(`任务「${draft.name || '未命名任务'}」调用时`);
    if (Number(draft.cooldown_secs) > 0) parts.push(`在 ${draft.cooldown_secs} 秒去重冷却窗口内仅放行首次`);
    if (draft.quiet_enabled) parts.push(`若命中 ${draft.quiet.start}–${draft.quiet.end}（偏移 ${draft.quiet.tz_offset_min} 分）则执行 ${draft.quiet.action === 'drop' ? '直接丢弃' : '延后投递'}`);
    const bText = bindings.map((b) => {
      const pri = b.channel_ids.map(chName).join('、');
      const fb = (b.fallback_channel_ids || []).map(chName).join('、');
      return `模板《${tplName(b.template_id)}》→ 主渠道 [${pri}]${fb ? `，全败后降级至 [${fb}]` : ''}`;
    }).join('；');
    parts.push(bText ? `按绑定投递：${bText}` : '尚未配置有效绑定（需选模板与至少 1 个主渠道）');
    parts.push(draft.retry.enabled ? `失败时以 ${draft.retry.mode === 'async' ? '异步入队' : '同步等待'} 模式指数退避重试（最多 ${draft.retry.max} 次，基数 ${draft.retry.base_ms}ms）` : '关闭失败重试');
    return parts.join('；') + '。';
  }
  function renderTaskForm(draft) {
    const s = D().getState();
    const esc = D().escHtml;
    return `
      <div class="hb-form" data-hb-form="task">
        <label class="hb-field">任务名
          <input class="hb-input" data-tk-bind="name" value="${esc(draft.name)}" placeholder="如：运维通知" />
        </label>
        <div class="hb-subbox">
          <div class="hb-spread">
            <span class="hb-muted">绑定（模板 → 主渠道组 + 可选备用渠道）</span>
            <button type="button" class="hb-btn sm" data-tk-act="add-bind">${I().plus('', 12)} 绑定</button>
          </div>
          ${draft.bindings.map((b, i) => `
            <div class="hb-binding-card">
              <div class="hb-spread" style="margin-bottom:8px;">
                <select class="hb-select" style="max-width:220px;" data-tk-btpl="${i}">
                  <option value="">选择模板</option>
                  ${s.templates.map((t) => `<option value="${t.id}" ${Number(b.template_id) === t.id ? 'selected' : ''}>${esc(t.name)}</option>`).join('')}
                </select>
                <div class="hb-row">
                  <span class="hb-badge">主 ${b.channel_ids.length}</span>
                  ${b.fallback_channel_ids?.length ? `<span class="hb-badge warn">备 ${b.fallback_channel_ids.length}</span>` : ''}
                  ${draft.bindings.length > 1 ? `<button type="button" class="hb-btn sm" data-tk-act="del-bind" data-idx="${i}">${I().close('', 12)}</button>` : ''}
                </div>
              </div>
              <div class="hb-muted" style="font-size:11.5px;margin-bottom:4px;">主渠道</div>
              <div class="hb-chips">
                ${s.channels.map((c) => `<button type="button" class="hb-chip ${b.channel_ids.includes(c.id) ? 'on' : ''}" data-tk-chip="${i}:p:${c.id}">${esc(c.name)}</button>`).join('')}
              </div>
              <div class="hb-muted" style="font-size:11.5px;margin:8px 0 4px;">备用渠道（全部主渠道终态失败后依次触发）</div>
              <div class="hb-chips">
                ${s.channels.map((c) => `<button type="button" class="hb-chip ${(b.fallback_channel_ids || []).includes(c.id) ? 'fb' : ''}" data-tk-chip="${i}:f:${c.id}">${esc(c.name)}</button>`).join('')}
              </div>
            </div>
          `).join('')}
        </div>
        <div class="hb-subbox">
          <div class="hb-muted" style="margin-bottom:8px;">告警降噪（去重冷却 + 静默时段）</div>
          <div class="hb-form-grid">
            <label class="hb-field">去重冷却秒数（0 关闭，最大 86400）
              <input class="hb-input" type="number" min="0" max="86400" data-tk-bind="cooldown_secs" value="${esc(draft.cooldown_secs)}" />
            </label>
            <label class="hb-check" style="align-self:end;padding-bottom:6px;">
              <input type="checkbox" data-tk-bind-bool="quiet_enabled" ${draft.quiet_enabled ? 'checked' : ''} /> 启用静默时段
            </label>
            ${draft.quiet_enabled ? `
              <label class="hb-field">开始时间（HH:MM）<input class="hb-input" data-tk-quiet="start" value="${esc(draft.quiet.start)}" /></label>
              <label class="hb-field">结束时间（HH:MM）<input class="hb-input" data-tk-quiet="end" value="${esc(draft.quiet.end)}" /></label>
              <label class="hb-field">时区偏移分钟（+480 东八区）<input class="hb-input" type="number" data-tk-quiet="tz_offset_min" value="${esc(draft.quiet.tz_offset_min)}" /></label>
              <label class="hb-field">窗口内动作
                <select class="hb-select" data-tk-quiet="action">
                  <option value="defer" ${draft.quiet.action === 'defer' ? 'selected' : ''}>defer —— 延后至结束时刻投递</option>
                  <option value="drop" ${draft.quiet.action === 'drop' ? 'selected' : ''}>drop —— 直接静默丢弃</option>
                </select>
              </label>
            ` : ''}
          </div>
        </div>
        <div class="hb-subbox">
          <div class="hb-spread">
            <span class="hb-muted">失败重试（指数退避：1s / 2s / 4s…）</span>
            <label class="hb-check"><input type="checkbox" data-tk-retry-bool="enabled" ${draft.retry.enabled ? 'checked' : ''} /> 启用</label>
          </div>
          ${draft.retry.enabled ? `
            <div class="hb-form-grid" style="margin-top:8px;">
              <label class="hb-field">重试次数（0–10）<input class="hb-input" type="number" min="0" max="10" data-tk-retry="max" value="${esc(draft.retry.max)}" /></label>
              <label class="hb-field">重试方式
                <select class="hb-select" data-tk-retry="mode">
                  <option value="sync" ${draft.retry.mode === 'sync' ? 'selected' : ''}>同步 —— 响应等待最终结果</option>
                  <option value="async" ${draft.retry.mode === 'async' ? 'selected' : ''}>异步 —— 落库后台定时重试</option>
                </select>
              </label>
              <label class="hb-field full">退避基数（毫秒，100–60000）<input class="hb-input" type="number" min="100" max="60000" step="100" data-tk-retry="base_ms" value="${esc(draft.retry.base_ms)}" /></label>
            </div>
          ` : ''}
        </div>
        <div class="hb-row" style="justify-content:flex-end;">
          <button type="button" class="hb-btn" data-tk-act="cancel">取消</button>
          <button type="button" class="hb-btn primary" data-tk-act="save">${draft.id ? '保存修改' : '创建任务'}</button>
        </div>
      </div>
    `;
  }
  function bindTaskForm(root, draft, rerender, onSaved, onCancel) {
    root.querySelectorAll('[data-tk-bind]').forEach((el) => {
      el.addEventListener('input', () => {
        draft[el.getAttribute('data-tk-bind')] = el.value;
        const c = root.querySelector('.hb-contract-live');
        if (c) c.textContent = buildContractSummary(draft);
      });
    });
    root.querySelectorAll('[data-tk-bind-bool]').forEach((el) => {
      el.addEventListener('change', () => { draft[el.getAttribute('data-tk-bind-bool')] = el.checked; rerender(); });
    });
    root.querySelectorAll('[data-tk-btpl]').forEach((el) => {
      el.addEventListener('change', () => { draft.bindings[Number(el.getAttribute('data-tk-btpl'))].template_id = Number(el.value) || ''; rerender(); });
    });
    root.querySelectorAll('[data-tk-chip]').forEach((el) => {
      el.addEventListener('click', () => {
        const [idx, role, cid] = el.getAttribute('data-tk-chip').split(':');
        const b = draft.bindings[Number(idx)];
        const arr = role === 'f' ? (b.fallback_channel_ids = b.fallback_channel_ids || []) : b.channel_ids;
        const idNum = Number(cid);
        const pos = arr.indexOf(idNum);
        if (pos >= 0) arr.splice(pos, 1); else arr.push(idNum);
        rerender();
      });
    });
    root.querySelectorAll('[data-tk-quiet]').forEach((el) => {
      const k = el.getAttribute('data-tk-quiet');
      el.addEventListener(k === 'action' ? 'change' : 'input', () => { draft.quiet[k] = el.value; });
    });
    root.querySelectorAll('[data-tk-retry-bool]').forEach((el) => {
      el.addEventListener('change', () => { draft.retry.enabled = el.checked; rerender(); });
    });
    root.querySelectorAll('[data-tk-retry]').forEach((el) => {
      const k = el.getAttribute('data-tk-retry');
      el.addEventListener(k === 'mode' ? 'change' : 'input', () => { draft.retry[k] = el.value; });
    });
    root.querySelectorAll('[data-tk-act]').forEach((el) => {
      el.addEventListener('click', () => {
        const a = el.getAttribute('data-tk-act');
        if (a === 'add-bind') { draft.bindings.push({ template_id: '', channel_ids: [], fallback_channel_ids: [] }); rerender(); }
        else if (a === 'del-bind') { draft.bindings.splice(Number(el.getAttribute('data-idx')), 1); rerender(); }
        else if (a === 'cancel') onCancel();
        else if (a === 'save') {
          const payload = {
            id: draft.id, name: draft.name, bindings: draft.bindings, retry: draft.retry,
            policy: { cooldown_secs: draft.cooldown_secs, quiet_hours: draft.quiet_enabled ? draft.quiet : null },
          };
          const saved = D().saveTask(payload);
          if (saved && onSaved) onSaved(saved);
        }
      });
    });
  }

  // ---- 任务测试台 ----
  function renderTaskTest(task, testState) {
    const esc = D().escHtml;
    const tpl = D().getTemplate(testState.template_id);
    const vars = tpl?.variables || [];
    return `
      <div class="hb-form" data-hb-form="task-test">
        <label class="hb-field">选择已绑定模板
          <select class="hb-select" data-tt-tpl>
            ${task.bindings.map((b) => `<option value="${b.template_id}" ${Number(testState.template_id) === b.template_id ? 'selected' : ''}>${esc(tplName(b.template_id))}</option>`).join('')}
          </select>
        </label>
        ${vars.length ? `
          <div class="hb-subbox">
            <div class="hb-muted" style="margin-bottom:8px;">测试变量（留空使用模板默认值）</div>
            <div class="hb-form-grid">
              ${vars.map((v) => `
                <label class="hb-field">${esc(v.key)}${v.desc ? `（${esc(v.desc)}）` : ''}
                  <input class="hb-input" data-tt-var="${esc(v.key)}" value="${esc(testState.vars[v.key] ?? '')}" placeholder="默认 ${esc(v.default ?? '')}" />
                </label>
              `).join('')}
            </div>
          </div>
        ` : `<p class="hb-muted" style="margin:0;">该模板无声明变量，将直接用示例 JSON 渲染测试。</p>`}
        <div class="hb-row" style="justify-content:flex-end;">
          <button type="button" class="hb-btn" data-tt-act="close">关闭</button>
          <button type="button" class="hb-btn primary" data-tt-act="send">${I().play('', 13)} 发送测试</button>
        </div>
        ${testState.results ? `
          <div class="hb-subbox">
            <div class="hb-muted" style="margin-bottom:8px;">逐渠道投递回执：${esc(testState.results.title || '')}</div>
            ${(testState.results.results || []).map((r) => `
              <div class="hb-result-row">
                <span><strong>${esc(r.channel)}</strong> <span class="hb-badge ${r.role === 'fallback' ? 'warn' : ''}">${r.role === 'fallback' ? '备' : '主'}</span></span>
                <span class="${r.status === 'ok' ? 'hb-ok' : 'hb-err'}">${r.status} · ${r.cost_ms}ms${r.via_proxy ? ' · 经代理' : ''}</span>
                ${r.error ? `<div class="hb-err" style="width:100%;font-size:12px;">${esc(r.error)}</div>` : ''}
              </div>
            `).join('') || `<p class="hb-muted" style="margin:0;">全局维护模式已拦截，未发起外部请求。</p>`}
          </div>
        ` : ''}
      </div>
    `;
  }
  function bindTaskTest(root, task, testState, rerender, onClose) {
    const sel = root.querySelector('[data-tt-tpl]');
    if (sel) sel.addEventListener('change', () => {
      testState.template_id = Number(sel.value);
      testState.vars = {};
      testState.results = null;
      rerender();
    });
    root.querySelectorAll('[data-tt-var]').forEach((el) => {
      el.addEventListener('input', () => { testState.vars[el.getAttribute('data-tt-var')] = el.value; });
    });
    root.querySelectorAll('[data-tt-act]').forEach((el) => {
      el.addEventListener('click', () => {
        const a = el.getAttribute('data-tt-act');
        if (a === 'close') onClose();
        else if (a === 'send') {
          const clean = {};
          Object.entries(testState.vars).forEach(([k, v]) => { if (v !== '') clean[k] = v; });
          testState.results = D().testTaskWithVars(task.id, testState.template_id, clean);
          rerender();
        }
      });
    });
  }

  // ---- 失联告警表单 ----
  function makeHbDraft(existing) {
    const s = D().getState();
    if (existing) return D().deepClone(existing);
    const t0 = s.tasks[0];
    return {
      id: null, name: '', task_id: t0?.id || '',
      template_id: t0?.bindings?.[0]?.template_id || '',
      interval_secs: 300, grace_secs: 60, enabled: true,
    };
  }
  function renderHbForm(draft) {
    const s = D().getState();
    const esc = D().escHtml;
    const task = D().getTask(draft.task_id);
    const bound = task?.bindings || [];
    return `
      <div class="hb-form" data-hb-form="heartbeat">
        <div class="hb-form-grid">
          <label class="hb-field full">名称<input class="hb-input" data-hb-bind="name" value="${esc(draft.name)}" placeholder="如：每晚备份脚本" /></label>
          <label class="hb-field">关联任务
            <select class="hb-select" data-hb-bind="task_id">
              <option value="">选择任务</option>
              ${s.tasks.map((t) => `<option value="${t.id}" ${Number(draft.task_id) === t.id ? 'selected' : ''}>${esc(t.name)}</option>`).join('')}
            </select>
          </label>
          <label class="hb-field">已绑定模板
            <select class="hb-select" data-hb-bind="template_id">
              <option value="">选择模板</option>
              ${bound.map((b) => `<option value="${b.template_id}" ${Number(draft.template_id) === b.template_id ? 'selected' : ''}>${esc(tplName(b.template_id))}</option>`).join('')}
            </select>
          </label>
          <label class="hb-field">期望间隔（秒）<input class="hb-input" type="number" min="1" data-hb-bind="interval_secs" value="${esc(draft.interval_secs)}" /></label>
          <label class="hb-field">宽限秒数（grace_secs）<input class="hb-input" type="number" min="0" data-hb-bind="grace_secs" value="${esc(draft.grace_secs)}" /></label>
        </div>
        <p class="hb-muted" style="margin:0;">失联或恢复时复用该任务与模板注入 <code>heartbeat</code>、<code>status</code>、<code>last_ping_at</code>、<code>at</code>。</p>
        <div class="hb-spread">
          <label class="hb-check"><input type="checkbox" data-hb-bind-bool="enabled" ${draft.enabled ? 'checked' : ''} /> 启用监测</label>
          <div class="hb-row">
            <button type="button" class="hb-btn" data-hb-f-act="cancel">取消</button>
            <button type="button" class="hb-btn primary" data-hb-f-act="save">保存心跳</button>
          </div>
        </div>
      </div>
    `;
  }
  function bindHbForm(root, draft, rerender, onSaved, onCancel) {
    root.querySelectorAll('[data-hb-bind]').forEach((el) => {
      const k = el.getAttribute('data-hb-bind');
      el.addEventListener(k === 'task_id' || k === 'template_id' ? 'change' : 'input', () => {
        draft[k] = el.value;
        if (k === 'task_id') {
          const t = D().getTask(draft.task_id);
          draft.template_id = t?.bindings?.[0]?.template_id || '';
          rerender();
        }
      });
    });
    root.querySelectorAll('[data-hb-bind-bool]').forEach((el) => {
      el.addEventListener('change', () => { draft.enabled = el.checked; });
    });
    root.querySelectorAll('[data-hb-f-act]').forEach((el) => {
      el.addEventListener('click', () => {
        const a = el.getAttribute('data-hb-f-act');
        if (a === 'cancel') onCancel();
        else if (a === 'save') {
          const saved = D().saveHeartbeat(draft);
          if (saved && onSaved) onSaved(saved);
        }
      });
    });
  }

  // ---- 站点与系统设置（5 大板块 + 改密，100% 对齐 SettingsTab.vue） ----
  function renderSettingsSections(s, stDraft) {
    const esc = D().escHtml;
    const siteCard = `
      <div class="hb-panel">
        <div class="hb-panel-head"><h3>站点与基础参数</h3></div>
        <div class="hb-form-grid">
          <label class="hb-field">站点标题<input class="hb-input" data-set-bind="site_title" value="${esc(stDraft.site_title)}" /></label>
          <label class="hb-field">标语<input class="hb-input" data-set-bind="site_slogan" value="${esc(stDraft.site_slogan)}" /></label>
          <label class="hb-field">主题色
            <div class="hb-row" style="flex-wrap:nowrap;">
              <input type="color" class="hb-color" data-set-bind="theme_color" value="${esc(stDraft.theme_color)}" />
              <input class="hb-input hb-mono" data-set-bind="theme_color_hex" value="${esc(stDraft.theme_color)}" />
            </div>
          </label>
          <label class="hb-field">日志保留天数（1–3650）
            <input class="hb-input" type="number" min="1" max="3650" data-set-bind="log_retention_days" value="${esc(stDraft.log_retention_days)}" />
          </label>
        </div>
        <div style="margin-top:12px;"><button class="hb-btn primary" data-set-act="save-site">保存设置</button></div>
      </div>
    `;
    const maintCard = `
      <div class="hb-panel">
        <div class="hb-panel-head"><h3>全局维护模式</h3></div>
        <p class="hb-muted" style="margin:0 0 10px;">维护期内推送按策略丢弃（drop）或延后入队（defer）；关闭时立即唤醒定时线程重投。</p>
        <div class="hb-form-grid">
          <label class="hb-field">模式
            <select class="hb-select" data-set-bind="maint_mode">
              <option value="off" ${stDraft.maint_mode === 'off' ? 'selected' : ''}>关闭（off）</option>
              <option value="drop" ${stDraft.maint_mode === 'drop' ? 'selected' : ''}>丢弃（drop）</option>
              <option value="defer" ${stDraft.maint_mode === 'defer' ? 'selected' : ''}>延后投递（defer）</option>
            </select>
          </label>
          <label class="hb-field">自动结束时间（UTC，可选）
            <input class="hb-input hb-mono" data-set-bind="maint_until" value="${esc(stDraft.maint_until)}" placeholder="YYYY-MM-DD HH:MM:SS（留空手动关闭）" />
          </label>
        </div>
        <div class="hb-row" style="margin-top:12px;">
          <button class="hb-btn sm" data-set-act="maint-30">+30 分钟</button>
          <button class="hb-btn sm" data-set-act="maint-60">+1 小时</button>
          <button class="hb-btn sm" data-set-act="maint-clear">清空时间</button>
          <button class="hb-btn primary" style="margin-left:auto;" data-set-act="save-maint">应用维护设置</button>
        </div>
      </div>
    `;
    const sessionsCard = `
      <div class="hb-panel">
        <div class="hb-panel-head">
          <h3>活跃会话管理（${s.sessions.length}）</h3>
          <div class="hb-row">
            <button class="hb-btn sm danger" data-set-act="revoke-others">踢出其他全部</button>
          </div>
        </div>
        <div class="hb-table-wrap">
          <table class="hb-table">
            <thead><tr><th>ID</th><th>IP</th><th>客户端</th><th>过期 (UTC)</th><th style="text-align:right">操作</th></tr></thead>
            <tbody>
              ${s.sessions.map((ss) => `
                <tr>
                  <td>#${ss.id} ${ss.is_current ? '<span class="hb-badge ok">当前</span>' : ''}</td>
                  <td><code>${esc(ss.ip)}</code></td>
                  <td class="hb-muted">${esc(ss.user_agent)}</td>
                  <td class="hb-muted" style="white-space:nowrap;">${esc(ss.expires_at)}</td>
                  <td style="text-align:right;"><button class="hb-btn sm danger" ${ss.is_current ? 'disabled' : ''} data-set-act="revoke-one" data-id="${ss.id}">踢出</button></td>
                </tr>
              `).join('')}
            </tbody>
          </table>
        </div>
      </div>
    `;
    const pwCard = `
      <div class="hb-panel">
        <div class="hb-panel-head"><h3>修改管理员密码</h3><span class="hb-muted">账号：${esc(s.auth.username)}</span></div>
        <p class="hb-muted" style="margin:0 0 10px;">修改成功后将原子清除其他所有活跃会话。</p>
        <div class="hb-form-grid">
          <label class="hb-field">旧密码<input class="hb-input" type="password" data-set-bind="old_pw" value="${esc(stDraft.old_pw)}" /></label>
          <label class="hb-field">新密码（≥8位）<input class="hb-input" type="password" data-set-bind="new_pw" value="${esc(stDraft.new_pw)}" /></label>
        </div>
        <div class="hb-row" style="margin-top:12px;">
          <button class="hb-btn primary" data-set-act="change-pw">确认修改密码</button>
          <button class="hb-btn danger" data-set-act="logout">${I().logOut('', 13)} 退出登录</button>
        </div>
      </div>
    `;
    const migrateCard = `
      <div class="hb-panel">
        <div class="hb-panel-head"><h3>配置 JSON 导出 / 导入</h3></div>
        <p class="hb-muted" style="margin:0 0 10px;">不含用户、会话、日志与令牌哈希；单事务 <code>skip</code> 导入，跨机迁移可勾选含明文凭据。</p>
        <div class="hb-row" style="margin-bottom:10px;">
          <label class="hb-check"><input type="checkbox" data-set-bind-bool="include_secrets" ${stDraft.include_secrets ? 'checked' : ''} /> 包含明文凭据（include_secrets=1）</label>
          <button class="hb-btn sm" style="margin-left:auto;" data-set-act="export-json">${I().download('', 13)} 导出配置 JSON</button>
        </div>
        <label class="hb-field">
          <span class="hb-spread"><span>导入 JSON（粘贴或选择 .json 文件）</span><label class="hb-btn sm" style="cursor:pointer;">选择文件<input type="file" accept=".json,application/json" style="display:none;" data-set-file /></label></span>
          <textarea class="hb-textarea" rows="4" data-set-bind="import_text" placeholder='{"version":1,"channels":[...],"templates":[...]}'>${esc(stDraft.import_text)}</textarea>
        </label>
        <div class="hb-row" style="margin-top:10px;">
          <button class="hb-btn primary" data-set-act="import-json">${I().upload('', 13)} 导入配置（skip 模式）</button>
        </div>
        ${s.lastImportResult ? `<p class="hb-muted" style="margin:10px 0 0;">最近导入：新增渠道 ${s.lastImportResult.imported.channels} / 模板 ${s.lastImportResult.imported.templates}，跳过重复渠道 ${s.lastImportResult.skipped.channels} / 模板 ${s.lastImportResult.skipped.templates}。</p>` : ''}
      </div>
    `;
    const backupCard = `
      <div class="hb-panel">
        <div class="hb-panel-head"><h3>在线热备份</h3></div>
        <p class="hb-muted" style="margin:0 0 12px;">通过 SQLite <code>VACUUM INTO</code> 在不停机状态下流式导出一致性快照。</p>
        <button class="hb-btn" data-set-act="backup-db">${I().download('', 14)} 下载 SQLite 热备份 (.db)</button>
      </div>
    `;
    return { siteCard, maintCard, sessionsCard, pwCard, migrateCard, backupCard };
  }
  function bindSettingsEvents(root, stDraft, rerender) {
    root.querySelectorAll('[data-set-bind]').forEach((el) => {
      const k = el.getAttribute('data-set-bind');
      el.addEventListener(k === 'maint_mode' ? 'change' : 'input', () => {
        if (k === 'theme_color_hex') stDraft.theme_color = el.value;
        else stDraft[k] = el.value;
      });
    });
    root.querySelectorAll('[data-set-bind-bool]').forEach((el) => {
      el.addEventListener('change', () => { stDraft[el.getAttribute('data-set-bind-bool')] = el.checked; });
    });
    const fileInp = root.querySelector('[data-set-file]');
    if (fileInp) {
      fileInp.addEventListener('change', async () => {
        const f = fileInp.files?.[0];
        if (!f) return;
        stDraft.import_text = await f.text();
        rerender();
      });
    }
    root.querySelectorAll('[data-set-act]').forEach((el) => {
      el.addEventListener('click', () => {
        const a = el.getAttribute('data-set-act');
        if (a === 'save-site') D().saveSiteSettings(stDraft);
        else if (a === 'maint-30') { stDraft.maint_until = D().nowUtcStr(1800); rerender(); }
        else if (a === 'maint-60') { stDraft.maint_until = D().nowUtcStr(3600); rerender(); }
        else if (a === 'maint-clear') { stDraft.maint_until = ''; rerender(); }
        else if (a === 'save-maint') D().setMaintenance(stDraft.maint_mode, stDraft.maint_until);
        else if (a === 'revoke-one') D().revokeSession(el.getAttribute('data-id'));
        else if (a === 'revoke-others') D().revokeOtherSessions();
        else if (a === 'change-pw') {
          if (D().changePassword(stDraft.old_pw, stDraft.new_pw)) { stDraft.old_pw = ''; stDraft.new_pw = ''; }
        }
        else if (a === 'logout') D().logout();
        else if (a === 'export-json') D().exportConfigJson(stDraft.include_secrets);
        else if (a === 'import-json') D().importConfigJson(stDraft.import_text);
        else if (a === 'backup-db') D().downloadHotBackup();
      });
    });
  }

  // ---- 登录与首登强制改密视图 ----
  function renderLoginView(s) {
    const esc = D().escHtml;
    const isForce = s.auth.loggedIn && s.auth.mustChangePassword;
    return `
      <div class="hb-login-wrap">
        <div class="hb-login-card">
          <div class="hb-login-brand">${I().bird('', 22)} <span>${esc(s.site.title)}</span></div>
          <p class="hb-muted" style="margin:6px 0 18px;">${isForce ? '首次登录必须修改初始密码后才能使用' : esc(s.site.slogan)}</p>
          ${isForce ? `
            <div class="hb-form">
              <label class="hb-field">旧密码<input class="hb-input" type="password" data-lg="old_pw" value="initial-pass" /></label>
              <label class="hb-field">新密码（≥8位）<input class="hb-input" type="password" data-lg="new_pw" value="new-secure-pass" /></label>
              <button class="hb-btn primary" data-lg-act="force-pw">确认修改并进入管理台</button>
            </div>
          ` : `
            <div class="hb-form">
              <label class="hb-field">用户名<input class="hb-input" data-lg="username" value="${esc(s.auth.username)}" /></label>
              <label class="hb-field">密码<input class="hb-input" type="password" data-lg="password" value="demo-password" /></label>
              <label class="hb-check"><input type="checkbox" data-lg="force" /> 预览「首登强制改密」流程</label>
              <button class="hb-btn primary" data-lg-act="login">登 录</button>
            </div>
          `}
        </div>
      </div>
    `;
  }
  function bindLoginView(root) {
    const btn = root.querySelector('[data-lg-act="login"]');
    if (btn) btn.addEventListener('click', () => {
      const u = root.querySelector('[data-lg="username"]')?.value || 'admin';
      const p = root.querySelector('[data-lg="password"]')?.value || '';
      const f = Boolean(root.querySelector('[data-lg="force"]')?.checked);
      D().login(u, p, f);
    });
    const fbtn = root.querySelector('[data-lg-act="force-pw"]');
    if (fbtn) fbtn.addEventListener('click', () => {
      const o = root.querySelector('[data-lg="old_pw"]')?.value || '';
      const n = root.querySelector('[data-lg="new_pw"]')?.value || '';
      D().changePassword(o, n);
    });
  }

  function bindGlobalBanners(root, onJump) {
    root.querySelectorAll('[data-hb-act]').forEach((el) => {
      el.addEventListener('click', () => {
        const a = el.getAttribute('data-hb-act');
        if (a === 'disable-maint') D().setMaintenance('off');
        else if (a === 'dismiss-secret') D().dismissIssuedSecret();
        else if (a === 'copy-secret-token') D().copyText(D().getState().issuedSecret?.token || '', '已复制 token');
        else if (a === 'copy-secret-curl') D().copyText(D().getState().issuedSecret?.curl || '', '已复制 curl 命令');
        else if (a === 'copy-demo-curl') D().copyText(`curl -H "Authorization: Bearer <token>" -X POST http://${D().getState().site.host}/api/push -d '{"template":"Alertmanager 告警","variables":{"status":"firing"}}'`, '示例 curl 已复制');
      });
    });
    root.querySelectorAll('[data-hb-jump]').forEach((el) => {
      el.addEventListener('click', () => onJump && onJump(el.getAttribute('data-hb-jump')));
    });
  }

  window.HBForms = {
    chName, tplName, taskName,
    renderMaintBanner, renderIssuedSecret, renderOverviewCharts,
    makeChannelDraft, renderChannelForm, bindChannelForm,
    makeTemplateDraft, renderTemplateForm, bindTemplateForm,
    makeTaskDraft, buildContractSummary, renderTaskForm, bindTaskForm,
    renderTaskTest, bindTaskTest,
    makeHbDraft, renderHbForm, bindHbForm,
    renderSettingsSections, bindSettingsEvents,
    renderLoginView, bindLoginView,
    bindGlobalBanners,
  };
})();
