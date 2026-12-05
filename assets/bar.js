(() => {
  'use strict';

  const FADE_MS = 400;
  const TRAIN_TICK_MS = 1000;
  const POLL_MS = 1000;
  const SUB_RUN = 3;

  const COUNT_KEYS = ['followers', 'subs', 'viewers'];
  const LATEST_KEYS = ['follower', 'subscriber', 'cheer', 'streaker'];

  const params = new URLSearchParams(location.search);
  const barId = location.pathname.split('/').pop() || '0';
  const demoMode = params.get('demo') === '1';
  const themeOverride = params.get('theme');

  const root = document.getElementById('info-bar');

  const DEFAULT_SETTINGS = {
    theme: 'classic', colors: {}, font: null, fontSize: null, googleFonts: true, rotateSeconds: 10,
    train: { enabled: true, type: 'subscriber', seconds: 30 },
    stats: { followers: true, subs: true, viewers: false },
    latest: { follower: true, subscriber: true, cheer: true, streaker: true },
  };

  const SVG_NS = 'http://www.w3.org/2000/svg';
  const ICON_PATHS = {
    heart: 'M12 21.35l-1.45-1.32C5.4 15.36 2 12.28 2 8.5 2 5.42 4.42 3 7.5 3c1.74 0 3.41.81 4.5 2.09C13.09 3.81 14.76 3 16.5 3 19.58 3 22 5.42 22 8.5c0 3.78-3.4 6.86-8.55 11.54L12 21.35z',
    crown: 'M3 8l4.5 4L12 4l4.5 8L21 8l-2 10H5L3 8zm2 12h14v2H5v-2z',
    eye: 'M12 4.5C7 4.5 2.73 7.61 1 12c1.73 4.39 6 7.5 11 7.5s9.27-3.11 11-7.5c-1.73-4.39-6-7.5-11-7.5zM12 17c-2.76 0-5-2.24-5-5s2.24-5 5-5 5 2.24 5 5-2.24 5-5 5zm0-8c-1.66 0-3 1.34-3 3s1.34 3 3 3 3-1.34 3-3-1.34-3-3-3z',
    star: 'M12 17.27L18.18 21l-1.64-7.03L22 9.24l-7.19-.61L12 2 9.19 8.63 2 9.24l5.46 4.73L5.82 21z',
    fire: 'M12 2c.6 3.4-2.2 5-3.6 7.6C7 12 7.6 14.6 9 16c-.1-1.6.6-2.6 1.6-3.6C12 11 13 9.4 12 2zm2.6 8.2c.3 2.4-1.6 3.6-1.6 6 0 1.4.8 2.4 1.8 2.8C17 18.4 18 16 17.4 13.6c-.4-1.6-1.4-2.4-2.8-3.4zM12 22a6.5 6.5 0 0 1-6.5-6.5c0-1.6.5-3 1.4-4.3.1 2.6 1.6 4.4 3.2 5.3C9.5 14 11 11.6 12.4 10.4c0 2.6 1.9 3.5 1.9 6.1 0 2-1.1 3.5-2.3 5.5z',
  };
  const ICONS = { followers: 'heart', subs: 'crown', viewers: 'eye', follower: 'heart', subscriber: 'crown', cheer: 'star', streaker: 'fire' };
  const EMPTY = { follower: 'No Followers', subscriber: 'No Subscribers', cheer: 'No Cheers', streaker: 'No Streakers' };

  const el = (tag, className, text) => {
    const e = document.createElement(tag);
    e.className = className;
    if (text !== undefined) e.textContent = text;
    return e;
  };
  const icon = (name) => {
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('class', 'fas');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    const path = document.createElementNS(SVG_NS, 'path');
    path.setAttribute('d', ICON_PATHS[name]);
    svg.append(path);
    return svg;
  };
  const accent = (text) => el('span', 'accent', text);
  const line = (...parts) => {
    const e = el('span', 'text');
    parts.forEach((p, i) => { if (i > 0) e.append(' '); e.append(p); });
    return e;
  };
  const counted = (n, one, many) => `${n} ${n > 1 ? many : one}`;

  let settings = structuredClone(DEFAULT_SETTINGS);
  let version = null;
  let state = null;
  let shownStatus = '';
  let seenSeq = null;

  let timers = [];
  let statsEl = null, latestEl = null, trainCountEl = null, trainBarEl = null;
  let statKeys = [], latestKeys = [];
  let statPos = 0, latestPos = 0;
  let subPos = 0, subRun = 0;
  let shownStat = null, shownLatest = null;
  let trainWidth = 0;
  let trainCount = 0;

  const withOverride = (s) => (themeOverride ? { ...s, theme: themeOverride } : s);

  function cssVars(s) {
    const parts = [];
    if (s.colors.accent) parts.push(`--accent-color:${s.colors.accent}`);
    if (s.colors.background) parts.push(`--background-color:${s.colors.background}`);
    if (s.colors.text) parts.push(`--text-color:${s.colors.text}`);
    if (s.colors.textAccent) parts.push(`--text-accent-color:${s.colors.textAccent}`);
    if (s.font) parts.push(`--font:'${s.font}', sans-serif`);
    if (s.fontSize) parts.push(`--font-size:${s.fontSize}px`);
    return parts.join(';');
  }

  const statLine = (key) => line(String(state?.counts[key] ?? 0), icon(ICONS[key]));
  function latestLine(key, rotating = false) {
    const subscribers = state?.subscribers ?? [];
    if (rotating && key === 'subscriber' && subscribers.length) {
      const who = subscribers[subPos % subscribers.length];
      subPos = (subPos + 1) % subscribers.length;
      return line(who.name, accent(`Tier ${who.tier}`), icon(ICONS[key]));
    }
    const event = state?.latest[key] ?? null;
    if (!event) return line(EMPTY[key], icon(ICONS[key]));
    switch (key) {
      case 'subscriber': return line(event.name, accent(counted(event.amount ?? 1, 'Month', 'Months')), icon(ICONS[key]));
      case 'cheer': return line(event.name, accent(counted(event.amount ?? 1, 'Bit', 'Bits')), icon(ICONS[key]));
      case 'streaker': return line(event.name, accent(counted(event.amount ?? 1, 'Stream', 'Streams')), icon(ICONS[key]));
      default: return line(event.name, icon(ICONS[key]));
    }
  }

  function clearTimers() {
    timers.forEach((t) => { clearTimeout(t); clearInterval(t); });
    timers = [];
  }

  function place(slot, content) {
    slot.replaceChildren(content);
    slot.style.width = '';
    const width = slot.getBoundingClientRect().width;
    const widest = Number(slot.dataset.widest ?? 0);
    if (width > widest) slot.dataset.widest = String(width);
    else slot.style.width = `${widest}px`;
  }
  function swap(slot, content) {
    slot.classList.add('hidden');
    timers.push(window.setTimeout(() => { place(slot, content); slot.classList.remove('hidden'); }, FADE_MS));
  }

  function rotate() {
    if (!state) return;
    if (statsEl && statKeys.length) { shownStat = statKeys[statPos]; swap(statsEl, statLine(shownStat)); statPos = (statPos + 1) % statKeys.length; }
    if (latestEl && latestKeys.length) {
      shownLatest = latestKeys[latestPos];
      swap(latestEl, latestLine(shownLatest, true));
      const listed = shownLatest === 'subscriber' ? (state.subscribers?.length ?? 0) : 0;
      if (listed > 1 && ++subRun < Math.min(SUB_RUN, listed)) return;
      subRun = 0;
      latestPos = (latestPos + 1) % latestKeys.length;
    }
  }

  function drawTrain() {
    if (trainCountEl) trainCountEl.textContent = String(trainCount);
    if (trainBarEl) trainBarEl.style.width = `${trainWidth}%`;
  }
  function bumpTrain() {
    if (!settings.train.enabled) return;
    trainWidth = 100;
    trainCount++;
    drawTrain();
  }

  // A style the user picked in the source's properties arrives either as text (a local file) or as {href} (a URL, which
  // this plugin downloads); it is added to the page here.
  let themeStyle = null;
  let themeLink = null;
  function applyThemeCss() {
    const picked = settings.themeCss;
    const css = typeof picked === 'string' ? picked : '';
    const href = picked && typeof picked === 'object' && typeof picked.href === 'string' ? picked.href : '';
    if (!css) { themeStyle?.remove(); themeStyle = null; }
    else {
      if (!themeStyle) { themeStyle = document.createElement('style'); document.head.append(themeStyle); }
      if (themeStyle.textContent !== css) themeStyle.textContent = css;
    }
    if (!href) { themeLink?.remove(); themeLink = null; }
    else {
      if (!themeLink) { themeLink = document.createElement('link'); themeLink.rel = 'stylesheet'; document.head.append(themeLink); }
      if (themeLink.getAttribute('href') !== href) themeLink.setAttribute('href', href);
    }
  }

  function dress() {
    applyThemeCss();
    root.dataset.theme = settings.theme;
    root.setAttribute('style', cssVars(settings));
    ensureFonts();
  }

  const SYSTEM_FONTS = new Set([
    'system-ui', 'ui-monospace', 'ui-sans-serif', 'ui-serif', '-apple-system', 'blinkmacsystemfont', 'sans-serif', 'serif',
    'monospace', 'cursive', 'fantasy', 'segoe ui', 'roboto', 'tahoma', 'geneva', 'georgia', 'menlo', 'consolas',
    'courier new', 'arial narrow', 'arial', 'helvetica', 'verdana', 'ms sans serif', 'times new roman',
  ]);
  const fontsAsked = new Set();

  function fontNames() {
    const stack = getComputedStyle(root).getPropertyValue('--font');
    return stack.split(',')
      .map((name) => name.trim().replace(/^['"]|['"]$/g, ''))
      .filter((name) => name && /^[A-Za-z0-9 ]{1,40}$/.test(name) && !SYSTEM_FONTS.has(name.toLowerCase()));
  }

  function reloadFontCss() {
    return new Promise((resolve) => {
      const old = document.querySelector('link[data-fonts]');
      const next = document.createElement('link');
      next.rel = 'stylesheet';
      next.dataset.fonts = '1';
      next.href = `/fonts.css?v=${Date.now()}`;
      next.onload = () => { old?.remove(); resolve(); };
      next.onerror = () => { next.remove(); resolve(); };
      document.head.append(next);
    });
  }

  async function fetchFont(name) {
    for (let tries = 0; tries < 90; tries++) {
      try {
        const res = await fetch(`/api/font?family=${encodeURIComponent(name)}`, { cache: 'no-store', signal: AbortSignal.timeout(5000) });
        const answer = await res.json();
        if (answer.status === 'ready') {
          await reloadFontCss();
          try { await Promise.race([document.fonts.load(`1em "${name}"`), new Promise((r) => setTimeout(r, 3000))]); } catch { }
          if (state && fontNames().includes(name)) mount();
          return;
        }
        if (answer.status === 'failed') return;
      } catch { }
      await new Promise((r) => setTimeout(r, 1000));
    }
  }

  function ensureFonts() {
    if (!settings.googleFonts) return;
    for (const name of fontNames()) {
      if (fontsAsked.has(name)) continue;
      fontsAsked.add(name);
      void fetchFont(name);
    }
  }

  function mount() {
    clearTimers();
    dress();

    statKeys = COUNT_KEYS.filter((k) => settings.stats[k]);
    latestKeys = LATEST_KEYS.filter((k) => settings.latest[k]);
    statPos = latestPos = 0;
    subPos = subRun = 0;
    shownStat = shownLatest = null;

    statsEl = statKeys.length ? el('div', 'stats-container component fade') : null;
    latestEl = latestKeys.length ? el('div', 'latest-container component fade') : null;
    const trainBox = settings.train.enabled ? el('div', 'train-container component') : null;
    trainCountEl = trainBox ? el('span', 'text train', String(trainCount)) : null;
    if (trainBox && trainCountEl) trainBox.append(trainCountEl);
    trainBarEl = settings.train.enabled ? el('div', 'train-bar') : null;

    const main = el('div', 'main-container');
    const slots = [statsEl, latestEl, trainBox].filter((s) => s !== null);
    slots.forEach((slot, i) => { if (i > 0) main.append(el('div', 'spacer')); main.append(slot); });
    root.replaceChildren(main, ...(trainBarEl ? [trainBarEl] : []));

    if (settings.train.enabled) {
      timers.push(window.setInterval(() => {
        trainWidth -= (TRAIN_TICK_MS / (settings.train.seconds * 1000)) * 100;
        if (trainWidth <= 0) { trainWidth = 0; trainCount = 0; }
        drawTrain();
      }, TRAIN_TICK_MS));
    }
    drawTrain();

    if (state) {
      rotate();
      timers.push(window.setInterval(rotate, settings.rotateSeconds * 1000));
    }
  }

  function showStatus(status) {
    clearTimers();
    dress();
    statsEl = latestEl = trainCountEl = trainBarEl = null;
    const slot = el('div', 'latest-container component');
    slot.append(line(status.label, accent(status.value)));
    const main = el('div', 'main-container');
    main.append(slot);
    root.replaceChildren(main);
  }

  // Only a higher event number counts as new, so a stale answer can never run the train twice.
  function receive(next) {
    const trainKey = settings.train.type === 'follower' ? 'follower' : 'subscriber';
    const seq = next.latest[trainKey]?.seq ?? 0;
    if (seenSeq !== null && seq > seenSeq) bumpTrain();
    seenSeq = Math.max(seenSeq ?? 0, seq);

    const previous = state;
    state = next;
    if (!previous) {
      mount();
      return;
    }
    if (statsEl && shownStat && previous.counts[shownStat] !== next.counts[shownStat]) place(statsEl, statLine(shownStat));
    const fresh = latestKeys.filter((k) => (next.latest[k]?.seq ?? 0) > (previous.latest[k]?.seq ?? 0));
    if (latestEl && fresh.length) {
      shownLatest = fresh[fresh.length - 1];
      subRun = 0;
      swap(latestEl, latestLine(shownLatest));
      latestPos = (latestKeys.indexOf(shownLatest) + 1) % latestKeys.length;
    } else if (latestEl && shownLatest && JSON.stringify(previous.latest[shownLatest]) !== JSON.stringify(next.latest[shownLatest])) {
      place(latestEl, latestLine(shownLatest));
    }
  }

  function handle(data) {
    const changed = data.v !== version;
    if (changed) { version = data.v; settings = withOverride(data.settings); }
    const next = { counts: data.counts, latest: data.latest, subscribers: data.subscribers ?? [] };

    if (data.status) {
      const key = `${data.status.label}|${data.status.value}`;
      if (key !== shownStatus || changed) { shownStatus = key; showStatus(data.status); }
      state = null;
      seenSeq = null;
      return;
    }
    if (shownStatus) { shownStatus = ''; state = null; seenSeq = null; }

    if (changed && state) {
      state = next;
      mount();
      return;
    }
    receive(next);
  }

  async function poll() {
    try {
      const res = await fetch(`/api/bar/${encodeURIComponent(barId)}/state`, { cache: 'no-store', signal: AbortSignal.timeout(5000) });
      if (res.ok) handle(await res.json());
    } catch { }
    setTimeout(poll, POLL_MS);
  }

  const demoState = () => ({
    counts: { followers: 1284, subs: 86, viewers: 42 },
    subscribers: [{ name: 'Relfy10', tier: 3 }, { name: 'NekoFan', tier: 2 }, { name: 'SogFan', tier: 1 }, { name: 'SomeoneNice', tier: 1 }],
    latest: {
      follower: { name: 'NekoFan', seq: 1 },
      subscriber: { name: 'Relfy10', amount: 12, seq: 1 },
      cheer: { name: 'SomeoneNice', amount: 500, seq: 1 },
      streaker: { name: 'SogFan', amount: 31, seq: 1 },
    },
  });

  function startDemo() {
    settings = withOverride(structuredClone(DEFAULT_SETTINGS));
    settings.rotateSeconds = 4;
    receive(demoState());
    window.setInterval(() => {
      const next = structuredClone(state);
      next.latest.subscriber = { name: 'TestViewer', amount: 3, seq: (state.latest.subscriber?.seq ?? 0) + 1 };
      next.counts.subs++;
      receive(next);
    }, 12000);
  }

  if (demoMode) startDemo();
  else { dress(); void poll(); }
})();