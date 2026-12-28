/* 蜂鸟原型 · 完整单色线性 SVG 图标库（1.6px 描边，继承 currentColor，严禁 Emoji） */
(function () {
  'use strict';

  const make = (body, cls, size, strokeWidth) => {
    const s = size || 16;
    const sw = strokeWidth || 1.6;
    const c = cls ? ` class="${cls}"` : '';
    return `<svg${c} width="${s}" height="${s}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="${sw}" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${body}</svg>`;
  };

  window.HBIcons = {
    bird: (cls = '', size = 18) =>
      make(
        '<path d="M21 5l-5.5 3.5L11 5 6.5 9.5 3 8l2 5.5 3 2.5L4.5 20l6-3.5L15 15l3.5-5L21 5z"/><circle cx="15.5" cy="9.5" r="0.8" fill="currentColor" stroke="none"/>',
        cls, size, 1.55
      ),
    overview: (cls = '', size = 16) =>
      make('<rect x="3" y="3" width="7" height="7" rx="1"/><rect x="14" y="3" width="7" height="7" rx="1"/><rect x="14" y="14" width="7" height="7" rx="1"/><rect x="3" y="14" width="7" height="7" rx="1"/>', cls, size),
    channels: (cls = '', size = 16) =>
      make('<path d="M4.9 19.1C1 15.2 1 8.8 4.9 4.9"/><path d="M7.8 16.2c-2.3-2.3-2.3-6.1 0-8.5"/><circle cx="12" cy="12" r="2"/><path d="M16.2 7.8c2.3 2.3 2.3 6.1 0 8.5"/><path d="M19.1 4.9c3.9 3.9 3.9 10.3 0 14.2"/>', cls, size),
    templates: (cls = '', size = 16) =>
      make('<path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z"/><polyline points="14 2 14 8 20 8"/><line x1="8" y1="13" x2="16" y2="13"/><line x1="8" y1="17" x2="13" y2="17"/>', cls, size),
    tasks: (cls = '', size = 16) =>
      make('<circle cx="5" cy="12" r="2.5"/><circle cx="19" cy="6" r="2.5"/><circle cx="19" cy="18" r="2.5"/><path d="M7.5 11.2L16.5 6.8"/><path d="M7.5 12.8L16.5 17.2"/>', cls, size),
    heartbeat: (cls = '', size = 16) =>
      make('<polyline points="22 12 18 12 15 21 9 3 6 12 2 12"/>', cls, size),
    queue: (cls = '', size = 16) =>
      make('<circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/>', cls, size),
    logs: (cls = '', size = 16) =>
      make('<line x1="8" y1="6" x2="21" y2="6"/><line x1="8" y1="12" x2="21" y2="12"/><line x1="8" y1="18" x2="21" y2="18"/><line x1="3" y1="6" x2="3.01" y2="6"/><line x1="3" y1="12" x2="3.01" y2="12"/><line x1="3" y1="18" x2="3.01" y2="18"/>', cls, size),
    settings: (cls = '', size = 16) =>
      make('<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.65 1.65 0 0 0 .33 1.82l.06.06a2 2 0 1 1-2.83 2.83l-.06-.06a1.65 1.65 0 0 0-1.82-.33 1.65 1.65 0 0 0-1 1.51V21a2 2 0 1 1-4 0v-.09A1.65 1.65 0 0 0 9 19.4a1.65 1.65 0 0 0-1.82.33l-.06.06a2 2 0 1 1-2.83-2.83l.06-.06a1.65 1.65 0 0 0 .33-1.82 1.65 1.65 0 0 0-1.51-1H3a2 2 0 1 1 0-4h.09A1.65 1.65 0 0 0 4.6 9a1.65 1.65 0 0 0-.33-1.82l-.06-.06a2 2 0 1 1 2.83-2.83l.06.06a1.65 1.65 0 0 0 1.82.33H9a1.65 1.65 0 0 0 1-1.51V3a2 2 0 1 1 4 0v.09a1.65 1.65 0 0 0 1 1.51 1.65 1.65 0 0 0 1.82-.33l.06-.06a2 2 0 1 1 2.83 2.83l-.06.06a1.65 1.65 0 0 0-.33 1.82V9a1.65 1.65 0 0 0 1.51 1H21a2 2 0 1 1 0 4h-.09a1.65 1.65 0 0 0-1.51 1z"/>', cls, size),
    plus: (cls = '', size = 16) =>
      make('<line x1="12" y1="5" x2="12" y2="19"/><line x1="5" y1="12" x2="19" y2="12"/>', cls, size, 1.8),
    edit: (cls = '', size = 16) =>
      make('<path d="M11 4H4a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h14a2 2 0 0 0 2-2v-7"/><path d="M18.5 2.5a2.12 2.12 0 0 1 3 3L12 15l-4 1 1-4 9.5-9.5z"/>', cls, size),
    trash: (cls = '', size = 16) =>
      make('<polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/><path d="M10 11v6M14 11v6"/><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/>', cls, size),
    play: (cls = '', size = 16) =>
      make('<polygon points="6 4 20 12 6 20 6 4"/>', cls, size),
    refresh: (cls = '', size = 16) =>
      make('<path d="M3 12a9 9 0 0 1 15.4-6.4L21 8"/><path d="M21 3v5h-5"/><path d="M21 12a9 9 0 0 1-15.4 6.4L3 16"/><path d="M3 21v-5h5"/>', cls, size),
    copy: (cls = '', size = 16) =>
      make('<rect x="9" y="9" width="13" height="13" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>', cls, size),
    key: (cls = '', size = 16) =>
      make('<circle cx="7.5" cy="15.5" r="4.5"/><path d="M21 2l-9.6 9.6"/><path d="M15.5 7.5l3 3L22 7l-3-3"/>', cls, size),
    download: (cls = '', size = 16) =>
      make('<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="7 10 12 15 17 10"/><line x1="12" y1="15" x2="12" y2="3"/>', cls, size),
    upload: (cls = '', size = 16) =>
      make('<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><polyline points="17 8 12 3 7 8"/><line x1="12" y1="3" x2="12" y2="15"/>', cls, size),
    logOut: (cls = '', size = 16) =>
      make('<path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4"/><polyline points="16 17 21 12 16 7"/><line x1="21" y1="12" x2="9" y2="12"/>', cls, size),
    lock: (cls = '', size = 16) =>
      make('<rect x="3" y="11" width="18" height="11" rx="2"/><path d="M7 11V7a5 5 0 0 1 10 0v4"/>', cls, size),
    search: (cls = '', size = 16) =>
      make('<circle cx="11" cy="11" r="7"/><line x1="20" y1="20" x2="16.2" y2="16.2"/>', cls, size),
    check: (cls = '', size = 16) =>
      make('<path d="M20 6L9 17l-5-5"/>', cls, size, 1.8),
    alert: (cls = '', size = 16) =>
      make('<path d="M10.3 3.9L1.8 18a2 2 0 0 0 1.7 3h17a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0z"/><path d="M12 9v4"/><path d="M12 17h.01"/>', cls, size),
    close: (cls = '', size = 16) =>
      make('<line x1="18" y1="6" x2="6" y2="18"/><line x1="6" y1="6" x2="18" y2="18"/>', cls, size, 1.8),
    chevronLeft: (cls = '', size = 16) =>
      make('<polyline points="15 18 9 12 15 6"/>', cls, size, 1.8),
    chevronRight: (cls = '', size = 16) =>
      make('<polyline points="9 18 15 12 9 6"/>', cls, size, 1.8),
    chevronDown: (cls = '', size = 16) =>
      make('<polyline points="6 9 12 15 18 9"/>', cls, size, 1.8),
    chevronUp: (cls = '', size = 16) =>
      make('<polyline points="18 15 12 9 6 15"/>', cls, size, 1.8),
    info: (cls = '', size = 16) =>
      make('<circle cx="12" cy="12" r="9"/><line x1="12" y1="16" x2="12" y2="12"/><line x1="12" y1="8" x2="12.01" y2="8"/>', cls, size),
    shield: (cls = '', size = 16) =>
      make('<path d="M12 22s8-4 8-10V5l-8-3-8 3v7c0 6 8 10 8 10z"/>', cls, size),
    zap: (cls = '', size = 16) =>
      make('<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/>', cls, size),
    menu: (cls = '', size = 16) =>
      make('<line x1="3" y1="6" x2="21" y2="6"/><line x1="3" y1="12" x2="21" y2="12"/><line x1="3" y1="18" x2="21" y2="18"/>', cls, size),
    arrowLeft: (cls = '', size = 16) =>
      make('<line x1="19" y1="12" x2="5" y2="12"/><polyline points="12 19 5 12 12 5"/>', cls, size),
  };
})();
