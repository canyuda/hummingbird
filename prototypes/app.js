/* 蜂鸟 UI 原型调度器：URL 参数同步 + 底部悬浮切换条 + 场景切换 + 设计理念浮层 */
(function () {
  'use strict';

  const ORDER = ['a', 'b', 'c', 'd'];
  let currentKey = 'a';
  let collapsed = false;
  let infoOpen = false;
  let toastTimer = null;

  function readVariantFromUrl() {
    try {
      const sp = new URLSearchParams(window.location.search);
      const q = (sp.get('variant') || '').toLowerCase();
      if (ORDER.includes(q)) return q;
    } catch {}
    try {
      const m = (window.location.hash || '').match(/variant=([a-d])/i);
      if (m && ORDER.includes(m[1].toLowerCase())) return m[1].toLowerCase();
    } catch {}
    return 'a';
  }

  function writeVariantToUrl(key) {
    try {
      const url = new URL(window.location.href);
      url.searchParams.set('variant', key);
      window.history.replaceState(null, '', url.toString());
    } catch {
      try {
        window.location.hash = 'variant=' + key;
      } catch {}
    }
  }

  function showToast(msg, tone) {
    const el = document.getElementById('proto-toast');
    if (!el) return;
    el.textContent = msg;
    el.className = tone || 'info';
    el.hidden = false;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      el.hidden = true;
    }, 3000);
  }

  function mountVariant(key) {
    const stage = document.getElementById('proto-stage');
    if (!stage) return;
    const prev = window.HBVariants[currentKey];
    if (prev && prev.unmount && currentKey !== key) prev.unmount();
    currentKey = ORDER.includes(key) ? key : 'a';
    const next = window.HBVariants[currentKey];
    document.title = `蜂鸟原型 · ${currentKey.toUpperCase()} ${next.name}`;
    next.mount(stage);
    renderSwitcher();
    renderInfo();
  }

  function switchTo(key) {
    writeVariantToUrl(key);
    mountVariant(key);
  }

  function cycle(delta) {
    const idx = ORDER.indexOf(currentKey);
    const nextIdx = (idx + delta + ORDER.length) % ORDER.length;
    switchTo(ORDER[nextIdx]);
  }

  function renderInfo() {
    const card = document.getElementById('proto-info-card');
    if (!card) return;
    const v = window.HBVariants[currentKey];
    card.hidden = !infoOpen;
    if (!infoOpen) return;
    card.innerHTML = `
      <h3>
        <span>方案 ${currentKey.toUpperCase()} · ${v.name}</span>
        <button class="sw-btn" id="sw-info-close" style="color:#c7ced9;background:transparent;border:1px solid rgba(255,255,255,.2);border-radius:6px;padding:2px 8px;cursor:pointer;">关闭</button>
      </h3>
      <p>${v.summary}</p>
      <p class="sw-hint">快捷键：← / → 循环切换 4 款风格。所有操作纯内存模拟，零后端依赖，不改动生产 web/ 与 crates/。</p>
    `;
    const btn = document.getElementById('sw-info-close');
    if (btn) btn.addEventListener('click', () => { infoOpen = false; renderInfo(); });
  }

  function renderSwitcher() {
    const bar = document.getElementById('proto-switcher');
    if (!bar) return;
    const icons = window.HBIcons;
    const state = window.HBProto.getState();

    if (collapsed) {
      bar.className = 'collapsed';
      bar.innerHTML = `
        <button class="sw-btn active" id="sw-expand">原型 ${currentKey.toUpperCase()} · 展开</button>
      `;
      document.getElementById('sw-expand').addEventListener('click', () => {
        collapsed = false;
        renderSwitcher();
      });
      return;
    }

    bar.className = '';
    const shortLabels = { a: 'A抽屉', b: 'B硬件', c: 'C画册', d: 'D矩阵' };
    const fullLabels = { a: 'A 右抽屉流', b: 'B 硬件电传', c: 'C 瑞士画册', d: 'D 双屏矩阵' };

    bar.innerHTML = `
      <button class="sw-btn sw-arrow" id="sw-prev" title="上一款 (←)" aria-label="上一款原型">${icons.chevronLeft('', 14)}</button>
      ${ORDER.map((k) => `
        <button class="sw-btn ${currentKey === k ? 'active' : ''}" data-sw="${k}" aria-pressed="${currentKey === k}">
          <span class="sw-label-full">${fullLabels[k]}</span>
          <span class="sw-label-short">${shortLabels[k]}</span>
        </button>
      `).join('')}
      <button class="sw-btn sw-arrow" id="sw-next" title="下一款 (→)" aria-label="下一款原型">${icons.chevronRight('', 14)}</button>
      <span class="sw-sep"></span>
      <select class="sw-select" id="sw-scenario" aria-label="切换演练场景">
        <option value="normal" ${state.scenario === 'normal' ? 'selected' : ''}>日常态</option>
        <option value="failover" ${state.scenario === 'failover' ? 'selected' : ''}>主渠故障</option>
        <option value="maintenance" ${state.scenario === 'maintenance' ? 'selected' : ''}>维护冻结</option>
      </select>
      <button class="sw-btn" id="sw-info" title="查看设计理念" aria-label="查看设计理念">${icons.info('', 14)}</button>
      <button class="sw-btn" id="sw-min" title="收起切换条" aria-label="收起切换条">${icons.close('', 13)}</button>
    `;

    document.getElementById('sw-prev').addEventListener('click', () => cycle(-1));
    document.getElementById('sw-next').addEventListener('click', () => cycle(1));
    bar.querySelectorAll('[data-sw]').forEach((btn) => {
      btn.addEventListener('click', () => switchTo(btn.getAttribute('data-sw')));
    });
    document.getElementById('sw-scenario').addEventListener('change', (e) => {
      window.HBProto.applyScenario(e.target.value);
    });
    document.getElementById('sw-info').addEventListener('click', () => {
      infoOpen = !infoOpen;
      renderInfo();
    });
    document.getElementById('sw-min').addEventListener('click', () => {
      collapsed = true;
      infoOpen = false;
      renderSwitcher();
      renderInfo();
    });
  }

  window.addEventListener('DOMContentLoaded', () => {
    window.HBProto.onToast(showToast);
    window.HBProto.subscribe(() => {
      const stage = document.getElementById('proto-stage');
      if (stage && window.HBVariants[currentKey]) {
        window.HBVariants[currentKey].mount(stage);
      }
      renderSwitcher();
    });

    window.addEventListener('keydown', (e) => {
      const tag = (document.activeElement?.tagName || '').toLowerCase();
      if (tag === 'input' || tag === 'textarea' || tag === 'select' || document.activeElement?.isContentEditable) return;
      if (e.key === 'ArrowLeft') { e.preventDefault(); cycle(-1); }
      else if (e.key === 'ArrowRight') { e.preventDefault(); cycle(1); }
    });

    window.addEventListener('resize', () => {
      if (!collapsed) renderSwitcher();
    });

    currentKey = readVariantFromUrl();
    mountVariant(currentKey);
  });
})();
