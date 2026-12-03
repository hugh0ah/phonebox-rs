(() => {
  'use strict';

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const isNum = (v) => typeof v === 'number' && isFinite(v);
  const clamp = (v, min, max) => Math.max(min, Math.min(max, v));
  const clone = (v) => (typeof structuredClone === 'function' ? structuredClone(v) : JSON.parse(JSON.stringify(v)));

  const state = {
    view: 'command',
    connected: false,
    lastFrame: 0,
    data: null,
    pc: {},
    media: {},
    audio: {},
    history: { cpu: [], gpu: [], ram: [], down: [], up: [] },
    lastSeq: null,
    mediaBase: { pos: 0, at: performance.now(), playing: false, dur: 0, key: '' },
    lyricsKey: '',
    lyrics: null,
    lyricsAuto: true,
    lyricsUserScrollAt: 0,
    lyricsActive: -1,
    work: null,
    limits: null,
    services: null,
    workLoading: false,
    config: null,
    configDraft: null,
    configVersion: '',
    configDirty: false,
    spotify: null,
    queue: [],
    playlists: [],
    spotifyLoading: false,
    lastConfigLoad: 0,
    lastWorkLoad: 0,
    lastSpotifyLoad: 0,
    volumeTimer: null,
    frameCount: 0,
    lastFpsAt: performance.now(),
    es: null,
    profiles: [],
    profilesVersion: '',
    profilesLoading: false,
    activeProfile: '',
    processes: [],
    processesLoading: false,
    lastProcLoad: 0,
    procTimer: null,
    agentQuery: '',
    agentFilter: 'all',
    paletteActions: [],
    paletteIndex: -1,
    paletteOpen: false,
  };

  const VIEW_META = {
    command: ['Centro de Mando', 'Todo tu PC, en una sola mirada.'],
    agents: ['Agentes IA & Límites', 'Sesiones, orquestación y cuotas de contexto en vivo.'],
    music: ['Música & Spotify', 'Control total del reproductor y letras sincronizadas.'],
    control: ['Control Deck', 'Atajos del sistema y configuración completa.'],
    system: ['Sistema', 'Perfiles, energía, procesos y lanzador de IA.'],
    settings: ['Ajustes', 'Agente, red local, Spotify y dispositivos.'],
  };

  const SERVICE_COLORS = {
    opencode: '#8b9cff',
    claude: '#fbbf24',
    codex: '#4ade80',
    gemini: '#6ee7f9',
    antigravity: '#c084fc',
    ollama: '#f472b6',
    llamacpp: '#94a3b8',
  };

  const TOOL_NAMES = {
    opencode: 'OpenCode',
    claude: 'Claude Code',
    codex: 'Codex',
    gemini: 'Gemini CLI',
    antigravity: 'Antigravity',
    agy: 'Antigravity',
    ollama: 'Ollama',
    llamacpp: 'llama.cpp',
  };

  const LAUNCH_DIR_KEY = 'phonebox.launchDir';

  const DEFAULT_PROFILES = [
    { id: 'gaming', name: 'Gaming', icon: '🎮', description: 'Máximo rendimiento, volumen alto y plan de energía agresivo.', volume: 85, plan: 'high', silent: false },
    { id: 'studio', name: 'Estudio / Código', icon: '💻', description: 'Equilibrio entre rendimiento, memoria y notificaciones.', volume: 55, plan: 'balanced', silent: false },
    { id: 'night', name: 'Noche / Silencio', icon: '🌙', description: 'Bajo consumo, volumen contenido y notificaciones en silencio.', volume: 20, plan: 'saver', silent: true },
  ];

  // ---------------------------------------------------------------- helpers
  function fmt(n, digits = 0) {
    if (!isNum(n)) return '—';
    return n.toLocaleString('es-ES', { minimumFractionDigits: digits, maximumFractionDigits: digits });
  }
  function pct(n) {
    if (!isNum(n)) return '—';
    return `${Math.round(n)}%`;
  }
  function gb(n) {
    if (!isNum(n)) return '—';
    return `${n.toFixed(n >= 10 ? 1 : 2)} GB`;
  }
  function tokens(n) {
    if (!isNum(n) || n <= 0) return '0';
    if (n >= 1e9) return `${(n / 1e9).toFixed(2)}B`;
    if (n >= 1e6) return `${(n / 1e6).toFixed(n >= 1e7 ? 1 : 2)}M`;
    if (n >= 1e3) return `${(n / 1e3).toFixed(n >= 1e4 ? 0 : 1)}k`;
    return String(Math.round(n));
  }
  function rate(bps) {
    if (!isNum(bps) || bps <= 0) return '0 KB/s';
    if (bps >= 1024 * 1024) return `${(bps / (1024 * 1024)).toFixed(1)} MB/s`;
    return `${Math.round(bps / 1024)} KB/s`;
  }
  function msToClock(ms) {
    if (!isNum(ms) || ms < 0) return '0:00';
    const total = Math.floor(ms / 1000);
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}` : `${m}:${String(s).padStart(2, '0')}`;
  }
  function uptime(sec) {
    if (!isNum(sec) || sec <= 0) return '—';
    const d = Math.floor(sec / 86400);
    const h = Math.floor((sec % 86400) / 3600);
    const m = Math.floor((sec % 3600) / 60);
    return d > 0 ? `${d}d ${h}h` : h > 0 ? `${h}h ${m}m` : `${m}m`;
  }
  function ago(ms) {
    if (!isNum(ms) || ms <= 0) return '—';
    const delta = Math.max(0, Date.now() - ms);
    if (delta < 60_000) return 'ahora';
    if (delta < 3_600_000) return `hace ${Math.floor(delta / 60_000)} min`;
    if (delta < 86_400_000) return `hace ${Math.floor(delta / 3_600_000)} h`;
    return `hace ${Math.floor(delta / 86_400_000)} d`;
  }
  function esc(value) {
    return String(value ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  }
  function initials(name) {
    const clean = String(name || '?').replace(/[^A-Za-z0-9]+/g, ' ').trim();
    return (clean.split(/\s+/).filter(Boolean).slice(0, 2).map((w) => w[0]).join('') || '?').toUpperCase();
  }
  function toolLabel(tool) {
    return TOOL_NAMES[String(tool || '').toLowerCase()] || tool || 'IA';
  }
  function statusLabel(status) {
    return { working: 'Trabajando', done: 'Terminado', error: 'Error', idle: 'En espera' }[status] || status || 'Desconocido';
  }
  function barClass(remaining) {
    if (!isNum(remaining)) return 'dashed';
    if (remaining <= 15) return 'red';
    if (remaining <= 35) return 'amber';
    return 'green';
  }
  function truncate(value, max) {
    const text = String(value ?? '');
    return text.length > max ? `${text.slice(0, max - 1)}…` : text;
  }
  function normalizeText(value) {
    return String(value ?? '')
      .normalize('NFD')
      .replace(/[\u0300-\u036f]/g, '')
      .toLowerCase();
  }

  async function api(path, options = {}) {
    const opts = { ...options, headers: { ...(options.headers || {}) } };
    if (options.body !== undefined && !(options.body instanceof FormData)) {
      opts.headers['Content-Type'] = 'application/json';
      opts.body = typeof options.body === 'string' ? options.body : JSON.stringify(options.body);
    }
    const res = await fetch(path, opts);
    const text = await res.text();
    let body = null;
    try { body = text ? JSON.parse(text) : null; } catch { body = text; }
    if (!res.ok) {
      const error = new Error((body && body.error) || `${res.status} ${res.statusText}`);
      error.status = res.status;
      error.body = body;
      throw error;
    }
    return { body, headers: res.headers, status: res.status };
  }

  function toast(message, kind = 'info', timeout = 4200) {
    const wrap = $('#toasts');
    if (!wrap) return;
    const node = document.createElement('div');
    node.className = `toast ${kind}`;
    node.innerHTML = `<span class="t-dot"></span><span>${esc(message)}</span>`;
    wrap.appendChild(node);
    setTimeout(() => {
      node.style.opacity = '0';
      node.style.transform = 'translateY(6px)';
      node.style.transition = '.22s';
      setTimeout(() => node.remove(), 240);
    }, timeout);
  }

  // ---------------------------------------------------------------- state
  function setConnection(online, note) {
    state.connected = online;
    const dot = $('#conn-dot');
    dot.classList.toggle('on', online);
    dot.classList.toggle('warn', !online);
    $('#conn-label').textContent = online ? 'Agente en vivo' : 'Reconectando…';
    $('#conn-sub').textContent = note || (online ? 'SSE · 1 s' : 'sin conexión');
  }

  function applyState(data) {
    if (!data || typeof data !== 'object') return;
    state.data = data;
    state.lastFrame = Date.now();
    state.pc = data.pc || {};
    state.media = data.media || {};
    state.audio = data.audio || {};
    const now = performance.now();
    const key = `${state.media.title || ''}|${state.media.artist || ''}`;
    if (key !== state.mediaBase.key || Math.abs((state.media.posMs || 0) - currentPosition()) > 2500) {
      state.mediaBase = {
        pos: Number(state.media.posMs) || 0,
        at: now,
        playing: !!state.media.playing,
        dur: Number(state.media.durMs) || 0,
        key,
      };
    } else {
      state.mediaBase.pos = Number(state.media.posMs) || 0;
      state.mediaBase.at = now;
      state.mediaBase.playing = !!state.media.playing;
      state.mediaBase.dur = Number(state.media.durMs) || 0;
    }
    setConnection(true, `SSE · ${Math.max(0, Date.now() - (data.ts || Date.now()))} ms`);
    $('#hostline').textContent = `${data.host || 'PC'} · ${data.os || ''}`;
    if (data.host) $('#hero-host').textContent = data.host;
    pushHistory(state.pc);
    updateCommand();
    updateMediaUI();
    updateAudioUI();
    if (state.view === 'music') maybeLoadLyrics();
    updateLyricsActive();
  }

  async function pollState() {
    try {
      const { body } = await api('/api/state');
      applyState(body);
    } catch (error) {
      if (Date.now() - state.lastFrame > 6000) setConnection(false, 'sin conexión');
    }
  }

  function pushHistory(pc) {
    if (!pc || !isNum(pc.seq)) return;
    if (state.lastSeq === pc.seq) return;
    state.lastSeq = pc.seq;
    const gpu = (pc.gpus && pc.gpus[0]) || pc.gpu || {};
    const push = (arr, value) => {
      if (!isNum(value)) return;
      arr.push(value);
      while (arr.length > 60) arr.shift();
    };
    push(state.history.cpu, Number(pc.cpu) || 0);
    push(state.history.gpu, Number(gpu.util) || 0);
    push(state.history.ram, pc.ramTotalGb > 0 ? (pc.ramUsedGb / pc.ramTotalGb) * 100 : 0);
    push(state.history.down, Number(pc.netDownBps) || 0);
    push(state.history.up, Number(pc.netUpBps) || 0);
    drawChart();
    drawSpark('#spark-cpu', state.history.cpu, '#8b9cff', 100);
    drawSpark('#spark-gpu', state.history.gpu, '#6ee7f9', 100);
    drawSpark('#spark-ram', state.history.ram, '#c084fc', 100);
    const netMax = Math.max(1024 * 1024, ...state.history.down, ...state.history.up);
    drawSpark('#spark-net', state.history.down, '#4ade80', netMax);
  }

  // ---------------------------------------------------------------- charts
  function drawSpark(selector, values, color, maxValue) {
    const host = $(selector);
    if (!host) return;
    const uid = selector.replace(/[^a-z0-9]/gi, '');
    if (!values || values.length < 2) {
      host.innerHTML = `<svg viewBox="0 0 100 40" preserveAspectRatio="none">
        <defs><linearGradient id="spark-${uid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${color}" stop-opacity=".22"/><stop offset="1" stop-color="${color}" stop-opacity="0"/></linearGradient></defs>
        <path d="M0 38 H100" stroke="rgba(255,255,255,.055)" stroke-width="1" fill="none"/>
      </svg>`;
      return;
    }
    const max = Math.max(1, maxValue || Math.max(...values));
    const step = 100 / Math.max(1, values.length - 1);
    const points = values.map((v, i) => `${(i * step).toFixed(2)},${(38 - clamp(v / max, 0, 1) * 34).toFixed(2)}`);
    const grid = [0, 1, 2, 3, 4].map((i) => {
      const y = 4 + (34 * i) / 4;
      return `<line x1="0" y1="${y.toFixed(2)}" x2="100" y2="${y.toFixed(2)}" stroke="rgba(255,255,255,.045)" stroke-width="1" vector-effect="non-scaling-stroke"/>`;
    }).join('');
    host.innerHTML = `<svg viewBox="0 0 100 40" preserveAspectRatio="none">
      <defs><linearGradient id="spark-${uid}" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="${color}" stop-opacity=".28"/><stop offset="1" stop-color="${color}" stop-opacity="0"/></linearGradient></defs>
      ${grid}
      <path d="M0,38 ${points.map((p) => `L${p}`).join(' ')} L100,38 Z" fill="url(#spark-${uid})"></path>
      <path d="M0,38 ${points.map((p) => `L${p}`).join(' ')}" fill="none" stroke="${color}" stroke-width="1.8" vector-effect="non-scaling-stroke" stroke-linecap="round" stroke-linejoin="round"></path>
    </svg>`;
  }

  function drawChart() {
    const canvas = $('#chart-main');
    if (!canvas) return;
    const rect = canvas.getBoundingClientRect();
    if (!rect.width || !rect.height) return;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    canvas.width = Math.round(rect.width * dpr);
    canvas.height = Math.round(rect.height * dpr);
    const ctx = canvas.getContext('2d');
    ctx.scale(dpr, dpr);
    const w = rect.width;
    const h = rect.height;
    ctx.clearRect(0, 0, w, h);
    ctx.strokeStyle = 'rgba(255,255,255,.055)';
    ctx.lineWidth = 1;
    for (let i = 0; i <= 4; i += 1) {
      const y = 8 + (h - 18) * (i / 4);
      ctx.beginPath();
      ctx.moveTo(0, y);
      ctx.lineTo(w, y);
      ctx.stroke();
    }
    const drawSeries = (values, color) => {
      if (!values.length) return;
      const step = w / Math.max(1, values.length - 1);
      const points = values.map((v, i) => [i * step, 8 + (h - 18) * (1 - clamp(v, 0, 100) / 100)]);
      const gradient = ctx.createLinearGradient(0, 0, 0, h);
      gradient.addColorStop(0, `${color}44`);
      gradient.addColorStop(1, `${color}00`);
      ctx.beginPath();
      points.forEach(([x, y], i) => (i === 0 ? ctx.moveTo(x, y) : ctx.lineTo(x, y)));
      ctx.lineTo(w, h - 10);
      ctx.lineTo(0, h - 10);
      ctx.closePath();
      ctx.fillStyle = gradient;
      ctx.fill();
      ctx.beginPath();
      points.forEach(([x, y], i) => (i === 0 ? ctx.moveTo(x, y) : ctx.lineTo(x, y)));
      ctx.strokeStyle = color;
      ctx.lineWidth = 2;
      ctx.lineJoin = 'round';
      ctx.lineCap = 'round';
      ctx.stroke();
      if (points.length) {
        const [x, y] = points[points.length - 1];
        ctx.beginPath();
        ctx.arc(x, y, 3, 0, Math.PI * 2);
        ctx.fillStyle = color;
        ctx.fill();
      }
    };
    drawSeries(state.history.cpu, '#8b9cff');
    drawSeries(state.history.gpu, '#6ee7f9');
  }

  // ---------------------------------------------------------------- command
  function updateCommand() {
    const pc = state.pc || {};
    const gpu = (pc.gpus && pc.gpus[0]) || pc.gpu || {};
    const cpu = Number(pc.cpu) || 0;
    const gpuUtil = isNum(gpu.util) ? gpu.util : null;
    const ramUsed = Number(pc.ramUsedGb) || 0;
    const ramTotal = Number(pc.ramTotalGb) || 0;
    const ramPct = ramTotal > 0 ? (ramUsed / ramTotal) * 100 : 0;

    $('#stat-cpu').textContent = fmt(cpu, 0);
    $('#stat-cpu-detail').textContent = isNum(pc.cpuTemp) ? `${pc.cpuTemp.toFixed(0)} °C` : '—';
    $('#stat-cpu-name').textContent = truncate(pc.cpuName || 'Procesador', 34);
    $('#stat-cpu-temp').textContent = isNum(pc.cpuPower) ? `${pc.cpuPower.toFixed(0)} W` : '';
    $('#stat-gpu').textContent = gpuUtil == null ? '—' : fmt(gpuUtil, 0);
    $('#stat-gpu-detail').textContent = isNum(gpu.temp) ? `${gpu.temp.toFixed(0)} °C` : '—';
    $('#stat-gpu-name').textContent = truncate(gpu.name || 'Sin GPU', 30);
    $('#stat-gpu-temp').textContent = isNum(gpu.power) ? `${gpu.power.toFixed(0)} W` : '';
    $('#stat-ram').textContent = ramUsed.toFixed(1);
    $('#stat-ram-total').textContent = `de ${ramTotal.toFixed(1)} GB`;
    $('#stat-ram-pct').textContent = pct(ramPct);
    $('#stat-ram-free').textContent = `${(ramTotal - ramUsed).toFixed(1)} GB libres`;
    const down = Number(pc.netDownBps) || 0;
    const up = Number(pc.netUpBps) || 0;
    $('#stat-net').textContent = (down / 1024).toFixed(0);
    $('#stat-net-unit').textContent = 'KB/s';
    $('#stat-net-down').textContent = `↓ ${rate(down)}`;
    $('#stat-net-up').textContent = `↑ ${rate(up)}`;
    $('#stat-net-total').textContent = `${state.history.down.length}s`;

    $('#chart-cpu-val').textContent = pct(cpu);
    $('#chart-gpu-val').textContent = pct(gpuUtil);
    $('#hero-gpu-badge').textContent = gpu.name ? truncate(gpu.name, 30) : 'GPU —';
    $('#hero-uptime').textContent = `Uptime ${uptime(pc.uptimeSec)}`;
    $('#hero-os').textContent = state.data?.os ? state.data.os.toUpperCase() : '—';
    $('#sys-uptime').textContent = uptime(pc.uptimeSec);
    $('#sys-net').textContent = `↓ ${rate(down)} · ↑ ${rate(up)}`;
    $('#sys-seq').textContent = pc.seq ?? '—';
    $('#hero-summary').textContent = gpu.name
      ? `${truncate(gpu.name, 42)} · ${isNum(gpu.temp) ? `${gpu.temp.toFixed(0)} °C` : 'sin temperatura'} · ${gb(gpu.vramUsed)} / ${gb(gpu.vramTotal)} VRAM`
      : 'Leyendo CPU, GPU, memoria y red desde el agente local.';
    $('#hero-mode').textContent = state.media?.title ? 'multimedia activa' : 'monitorización activa';

    $('#gpu-name').textContent = gpu.name || 'Sin GPU detectada';
    $('#gpu-source').textContent = gpu.source || '—';
    $('#gpu-util').textContent = pct(gpuUtil);
    $('#gpu-vram').textContent = `${gb(gpu.vramUsed)} / ${gb(gpu.vramTotal)}`;
    $('#gpu-power').textContent = isNum(gpu.power) ? `${gpu.power.toFixed(0)} W${isNum(gpu.powerPct) ? ` · ${gpu.powerPct.toFixed(0)}%` : ''}` : isNum(gpu.powerPct) ? `${gpu.powerPct.toFixed(0)}%` : '—';
    $('#gpu-temp').textContent = isNum(gpu.temp) ? `${gpu.temp.toFixed(0)} °C${isNum(gpu.tempMax) ? ` / ${gpu.tempMax.toFixed(0)} °C` : ''}` : '—';
    const gpuClock = isNum(gpu.clock) ? `${gpu.clock.toFixed(0)} MHz` : '';
    $('#gpu-driver').textContent = `${gpu.driver || '—'}${gpuClock ? ` · ${gpuClock}` : ''}`;
    setBar('#gpu-util-bar', gpuUtil);
    setBar('#gpu-vram-bar', gpu.vramTotal > 0 ? (gpu.vramUsed / gpu.vramTotal) * 100 : null);
    setBar('#gpu-power-bar', gpu.powerPct);

    const diskHost = $('#disk-list');
    const disks = Array.isArray(pc.disks) ? pc.disks : [];
    if (!disks.length) {
      diskHost.innerHTML = '<div class="empty">Sin datos de discos</div>';
    } else {
      diskHost.innerHTML = disks.map((disk) => {
        const used = Number(disk.usedGb) || 0;
        const total = Number(disk.totalGb) || 0;
        const p = total > 0 ? (used / total) * 100 : 0;
        return `<div class="disk"><span class="name">${esc(disk.name || '?')}</span><div class="bar ${p > 90 ? 'red' : p > 75 ? 'amber' : ''}"><i style="width:${clamp(p, 0, 100)}%"></i></div><span class="pct">${p.toFixed(0)}%</span></div>`;
      }).join('');
    }
    renderMiniAgents();
  }

  function setBar(selector, value) {
    const el = $(selector);
    if (!el) return;
    el.style.width = `${clamp(isNum(value) ? value : 0, 0, 100)}%`;
  }

  function renderMiniAgents() {
    const host = $('#mini-agents');
    if (!host) return;
    const sessions = state.work?.sessions || [];
    const active = sessions.filter((s) => s.status === 'working' || s.status === 'idle').slice(0, 4);
    $('#mini-agents-sub').textContent = sessions.length
      ? `${sessions.length} sesiones · ${active.filter((s) => s.status === 'working').length} trabajando`
      : 'Sesiones de IA detectadas';
    if (!sessions.length) {
      host.innerHTML = '<div class="empty">Sin sesiones activas. Abre OpenCode o lanza un agente.</div>';
      return;
    }
    host.innerHTML = sessions.slice(0, 4).map((s) => {
      const color = SERVICE_COLORS[s.tool] || '#8b9cff';
      return `<div class="agent-mini">
        <div class="avatar" style="background:${color}22;color:${color}">${esc(initials(s.tool || s.agent))}</div>
        <div class="grow"><strong class="truncate">${esc(s.title || s.name || 'Sesión sin título')}</strong>
        <span class="truncate">${esc(toolLabel(s.tool))} · ${esc(s.model || 'modelo desconocido')}${s.effort ? ` · ${esc(s.effort)}` : ''} · ${esc(statusLabel(s.status))}${Number(s.duplicates) > 1 ? ` · ×${Number(s.duplicates)}` : ''}</span></div>
        <span class="status-dot ${esc(s.status || '')}" style="margin-top:7px"></span>
      </div>`;
    }).join('');
  }

  // ---------------------------------------------------------------- media
  function currentPosition() {
    const base = state.mediaBase;
    if (!base) return 0;
    let pos = base.pos;
    if (base.playing) pos += performance.now() - base.at;
    if (base.dur > 0) pos = Math.min(pos, base.dur);
    return Math.max(0, pos);
  }

  function setArt(img, placeholder, media) {
    const url = media.art ? (media.artUrl || `/api/media/art?v=${media.artVersion || 0}`) : '';
    if (!url) {
      img.classList.add('hidden');
      img.removeAttribute('src');
      img.dataset.url = '';
      placeholder.classList.remove('hidden');
      return;
    }
    if (img.dataset.url !== url) {
      img.dataset.url = url;
      img.src = url;
      img.onerror = () => { img.classList.add('hidden'); placeholder.classList.remove('hidden'); };
    }
    img.classList.remove('hidden');
    placeholder.classList.add('hidden');
  }

  function updateMediaUI() {
    const media = state.media || {};
    const has = !!(media.title || media.artist);
    const title = has ? media.title || media.artist : 'Nada reproduciéndose';
    const artist = has ? media.artist || 'Artista desconocido' : 'Abre Spotify o cualquier reproductor';
    const album = has ? media.album || '—' : '—';
    const playing = !!media.playing;
    const status = has ? (playing ? 'REPRODUCIENDO' : 'EN PAUSA') : 'SIN REPRODUCTOR';

    $('#np-title').textContent = title;
    $('#np-artist').textContent = artist;
    $('#np-album').textContent = album;
    $('#np-status').textContent = status;
    $('#np-status').style.color = playing ? 'var(--green)' : 'var(--dim)';
    $('#np-app').textContent = has ? media.app || 'Reproductor' : 'Sin reproductor';
    $('#np-shuffle').classList.toggle('active', !!media.shuffle);
    $('#np-shuffle').title = media.shuffle ? 'Aleatorio activado' : 'Aleatorio desactivado';
    $('#np-play-icon').innerHTML = playing
      ? '<path d="M6 5h4v14H6zM14 5h4v14h-4z"/>'
      : '<path d="M8 5v14l11-7z"/>';
    setArt($('#np-art-img'), $('#np-art-ph'), media);
    setArt($('#mini-art-img'), $('#mini-art-ph'), media);

    $('#mini-title').textContent = title;
    $('#mini-artist').textContent = has ? `${artist}${media.album ? ` · ${media.album}` : ''}` : artist;
    $('#mini-status').textContent = has ? `${media.app || 'Reproductor'} · ${playing ? 'en reproducción' : 'en pausa'}` : 'Sin sesión de medios';
    setBar('#mini-progress', media.durMs > 0 ? (currentPosition() / media.durMs) * 100 : 0);
    $('#mini-pos').textContent = msToClock(currentPosition());
    $('#mini-dur').textContent = msToClock(media.durMs);
    const playMini = $('#mini-play');
    if (playMini) playMini.innerHTML = playing
      ? '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M6 5h4v14H6zM14 5h4v14h-4z"/></svg>'
      : '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z"/></svg>';

    $('#hero-play').innerHTML = playing
      ? '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M6 5h4v14H6zM14 5h4v14h-4z"/></svg> Pausar'
      : '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z"/></svg> Reproducir';

    updateMiniPlayer();
    if (state.view === 'music') maybeLoadLyrics();
  }

  function updateAudioUI() {
    const audio = state.audio || {};
    const volume = clamp(Number(audio.volume) || 0, 0, 100);
    const slider = $('#volume-slider');
    if (slider && document.activeElement !== slider) slider.value = String(volume);
    $('#volume-val').textContent = audio.muted ? 'Mudo' : `${volume}%`;
    $('#np-mute').classList.toggle('active', !!audio.muted);
  }

  function tickMedia() {
    const media = state.media || {};
    const pos = currentPosition();
    const dur = Number(media.durMs) || 0;
    $('#np-progress-fill').style.width = dur > 0 ? `${clamp((pos / dur) * 100, 0, 100)}%` : '0%';
    $('#np-pos').textContent = msToClock(pos);
    $('#np-dur').textContent = msToClock(dur);
    $('#mini-progress').style.width = dur > 0 ? `${clamp((pos / dur) * 100, 0, 100)}%` : '0%';
    $('#mini-pos').textContent = msToClock(pos);
    $('#mini-dur').textContent = msToClock(dur);
    updateMiniPlayer();
    updateLyricsActive();
  }

  async function refreshMedia() {
    try {
      const [media, audio] = await Promise.all([api('/api/media'), api('/api/volume')]);
      state.media = media.body || {};
      state.audio = audio.body || {};
      state.mediaBase = {
        pos: Number(state.media.posMs) || 0,
        at: performance.now(),
        playing: !!state.media.playing,
        dur: Number(state.media.durMs) || 0,
        key: `${state.media.title || ''}|${state.media.artist || ''}`,
      };
      updateMediaUI();
      updateAudioUI();
      tickMedia();
    } catch (error) {
      toast(`No se pudo leer el reproductor: ${error.message}`, 'err');
    }
  }

  async function mediaAction(path, body = null) {
    try {
      await api(path, { method: 'POST', body: body === null ? undefined : body });
      setTimeout(refreshMedia, 350);
      setTimeout(refreshMedia, 1200);
    } catch (error) {
      toast(`Acción no aplicada: ${error.message}`, 'err');
    }
  }

  // ---------------------------------------------------------------- lyrics
  function lyricsTrackKey() {
    return `${(state.media.artist || '').toLowerCase()}|${(state.media.title || '').toLowerCase()}`;
  }

  async function maybeLoadLyrics() {
    const media = state.media || {};
    if (!media.title) {
      if (state.lyricsKey !== '') {
        state.lyricsKey = '';
        state.lyrics = null;
        renderLyrics();
      }
      return;
    }
    const key = lyricsTrackKey();
    if (key === state.lyricsKey) return;
    state.lyricsKey = key;
    state.lyrics = null;
    $('#lyrics-badge').textContent = 'Buscando…';
    $('#lyrics-badge').className = 'badge';
    $('#lyrics-source').textContent = 'LRCLIB · consultando';
    $('#lyrics').innerHTML = '<div class="lyrics-empty"><span>Buscando letra en LRCLIB…</span></div>';
    try {
      const { body } = await api(`/api/media/lyrics?artist=${encodeURIComponent(media.artist || '')}&title=${encodeURIComponent(media.title || '')}`);
      if (state.lyricsKey !== key) return;
      state.lyrics = body;
      renderLyrics();
    } catch (error) {
      if (state.lyricsKey !== key) return;
      state.lyrics = { lines: [], plain: '', synced: false, error: error.message };
      renderLyrics();
    }
  }

  function renderLyrics() {
    const host = $('#lyrics');
    const lyrics = state.lyrics;
    if (!lyrics) {
      host.innerHTML = '<div class="lyrics-empty"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M9 18V5l11-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="17" cy="16" r="3"/></svg><span>Pon una canción para ver la letra.</span></div>';
      $('#lyrics-badge').textContent = '—';
      $('#lyrics-badge').className = 'badge';
      $('#lyrics-source').textContent = 'LRCLIB · esperando pista';
      return;
    }
    const lines = Array.isArray(lyrics.lines) ? lyrics.lines : [];
    if (lines.length) {
      host.innerHTML = lines.map((line, i) => {
        const time = Number(line.timeMs);
        const timed = Number.isFinite(time);
        return `<div class="lyric-line" data-index="${i}"${timed ? ` data-time="${time}" role="button" tabindex="0"` : ''}>${esc(line.text || '♪')}</div>`;
      }).join('');
      state.lyricsActive = -1;
      $('#lyrics-badge').textContent = lyrics.synced ? 'Sincronizada' : 'Con tiempos';
      $('#lyrics-badge').className = 'badge green';
      $('#lyrics-source').textContent = `LRCLIB · ${lines.length} líneas`;
      updateLyricsActive();
      return;
    }
    if (lyrics.plain && lyrics.plain.trim()) {
      const plain = lyrics.plain.split(/\r?\n/).filter((l) => l.trim());
      host.innerHTML = plain.map((text) => `<div class="lyric-line">${esc(text)}</div>`).join('');
      $('#lyrics-badge').textContent = 'Texto';
      $('#lyrics-badge').className = 'badge blue';
      $('#lyrics-source').textContent = 'LRCLIB · sin tiempos';
      return;
    }
    host.innerHTML = `<div class="lyrics-empty"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.4"><path d="M9 18V5l11-2v13"/><circle cx="6" cy="18" r="3"/><circle cx="17" cy="16" r="3"/></svg><span>${lyrics.instrumental ? 'Pista instrumental.' : 'LRCLIB no tiene la letra de esta canción.'}</span></div>`;
    $('#lyrics-badge').textContent = 'Sin letra';
    $('#lyrics-badge').className = 'badge amber';
    $('#lyrics-source').textContent = 'LRCLIB · sin resultados';
  }

  function updateLyricsActive() {
    const host = $('#lyrics');
    if (!host || !state.lyrics || !Array.isArray(state.lyrics.lines) || !state.lyrics.lines.length) return;
    const pos = currentPosition() + 250;
    const lines = state.lyrics.lines;
    let active = -1;
    for (let i = 0; i < lines.length; i += 1) {
      if ((Number(lines[i].timeMs) || 0) <= pos) active = i;
      else break;
    }
    if (active === state.lyricsActive) return;
    const previous = state.lyricsActive;
    state.lyricsActive = active;
    $$('.lyric-line[data-index]', host).forEach((el) => {
      const index = Number(el.dataset.index);
      el.classList.toggle('active', index === active);
      el.classList.toggle('past', index < active);
    });
    if (state.lyricsAuto && active >= 0 && previous !== active) {
      const el = $(`.lyric-line[data-index="${active}"]`, host);
      if (el) {
        host.scrollTo({ top: Math.max(0, el.offsetTop - host.clientHeight * 0.36), behavior: 'smooth' });
      }
    }
  }

  // ---------------------------------------------------------------- spotify
  async function loadSpotify(force = false) {
    if (state.spotifyLoading) return;
    if (!force && Date.now() - state.lastSpotifyLoad < 15_000) return;
    state.spotifyLoading = true;
    state.lastSpotifyLoad = Date.now();
    try {
      const { body } = await api('/api/media/spotify/status');
      state.spotify = body || {};
      const linked = !!state.spotify.linked;
      $('#spotify-state').textContent = linked ? 'Vinculado' : state.spotify.configured ? 'Configurado' : 'Sin vincular';
      $('#spotify-state').className = `badge ${linked ? 'green' : state.spotify.configured ? 'blue' : ''}`;
      $('#settings-spotify-state').textContent = linked ? 'Vinculado' : state.spotify.configured ? 'Configurado' : 'Sin configurar';
      $('#settings-spotify-state').className = `badge ${linked ? 'green' : state.spotify.configured ? 'blue' : ''}`;
      if (state.spotify.clientId) {
        if (document.activeElement !== $('#spotify-client-id')) $('#spotify-client-id').value = state.spotify.clientId;
        if (document.activeElement !== $('#settings-spotify-client')) $('#settings-spotify-client').value = state.spotify.clientId;
      }
      $('#spotify-note').textContent = linked
        ? 'Spotify vinculado. La cola y las playlists se actualizan desde este panel.'
        : 'Crea una app en developer.spotify.com, añade la Redirect URI y pega aquí el Client ID.';
      if (linked && state.view === 'music') {
        loadQueue();
        loadPlaylists();
      }
    } catch (error) {
      $('#spotify-state').textContent = 'Error';
      $('#spotify-state').className = 'badge red';
    } finally {
      state.spotifyLoading = false;
    }
  }

  function trackArt(track) {
    const images = track?.album?.images || track?.images || [];
    return images.find((img) => img && img.url)?.url || '';
  }

  async function loadQueue(force = false) {
    if (!state.spotify?.linked) {
      $('#queue-list').innerHTML = '<div class="empty">Vincula Spotify para ver la cola</div>';
      return;
    }
    if (!force && Date.now() - (state.lastQueueAt || 0) < 12_000) return;
    state.lastQueueAt = Date.now();
    try {
      const { body } = await api('/api/media/spotify/queue');
      if (!body || body.linked === false) {
        $('#queue-list').innerHTML = '<div class="empty">Spotify no está vinculado</div>';
        return;
      }
      if (body.error) {
        $('#queue-list').innerHTML = `<div class="empty">${esc(body.error)}</div>`;
        return;
      }
      const items = Array.isArray(body.queue) ? body.queue : [];
      if (!items.length) {
        $('#queue-list').innerHTML = '<div class="empty">La cola está vacía. Reproduce algo en Spotify.</div>';
        return;
      }
      $('#queue-list').innerHTML = items.slice(0, 40).map((track) => {
        const artists = (track.artists || []).map((a) => a.name).join(', ');
        const art = trackArt(track);
        return `<button class="track-row" data-uri="${esc(track.uri || '')}" title="Reproducir ${esc(track.name || '')}">
          ${art ? `<img src="${esc(art)}" alt="" loading="lazy">` : '<div class="mini-art" style="width:26px;height:26px;border-radius:6px"></div>'}
          <div><strong class="truncate">${esc(track.name || 'Pista')}</strong><span class="truncate">${esc(artists || '—')}</span></div>
          <span class="play">▶</span>
        </button>`;
      }).join('');
    } catch (error) {
      $('#queue-list').innerHTML = `<div class="empty">${esc(error.message)}</div>`;
    }
  }

  async function loadPlaylists(force = false) {
    if (!state.spotify?.linked) {
      $('#playlist-list').innerHTML = '<div class="empty" style="grid-column:1/-1">Vincula Spotify para ver tus playlists</div>';
      return;
    }
    if (!force && Date.now() - (state.lastPlaylistsAt || 0) < 20_000) return;
    state.lastPlaylistsAt = Date.now();
    try {
      const { body } = await api('/api/media/spotify/playlists');
      if (!body || body.linked === false) {
        $('#playlist-list').innerHTML = '<div class="empty" style="grid-column:1/-1">Spotify no está vinculado</div>';
        return;
      }
      if (body.error) {
        $('#playlist-list').innerHTML = `<div class="empty" style="grid-column:1/-1">${esc(body.error)}</div>`;
        return;
      }
      const items = Array.isArray(body.items) ? body.items : [];
      if (!items.length) {
        $('#playlist-list').innerHTML = '<div class="empty" style="grid-column:1/-1">No hay playlists en esta cuenta.</div>';
        return;
      }
      $('#playlist-list').innerHTML = items.map((playlist) => {
        const images = playlist.images || [];
        const art = images.find((img) => img && img.url)?.url || '';
        const count = playlist.tracks?.total;
        return `<button class="playlist" data-uri="${esc(playlist.uri || '')}" title="Reproducir ${esc(playlist.name || '')}">
          ${art ? `<img src="${esc(art)}" alt="" loading="lazy">` : '<div class="mini-art" style="width:34px;height:34px;border-radius:8px"></div>'}
          <div class="grow"><strong class="truncate">${esc(playlist.name || 'Playlist')}</strong><span class="truncate">${isNum(count) ? `${count} pistas` : 'Playlist'}</span></div>
        </button>`;
      }).join('');
    } catch (error) {
      $('#playlist-list').innerHTML = `<div class="empty" style="grid-column:1/-1">${esc(error.message)}</div>`;
    }
  }

  async function saveSpotifyClient(input, button) {
    const clientId = input.value.trim();
    if (!clientId) {
      toast('Escribe el Client ID de Spotify.', 'warn');
      return;
    }
    button.disabled = true;
    try {
      await api('/api/settings', { method: 'PUT', body: { spotify: { clientId } } });
      toast('Client ID guardado.', 'ok');
      state.config = null;
      await loadSpotify(true);
      if (state.view === 'control' || state.view === 'settings') await loadConfig(true);
      if (state.view === 'settings') await loadSettings();
    } catch (error) {
      toast(`No se pudo guardar: ${error.message}`, 'err');
    } finally {
      button.disabled = false;
    }
  }

  async function startSpotifyAuth() {
    try {
      const { body } = await api('/api/media/spotify/auth/start');
      if (!body?.url) {
        toast(body?.error || 'Falta el Client ID de Spotify.', 'warn');
        return;
      }
      const win = window.open(body.url, 'phonebox-spotify', 'width=520,height=760');
      if (!win) {
        toast('El navegador bloqueó la ventana. Permite ventanas emergentes o abre el enlace desde Ajustes.', 'warn', 7000);
      } else {
        toast('Completa el login de Spotify en la ventana abierta.', 'info', 6000);
      }
    } catch (error) {
      toast(error.message, 'err');
    }
  }

  // ---------------------------------------------------------------- work
  async function loadWork(force = false) {
    if (state.workLoading) return;
    if (!force && Date.now() - state.lastWorkLoad < 5_000) return;
    state.workLoading = true;
    state.lastWorkLoad = Date.now();
    try {
      const [work, limits] = await Promise.allSettled([
        api('/api/work'),
        api('/api/work/limits'),
      ]);
      if (work.status === 'fulfilled') {
        state.work = work.value.body || {};
        state.services = state.work.services || null;
      }
      if (limits.status === 'fulfilled') {
        state.limits = limits.value.body || {};
        if (Array.isArray(state.limits.services)) state.services = state.limits.services;
      }
      prefillLaunchDir();
      renderAgents();
      renderMiniAgents();
    } catch (error) {
      toast(`No se pudieron cargar los agentes: ${error.message}`, 'err');
    } finally {
      state.workLoading = false;
    }
  }

  function agentSearchText(session) {
    return normalizeText([
      session.name,
      session.title,
      session.model,
      session.project,
      session.directory,
      session.agent,
      session.tool,
      session.status,
    ].join(' '));
  }

  function agentStatusMatches(session, filter) {
    if (!filter || filter === 'all') return true;
    if (filter === 'working') return session.status === 'working';
    if (filter === 'idle') return session.status === 'idle';
    if (filter === 'attention') {
      const contextPct = Number(session.contextPct);
      const remaining = Number(session.remainingPct);
      return session.status === 'error'
        || (Number.isFinite(contextPct) && contextPct >= 85)
        || (Number.isFinite(remaining) && remaining <= 15);
    }
    return true;
  }

  function agentMatches(session, query, filter) {
    if (!agentStatusMatches(session, filter)) return false;
    return !query || agentSearchText(session).includes(query);
  }

  function filterAgentNode(node, query, filter) {
    if (!node) return null;
    const children = Array.isArray(node.children) ? node.children : [];
    const visibleChildren = children.map((kid) => filterAgentNode(kid, query, filter)).filter(Boolean);
    if (agentMatches(node, query, filter) || visibleChildren.length) {
      return { ...node, children: visibleChildren };
    }
    return null;
  }

  function countAgentNodes(node) {
    if (!node) return 0;
    const children = Array.isArray(node.children) ? node.children : [];
    return 1 + children.reduce((sum, kid) => sum + countAgentNodes(kid), 0);
  }

  function renderAgents() {
    const work = state.work || {};
    const sessions = Array.isArray(work.sessions) ? work.sessions : [];
    const limits = state.limits || {};
    const services = Array.isArray(limits.services)
      ? limits.services
      : (Array.isArray(state.work?.services) ? state.work.services : []);
    const totals = limits.totals || {};
    const activeServices = Number(totals.active) || services.filter((s) => s.active).length;
    const liveSessions = sessions.length;
    const totalTokens = Number(totals.tokens) || sessions.reduce((sum, s) => sum + (Number(s.tokens) || 0), 0);
    const maxCtx = sessions.reduce((max, s) => Math.max(max, Number(s.contextPct) || 0), 0);
    const query = normalizeText(state.agentQuery || '');
    const filter = state.agentFilter || 'all';
    const visibleSessions = sessions.filter((session) => agentMatches(session, query, filter));

    $('#sum-active').textContent = fmt(activeServices);
    $('#sum-sessions').textContent = fmt(liveSessions);
    $('#sum-tokens').textContent = tokens(totalTokens);
    $('#sum-context').textContent = maxCtx > 0 ? `${Math.round(maxCtx)}%` : '—';

    const roots = work.tree?.roots || [];
    const visibleRoots = roots.map((root) => filterAgentNode(root, query, filter)).filter(Boolean);
    const visibleCount = roots.length
      ? visibleRoots.reduce((sum, root) => sum + countAgentNodes(root), 0)
      : visibleSessions.length;
    $('#tree-count').textContent = `${visibleCount} ${visibleCount === 1 ? 'sesión' : 'sesiones'}`;

    const treeHost = $('#agent-tree');
    if (!sessions.length) {
      treeHost.innerHTML = '<div class="empty">No hay sesiones de OpenCode recientes. Abre una sesión para verla aquí.</div>';
    } else if (!visibleSessions.length) {
      treeHost.innerHTML = '<div class="empty">No hay sesiones que coincidan con la búsqueda o el filtro.</div>';
    } else if (!roots.length) {
      treeHost.innerHTML = visibleSessions.map((s) => agentCard(s, false)).join('');
    } else if (!visibleRoots.length) {
      treeHost.innerHTML = '<div class="empty">No hay sesiones que coincidan con la búsqueda o el filtro.</div>';
    } else {
      treeHost.innerHTML = visibleRoots.map((root) => renderTreeNode(root, 0)).join('');
    }
    bindAgentClicks();
    renderServices(services);
    renderLimits(services, limits);
  }

  function agentColor(session) {
    return SERVICE_COLORS[session.tool] || SERVICE_COLORS[String(session.agent || '').toLowerCase()] || '#8b9cff';
  }

  function agentCard(session, isChild) {
    const color = agentColor(session);
    const contextPct = Number(session.contextPct);
    const remaining = Number(session.remainingPct);
    const hasContext = contextPct >= 0 && isFinite(contextPct) && session.contextUsed > 0;
    return `<div class="agent-card" data-session="${esc(session.sessionId || '')}" data-tool="${esc(session.tool || '')}" data-pid="${Number(session.pid) || 0}" role="button" tabindex="0">
      <div class="agent-avatar" style="background:${color}20;color:${color}">${esc(initials(session.agent || session.tool))}</div>
      <div class="grow">
        <h3 class="truncate">${esc(session.title || session.name || 'Sesión sin título')}</h3>
        <div class="meta">
          <span class="status-dot ${esc(session.status || '')}"></span>
          <span>${esc(statusLabel(session.status))}</span>
          <span class="badge" style="border-color:${color}44;color:${color}">${esc(toolLabel(session.tool))}</span>
          ${Number(session.duplicates) > 1 ? `<span class="badge amber" title="${Number(session.duplicates)} sesiones con el mismo título">×${Number(session.duplicates)}</span>` : ''}
          ${session.model ? `<span class="badge">${esc(session.model)}</span>` : ''}
          ${session.effort ? `<span class="badge">${esc(session.effort)}</span>` : ''}
          ${session.project ? `<span>${esc(session.project)}</span>` : ''}
          <span>${esc(ago(session.since))}</span>
        </div>
        <div class="doing truncate">${esc(session.doing || session.lastAction || 'Sin actividad reciente')}</div>
      </div>
      <div class="side">
        <span class="badge">${tokens(session.tokens)} tok</span>
        ${hasContext ? `<div class="ctx"><div class="bar ${barClass(remaining)}"><i style="width:${clamp(contextPct, 0, 100)}%"></i></div><span style="font-size:9.5px;color:var(--dim)">${Math.round(remaining)}% libre</span></div>` : '<span style="font-size:10px;color:var(--dim)">sin contexto</span>'}
      </div>
    </div>`;
  }

  function renderTreeNode(node, depth) {
    if (!node) return '';
    const kids = Array.isArray(node.children) ? node.children : [];
    return `<div class="agent-node">
      ${agentCard(node, depth > 0)}
      ${kids.length ? `<div class="kids">${kids.map((kid) => renderTreeNode(kid, depth + 1)).join('')}</div>` : ''}
    </div>`;
  }

  function bindAgentClicks() {
    $$('#agent-tree .agent-card').forEach((card) => {
      card.addEventListener('click', () => focusSession(card.dataset));
      card.addEventListener('keydown', (event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          focusSession(card.dataset);
        }
      });
    });
  }

  async function focusSession(dataset) {
    const payload = {
      sessionId: dataset.session || '',
      tool: dataset.tool || '',
      pid: Number(dataset.pid) || 0,
    };
    try {
      await api('/api/work/focus', { method: 'POST', body: payload });
      toast('Terminal enfocada.', 'ok');
    } catch (error) {
      toast('No se pudo enfocar la ventana. Windows puede bloquear el cambio mientras otro programa está en primer plano.', 'warn', 7000);
    }
  }

  function renderServices(services) {
    const host = $('#service-grid');
    if (!host) return;
    if (!services.length) {
      host.innerHTML = '<div class="empty" style="grid-column:1/-1">No se detectaron servicios de IA.</div>';
      return;
    }
    host.innerHTML = services.map((service) => {
      const color = SERVICE_COLORS[service.id] || '#8b9cff';
      const active = !!service.active;
      const installed = !!service.installed;
      const ctx = Number(service.contextPct);
      const hasCtx = ctx >= 0 && isFinite(ctx) && service.contextUsed > 0;
      return `<article class="card service-card">
        <div class="top">
          <div class="avatar" style="width:36px;height:36px;border-radius:10px;background:${color}1d;color:${color};font-size:11px">${esc(initials(service.name || service.id))}</div>
          <div class="grow"><strong>${esc(service.name || service.id)}</strong><span>${esc(service.plan || '')}${service.model ? ` · ${esc(service.model)}` : ''}</span></div>
          <span class="badge ${active ? 'green' : installed ? 'blue' : ''}">${active ? 'Activo' : installed ? 'Instalado' : 'No instalado'}</span>
        </div>
        <div class="stats">
          <div><b>${fmt(service.sessions || 0)}</b><span>sesiones</span></div>
          <div><b>${tokens(service.usedTokens || 0)}</b><span>tokens</span></div>
          <div><b>${hasCtx ? `${Math.round(ctx)}%` : '—'}</b><span>contexto</span></div>
        </div>
        <div class="bar ${hasCtx ? barClass(service.remainingPct) : 'dashed'}"><i style="width:${hasCtx ? clamp(ctx, 0, 100) : 100}%"></i></div>
        <div class="foot" style="margin-top:8px"><span>${esc(service.detail || service.source || '')}</span>${active ? '<button class="btn small ghost" data-service="' + esc(service.id) + '">Enfocar</button>' : ''}</div>
      </article>`;
    }).join('');
    $$('#service-grid [data-service]').forEach((button) => {
      button.addEventListener('click', (event) => {
        event.stopPropagation();
        focusSession({ tool: button.dataset.service, session: '' });
      });
    });
  }

  function renderLimits(services, limits) {
    const host = $('#limit-grid');
    if (!host) return;
    if (!services.length) {
      host.innerHTML = '<div class="empty">Sin telemetría de límites.</div>';
      return;
    }
    host.innerHTML = services.map((service) => {
      const color = SERVICE_COLORS[service.id] || '#8b9cff';
      const ctx = Number(service.contextPct);
      const remaining = Number(service.remainingPct);
      const hasCtx = ctx >= 0 && isFinite(ctx) && service.contextUsed > 0;
      return `<article class="limit-card">
        <div class="head"><strong style="color:${color}">${esc(service.name || service.id)}</strong><span>${esc(service.source || '')}</span></div>
        <div class="tokens">${tokens(service.usedTokens || 0)}<small>tokens usados</small></div>
        <div class="bar ${hasCtx ? barClass(remaining) : 'dashed'}"><i style="width:${hasCtx ? clamp(ctx, 0, 100) : 100}%"></i></div>
        <div class="row between" style="margin-top:6px">
          <span class="detail">${esc(service.detail || 'Sin telemetría de contexto')}</span>
          <span class="detail">${hasCtx ? `${Math.round(remaining)}% libre` : '—'}</span>
        </div>
        <div class="row between" style="margin-top:4px">
          <span class="detail">${fmt(service.contextUsed || 0)} / ${fmt(service.contextWindow || 0)}</span>
          <span class="badge ${service.active ? 'green' : ''}">${service.active ? 'Activo' : service.installed ? 'Instalado' : 'No instalado'}</span>
        </div>
      </article>`;
    }).join('');
  }

  // ---------------------------------------------------------------- config
  async function loadConfig(force = false) {
    if (!force && state.config && Date.now() - state.lastConfigLoad < 30_000) return;
    state.lastConfigLoad = Date.now();
    try {
      const { body, headers } = await api('/api/config');
      // Wire shape: { version, config }. Older agents returned the bare
      // config, so keep that fallback while the phone and desktop share it.
      state.config = body?.config || body || {};
      state.configDraft = clone(state.config);
      state.configVersion = body?.version || headers.get('x-config-version') || '';
      state.configDirty = false;
      renderConfig();
      renderShortcuts();
      updateConfigDirty();
      $('#deck-version').textContent = state.configVersion || '—';
      if (state.view === 'settings') fillSettingsFromConfig();
    } catch (error) {
      $('#config-tree').innerHTML = `<div class="empty">No se pudo cargar config.json: ${esc(error.message)}</div>`;
    }
  }

  function getAt(root, path) {
    let node = root;
    for (const key of path) {
      if (node == null) return undefined;
      node = node[key];
    }
    return node;
  }

  function setAt(root, path, value) {
    if (!path.length) return;
    let node = root;
    for (let i = 0; i < path.length - 1; i += 1) {
      if (node == null) return;
      node = node[path[i]];
    }
    if (node != null) node[path[path.length - 1]] = value;
  }

  function deleteAt(root, path) {
    if (!path.length) return;
    let node = root;
    for (let i = 0; i < path.length - 1; i += 1) node = node[path[i]];
    if (node == null) return;
    if (Array.isArray(node)) node.splice(Number(path[path.length - 1]), 1);
    else delete node[path[path.length - 1]];
  }

  function markDirty() {
    state.configDirty = true;
    updateConfigDirty();
  }

  function updateConfigDirty() {
    const label = $('#config-dirty');
    if (!label) return;
    if (state.configDirty) {
      label.textContent = 'Cambios sin guardar';
      label.className = 'config-dirty';
      $('#config-save').classList.add('primary');
    } else {
      label.textContent = 'Sin cambios';
      label.className = 'dim';
      $('#config-save').classList.remove('primary');
    }
  }

  function createChevron() {
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('fill', 'none');
    svg.setAttribute('stroke', 'currentColor');
    svg.setAttribute('stroke-width', '2');
    svg.classList.add('chev');
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', 'M9 6l6 6-6 6');
    svg.appendChild(path);
    return svg;
  }

  function renderConfig() {
    const host = $('#config-tree');
    const draft = state.configDraft;
    if (!host || draft == null) return;
    host.innerHTML = '';
    const isObject = draft && typeof draft === 'object' && !Array.isArray(draft);
    if (!isObject) {
      host.appendChild(primitiveLeaf('config', draft, []));
      return;
    }
    Object.keys(draft).forEach((key) => {
      host.appendChild(nodeView(key, draft[key], [key], 0));
    });
    applyConfigFilter();
  }

  function nodeView(key, value, path, depth) {
    const isObject = value && typeof value === 'object' && !Array.isArray(value);
    const isArray = Array.isArray(value);
    if (!isObject && !isArray) return primitiveLeaf(key, value, path);
    const details = document.createElement('details');
    details.className = 'node';
    if (depth < 2 || isArray) details.open = true;
    details.dataset.depth = String(depth);
    const summary = document.createElement('summary');
    summary.appendChild(createChevron());
    const keyEl = document.createElement('span');
    keyEl.className = 'key';
    keyEl.textContent = key;
    summary.appendChild(keyEl);
    const count = document.createElement('span');
    count.className = 'count';
    const entries = isArray ? value.length : Object.keys(value).length;
    count.textContent = isArray ? `${entries} elementos` : `${entries} claves`;
    summary.appendChild(count);
    details.appendChild(summary);
    const children = document.createElement('div');
    children.className = 'children';
    if (isArray) {
      value.forEach((item, index) => children.appendChild(nodeView(String(index), item, [...path, index], depth + 1)));
    } else {
      Object.keys(value).forEach((childKey) => children.appendChild(nodeView(childKey, value[childKey], [...path, childKey], depth + 1)));
    }
    children.appendChild(addRow(isArray, path));
    details.appendChild(children);
    return details;
  }

  function primitiveLeaf(key, value, path) {
    const row = document.createElement('div');
    row.className = 'leaf';
    const label = document.createElement('span');
    label.className = 'key';
    label.textContent = key;
    label.title = key;
    row.appendChild(label);

    const type = value === null ? 'null' : typeof value;
    let input;
    if (type === 'boolean') {
      input = document.createElement('input');
      input.type = 'checkbox';
      input.checked = !!value;
      input.style.justifySelf = 'start';
      input.addEventListener('change', () => {
        setAt(state.configDraft, path, input.checked);
        markDirty();
      });
    } else if (type === 'string' && (value.includes('\n') || value.length > 110)) {
      input = document.createElement('textarea');
      input.className = 'input';
      input.value = value;
      input.addEventListener('input', () => {
        setAt(state.configDraft, path, input.value);
        markDirty();
      });
    } else if (type === 'number') {
      input = document.createElement('input');
      input.className = 'input';
      input.type = 'number';
      input.step = Number.isInteger(value) ? '1' : 'any';
      input.value = String(value);
      input.addEventListener('input', () => {
        const numeric = Number(input.value);
        if (input.value !== '' && Number.isFinite(numeric)) {
          setAt(state.configDraft, path, numeric);
          markDirty();
        }
      });
    } else {
      input = document.createElement('input');
      input.className = 'input';
      input.type = 'text';
      input.value = value === null ? '' : String(value);
      if (type === 'null') input.placeholder = 'null';
      input.addEventListener('input', () => {
        setAt(state.configDraft, path, input.value);
        markDirty();
      });
    }
    input.dataset.path = JSON.stringify(path);
    row.appendChild(input);

    const del = document.createElement('button');
    del.className = 'del';
    del.title = 'Quitar';
    del.innerHTML = '×';
    del.addEventListener('click', (event) => {
      event.preventDefault();
      event.stopPropagation();
      deleteAt(state.configDraft, path);
      markDirty();
      renderConfig();
    });
    row.appendChild(del);
    return row;
  }

  function addRow(isArray, path) {
    const row = document.createElement('div');
    row.className = 'add-row';
    if (isArray) {
      const button = document.createElement('button');
      button.className = 'btn small ghost';
      button.textContent = '+ elemento';
      button.addEventListener('click', () => {
        const node = getAt(state.configDraft, path);
        if (Array.isArray(node)) node.push('');
        markDirty();
        renderConfig();
      });
      row.appendChild(button);
    } else {
      const input = document.createElement('input');
      input.className = 'input';
      input.placeholder = 'nueva clave';
      input.style.width = '130px';
      const button = document.createElement('button');
      button.className = 'btn small ghost';
      button.textContent = '+';
      const add = () => {
        const key = input.value.trim();
        if (!key) return;
        const node = getAt(state.configDraft, path);
        if (node && typeof node === 'object' && !(key in node)) {
          node[key] = '';
          markDirty();
          renderConfig();
        } else {
          toast('Esa clave ya existe.', 'warn');
        }
      };
      button.addEventListener('click', add);
      input.addEventListener('keydown', (event) => {
        if (event.key === 'Enter') add();
      });
      row.appendChild(input);
      row.appendChild(button);
    }
    return row;
  }

  function applyConfigFilter() {
    const query = $('#config-search').value.trim().toLowerCase();
    const host = $('#config-tree');
    if (!host) return;
    Array.from(host.children).forEach((node) => {
      if (!query) {
        node.classList.remove('hidden');
        return;
      }
      const text = node.textContent.toLowerCase();
      const match = text.includes(query);
      node.classList.toggle('hidden', !match);
      if (match && node.tagName === 'DETAILS') node.open = true;
    });
  }

  function renderShortcuts() {
    const host = $('#shortcut-grid');
    const shortcuts = Array.isArray(state.config?.shortcuts) ? state.config.shortcuts : [];
    if (!host) return;
    if (!shortcuts.length) {
      host.innerHTML = '<div class="empty" style="grid-column:1/-1">No hay atajos configurados.</div>';
      return;
    }
    host.innerHTML = shortcuts.map((shortcut) => {
      const color = shortcut.color || '#8b9cff';
      const icon = shortcut.icon && shortcut.icon.length <= 3 ? shortcut.icon : '•';
      return `<button class="shortcut" data-shortcut="${esc(shortcut.id || '')}" title="${esc(shortcut.cmd || '')}">
        <span class="ic" style="background:${color}22;color:${color}">${esc(icon)}</span>
        <span>${esc(shortcut.label || shortcut.id || 'Atajo')}</span>
      </button>`;
    }).join('');
    $$('#shortcut-grid [data-shortcut]').forEach((button) => {
      button.addEventListener('click', async () => {
        const id = button.dataset.shortcut;
        button.disabled = true;
        try {
          await api(`/api/run/${encodeURIComponent(id)}`, { method: 'POST' });
          toast(`Ejecutado: ${id}`, 'ok');
        } catch (error) {
          toast(`No se pudo ejecutar ${id}: ${error.message}`, 'err');
        } finally {
          setTimeout(() => { button.disabled = false; }, 700);
        }
      });
    });
  }

  async function saveConfig() {
    if (!state.configDraft) return;
    const button = $('#config-save');
    button.disabled = true;
    try {
      const headers = {};
      if (state.configVersion) headers['x-config-version'] = state.configVersion;
      const { body } = await api('/api/config', { method: 'PUT', headers, body: state.configDraft });
      state.configVersion = body?.version || state.configVersion;
      state.config = clone(state.configDraft);
      state.configDirty = false;
      updateConfigDirty();
      $('#deck-version').textContent = state.configVersion || '—';
      renderShortcuts();
      toast('config.json guardado sin perder ninguna sección.', 'ok');
      if (state.view === 'settings') await loadSettings();
    } catch (error) {
      if (error.status === 409) {
        toast('El archivo cambió en otra pestaña. Recarga antes de guardar.', 'warn', 7000);
      } else {
        toast(`No se pudo guardar: ${error.message}`, 'err');
      }
    } finally {
      button.disabled = false;
    }
  }

  // ---------------------------------------------------------------- settings
  async function loadSettings() {
    try {
      if (!state.config) await loadConfig(true);
      const [info, lan, phones, spotify] = await Promise.allSettled([
        api('/api/info'),
        api('/api/lan'),
        api('/api/phones'),
        api('/api/media/spotify/status'),
      ]);
      if (info.status === 'fulfilled') renderInfo(info.value.body || {});
      if (lan.status === 'fulfilled') renderLan(lan.value.body || {});
      if (phones.status === 'fulfilled') renderPhones(Array.isArray(phones.value.body) ? phones.value.body : []);
      if (spotify.status === 'fulfilled') {
        state.spotify = spotify.value.body || state.spotify;
        const linked = !!state.spotify?.linked;
        $('#settings-spotify-state').textContent = linked ? 'Vinculado' : state.spotify?.configured ? 'Configurado' : 'Sin configurar';
        $('#settings-spotify-state').className = `badge ${linked ? 'green' : state.spotify?.configured ? 'blue' : ''}`;
        if (state.spotify?.clientId && document.activeElement !== $('#settings-spotify-client')) {
          $('#settings-spotify-client').value = state.spotify.clientId;
        }
      }
      fillSettingsFromConfig();
    } catch (error) {
      toast(`Ajustes: ${error.message}`, 'err');
    }
  }

  function renderInfo(info) {
    const host = $('#info-list');
    if (!host) return;
    const rows = [
      ['Versión', info.version || '—'],
      ['Sistema', info.os || '—'],
      ['Config', info.configPath || '—'],
      ['ADB', info.adb || 'No encontrado'],
      ['Dispositivos', (info.devices || []).join(', ') || 'Ninguno'],
      ['LAN', info.lanEnabled ? 'Activada' : 'Desactivada'],
    ];
    host.innerHTML = rows.map(([k, v]) => `<div class="info-row"><span class="k">${esc(k)}</span><span class="v">${esc(v)}</span></div>`).join('');
  }

  function renderLan(lan) {
    $('#lan-state').textContent = lan.enabled ? 'Activa' : 'Desactivada';
    $('#lan-state').className = `badge ${lan.enabled ? 'green' : ''}`;
    $('#lan-enabled').checked = !!lan.enabled;
    if (document.activeElement !== $('#lan-port')) $('#lan-port').value = lan.port || 8766;
    $('#tls-fingerprint').textContent = lan.fingerprint || '—';
    $('#lan-note').textContent = lan.enabled ? `Escuchando en :${lan.port}` : 'Guardado en config.json';
  }

  function fillSettingsFromConfig() {
    const cfg = state.config || {};
    const lan = cfg.lan || {};
    if (!$('#lan-enabled').matches(':focus')) $('#lan-enabled').checked = !!lan.enabled;
    if (document.activeElement !== $('#lan-port')) $('#lan-port').value = lan.port || 8766;
    const spotify = cfg.spotify || {};
    if (spotify.clientId && document.activeElement !== $('#settings-spotify-client')) {
      $('#settings-spotify-client').value = spotify.clientId;
    }
  }

  function renderPhones(phones) {
    const host = $('#phone-list');
    if (!host) return;
    if (!phones.length) {
      host.innerHTML = '<div class="empty">Sin teléfonos conectados por ADB</div>';
      return;
    }
    host.innerHTML = phones.map((phone) => `<div class="phone-row">
      <div class="phone-icon"><svg viewBox="0 0 24 24" width="16" height="16" fill="none" stroke="currentColor" stroke-width="1.8"><rect x="7" y="2" width="10" height="20" rx="2"/><path d="M11 18h2"/></svg></div>
      <div class="grow"><strong style="font-size:12.5px">${esc(phone.model || 'Android')}</strong><div class="setting-note mono">${esc(phone.id || '')}</div></div>
      <span class="badge green">${esc(phone.via || 'USB')}</span>
    </div>`).join('');
  }

  async function saveLan() {
    const enabled = $('#lan-enabled').checked;
    const port = Number($('#lan-port').value) || 8766;
    try {
      await api('/api/settings', { method: 'PUT', body: { lan: { enabled, port } } });
      state.lastConfigLoad = 0;
      await loadConfig(true);
      toast('Red local guardada. Reinicia el agente para aplicar el puerto.', 'ok', 6000);
      await loadSettings();
    } catch (error) {
      toast(`No se pudo guardar la red: ${error.message}`, 'err');
    }
  }

  async function startPairing() {
    const host = $('#pair-result');
    host.innerHTML = '<div class="empty">Generando código…</div>';
    try {
      const { body } = await api('/api/pair/start', { method: 'POST' });
      if (body?.svg) {
        host.innerHTML = `<div class="qr">${body.svg}</div><div style="text-align:center;color:var(--muted);font-size:12px">Código <b class="mono" style="color:var(--text);letter-spacing:.2em">${esc(body.code || '')}</b></div>`;
      } else {
        host.innerHTML = `<div class="empty">Código: <b>${esc(body?.code || '—')}</b></div>`;
      }
    } catch (error) {
      host.innerHTML = `<div class="empty">${esc(error.message)}</div>`;
    }
  }

  // ---------------------------------------------------------------- system
  async function ensureConfigVersion() {
    if (state.profilesVersion) return state.profilesVersion;
    if (state.configVersion) return state.configVersion;
    try {
      const { headers } = await api('/api/settings');
      state.profilesVersion = headers.get('x-config-version') || '';
    } catch {
      /* La versión es opcional: el servidor acepta PUT sin cabecera. */
    }
    return state.profilesVersion;
  }

  function normalizeProfile(raw, index) {
    const source = raw && typeof raw === 'object' ? raw : {};
    const fallback = DEFAULT_PROFILES[index] || DEFAULT_PROFILES[0];
    const id = String(source.id ?? source.key ?? fallback.id ?? `profile-${index}`);
    const name = String(source.name ?? source.label ?? source.title ?? fallback.name ?? id);
    const planRaw = String(source.plan ?? source.powerPlan ?? fallback.plan ?? 'balanced').toLowerCase();
    const plan = ['high', 'performance', 'max'].includes(planRaw)
      ? 'high'
      : ['saver', 'power-saver', 'low', 'ahorro'].includes(planRaw)
        ? 'saver'
        : 'balanced';
    return {
      ...source,
      id,
      name,
      icon: String(source.icon ?? fallback.icon ?? '🎛️'),
      description: String(source.description ?? source.desc ?? fallback.description ?? ''),
      volume: clamp(Number(source.volume ?? source.vol ?? fallback.volume ?? 50) || 0, 0, 100),
      plan,
      silent: !!(source.silent ?? source.muted ?? source.quiet ?? fallback.silent),
    };
  }

  async function loadProfiles(force = false) {
    if (state.profilesLoading) return;
    state.profilesLoading = true;
    const grid = $('#profile-grid');
    if (grid) grid.classList.add('is-loading');
    try {
      const { body, headers } = await api('/api/profiles');
      const list = Array.isArray(body) ? body : (Array.isArray(body?.profiles) ? body.profiles : []);
      state.profiles = (list.length ? list : DEFAULT_PROFILES)
        .slice(0, 3)
        .map((profile, index) => normalizeProfile(profile, index));
      const active = state.profiles.find((profile) => profile.active);
      if (active) state.activeProfile = String(active.id);
      const version = headers.get('x-config-version');
      if (version) state.profilesVersion = version;
      renderProfiles();
    } catch (error) {
      if (grid) grid.innerHTML = `<div class="empty" style="grid-column:1/-1">No se pudieron cargar los perfiles: ${esc(error.message)}</div>`;
      toast(`Perfiles: ${error.message}`, 'err');
    } finally {
      state.profilesLoading = false;
      if (grid) grid.classList.remove('is-loading');
    }
  }

  function renderProfiles() {
    const host = $('#profile-grid');
    if (!host) return;
    const profiles = Array.isArray(state.profiles) ? state.profiles : [];
    if (!profiles.length) {
      host.innerHTML = '<div class="empty" style="grid-column:1/-1">No hay perfiles disponibles.</div>';
      return;
    }
    const planOptions = [['high', 'Alto'], ['balanced', 'Equilibrado'], ['saver', 'Ahorro']];
    host.innerHTML = profiles.map((profile, index) => {
      const id = esc(profile.id || `profile-${index}`);
      const name = esc(profile.name || `Perfil ${index + 1}`);
      const icon = esc(profile.icon || '🎛️');
      const description = esc(profile.description || '');
      const volume = clamp(Number(profile.volume) || 0, 0, 100);
      const plan = ['high', 'balanced', 'saver'].includes(profile.plan) ? profile.plan : 'balanced';
      const planLabel = plan === 'high' ? 'Rendimiento alto' : plan === 'saver' ? 'Ahorro' : 'Equilibrado';
      const silent = !!profile.silent;
      const active = String(profile.id) === String(state.activeProfile);
      const options = planOptions.map(([value, label]) => `<option value="${value}"${value === plan ? ' selected' : ''}>${label}</option>`).join('');
      return `<article class="profile-card${active ? ' active' : ''}" data-profile-id="${id}">
        <div class="p-top"><span class="p-ico">${icon}</span><div class="grow"><strong>${name}</strong><div class="p-sub">${planLabel}</div></div></div>
        <p>${description}</p>
        <div class="p-sliders">
          <label>Volumen <input type="range" min="0" max="100" value="${volume}" data-profile-volume></label>
          <label>Plan <select class="select" data-profile-plan>${options}</select></label>
          <label>Silencio <input type="checkbox" data-profile-silent${silent ? ' checked' : ''}></label>
        </div>
        <div class="row wrap" style="margin-top:10px;gap:8px">
          <button class="btn small primary" type="button" data-profile-save>Guardar</button>
          <button class="btn small" type="button" data-profile-apply>Aplicar</button>
        </div>
      </article>`;
    }).join('');
  }

  async function saveProfiles(button) {
    if (!state.profiles.length) {
      toast('No hay perfiles para guardar.', 'warn');
      return;
    }
    const original = button?.textContent || 'Guardar';
    if (button) {
      button.disabled = true;
      button.textContent = 'Guardando…';
    }
    try {
      const version = await ensureConfigVersion();
      const headers = version ? { 'x-config-version': version } : {};
      const profiles = state.profiles.map((profile) => ({
        id: profile.id,
        name: profile.name,
        icon: profile.icon,
        description: profile.description,
        powerPlan: profile.plan,
        volume: profile.volume,
        muted: !!profile.silent,
      }));
      const { body } = await api('/api/settings', { method: 'PUT', headers, body: { profiles } });
      state.profilesVersion = body?.version || state.profilesVersion || version;
      state.configVersion = state.profilesVersion || state.configVersion;
      state.lastConfigLoad = 0;
      toast('Perfiles guardados.', 'ok');
    } catch (error) {
      if (error.status === 409) {
        toast('Los perfiles cambiaron en otra pestaña. Recarga antes de guardar.', 'warn', 7000);
      } else {
        toast(`No se pudieron guardar los perfiles: ${error.message}`, 'err');
      }
    } finally {
      if (button) {
        button.disabled = false;
        button.textContent = original;
      }
    }
  }

  async function applyProfile(id, name, button) {
    if (!id) return;
    const original = button?.textContent || 'Aplicar';
    if (button) {
      button.disabled = true;
      button.textContent = 'Aplicando…';
    }
    try {
      const { body } = await api('/api/profiles/apply', { method: 'POST', body: { id } });
      if (body && body.ok === false) {
        toast(body.error || 'No se pudo aplicar el perfil.', 'err');
        return;
      }
      state.activeProfile = String(id);
      renderProfiles();
      toast(body?.message || `Perfil ${name || id} aplicado.`, 'ok');
    } catch (error) {
      toast(`No se pudo aplicar el perfil: ${error.message}`, 'err');
    } finally {
      if (button) {
        button.disabled = false;
        button.textContent = original;
      }
    }
  }

  function processSkeletonRows() {
    return Array.from({ length: 3 }, () => '<tr class="skeleton-row"><td><span class="skeleton skeleton-line"></span></td><td><span class="skeleton skeleton-line sm"></span></td><td><span class="skeleton skeleton-line sm"></span></td><td><span class="skeleton skeleton-line sm"></span></td><td><span class="skeleton skeleton-line xs"></span></td></tr>').join('');
  }

  async function loadProcesses(force = false, silent = false) {
    if (state.processesLoading) return;
    if (!force && Date.now() - state.lastProcLoad < 2000) return;
    state.processesLoading = true;
    state.lastProcLoad = Date.now();
    const bodyHost = $('#proc-body');
    if (bodyHost && !state.processes.length) bodyHost.innerHTML = processSkeletonRows();
    try {
      let response;
      try {
        response = await api('/api/processes');
      } catch (error) {
        if (error.status === 404) response = await api('/api/procs');
        else throw error;
      }
      const raw = response.body;
      const list = Array.isArray(raw) ? raw : (Array.isArray(raw?.processes) ? raw.processes : []);
      state.processes = list.map((proc) => ({
        pid: Number(proc.pid) || 0,
        name: proc.name || proc.process || '—',
        cpu: Number(proc.cpu) || 0,
        memMb: Number(proc.memMb ?? proc.mem_mb ?? proc.ramMb ?? proc.memoryMb) || 0,
      })).filter((proc) => proc.pid > 0);
      renderProcesses();
    } catch (error) {
      if (bodyHost) bodyHost.innerHTML = `<tr class="table-empty"><td colspan="5">No se pudieron cargar los procesos: ${esc(error.message)}</td></tr>`;
      if (!silent) toast(`Procesos: ${error.message}`, 'err');
    } finally {
      state.processesLoading = false;
    }
  }

  function renderProcesses() {
    const host = $('#proc-body');
    if (!host) return;
    const query = normalizeText($('#proc-search')?.value || '');
    const matches = state.processes
      .filter((proc) => !query || normalizeText(`${proc.name} ${proc.pid}`).includes(query))
      .sort((a, b) => (b.cpu - a.cpu) || (b.memMb - a.memMb));
    const list = matches.slice(0, 15);
    if (!list.length) {
      host.innerHTML = `<tr class="table-empty"><td colspan="5">${state.processes.length ? 'Sin procesos que coincidan.' : 'No hay datos de procesos.'}</td></tr>`;
      return;
    }
    const maxCpu = Math.max(1, ...list.map((proc) => proc.cpu));
    const maxMem = Math.max(1, ...list.map((proc) => proc.memMb));
    host.innerHTML = list.map((proc) => {
      const cpuWidth = clamp((proc.cpu / maxCpu) * 100, 0, 100);
      const memWidth = clamp((proc.memMb / maxMem) * 100, 0, 100);
      return `<tr data-pid="${proc.pid}">
        <td class="p-name" title="${esc(proc.name)}">${esc(truncate(proc.name, 42))}</td>
        <td class="mono">${proc.pid}</td>
        <td><div class="p-meter"><div class="bar"><i style="width:${cpuWidth.toFixed(1)}%"></i></div><span>${proc.cpu.toFixed(1)}%</span></div></td>
        <td><div class="p-meter"><div class="bar"><i style="width:${memWidth.toFixed(1)}%"></i></div><span>${proc.memMb.toFixed(0)} MB</span></div></td>
        <td><button class="btn small ghost" type="button" data-kill="${proc.pid}" title="Cerrar ${esc(proc.name)}">🗙</button></td>
      </tr>`;
    }).join('');
  }

  async function killProcess(pid, name, button) {
    if (!pid) return;
    const original = button?.textContent || '🗙';
    if (button) {
      button.disabled = true;
      button.textContent = '…';
    }
    try {
      try {
        await api('/api/processes/kill', { method: 'POST', body: { pid } });
      } catch (error) {
        if (error.status === 404) await api(`/api/procs/${pid}`, { method: 'DELETE' });
        else throw error;
      }
      toast(`Proceso ${name || pid} cerrado.`, 'ok');
      await loadProcesses(true, true);
    } catch (error) {
      toast(`No se pudo cerrar ${name || pid}: ${error.message}`, 'err');
    } finally {
      if (button) {
        button.disabled = false;
        button.textContent = original;
      }
    }
  }

  function startProcPoll() {
    stopProcPoll();
    state.procTimer = setInterval(() => {
      if (state.view !== 'system') {
        stopProcPoll();
        return;
      }
      loadProcesses(true, true);
    }, 5000);
  }

  function stopProcPoll() {
    if (state.procTimer) {
      clearInterval(state.procTimer);
      state.procTimer = null;
    }
  }

  async function loadSystem(force = false) {
    await Promise.allSettled([loadProfiles(force), loadProcesses(force, true)]);
  }

  async function powerAction(action, button) {
    if (!action) return;
    if (action === 'sleep' && !confirm('La sesión quedará suspendida. ¿Continuar?')) return;
    if (action === 'display-off' && !confirm('La pantalla se apagará. Se recupera moviendo el ratón o pulsando una tecla. ¿Continuar?')) return;
    if (button) button.disabled = true;
    try {
      const { body } = await api(`/api/power/${encodeURIComponent(action)}`, { method: 'POST' });
      if (body && body.ok === false) {
        toast(body.error || 'La acción de energía no se pudo completar.', 'warn');
        return;
      }
      const message = action === 'lock'
        ? 'Sesión bloqueada.'
        : action === 'display-off'
          ? 'Pantalla apagada. Mueve el ratón o pulsa una tecla para recuperarla.'
          : 'Equipo suspendido.';
      toast(message, 'ok');
    } catch (error) {
      toast(`Energía: ${error.message}`, 'err');
    } finally {
      if (button) button.disabled = false;
    }
  }

  function prefillLaunchDir() {
    const input = $('#launch-dir');
    if (!input || input.value.trim()) return;
    let saved = '';
    try { saved = localStorage.getItem(LAUNCH_DIR_KEY) || ''; } catch { /* almacenamiento no disponible */ }
    const sessionDir = state.work?.sessions?.[0]?.directory || '';
    const directory = saved || sessionDir;
    if (directory) input.value = directory;
  }

  async function launchTool(tool, button) {
    const input = $('#launch-dir');
    let saved = '';
    try { saved = localStorage.getItem(LAUNCH_DIR_KEY) || ''; } catch { /* almacenamiento no disponible */ }
    const directory = String(input?.value || saved || '').trim();
    if (!directory) {
      toast('Indica una carpeta de trabajo para lanzar la sesión.', 'warn');
      goView('system');
      setTimeout(() => $('#launch-dir')?.focus(), 80);
      return;
    }
    const target = button || $('#launch-run');
    const original = target?.textContent || '';
    if (target) {
      target.disabled = true;
      target.textContent = 'Lanzando…';
    }
    try {
      const { body } = await api('/api/work/launch', { method: 'POST', body: { tool, directory } });
      if (body && body.ok === false) {
        toast(body.error || 'No se pudo lanzar la sesión.', 'err');
        return;
      }
      try { localStorage.setItem(LAUNCH_DIR_KEY, directory); } catch { /* almacenamiento no disponible */ }
      if (input) input.value = directory;
      toast(`${toolLabel(tool)} lanzado en ${directory}.`, 'ok');
      setTimeout(() => loadWork(true), 1200);
    } catch (error) {
      toast(`Lanzador: ${error.message}`, 'err');
    } finally {
      if (target) {
        target.disabled = false;
        target.textContent = original;
      }
    }
  }

  // ---------------------------------------------------------------- palette
  function paletteProfileList() {
    return (Array.isArray(state.profiles) && state.profiles.length ? state.profiles : DEFAULT_PROFILES).slice(0, 3);
  }

  function buildPaletteActions() {
    const actions = [];
    const views = [
      ['command', 'Centro de Mando', 'Vista general del PC', 'dashboard,inicio,centro,mando,resumen'],
      ['agents', 'Agentes', 'Sesiones, límites y servicios IA', 'agentes,ia,sessions,work,limites,servicios'],
      ['music', 'Música', 'Reproductor, cola y letras', 'musica,spotify,reproductor,letras,cola'],
      ['control', 'Control Deck', 'Atajos y configuración', 'control,deck,atajos,config'],
      ['system', 'Sistema', 'Perfiles, energía, procesos y lanzador', 'sistema,perfiles,procesos,energia,lanzador'],
      ['settings', 'Ajustes', 'Agente, red local y dispositivos', 'ajustes,settings,config,red,dispositivos'],
    ];
    views.forEach(([view, label, meta, keywords]) => {
      actions.push({
        id: `view:${view}`,
        label: `Ir a ${label}`,
        meta,
        keywords,
        icon: '↗',
        run: () => goView(view),
      });
    });
    paletteProfileList().forEach((profile) => {
      actions.push({
        id: `profile:${profile.id}`,
        label: `Aplicar perfil ${profile.name}`,
        meta: 'Perfiles',
        keywords: `perfil profile ${profile.name} ${profile.id} ${profile.description || ''}`,
        icon: profile.icon || '🎛️',
        run: () => applyProfile(profile.id, profile.name),
      });
    });
    actions.push(
      { id: 'power:lock', label: 'Bloquear sesión', meta: 'Energía', keywords: 'bloquear lock seguridad energia', icon: '🔒', run: () => powerAction('lock') },
      { id: 'power:display', label: 'Apagar pantalla', meta: 'Energía', keywords: 'apagar pantalla display monitor off energia', icon: '🌙', run: () => powerAction('display-off') },
      { id: 'power:sleep', label: 'Suspender equipo', meta: 'Energía', keywords: 'suspender sleep dormir energia', icon: '⏾', run: () => powerAction('sleep') },
    );
    [['opencode', 'OpenCode'], ['claude', 'Claude Code'], ['codex', 'Codex']].forEach(([tool, label]) => {
      actions.push({
        id: `launch:${tool}`,
        label: `Lanzar ${label}`,
        meta: 'Lanzador IA',
        keywords: `lanzar launch ${tool} ${label} terminal carpeta`,
        icon: '🚀',
        run: () => launchTool(tool),
      });
    });
    actions.push(
      { id: 'media:toggle', label: 'Reproducir / pausar', meta: 'Música', keywords: 'reproducir pausar play pause media', icon: '⏯', run: () => mediaAction('/api/media/play-pause') },
      { id: 'media:next', label: 'Siguiente pista', meta: 'Música', keywords: 'siguiente next cancion media', icon: '⏭', run: () => mediaAction('/api/media/next') },
      { id: 'media:open', label: 'Abrir Música', meta: 'Música', keywords: 'abrir musica reproductor spotify', icon: '🎵', run: () => goView('music') },
      { id: 'refresh:all', label: 'Refrescar datos', meta: 'Sistema', keywords: 'refrescar actualizar refresh reload datos', icon: '↻', run: () => refreshAll() },
    );
    return actions;
  }

  function goView(view) {
    if (!VIEW_META[view]) {
      toast('Vista no disponible.', 'warn');
      return;
    }
    if (view === 'system' && !$('#view-system')) {
      toast('La vista Sistema aún no está disponible.', 'warn');
      return;
    }
    setView(view);
  }

  async function refreshAll() {
    await Promise.allSettled([pollState(), refreshMedia()]);
    if (state.view === 'agents') await loadWork(true);
    if (state.view === 'system') await loadSystem(true);
    if (state.view === 'music') {
      await Promise.allSettled([loadSpotify(true), loadQueue(true), loadPlaylists(true)]);
    }
    if (state.view === 'control' || state.view === 'settings') await loadConfig(true);
    if (state.view === 'settings') await loadSettings();
    toast('Datos actualizados.', 'ok', 1600);
  }

  function openPalette() {
    const palette = $('#palette');
    if (!palette) return;
    state.paletteOpen = true;
    palette.hidden = false;
    document.body.classList.add('palette-open');
    document.body.style.overflow = 'hidden';
    const input = $('#palette-input');
    if (input) input.value = '';
    renderPalette('');
    if (input) {
      input.focus();
      if (typeof input.select === 'function') input.select();
    }
  }

  function closePalette() {
    const palette = $('#palette');
    if (!palette) return;
    state.paletteOpen = false;
    palette.hidden = true;
    document.body.classList.remove('palette-open');
    document.body.style.overflow = '';
  }

  function togglePalette() {
    if (state.paletteOpen) closePalette();
    else openPalette();
  }

  function setPaletteActive(index) {
    const items = $$('#palette-results .palette-item');
    if (!items.length) {
      state.paletteIndex = -1;
      return;
    }
    const next = ((index % items.length) + items.length) % items.length;
    state.paletteIndex = next;
    items.forEach((item, i) => item.classList.toggle('active', i === next));
    items[next].scrollIntoView({ block: 'nearest' });
  }

  function movePalette(delta) {
    setPaletteActive((state.paletteIndex < 0 ? 0 : state.paletteIndex) + delta);
  }

  function renderPalette(query = '') {
    const host = $('#palette-results');
    if (!host) return;
    const normalized = normalizeText(String(query).trim());
    const all = buildPaletteActions();
    const filtered = normalized
      ? all.filter((action) => normalizeText(`${action.label} ${action.meta} ${action.keywords}`).includes(normalized))
      : all;
    state.paletteActions = filtered;
    state.paletteIndex = filtered.length ? 0 : -1;
    host.scrollTop = 0;
    if (!filtered.length) {
      host.innerHTML = `<div class="palette-empty">Sin resultados para “${esc(String(query).trim())}”.</div>`;
      return;
    }
    host.innerHTML = filtered.map((action, index) => `<button class="palette-item${index === 0 ? ' active' : ''}" type="button" data-action="${esc(action.id)}">
      <span class="pi-ic">${esc(action.icon || '•')}</span>
      <div class="pi-body"><div class="pi-title">${esc(action.label)}</div><div class="pi-meta">${esc(action.meta || '')}</div></div>
      <span class="pi-key"></span>
    </button>`).join('');
  }

  function runPaletteAction(id) {
    const action = state.paletteActions.find((item) => item.id === id);
    if (!action) return;
    closePalette();
    try {
      const result = action.run();
      if (result && typeof result.then === 'function') {
        result.catch((error) => toast(error?.message || 'La acción falló.', 'err'));
      }
    } catch (error) {
      toast(error?.message || 'La acción falló.', 'err');
    }
  }

  // ---------------------------------------------------------------- mini player
  function updateMiniPlayer() {
    const host = $('#mini-player');
    if (!host) return;
    const media = state.media || {};
    const has = !!(media.title || media.artist);
    const visible = has && state.view !== 'music';
    host.hidden = !visible;
    if (!visible) return;

    const title = media.title || media.artist || '—';
    const artist = media.artist || 'Artista desconocido';
    const titleEl = host.querySelector('#player-title');
    const artistEl = host.querySelector('#player-artist');
    const cover = host.querySelector('#mini-cover');
    const progress = host.querySelector('#player-progress');
    const toggle = host.querySelector('#mini-toggle');

    if (titleEl) titleEl.textContent = title;
    if (artistEl) artistEl.textContent = media.album ? `${artist} · ${media.album}` : artist;

    if (cover) {
      const url = media.art ? (media.artUrl || `/api/media/art?v=${media.artVersion || 0}`) : '';
      if (url) {
        if (cover.dataset.url !== url) {
          cover.dataset.url = url;
          cover.src = url;
        }
        cover.alt = title;
        cover.style.display = '';
      } else {
        cover.removeAttribute('src');
        cover.dataset.url = '';
        cover.alt = '';
        cover.style.display = 'none';
      }
    }

    const duration = Number(media.durMs) || 0;
    const position = currentPosition();
    if (progress) progress.style.width = duration > 0 ? `${clamp((position / duration) * 100, 0, 100)}%` : '0%';

    if (toggle) {
      const playing = !!media.playing;
      toggle.textContent = playing ? '⏸' : '▶';
      toggle.title = playing ? 'Pausar' : 'Reproducir';
      toggle.setAttribute('aria-label', playing ? 'Pausar' : 'Reproducir');
    }
  }

  // ---------------------------------------------------------------- view
  function setView(view, push = true) {
    if (!VIEW_META[view]) view = 'command';
    state.view = view;
    if (view !== 'system') stopProcPoll();
    $$('.nav-item').forEach((item) => item.classList.toggle('active', item.dataset.view === view));
    $$('.view').forEach((section) => section.classList.toggle('active', section.id === `view-${view}`));
    $('#view-title').textContent = VIEW_META[view][0];
    $('#view-sub').textContent = VIEW_META[view][1];
    if (push && location.hash !== `#${view}`) history.replaceState(null, '', `#${view}`);
    if (view === 'agents') loadWork();
    if (view === 'music') { loadSpotify(); maybeLoadLyrics(); loadQueue(); loadPlaylists(); }
    if (view === 'control') loadConfig();
    if (view === 'system') {
      if ($('#view-system')) {
        prefillLaunchDir();
        loadSystem();
        startProcPoll();
      } else {
        stopProcPoll();
      }
    }
    if (view === 'settings') loadSettings();
    if (view === 'command') drawChart();
    updateMiniPlayer();
  }

  // ---------------------------------------------------------------- bindings
  function bind() {
    $$('.nav-item').forEach((item) => item.addEventListener('click', () => setView(item.dataset.view)));
    $$('[data-go]').forEach((button) => button.addEventListener('click', () => setView(button.dataset.go)));
    $('#refresh-btn').addEventListener('click', async () => {
      const button = $('#refresh-btn');
      button.classList.add('spin');
      try {
        await pollState();
        await refreshMedia();
        if (state.view === 'agents') await loadWork(true);
        if (state.view === 'music') { await loadSpotify(true); await loadQueue(true); await loadPlaylists(true); }
        if (state.view === 'control' || state.view === 'settings') await loadConfig(true);
        if (state.view === 'settings') await loadSettings();
        toast('Datos actualizados.', 'ok', 1800);
      } finally {
        setTimeout(() => button.classList.remove('spin'), 500);
      }
    });

    // media controls
    $('#hero-play').addEventListener('click', () => mediaAction('/api/media/play-pause'));
    $('#mini-play').addEventListener('click', () => mediaAction('/api/media/play-pause'));
    $('#np-play').addEventListener('click', () => mediaAction('/api/media/play-pause'));
    $('#mini-prev').addEventListener('click', () => mediaAction('/api/media/previous'));
    $('#np-prev').addEventListener('click', () => mediaAction('/api/media/previous'));
    $('#mini-next').addEventListener('click', () => mediaAction('/api/media/next'));
    $('#np-next').addEventListener('click', () => mediaAction('/api/media/next'));
    $('#np-shuffle').addEventListener('click', () => mediaAction('/api/media/shuffle'));
    $('#np-mute').addEventListener('click', () => mediaAction('/api/media/volume', { muted: !state.audio.muted }));

    $('#np-progress').addEventListener('click', (event) => {
      const dur = Number(state.media.durMs) || 0;
      if (!dur) return;
      const rect = event.currentTarget.getBoundingClientRect();
      const ratio = clamp((event.clientX - rect.left) / rect.width, 0, 1);
      mediaAction('/api/media/seek', { positionMs: Math.round(dur * ratio) });
    });

    $('#volume-slider').addEventListener('input', (event) => {
      const value = Number(event.target.value) || 0;
      $('#volume-val').textContent = `${value}%`;
      clearTimeout(state.volumeTimer);
      state.volumeTimer = setTimeout(async () => {
        try {
          const { body } = await api('/api/media/volume', { method: 'POST', body: { volume: value } });
          state.audio = body || state.audio;
          updateAudioUI();
        } catch (error) {
          toast(`Volumen: ${error.message}`, 'err');
        }
      }, 120);
    });

    // lyrics
    $('#lyrics').addEventListener('scroll', () => {
      state.lyricsUserScrollAt = Date.now();
      state.lyricsAuto = false;
      clearTimeout(state.lyricsAutoTimer);
      state.lyricsAutoTimer = setTimeout(() => { state.lyricsAuto = true; }, 7000);
    });
    $('#lyrics').addEventListener('click', (event) => {
      const line = event.target.closest('.lyric-line[data-time]');
      if (!line) return;
      mediaAction('/api/media/seek', { positionMs: Number(line.dataset.time) });
    });
    $('#lyrics').addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' && event.key !== ' ') return;
      const line = event.target.closest('.lyric-line[data-time]');
      if (!line) return;
      event.preventDefault();
      mediaAction('/api/media/seek', { positionMs: Number(line.dataset.time) });
    });

    // spotify
    $('#spotify-save').addEventListener('click', () => saveSpotifyClient($('#spotify-client-id'), $('#spotify-save')));
    $('#spotify-link').addEventListener('click', startSpotifyAuth);
    $('#spotify-refresh').addEventListener('click', () => loadSpotify(true).then(() => toast('Estado de Spotify actualizado.', 'ok', 1600)));
    $('#spotify-copy').addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText('http://127.0.0.1:8765/api/media/spotify/callback');
        toast('Redirect URI copiada.', 'ok', 1600);
      } catch {
        toast('No se pudo copiar automáticamente.', 'warn');
      }
    });
    $('#queue-refresh').addEventListener('click', () => loadQueue(true));
    $('#playlists-refresh').addEventListener('click', () => loadPlaylists(true));
    $('#queue-list').addEventListener('click', async (event) => {
      const row = event.target.closest('[data-uri]');
      if (!row) return;
      try {
        await api('/api/media/spotify/play-track', { method: 'POST', body: { uri: row.dataset.uri } });
        toast('Reproduciendo en Spotify.', 'ok');
        setTimeout(refreshMedia, 900);
      } catch (error) {
        toast(`Spotify: ${error.message}`, 'err');
      }
    });
    $('#playlist-list').addEventListener('click', async (event) => {
      const row = event.target.closest('[data-uri]');
      if (!row) return;
      try {
        await api('/api/media/spotify/play-playlist', { method: 'POST', body: { uri: row.dataset.uri } });
        toast('Playlist enviada a Spotify.', 'ok');
        setTimeout(refreshMedia, 900);
      } catch (error) {
        toast(`Spotify: ${error.message}`, 'err');
      }
    });

    // config
    $('#config-search').addEventListener('input', applyConfigFilter);
    $('#config-save').addEventListener('click', saveConfig);
    $('#config-reload').addEventListener('click', () => loadConfig(true));
    $('#config-expand').addEventListener('click', () => {
      const anyClosed = $$('#config-tree details').some((node) => !node.open);
      $$('#config-tree details').forEach((node) => { node.open = anyClosed; });
      $('#config-expand').textContent = anyClosed ? 'Contraer' : 'Expandir';
    });

    // settings
    $('#lan-save').addEventListener('click', saveLan);
    $('#settings-spotify-save').addEventListener('click', () => saveSpotifyClient($('#settings-spotify-client'), $('#settings-spotify-save')));
    $('#settings-spotify-link').addEventListener('click', startSpotifyAuth);
    $('#pair-btn').addEventListener('click', startPairing);
    $('#phones-refresh').addEventListener('click', () => loadSettings().then(() => toast('Dispositivos actualizados.', 'ok', 1600)));

    // system
    $('#system-refresh')?.addEventListener('click', async (event) => {
      const button = event.currentTarget;
      const original = button.textContent;
      button.disabled = true;
      button.textContent = 'Actualizando…';
      try {
        await loadSystem(true);
        toast('Sistema actualizado.', 'ok', 1600);
      } finally {
        button.disabled = false;
        button.textContent = original;
      }
    });
    $('#proc-refresh')?.addEventListener('click', async (event) => {
      const button = event.currentTarget;
      const original = button.textContent;
      button.disabled = true;
      button.textContent = 'Refrescando…';
      try {
        await loadProcesses(true);
        toast('Procesos actualizados.', 'ok', 1600);
      } finally {
        button.disabled = false;
        button.textContent = original;
      }
    });
    $('#proc-search')?.addEventListener('input', () => renderProcesses());
    $('#proc-body')?.addEventListener('click', (event) => {
      const button = event.target.closest('[data-kill]');
      if (!button) return;
      const row = button.closest('tr');
      const name = row?.querySelector('.p-name')?.textContent || 'proceso';
      const pid = Number(button.dataset.kill) || 0;
      if (!pid) return;
      if (!confirm(`¿Cerrar ${name} (PID ${pid})?`)) return;
      killProcess(pid, name, button);
    });
    const onProfileEdit = (event) => {
      const card = event.target.closest('[data-profile-id]');
      if (!card) return;
      const profile = state.profiles.find((item) => String(item.id) === card.dataset.profileId);
      if (!profile) return;
      if (event.target.matches('[data-profile-volume]')) profile.volume = clamp(Number(event.target.value) || 0, 0, 100);
      else if (event.target.matches('[data-profile-plan]')) profile.plan = event.target.value;
      else if (event.target.matches('[data-profile-silent]')) profile.silent = !!event.target.checked;
    };
    $('#profile-grid')?.addEventListener('input', onProfileEdit);
    $('#profile-grid')?.addEventListener('change', onProfileEdit);
    $('#profile-grid')?.addEventListener('click', (event) => {
      const card = event.target.closest('[data-profile-id]');
      if (!card) return;
      const profile = state.profiles.find((item) => String(item.id) === card.dataset.profileId);
      if (!profile) return;
      if (event.target.closest('[data-profile-save]')) saveProfiles(event.target.closest('button'));
      else if (event.target.closest('[data-profile-apply]')) applyProfile(profile.id, profile.name, event.target.closest('button'));
    });
    $('#launch-run')?.addEventListener('click', () => launchTool($('#launch-tool')?.value || 'opencode', $('#launch-run')));
    document.addEventListener('click', (event) => {
      const button = event.target.closest('[data-power]');
      if (!button || button.disabled) return;
      powerAction(button.dataset.power, button);
    });

    // agents
    $('#agent-search')?.addEventListener('input', (event) => {
      state.agentQuery = event.target.value;
      renderAgents();
    });
    $('#agent-filters')?.addEventListener('click', (event) => {
      const button = event.target.closest('[data-agent-filter]');
      if (!button) return;
      state.agentFilter = button.dataset.agentFilter || 'all';
      $$('[data-agent-filter]', event.currentTarget).forEach((chip) => chip.classList.toggle('active', chip === button));
      renderAgents();
    });

    // command palette
    $('#palette-trigger')?.addEventListener('click', openPalette);
    $('#palette')?.addEventListener('click', (event) => {
      if (event.target === event.currentTarget) closePalette();
    });
    $('#palette-input')?.addEventListener('input', (event) => renderPalette(event.target.value));
    $('#palette-input')?.addEventListener('keydown', (event) => {
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        movePalette(1);
      } else if (event.key === 'ArrowUp') {
        event.preventDefault();
        movePalette(-1);
      } else if (event.key === 'Enter') {
        event.preventDefault();
        const action = state.paletteActions[state.paletteIndex];
        if (action) runPaletteAction(action.id);
      } else if (event.key === 'Escape') {
        event.preventDefault();
        closePalette();
      }
    });
    $('#palette-results')?.addEventListener('click', (event) => {
      const item = event.target.closest('.palette-item');
      if (item) runPaletteAction(item.dataset.action);
    });
    $('#palette-results')?.addEventListener('mousemove', (event) => {
      const item = event.target.closest('.palette-item');
      if (!item) return;
      const items = $$('#palette-results .palette-item');
      const index = items.indexOf(item);
      if (index >= 0 && index !== state.paletteIndex) setPaletteActive(index);
    });
    document.addEventListener('keydown', (event) => {
      if ((event.ctrlKey || event.metaKey) && !event.altKey && (event.key === 'k' || event.key === 'K')) {
        event.preventDefault();
        togglePalette();
        return;
      }
      if (state.paletteOpen && event.key === 'Escape') {
        event.preventDefault();
        closePalette();
      }
    });

    // mini player
    const miniPlayer = $('#mini-player');
    if (miniPlayer) {
      miniPlayer.addEventListener('click', (event) => {
        if (!event.target.closest('button')) setView('music');
      });
      miniPlayer.querySelector('#mini-open')?.addEventListener('click', () => setView('music'));
      miniPlayer.querySelector('#mini-toggle')?.addEventListener('click', () => mediaAction('/api/media/play-pause'));
      miniPlayer.querySelector('#player-next')?.addEventListener('click', () => mediaAction('/api/media/next'));
    }

    window.addEventListener('resize', () => drawChart());
    window.addEventListener('hashchange', () => setView(location.hash.slice(1) || 'command', false));
  }

  function startClock() {
    const update = () => {
      const now = new Date();
      $('#clock').textContent = now.toLocaleTimeString('es-ES', { hour: '2-digit', minute: '2-digit' });
    };
    update();
    setInterval(update, 5000);
    setInterval(tickMedia, 250);
    setInterval(() => {
      if (state.view === 'agents') loadWork();
      if (state.view === 'music' && state.spotify?.linked) {
        loadQueue();
        loadPlaylists();
      }
    }, 12000);
    setInterval(() => { if (!state.connected || Date.now() - state.lastFrame > 4000) pollState(); }, 4000);
    setInterval(() => {
      if (state.view === 'music' && state.spotify?.linked) loadSpotify(true);
    }, 45_000);
  }

  function connectStream() {
    if (!('EventSource' in window)) {
      setConnection(false, 'polling');
      pollState();
      return;
    }
    const es = new EventSource('/api/stream');
    state.es = es;
    es.addEventListener('state', (event) => {
      try { applyState(JSON.parse(event.data)); } catch { /* ignore malformed frame */ }
    });
    es.onopen = () => setConnection(true, 'SSE · en vivo');
    es.onerror = () => {
      setConnection(false, 'reconectando');
      if (es.readyState === EventSource.CLOSED) {
        setTimeout(() => {
          if (state.es === es) connectStream();
        }, 2000);
      }
    };
  }

  async function boot() {
    bind();
    setView(location.hash.slice(1) || 'command', false);
    startClock();
    connectStream();
    pollState();
    loadWork(true);
    loadSpotify(true);
    if (state.view === 'control' || state.view === 'settings') loadConfig();
    if (state.view === 'settings') loadSettings();
    setTimeout(() => { if (!state.connected) pollState(); }, 1500);
  }

  boot();
})();
