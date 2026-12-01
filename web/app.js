'use strict';

/* scale me up — client.
   No framework, no build. One canvas, one project, one honest pipeline. */

const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));

const MAX_OUTPUT_SIDE = 16384;
const MAX_OUTPUT_PIXELS = 150000000;
const DEFAULT_SETTINGS = { engine: 'auto', scale: 4, creativity: 4, tile_size: 1024, overlap: 0.25 };

const ICONS = {
  image: '<svg viewBox="0 0 16 16" fill="none"><rect x="2.2" y="3.2" width="11.6" height="9.6" rx="1" stroke="currentColor" stroke-width="1.1"/><path d="m3.4 11 3-3.2 2.2 2.1 1.6-1.7 2.4 2.8" stroke="currentColor" stroke-width="1.1"/><circle cx="5.7" cy="6.1" r=".8" fill="currentColor"/></svg>',
  eye: '<svg viewBox="0 0 16 16" fill="none"><path d="M1.8 8s2.3-4 6.2-4 6.2 4 6.2 4-2.3 4-6.2 4S1.8 8 1.8 8Z" stroke="currentColor" stroke-width="1.1"/><circle cx="8" cy="8" r="1.8" stroke="currentColor" stroke-width="1.1"/></svg>',
  eyeOff: '<svg viewBox="0 0 16 16" fill="none"><path d="M2.2 2.2 13.8 13.8" stroke="currentColor" stroke-width="1.1"/><path d="M6.1 4.3A6.6 6.6 0 0 1 8 4c3.9 0 6.2 4 6.2 4a11 11 0 0 1-2.3 2.7M4 5.4C2.6 6.5 1.8 8 1.8 8s2.3 4 6.2 4c.8 0 1.5-.2 2.2-.5" stroke="currentColor" stroke-width="1.1"/></svg>',
  up: '<svg viewBox="0 0 16 16" fill="none"><path d="m4.5 9.5 3.5-3.5 3.5 3.5" stroke="currentColor" stroke-width="1.2"/></svg>',
  down: '<svg viewBox="0 0 16 16" fill="none"><path d="m4.5 6.5 3.5 3.5 3.5-3.5" stroke="currentColor" stroke-width="1.2"/></svg>',
  close: '<svg viewBox="0 0 16 16" fill="none"><path d="m4 4 8 8M12 4l-8 8" stroke="currentColor" stroke-width="1.3"/></svg>'
};

const state = {
  health: null,
  projects: [],
  project: null,
  sourceImage: null,
  sourceUrl: '',
  baseSettings: defaults(),
  view: { scale: 1, tx: 0, ty: 0, ready: false, fitMode: false },
  vw: 0,
  vh: 0,
  dpr: 1,
  selection: null,
  drag: null,
  space: false,
  preview: null,
  pendingPreviewJob: null,
  pendingRenderJob: null,
  jobs: [],
  jobsPrimed: false,
  polling: false,
  notified: new Set(),
  notifiedBatches: new Set(),
  results: [],
  batchCreativity: new Set([0, 4, 8]),
  dialogResult: null,
  split: 50,
  toastTimer: null,
  layerSaveTimer: null,
  pendingLayerSave: null,
  layerSavePromise: Promise.resolve(),
  raf: 0,
  activity: null,
  activityDisplay: 0,
  motionLast: 0,
  previewReveal: null,
  motionRaf: 0,
  reduceMotion: window.matchMedia('(prefers-reduced-motion: reduce)').matches
};

const els = {};

function defaults() {
  return { engine: 'auto', scale: 4, creativity: 4, tile_size: 1024, overlap: 0.25 };
}

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
}

function esc(value) {
  return String(value == null ? '' : value)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function fmtInt(value) {
  return Math.round(value).toLocaleString('en-US');
}

function fmtDuration(ms) {
  if (!ms || ms < 0) return '—';
  if (ms < 1000) return Math.round(ms) + ' ms';
  if (ms < 60000) return (ms / 1000).toFixed(1) + ' s';
  return Math.floor(ms / 60000) + 'm ' + Math.round((ms % 60000) / 1000) + 's';
}

function sameRect(a, b) {
  if (!a || !b) return false;
  return Math.abs(a.x - b.x) < 0.6 && Math.abs(a.y - b.y) < 0.6 &&
    Math.abs(a.w - b.w) < 0.6 && Math.abs(a.h - b.h) < 0.6;
}

function currentLayer() {
  if (!state.project || !state.selectedLayerId) return null;
  return state.project.layers.find(function (layer) { return layer.id === state.selectedLayerId; }) || null;
}

function currentSettings() {
  const layer = currentLayer();
  return layer ? layer.settings : state.baseSettings;
}

function targetRect() {
  const layer = currentLayer();
  return layer ? layer.rect : state.selection;
}

function normalizeSettings(raw) {
  const out = defaults();
  if (!raw || typeof raw !== 'object') return out;
  if (raw.engine === 'auto' || raw.engine === 'kandinsky' || raw.engine === 'classical') out.engine = raw.engine;
  const scale = Number(raw.scale);
  if (scale === 1 || scale === 2 || scale === 4) out.scale = scale;
  const creativity = Number(raw.creativity);
  if (Number.isFinite(creativity)) out.creativity = clamp(Math.round(creativity), 0, 8);
  out.tile_size = 1024;
  const overlap = Number(raw.overlap);
  if (Number.isFinite(overlap)) out.overlap = clamp(overlap, 0, 0.5);
  return out;
}

function settingsLabel(settings) {
  return '×' + settings.scale + ' · c' + settings.creativity;
}

function engineShort(engine) {
  if (!engine) return '—';
  if (engine.indexOf('kandinsky') >= 0) return 'Kandinsky';
  if (engine.indexOf('classical') >= 0) return 'Lanczos';
  return engine;
}

async function api(path, options) {
  const response = await fetch('/api' + path, options || {});
  if (!response.ok) {
    let message = response.statusText || ('HTTP ' + response.status);
    try {
      const body = await response.json();
      if (body && body.error) message = body.error;
    } catch (ignored) {}
    throw new Error(message);
  }
  if (response.status === 204) return null;
  return response.json();
}

function jsonBody(method, payload) {
  return { method: method, headers: { 'content-type': 'application/json' }, body: JSON.stringify(payload) };
}

function resultUrl(result, variant) {
  return '/api/projects/' + encodeURIComponent(state.project.id) + '/results/' + encodeURIComponent(result.id) + '/' + variant;
}

/* ------------------------------------------------------------------ boot */

async function init() {
  cacheEls();
  bindEvents();
  buildChips();
  syncRailMode();
  resizeCanvas();

  try {
    await refreshHealth();
  } catch (ignored) {}

  try {
    const projects = await api('/projects');
    state.projects = projects;
    renderRecent();
    const wanted = location.hash.indexOf('#/p/') === 0 ? location.hash.slice(4) : '';
    if (wanted) {
      await loadProject(wanted);
    } else if (projects.length) {
      await loadProject(projects[0].id);
    } else {
      renderAll();
    }
  } catch (error) {
    toast('Could not reach the studio: ' + error.message, 'error');
    renderAll();
  }

  window.setInterval(pollJobs, 800);
  window.setInterval(refreshHealth, 6000);
}

function cacheEls() {
  els.canvas = $('#canvas');
  els.viewport = $('#viewport');
  els.empty = $('#empty');
  els.busy = $('#busy');
  els.busyLabel = $('#busyLabel');
  els.dropOverlay = $('#dropOverlay');
  els.projectName = $('#projectName');
  els.projectDims = $('#projectDims');
  els.enginePill = $('#enginePill');
  els.engineLabel = $('#engineLabel');
  els.renderBtn = $('#renderBtn');
  els.newBtn = $('#newBtn');
  els.fileInput = $('#fileInput');
  els.emptyPick = $('#emptyPick');
  els.layerList = $('#layerList');
  els.addLayerBtn = $('#addLayerBtn');
  els.addLayerBtn2 = $('#addLayerBtn2');
  els.runCount = $('#runCount');
  els.filmstrip = $('#filmstrip');
  els.queueBar = $('#queueBar');
  els.queueStage = $('#queueStage');
  els.queueProgress = $('#queueProgress');
  els.queueCount = $('#queueCount');
  els.fitBtn = $('#fitBtn');
  els.oneBtn = $('#oneBtn');
  els.zoomReadout = $('#zoomReadout');
  els.hudImage = $('#hudImage');
  els.hudSelection = $('#hudSelection');
  els.inspectorEyebrow = $('#inspectorEyebrow');
  els.inspectorTitle = $('#inspectorTitle');
  els.inspectorBadge = $('#inspectorBadge');
  els.regionInfo = $('#regionInfo');
  els.regionOutput = $('#regionOutput');
  els.useSelectionBtn = $('#useSelectionBtn');
  els.clearSelectionBtn = $('#clearSelectionBtn');
  els.scaleControl = $('#scaleControl');
  els.scaleHint = $('#scaleHint');
  els.creativity = $('#creativity');
  els.creativityValue = $('#creativityValue');
  els.layerControls = $('#layerControls');
  els.layerName = $('#layerName');
  els.layerHint = $('#layerHint');
  els.feather = $('#feather');
  els.featherValue = $('#featherValue');
  els.opacity = $('#opacity');
  els.opacityValue = $('#opacityValue');
  els.layerVisibleBtn = $('#layerVisibleBtn');
  els.layerDeleteBtn = $('#layerDeleteBtn');
  els.engineSelect = $('#engineSelect');
  els.engineHint = $('#engineHint');
  els.overlapSelect = $('#overlapSelect');
  els.previewBtn = $('#previewBtn');
  els.batchBtn = $('#batchBtn');
  els.batchChips = $('#batchChips');
  els.batchCount = $('#batchCount');
  els.batchMeta = $('#batchMeta');
  els.engineNotice = $('#engineNotice');
  els.modelFolderBtn = $('#modelFolderBtn');
  els.modelFolderHint = $('#modelFolderHint');
  els.studioDialog = $('#studioDialog');
  els.modelPathInput = $('#modelPathInput');
  els.modelFormNote = $('#modelFormNote');
  els.modelCommand = $('#modelCommand');
  els.modelCardLink = $('#modelCardLink');
  els.copyModelCmd = $('#copyModelCmd');
  els.studioClose = $('#studioClose');
  els.studioCancel = $('#studioCancel');
  els.studioSave = $('#studioSave');
  els.studioClear = $('#studioClear');
  els.recentProjects = $('#recentProjects');
  els.recentList = $('#recentList');
  els.toast = $('#toast');
  els.layersRail = $('#layersRail');
  els.setupRail = $('#setupRail');
  els.railScrim = $('#railScrim');
  els.mobileLayersBtn = $('#mobileLayersBtn');
  els.mobileSetupBtn = $('#mobileSetupBtn');
  els.resultDialog = $('#resultDialog');
  els.dialogKicker = $('#dialogKicker');
  els.dialogTitle = $('#dialogTitle');
  els.dialogMeta = $('#dialogMeta');
  els.beforeImg = $('#beforeImg');
  els.afterImg = $('#afterImg');
  els.compare = $('#compare');
  els.compareDivider = $('#compareDivider');
  els.compareRange = $('#compareRange');
  els.downloadLink = $('#downloadLink');
  els.dialogClose = $('#dialogClose');
}

function bindEvents() {
  els.newBtn.addEventListener('click', function () { els.fileInput.click(); });
  els.emptyPick.addEventListener('click', function () { els.fileInput.click(); });
  els.fileInput.addEventListener('change', function () {
    const file = els.fileInput.files && els.fileInput.files[0];
    if (file) uploadFile(file);
  });

  els.addLayerBtn.addEventListener('click', addLayer);
  els.addLayerBtn2.addEventListener('click', addLayer);
  els.previewBtn.addEventListener('click', previewRegion);
  els.batchBtn.addEventListener('click', runBatch);
  els.renderBtn.addEventListener('click', renderFull);

  els.scaleControl.addEventListener('click', function (event) {
    const button = event.target.closest('[data-scale]');
    if (!button) return;
    patchSettings({ scale: Number(button.dataset.scale) });
  });
  els.creativity.addEventListener('input', function () {
    patchSettings({ creativity: Number(els.creativity.value) });
  });
  els.engineSelect.addEventListener('change', function () {
    patchSettings({ engine: els.engineSelect.value });
  });
  els.overlapSelect.addEventListener('change', function () {
    patchSettings({ overlap: Number(els.overlapSelect.value) });
  });

  els.layerName.addEventListener('input', function () {
    const layer = currentLayer();
    if (!layer) return;
    layer.name = els.layerName.value.slice(0, 80);
    scheduleLayerSave();
    renderLayers();
  });
  els.feather.addEventListener('input', function () {
    const layer = currentLayer();
    if (!layer) return;
    layer.feather = Number(els.feather.value);
    els.featherValue.textContent = String(layer.feather);
    setRangeFill(els.feather);
    scheduleLayerSave();
  });
  els.opacity.addEventListener('input', function () {
    const layer = currentLayer();
    if (!layer) return;
    layer.opacity = clamp(Number(els.opacity.value) / 100, 0, 1);
    els.opacityValue.textContent = Math.round(layer.opacity * 100) + '%';
    setRangeFill(els.opacity);
    scheduleLayerSave();
  });
  els.layerVisibleBtn.addEventListener('click', function () {
    const layer = currentLayer();
    if (layer) toggleLayer(layer.id);
  });
  els.layerDeleteBtn.addEventListener('click', deleteLayer);
  els.useSelectionBtn.addEventListener('click', useSelectionForLayer);
  els.clearSelectionBtn.addEventListener('click', clearSelection);

  els.layerList.addEventListener('click', function (event) {
    const row = event.target.closest('[data-row]');
    if (!row) return;
    if (event.target.closest('[data-action="toggle"]')) {
      const id = row.dataset.layerId;
      if (id) toggleLayer(id);
      return;
    }
    const move = event.target.closest('[data-move]');
    if (move) {
      const id = row.dataset.layerId;
      if (id) moveLayer(id, move.dataset.move);
      return;
    }
    if (row.dataset.base === '1') {
      selectBase();
    } else if (row.dataset.layerId) {
      selectLayer(row.dataset.layerId);
    }
  });

  els.filmstrip.addEventListener('click', function (event) {
    const card = event.target.closest('[data-result]');
    if (!card) return;
    const result = state.results.find(function (item) { return item.id === card.dataset.result; });
    if (result) showResult(result);
  });

  els.recentList.addEventListener('click', function (event) {
    const button = event.target.closest('[data-project]');
    if (button) loadProject(button.dataset.project);
  });

  els.fitBtn.addEventListener('click', fitView);
  els.oneBtn.addEventListener('click', oneToOne);
  els.enginePill.addEventListener('click', openStudioSettings);
  els.modelFolderBtn.addEventListener('click', openStudioSettings);
  els.engineNotice.addEventListener('click', function (event) {
    if (event.target.closest('[data-model-settings]')) openStudioSettings();
  });
  els.studioClose.addEventListener('click', function () { els.studioDialog.close(); });
  els.studioCancel.addEventListener('click', function () { els.studioDialog.close(); });
  els.studioSave.addEventListener('click', function () { saveStudioFolder(els.modelPathInput.value); });
  els.studioClear.addEventListener('click', function () { saveStudioFolder(''); });
  els.modelPathInput.addEventListener('keydown', function (event) {
    if (event.key === 'Enter') {
      event.preventDefault();
      saveStudioFolder(els.modelPathInput.value);
    }
  });
  els.copyModelCmd.addEventListener('click', async function () {
    const command = els.modelCommand.textContent || '';
    try {
      await navigator.clipboard.writeText(command);
      toast('Download command copied.', 'ok');
    } catch (error) {
      toast('Could not copy. Select the command and copy it manually.', 'error');
      els.modelCommand.focus();
    }
  });
  els.studioDialog.addEventListener('close', function () {
    els.modelFormNote.dataset.state = '';
  });

  els.mobileLayersBtn.addEventListener('click', function () { toggleRail('layers'); });
  els.mobileSetupBtn.addEventListener('click', function () { toggleRail('setup'); });
  els.railScrim.addEventListener('click', closeRails);

  els.canvas.addEventListener('pointerdown', onPointerDown);
  els.canvas.addEventListener('pointermove', onPointerMove);
  els.canvas.addEventListener('pointerup', onPointerUp);
  els.canvas.addEventListener('pointercancel', onPointerUp);
  els.canvas.addEventListener('wheel', onWheel, { passive: false });
  els.canvas.addEventListener('dblclick', fitView);
  els.viewport.addEventListener('contextmenu', function (event) { event.preventDefault(); });

  window.addEventListener('keydown', onKeyDown);
  window.addEventListener('keyup', onKeyUp);
  const motionPreference = window.matchMedia('(prefers-reduced-motion: reduce)');
  motionPreference.addEventListener('change', function (event) {
    state.reduceMotion = event.matches;
    if (event.matches) {
      state.previewReveal = null;
      if (state.activity) state.activityDisplay = state.activity.progress;
    } else {
      startMotion();
    }
    requestDraw();
  });
  window.addEventListener('resize', function () {
    resizeCanvas();
    syncRailMode();
    if (els.resultDialog.open) sizeCompare();
  });
  window.addEventListener('hashchange', function () {
    if (location.hash.indexOf('#/p/') === 0) {
      const id = location.hash.slice(4);
      if (id && (!state.project || state.project.id !== id)) loadProject(id);
    }
  });

  let dragDepth = 0;
  window.addEventListener('dragenter', function (event) {
    if (hasFiles(event)) {
      event.preventDefault();
      dragDepth += 1;
      document.body.classList.add('dragging');
    }
  });
  window.addEventListener('dragover', function (event) {
    if (hasFiles(event)) event.preventDefault();
  });
  window.addEventListener('dragleave', function (event) {
    if (!hasFiles(event)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (dragDepth === 0) document.body.classList.remove('dragging');
  });
  window.addEventListener('drop', function (event) {
    event.preventDefault();
    dragDepth = 0;
    document.body.classList.remove('dragging');
    const file = event.dataTransfer && event.dataTransfer.files && event.dataTransfer.files[0];
    if (file) uploadFile(file);
  });

  els.compareRange.addEventListener('input', function () { setSplit(Number(els.compareRange.value)); });
  els.dialogClose.addEventListener('click', function () { els.resultDialog.close(); });
  els.resultDialog.addEventListener('click', function (event) {
    if (event.target === els.resultDialog) els.resultDialog.close();
  });

  if ('ResizeObserver' in window) {
    const observer = new ResizeObserver(function () { resizeCanvas(); });
    observer.observe(els.viewport);
  }
}

function hasFiles(event) {
  if (!event.dataTransfer) return false;
  return Array.from(event.dataTransfer.types || []).indexOf('Files') >= 0;
}

/* --------------------------------------------------------------- project */

async function refreshHealth() {
  try {
    state.health = await api('/health');
  } catch (error) {
    state.health = { engine: { state: 'error', detail: error.message, available: false } };
  }
  renderEngine();
  renderInspector();
}

async function loadProject(id) {
  setBusy(true, 'Opening project…');
  stopMotion();
  els.queueBar.hidden = true;
  try {
    const project = await api('/projects/' + encodeURIComponent(id));
    state.project = project;
    state.baseSettings = loadBaseSettings(project);
    state.selectedLayerId = null;
    state.selection = null;
    state.preview = null;
    state.pendingPreviewJob = null;
    state.pendingRenderJob = null;
    state.jobs = [];
    state.jobsPrimed = false;
    state.notified = new Set();
    if (state.layerSaveTimer) clearTimeout(state.layerSaveTimer);
    state.layerSaveTimer = null;
    state.pendingLayerSave = null;
    state.layerSavePromise = Promise.resolve();
    state.notifiedBatches = new Set();
    state.results = (project.results || []).slice();
    closeRails();
    state.sourceImage = null;
    state.sourceUrl = '';
    state.drag = null;

    if (!state.projects.some(function (item) { return item.id === project.id; })) {
      state.projects.unshift(project);
    }

    try {
      await loadSource(project);
    } catch (error) {
      toast(error.message, 'error');
    }
    state.view.ready = false;
    resizeCanvas();
    fitView();
    updateHash(project.id);
    renderAll();
    await pollJobs();
  } catch (error) {
    toast('Could not open project: ' + error.message, 'error');
  } finally {
    setBusy(false);
  }
}

function loadSource(project) {
  return new Promise(function (resolve, reject) {
    const image = new Image();
    image.decoding = 'async';
    image.onload = function () {
      state.sourceImage = image;
      state.sourceUrl = '/api/projects/' + encodeURIComponent(project.id) + '/source?v=' + encodeURIComponent(project.source.hash);
      state.view.ready = false;
      resolve();
    };
    image.onerror = function () {
      reject(new Error('The source image could not be loaded.'));
    };
    image.src = '/api/projects/' + encodeURIComponent(project.id) + '/source?v=' + encodeURIComponent(project.source.hash);
  });
}

function loadBaseSettings(project) {
  try {
    const stored = localStorage.getItem('smu:base:' + project.id);
    if (stored) return normalizeSettings(JSON.parse(stored));
  } catch (ignored) {}
  const render = (project.results || []).find(function (result) { return result.kind === 'render'; });
  return normalizeSettings(render ? render.settings : null);
}

function persistBaseSettings() {
  if (!state.project) return;
  try {
    localStorage.setItem('smu:base:' + state.project.id, JSON.stringify(state.baseSettings));
  } catch (ignored) {}
}

function updateHash(id) {
  const wanted = '#/p/' + id;
  if (location.hash !== wanted) history.replaceState(null, '', wanted);
}

async function uploadFile(file) {
  if (!file.type || file.type.indexOf('image/') !== 0) {
    toast('That file is not an image.', 'error');
    return;
  }
  setBusy(true, 'Opening ' + file.name + '…');
  try {
    const form = new FormData();
    form.append('file', file, file.name);
    const response = await fetch('/api/projects', { method: 'POST', body: form });
    if (!response.ok) {
      let message = 'Upload failed';
      try { const body = await response.json(); if (body.error) message = body.error; } catch (ignored) {}
      throw new Error(message);
    }
    const project = await response.json();
    state.projects = [project].concat(state.projects.filter(function (item) { return item.id !== project.id; }));
    await loadProject(project.id);
    toast('Opened ' + project.name, 'ok');
  } catch (error) {
    toast(error.message, 'error');
    setBusy(false);
  } finally {
    els.fileInput.value = '';
  }
}

/* ----------------------------------------------------------------- canvas */

function resizeCanvas() {
  if (!els.canvas) return;
  const rect = els.viewport.getBoundingClientRect();
  const dpr = Math.min(window.devicePixelRatio || 1, 2);
  state.vw = Math.max(1, rect.width);
  state.vh = Math.max(1, rect.height);
  state.dpr = dpr;
  const width = Math.max(1, Math.round(rect.width * dpr));
  const height = Math.max(1, Math.round(rect.height * dpr));
  if (els.canvas.width !== width || els.canvas.height !== height) {
    els.canvas.width = width;
    els.canvas.height = height;
  }
  if (state.sourceImage && (!state.view.ready || state.view.fitMode)) fitView();
  requestDraw();
}

function fitView() {
  if (!state.sourceImage) return;
  const image = state.sourceImage;
  const pad = state.vw < 640 ? 24 : 48;
  const scale = Math.min((state.vw - pad * 2) / image.naturalWidth, (state.vh - pad * 2) / image.naturalHeight, 1);
  state.view.scale = Math.max(0.01, scale);
  state.view.tx = (state.vw - image.naturalWidth * state.view.scale) / 2;
  state.view.ty = (state.vh - image.naturalHeight * state.view.scale) / 2;
  state.view.ready = true;
  state.view.fitMode = true;
  updateZoomReadout();
  requestDraw();
}

function oneToOne() {
  if (!state.sourceImage) return;
  const image = state.sourceImage;
  state.view.scale = 1;
  state.view.tx = (state.vw - image.naturalWidth) / 2;
  state.view.ty = (state.vh - image.naturalHeight) / 2;
  state.view.ready = true;
  state.view.fitMode = false;
  updateZoomReadout();
  requestDraw();
}

function updateZoomReadout() {
  els.zoomReadout.textContent = Math.round(state.view.scale * 100) + '%';
}

function pointerPoint(event) {
  const rect = els.canvas.getBoundingClientRect();
  const x = event.clientX - rect.left;
  const y = event.clientY - rect.top;
  return {
    x: x,
    y: y,
    ix: (x - state.view.tx) / state.view.scale,
    iy: (y - state.view.ty) / state.view.scale
  };
}

function imageSize() {
  return state.sourceImage ? { w: state.sourceImage.naturalWidth, h: state.sourceImage.naturalHeight } : { w: 0, h: 0 };
}

function clampPoint(point) {
  const size = imageSize();
  return { x: clamp(point.x, 0, size.w), y: clamp(point.y, 0, size.h) };
}

function selectionScreen() {
  if (!state.selection) return null;
  return {
    x: state.view.tx + state.selection.x * state.view.scale,
    y: state.view.ty + state.selection.y * state.view.scale,
    w: state.selection.w * state.view.scale,
    h: state.selection.h * state.view.scale
  };
}

function hitSelection(x, y) {
  const screen = selectionScreen();
  if (!screen) return null;
  const t = 8;
  if (Math.abs(x - screen.x) <= t && Math.abs(y - screen.y) <= t) return 'nw';
  if (Math.abs(x - (screen.x + screen.w)) <= t && Math.abs(y - screen.y) <= t) return 'ne';
  if (Math.abs(x - screen.x) <= t && Math.abs(y - (screen.y + screen.h)) <= t) return 'sw';
  if (Math.abs(x - (screen.x + screen.w)) <= t && Math.abs(y - (screen.y + screen.h)) <= t) return 'se';
  if (x >= screen.x && x <= screen.x + screen.w && y >= screen.y && y <= screen.y + screen.h) return 'move';
  return null;
}

function normalizeSelection(selection) {
  const size = imageSize();
  let x = Math.round(selection.x);
  let y = Math.round(selection.y);
  let w = Math.max(1, Math.round(selection.w));
  let h = Math.max(1, Math.round(selection.h));
  w = Math.min(w, size.w);
  h = Math.min(h, size.h);
  if (w < 8) w = Math.min(8, size.w);
  if (h < 8) h = Math.min(8, size.h);
  x = clamp(x, 0, Math.max(0, size.w - w));
  y = clamp(y, 0, Math.max(0, size.h - h));
  return { x: x, y: y, w: w, h: h };
}

function onPointerDown(event) {
  if (!state.sourceImage) return;
  if (event.button === 1 || state.space) {
    event.preventDefault();
    state.drag = {
      mode: 'pan',
      clientX: event.clientX,
      clientY: event.clientY,
      tx: state.view.tx,
      ty: state.view.ty
    };
    els.viewport.classList.add('is-panning');
    els.canvas.setPointerCapture(event.pointerId);
    return;
  }
  if (event.button !== 0) return;
  const point = pointerPoint(event);
  const hit = hitSelection(point.x, point.y);
  if (hit) {
    state.drag = {
      mode: hit,
      start: { ix: point.ix, iy: point.iy },
      startSelection: Object.assign({}, state.selection),
      moved: false
    };
  } else {
    const start = clampPoint({ x: point.ix, y: point.iy });
    if (state.selectedLayerId) {
      state.selectedLayerId = null;
      renderLayers();
      renderInspector();
    }
    state.selection = { x: start.x, y: start.y, w: 0, h: 0 };
    state.preview = null;
    state.drag = { mode: 'new', start: start, moved: false };
  }
  els.canvas.setPointerCapture(event.pointerId);
  els.viewport.classList.remove('is-pan-ready');
  updateHud();
}

function onPointerMove(event) {
  if (!state.sourceImage) return;
  if (state.drag && state.drag.mode === 'pan') {
    state.view.tx = state.drag.tx + (event.clientX - state.drag.clientX);
    state.view.ty = state.drag.ty + (event.clientY - state.drag.clientY);
    state.view.ready = true;
    state.view.fitMode = false;
    requestDraw();
    return;
  }
  if (!state.drag) {
    const point = pointerPoint(event);
    if (state.space) {
      els.canvas.style.cursor = 'grab';
      return;
    }
    const hit = hitSelection(point.x, point.y);
    if (hit === 'move') els.canvas.style.cursor = 'move';
    else if (hit === 'nw' || hit === 'se') els.canvas.style.cursor = 'nwse-resize';
    else if (hit === 'ne' || hit === 'sw') els.canvas.style.cursor = 'nesw-resize';
    else els.canvas.style.cursor = 'crosshair';
    return;
  }

  const point = pointerPoint(event);
  const drag = state.drag;
  if (drag.mode === 'new') {
    const end = clampPoint({ x: point.ix, y: point.iy });
    let x1 = Math.min(drag.start.x, end.x);
    let y1 = Math.min(drag.start.y, end.y);
    let x2 = Math.max(drag.start.x, end.x);
    let y2 = Math.max(drag.start.y, end.y);
    if (event.shiftKey) {
      const side = Math.max(x2 - x1, y2 - y1);
      x1 = end.x < drag.start.x ? drag.start.x - side : drag.start.x;
      y1 = end.y < drag.start.y ? drag.start.y - side : drag.start.y;
      x2 = x1 + side;
      y2 = y1 + side;
    }
    state.selection = { x: x1, y: y1, w: x2 - x1, h: y2 - y1 };
    if (Math.abs(end.x - drag.start.x) > 2 || Math.abs(end.y - drag.start.y) > 2) drag.moved = true;
  } else if (drag.mode === 'move') {
    const size = imageSize();
    const dx = point.ix - drag.start.ix;
    const dy = point.iy - drag.start.iy;
    state.selection = {
      x: clamp(drag.startSelection.x + dx, 0, Math.max(0, size.w - drag.startSelection.w)),
      y: clamp(drag.startSelection.y + dy, 0, Math.max(0, size.h - drag.startSelection.h)),
      w: drag.startSelection.w,
      h: drag.startSelection.h
    };
  } else {
    const size = imageSize();
    const base = drag.startSelection;
    let left = base.x;
    let top = base.y;
    let right = base.x + base.w;
    let bottom = base.y + base.h;
    if (drag.mode.indexOf('w') >= 0) left = clamp(point.ix, 0, right - 1);
    if (drag.mode.indexOf('e') >= 0) right = clamp(point.ix, left + 1, size.w);
    if (drag.mode.indexOf('n') >= 0) top = clamp(point.iy, 0, bottom - 1);
    if (drag.mode.indexOf('s') >= 0) bottom = clamp(point.iy, top + 1, size.h);
    state.selection = { x: left, y: top, w: right - left, h: bottom - top };
  }
  state.preview = null;
  updateHud();
  requestDraw();
}

function onPointerUp(event) {
  if (!state.drag) return;
  const drag = state.drag;
  state.drag = null;
  els.viewport.classList.remove('is-panning');
  if (drag.mode === 'pan') {
    if (state.space) els.viewport.classList.add('is-pan-ready');
    if (els.canvas.hasPointerCapture(event.pointerId)) els.canvas.releasePointerCapture(event.pointerId);
    return;
  }
  if (els.canvas.hasPointerCapture(event.pointerId)) els.canvas.releasePointerCapture(event.pointerId);
  if (drag.mode === 'new' && !drag.moved) {
    state.selection = null;
  } else if (state.selection) {
    const normalized = normalizeSelection(state.selection);
    state.selection = normalized.w >= 8 && normalized.h >= 8 ? normalized : null;
  }
  state.preview = null;
  renderInspector();
  updateHud();
  requestDraw();
}

function onWheel(event) {
  if (!state.sourceImage) return;
  event.preventDefault();
  const point = pointerPoint(event);
  const factor = Math.exp(-event.deltaY * 0.0015);
  const next = clamp(state.view.scale * factor, 0.02, 16);
  const imageX = (point.x - state.view.tx) / state.view.scale;
  const imageY = (point.y - state.view.ty) / state.view.scale;
  state.view.scale = next;
  state.view.tx = point.x - imageX * next;
  state.view.ty = point.y - imageY * next;
  state.view.ready = true;
  state.view.fitMode = false;
  updateZoomReadout();
  requestDraw();
}

function onKeyDown(event) {
  const tag = event.target && event.target.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || (event.target && event.target.isContentEditable)) return;
  if (els.studioDialog.open) return;

  if (event.key === ' ' && !event.repeat) {
    state.space = true;
    els.viewport.classList.add('is-pan-ready');
    event.preventDefault();
    return;
  }
  if (event.key === 'Escape') {
    if (els.resultDialog.open) els.resultDialog.close();
    else if (els.layersRail.classList.contains('open') || els.setupRail.classList.contains('open')) closeRails();
    else clearSelection();
    return;
  }
  if (event.key === 'f' || event.key === 'F') { fitView(); return; }
  if (event.key === '1') { oneToOne(); return; }
  if (event.key === 'p' || event.key === 'P') { event.preventDefault(); previewRegion(); return; }
  if ((event.metaKey || event.ctrlKey) && event.key === 'Enter') {
    event.preventDefault();
    renderFull();
  }
}

function onKeyUp(event) {
  if (event.key === ' ') {
    state.space = false;
    els.viewport.classList.remove('is-pan-ready');
  }
}

function isNarrow() {
  return window.matchMedia('(max-width: 820px)').matches;
}

function updateRailButtons() {
  const layersOpen = els.layersRail.classList.contains('open');
  const setupOpen = els.setupRail.classList.contains('open');
  els.mobileLayersBtn.classList.toggle('open', layersOpen);
  els.mobileSetupBtn.classList.toggle('open', setupOpen);
  els.mobileLayersBtn.setAttribute('aria-expanded', String(layersOpen));
  els.mobileSetupBtn.setAttribute('aria-expanded', String(setupOpen));
}

function openRail(which) {
  if (!isNarrow()) return;
  closeRails();
  const rail = which === 'layers' ? els.layersRail : els.setupRail;
  rail.classList.add('open');
  rail.inert = false;
  els.railScrim.hidden = false;
  document.body.classList.add('rail-open');
  updateRailButtons();
  requestDraw();
}

function closeRails() {
  [els.layersRail, els.setupRail].forEach(function (rail) {
    if (!rail) return;
    rail.classList.remove('open');
    rail.inert = isNarrow();
  });
  if (els.railScrim) els.railScrim.hidden = true;
  document.body.classList.remove('rail-open');
  updateRailButtons();
}

function toggleRail(which) {
  const rail = which === 'layers' ? els.layersRail : els.setupRail;
  if (rail.classList.contains('open')) closeRails();
  else openRail(which);
}

function syncRailMode() {
  if (!els.layersRail) return;
  if (!isNarrow()) {
    els.layersRail.classList.remove('open');
    els.setupRail.classList.remove('open');
    els.layersRail.inert = false;
    els.setupRail.inert = false;
    els.railScrim.hidden = true;
    document.body.classList.remove('rail-open');
    updateRailButtons();
    return;
  }
  if (!els.layersRail.classList.contains('open') && !els.setupRail.classList.contains('open')) {
    els.layersRail.inert = true;
    els.setupRail.inert = true;
    els.railScrim.hidden = true;
    updateRailButtons();
  }
}

function clearSelection() {
  state.selection = null;
  state.selectedLayerId = null;
  state.preview = null;
  renderLayers();
  renderInspector();
  requestDraw();
  updateHud();
}

function requestDraw() {
  if (state.raf) return;
  state.raf = requestAnimationFrame(function () {
    state.raf = 0;
    draw();
  });
}

function easeOutCubic(value) {
  return 1 - Math.pow(1 - clamp(value, 0, 1), 3);
}

function startMotion() {
  if (state.reduceMotion) {
    if (state.activity) state.activityDisplay = state.activity.progress;
    state.previewReveal = null;
    requestDraw();
    return;
  }
  if (!state.activity && !state.previewReveal) return;
  if (state.motionRaf) return;
  state.motionRaf = requestAnimationFrame(stepMotion);
}

function stepMotion(now) {
  state.motionRaf = 0;
  const elapsed = state.motionLast ? Math.min(250, now - state.motionLast) : 16;
  state.motionLast = now;
  if (state.activity) {
    const target = clamp(state.activity.progress || 0, 0, 1);
    const difference = target - state.activityDisplay;
    const blend = 1 - Math.exp(-elapsed / 90);
    state.activityDisplay = Math.abs(difference) < 0.0015 ? target : state.activityDisplay + difference * blend;
  }
  if (state.previewReveal && now - state.previewReveal.started >= state.previewReveal.duration) {
    state.previewReveal = null;
  }
  draw();
  if (state.activity || state.previewReveal) state.motionRaf = requestAnimationFrame(stepMotion);
}

function stopMotion() {
  if (state.motionRaf) cancelAnimationFrame(state.motionRaf);
  state.motionRaf = 0;
  state.activity = null;
  state.activityDisplay = 0;
  state.motionLast = 0;
  state.previewReveal = null;
  if (els.viewport) els.viewport.classList.remove('is-scaling');
}

function activityScreenRect() {
  const activity = state.activity;
  if (!activity || !state.sourceImage) return null;
  const rect = activity.rect;
  if (!rect || rect.w < 1 || rect.h < 1) return null;
  return {
    x: state.view.tx + rect.x * state.view.scale,
    y: state.view.ty + rect.y * state.view.scale,
    w: rect.w * state.view.scale,
    h: rect.h * state.view.scale
  };
}

function drawScalingOverlay(ctx, now) {
  const activity = state.activity;
  const rect = activityScreenRect();
  if (!activity || !rect) return;
  const progress = clamp(state.reduceMotion ? activity.progress : state.activityDisplay, 0, 1);
  const edge = rect.y + rect.h * progress;

  ctx.save();
  ctx.beginPath();
  ctx.rect(rect.x, rect.y, rect.w, rect.h);
  ctx.clip();

  ctx.fillStyle = 'rgba(6,8,5,0.16)';
  ctx.fillRect(rect.x, rect.y, rect.w, rect.h);

  const grid = 34;
  ctx.beginPath();
  for (let x = Math.ceil(rect.x / grid) * grid; x < rect.x + rect.w; x += grid) {
    ctx.moveTo(Math.round(x) + 0.5, rect.y);
    ctx.lineTo(Math.round(x) + 0.5, rect.y + rect.h);
  }
  for (let y = Math.ceil(rect.y / grid) * grid; y < rect.y + rect.h; y += grid) {
    ctx.moveTo(rect.x, Math.round(y) + 0.5);
    ctx.lineTo(rect.x + rect.w, Math.round(y) + 0.5);
  }
  ctx.strokeStyle = 'rgba(216,255,99,0.05)';
  ctx.lineWidth = 1;
  ctx.stroke();

  if (progress > 0.002) {
    const wash = ctx.createLinearGradient(0, rect.y, 0, Math.max(rect.y + 1, edge));
    wash.addColorStop(0, 'rgba(216,255,99,0.018)');
    wash.addColorStop(1, 'rgba(216,255,99,0.14)');
    ctx.fillStyle = wash;
    ctx.fillRect(rect.x, rect.y, rect.w, Math.max(0, edge - rect.y));
  }

  ctx.save();
  ctx.shadowColor = 'rgba(216,255,99,0.55)';
  ctx.shadowBlur = 14;
  ctx.fillStyle = 'rgba(216,255,99,0.88)';
  ctx.fillRect(rect.x, clamp(edge, rect.y, rect.y + rect.h), rect.w, 1);
  ctx.restore();

  if (!state.reduceMotion && progress < 0.999) {
    const phase = (now % 1800) / 1800;
    const markerX = rect.x + 14 + phase * Math.max(0, rect.w - 28);
    ctx.fillStyle = 'rgba(216,255,99,0.75)';
    ctx.fillRect(markerX, clamp(edge - 3, rect.y, rect.y + rect.h), 1, 7);
  }

  const corner = Math.min(14, rect.w / 4, rect.h / 4);
  ctx.strokeStyle = 'rgba(216,255,99,0.86)';
  ctx.lineWidth = 1.2;
  ctx.beginPath();
  ctx.moveTo(rect.x, rect.y + corner);
  ctx.lineTo(rect.x, rect.y);
  ctx.lineTo(rect.x + corner, rect.y);
  ctx.moveTo(rect.x + rect.w - corner, rect.y);
  ctx.lineTo(rect.x + rect.w, rect.y);
  ctx.lineTo(rect.x + rect.w, rect.y + corner);
  ctx.moveTo(rect.x, rect.y + rect.h - corner);
  ctx.lineTo(rect.x, rect.y + rect.h);
  ctx.lineTo(rect.x + corner, rect.y + rect.h);
  ctx.moveTo(rect.x + rect.w - corner, rect.y + rect.h);
  ctx.lineTo(rect.x + rect.w, rect.y + rect.h);
  ctx.lineTo(rect.x + rect.w, rect.y + rect.h - corner);
  ctx.stroke();
  ctx.restore();

  const stageVerb = activity.stage === 'loading model' ? 'LOADING MODEL'
    : activity.stage === 'preparing' ? 'PREPARING'
      : activity.stage === 'saving' ? 'SAVING'
        : activity.status === 'queued' ? 'QUEUED' : 'SCALING';
  const label = stageVerb + ' ×' + activity.scale + '  ·  ' + Math.round(activity.progress * 100) + '%';
  ctx.font = '9px "SF Mono", Menlo, monospace';
  const labelWidth = ctx.measureText(label).width + 18;
  const labelHeight = 16;
  let labelX = rect.x + 6;
  let labelY = rect.y + rect.h - labelHeight - 6;
  if (rect.h < 32 || rect.w < labelWidth + 14) {
    labelX = rect.x + (rect.w - labelWidth) / 2;
    labelY = rect.y + rect.h + 6;
  }
  labelX = clamp(labelX, 4, Math.max(4, state.vw - labelWidth - 4));
  labelY = clamp(labelY, 4, Math.max(4, state.vh - labelHeight - 4));
  ctx.fillStyle = 'rgba(12,14,11,0.88)';
  ctx.fillRect(labelX, labelY, labelWidth, labelHeight);
  ctx.fillStyle = 'rgba(216,255,99,0.88)';
  ctx.fillRect(labelX, labelY, 2, labelHeight);
  ctx.fillStyle = '#d8ff63';
  ctx.fillText(label, labelX + 8, labelY + 11);
}

function draw() {
  if (!els.canvas) return;
  const ctx = els.canvas.getContext('2d');
  const dpr = state.dpr || 1;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, state.vw, state.vh);
  if (!state.sourceImage) return;

  const image = state.sourceImage;
  const view = state.view;
  const now = performance.now();
  ctx.imageSmoothingEnabled = view.scale < 2;
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(image, view.tx, view.ty, image.naturalWidth * view.scale, image.naturalHeight * view.scale);

  const preview = state.preview;
  if (preview && preview.img && state.selection && sameRect(preview.rect, state.selection)) {
    const screen = selectionScreen();
    let reveal = 1;
    if (state.previewReveal && state.previewReveal.id === preview.result.id && !state.reduceMotion) {
      reveal = easeOutCubic((now - state.previewReveal.started) / state.previewReveal.duration);
    } else if (state.previewReveal && state.previewReveal.id !== preview.result.id) {
      state.previewReveal = null;
    }
    if (reveal < 1) {
      ctx.save();
      ctx.beginPath();
      ctx.rect(screen.x, screen.y + screen.h * (1 - reveal), screen.w, screen.h * reveal);
      ctx.clip();
    }
    ctx.drawImage(preview.img, screen.x, screen.y, screen.w, screen.h);
    if (reveal < 1) {
      ctx.restore();
      const edge = screen.y + screen.h * (1 - reveal);
      const glow = ctx.createLinearGradient(0, edge - 34, 0, edge);
      glow.addColorStop(0, 'rgba(216,255,99,0)');
      glow.addColorStop(1, 'rgba(216,255,99,0.2)');
      ctx.fillStyle = glow;
      ctx.fillRect(screen.x, edge - 34, screen.w, 34);
      ctx.fillStyle = 'rgba(216,255,99,0.9)';
      ctx.fillRect(screen.x, edge, screen.w, 1);
    }
    ctx.fillStyle = 'rgba(216,255,99,0.85)';
    ctx.fillRect(screen.x + 6, screen.y + screen.h - 18, 46, 13);
    ctx.fillStyle = '#151a08';
    ctx.font = '8px "SF Mono", Menlo, monospace';
    ctx.fillText('preview', screen.x + 10, screen.y + screen.h - 8);
  } else if (state.previewReveal) {
    state.previewReveal = null;
  }

  drawScalingOverlay(ctx, now);

  if (state.selection) {
    const screen = selectionScreen();
    ctx.save();
    ctx.fillStyle = 'rgba(6, 8, 5, 0.46)';
    ctx.beginPath();
    ctx.rect(0, 0, state.vw, state.vh);
    ctx.rect(screen.x, screen.y, screen.w, screen.h);
    ctx.fill('evenodd');
    ctx.restore();

    ctx.strokeStyle = '#d8ff63';
    ctx.lineWidth = 1;
    ctx.strokeRect(Math.round(screen.x) + 0.5, Math.round(screen.y) + 0.5, Math.round(screen.w), Math.round(screen.h));

    const handles = [
      [screen.x, screen.y], [screen.x + screen.w, screen.y],
      [screen.x, screen.y + screen.h], [screen.x + screen.w, screen.y + screen.h]
    ];
    ctx.fillStyle = '#0c0e0b';
    ctx.strokeStyle = '#d8ff63';
    for (let i = 0; i < handles.length; i += 1) {
      const hx = handles[i][0];
      const hy = handles[i][1];
      ctx.fillRect(hx - 3, hy - 3, 6, 6);
      ctx.strokeRect(hx - 3.5, hy - 3.5, 7, 7);
    }

    const settings = currentSettings();
    const label = Math.round(state.selection.w) + ' × ' + Math.round(state.selection.h) +
      '  →  ' + fmtInt(state.selection.w * settings.scale) + ' × ' + fmtInt(state.selection.h * settings.scale);
    ctx.font = '9px "SF Mono", Menlo, monospace';
    const width = ctx.measureText(label).width;
    let lx = screen.x;
    let ly = screen.y - 9;
    if (ly < 16) ly = screen.y + 17;
    lx = clamp(lx, 4, state.vw - width - 12);
    ctx.fillStyle = 'rgba(12,14,11,0.86)';
    ctx.fillRect(lx - 4, ly - 10, width + 8, 15);
    ctx.fillStyle = '#d8ff63';
    ctx.fillText(label, lx, ly + 1);
  }
}

/* -------------------------------------------------------------- rendering */

function renderAll() {
  renderProjectHeader();
  renderLayers();
  renderInspector();
  renderFilmstrip();
  renderEngine();
  updateRenderButton();
  updateHud();
  els.empty.hidden = !!state.sourceImage;
  requestDraw();
}

function renderProjectHeader() {
  const project = state.project;
  els.projectName.textContent = project ? project.name : 'No image yet';
  els.projectDims.textContent = project ? fmtInt(project.source.width) + ' × ' + fmtInt(project.source.height) : '';
  document.title = project ? project.name + ' — scale me up' : 'scale me up — Kandinsky ImageSR studio';
}

function renderLayers() {
  const project = state.project;
  if (!project) {
    els.layerList.innerHTML = '<div class="layer-empty">Drop an image to begin.<br>The source becomes the base layer.</div>';
    els.addLayerBtn.disabled = true;
    return;
  }
  let html = '';
  const baseActive = !state.selectedLayerId;
  html += '<div class="layer-row ' + (baseActive ? 'active' : '') + '" data-row="1" data-base="1">' +
    '<span class="layer-swatch base">' + ICONS.image + '</span>' +
    '<span class="layer-copy"><span class="layer-name">Base image</span>' +
    '<span class="layer-sub">' + fmtInt(project.source.width) + ' × ' + fmtInt(project.source.height) + ' · source</span></span>' +
    '</div>';

  const layers = project.layers || [];
  for (let i = layers.length - 1; i >= 0; i -= 1) {
    const layer = layers[i];
    const active = layer.id === state.selectedLayerId;
    const hidden = !layer.enabled;
    const isTop = i === layers.length - 1;
    const isBottom = i === 0;
    html += '<div class="layer-row ' + (active ? 'active ' : '') + (hidden ? 'is-hidden' : '') + '" data-row="1" data-layer-id="' + esc(layer.id) + '">' +
      '<span class="layer-swatch">' + String(i + 1).padStart(2, '0') + '</span>' +
      '<span class="layer-copy"><span class="layer-name">' + esc(layer.name) + '</span>' +
      '<span class="layer-sub">' + layer.rect.w + '×' + layer.rect.h + ' · ×' + layer.settings.scale + ' · c' + layer.settings.creativity + '</span></span>' +
      '<span class="layer-tools">' +
        '<button class="icon-btn layer-eye" data-action="toggle" type="button" title="' + (layer.enabled ? 'Hide layer' : 'Show layer') + '">' + (layer.enabled ? ICONS.eye : ICONS.eyeOff) + '</button>' +
        '<button class="icon-btn" data-move="up" type="button" title="Move up" ' + (isTop ? 'disabled' : '') + '>' + ICONS.up + '</button>' +
        '<button class="icon-btn" data-move="down" type="button" title="Move down" ' + (isBottom ? 'disabled' : '') + '>' + ICONS.down + '</button>' +
      '</span>' +
    '</div>';
  }
  if (!layers.length) {
    html += '<div class="layer-empty">No regions yet.<br>Draw a region, then “Add as layer”.</div>';
  }
  els.layerList.innerHTML = html;
  els.addLayerBtn.disabled = !state.selection;
}

function renderFilmstrip() {
  els.runCount.textContent = String(state.results.length);
  if (!state.project) {
    els.filmstrip.innerHTML = '<div class="strip-empty">No runs yet.</div>';
    return;
  }
  if (!state.results.length) {
    els.filmstrip.innerHTML = '<div class="strip-empty">No runs yet — preview a region, then render the full image.</div>';
    return;
  }
  let html = '';
  for (let i = 0; i < state.results.length; i += 1) {
    const result = state.results[i];
    const thumb = resultUrl(result, 'thumb');
    const kind = result.kind === 'render' ? 'render' : 'preview';
    html += '<button class="run-card" data-result="' + esc(result.id) + '" type="button" title="' + esc(result.label) + '">' +
      '<img loading="lazy" src="' + thumb + '" alt="" />' +
      '<span class="run-kind ' + (kind === 'render' ? 'render' : '') + '">' + kind + '</span>' +
      (result.cached ? '<span class="run-cache">cache</span>' : '') +
      '<span class="run-label">' + esc(result.label) + '</span>' +
    '</button>';
  }
  els.filmstrip.innerHTML = html;
}

function renderInspector() {
  const project = state.project;
  const layer = currentLayer();
  const settings = layer ? layer.settings : state.baseSettings;
  const rect = layer ? layer.rect : state.selection;
  const full = project ? { x: 0, y: 0, w: project.source.width, h: project.source.height } : null;
  const target = rect || full;

  els.inspectorEyebrow.textContent = layer ? 'Layer settings' : 'Base settings';
  els.inspectorTitle.textContent = layer ? layer.name : 'Base image';
  els.inspectorBadge.textContent = layer ? (layer.enabled ? 'visible' : 'hidden') : (project ? '×' + settings.scale : '—');
  els.inspectorBadge.classList.toggle('on', !!layer && layer.enabled);

  if (!project) {
    els.regionInfo.textContent = 'no image';
    els.regionOutput.textContent = 'Open an image to begin.';
  } else if (rect) {
    els.regionInfo.textContent = fmtInt(rect.x) + ', ' + fmtInt(rect.y) + ' · ' + fmtInt(rect.w) + ' × ' + fmtInt(rect.h);
    const outW = Math.round(rect.w * settings.scale);
    const outH = Math.round(rect.h * settings.scale);
    els.regionOutput.textContent = fmtInt(outW) + ' × ' + fmtInt(outH) + ' px · ' + (outW * outH / 1e6).toFixed(1) + ' MP';
    els.regionOutput.style.color = outW > MAX_OUTPUT_SIDE || outH > MAX_OUTPUT_SIDE || outW * outH > MAX_OUTPUT_PIXELS ? 'var(--orange)' : '';
  } else {
    els.regionInfo.textContent = 'none';
    els.regionOutput.textContent = 'Draw a region to preview locally.';
    els.regionOutput.style.color = '';
  }

  const outW = target ? Math.round(target.w * settings.scale) : 0;
  const outH = target ? Math.round(target.h * settings.scale) : 0;
  els.scaleHint.textContent = target ? fmtInt(outW) + ' × ' + fmtInt(outH) : '';

  $$('[data-scale]', els.scaleControl).forEach(function (button) {
    const value = Number(button.dataset.scale);
    button.classList.toggle('active', value === settings.scale);
    const sub = button.querySelector('span');
    if (sub) {
      if (!target || value === 1) sub.textContent = 'native';
      else sub.textContent = fmtInt(target.w * value);
    }
  });
  els.creativity.value = String(settings.creativity);
  els.creativityValue.textContent = String(settings.creativity);
  setRangeFill(els.creativity);
  if (els.engineSelect.value !== settings.engine) els.engineSelect.value = settings.engine;
  els.overlapSelect.value = String(settings.overlap);

  const ready = !!project && !!rect;
  const previewing = !!state.pendingPreviewJob || !!activeJob('preview');
  els.previewBtn.disabled = !ready || previewing;
  els.previewBtn.textContent = previewing ? 'Previewing…' : (layer ? 'Preview layer' : 'Preview region');
  els.addLayerBtn2.disabled = !project || !state.selection;
  els.addLayerBtn.disabled = !project || !state.selection;
  updateBatchUi();
  els.useSelectionBtn.disabled = !layer || !state.selection || sameRect(layer.rect, state.selection);
  els.clearSelectionBtn.disabled = !state.selection;

  els.layerControls.hidden = !layer;
  if (layer) {
    if (document.activeElement !== els.layerName) els.layerName.value = layer.name;
    els.layerHint.textContent = layer.rect.w + ' × ' + layer.rect.h;
    els.feather.value = String(layer.feather);
    els.featherValue.textContent = String(layer.feather);
    els.opacity.value = String(Math.round(layer.opacity * 100));
    els.opacityValue.textContent = Math.round(layer.opacity * 100) + '%';
    els.layerVisibleBtn.textContent = layer.enabled ? 'Hide' : 'Show';
    setRangeFill(els.feather);
    setRangeFill(els.opacity);
  }
  updateEngineNotice(settings);
}

function updateEngineNotice(settings) {
  const engine = state.health && state.health.engine;
  if (!engine || !state.project) {
    els.engineNotice.hidden = true;
    return;
  }
  const missing = engine.state === 'missing' || engine.state === 'error';
  const classicalOnly = settings.engine === 'classical';
  if (!missing || classicalOnly) {
    els.engineNotice.hidden = true;
    return;
  }
  const detail = engine.detail ? '<br><span>' + esc(engine.detail) + '</span>' : '';
  const reason = engine.model_configured
    ? 'Previews and renders fall back to Lanczos resize until the Python runtime is working.'
    : 'Previews and renders fall back to Lanczos resize until you choose the downloaded snapshot.';
  els.engineNotice.hidden = false;
  els.engineNotice.innerHTML = '<strong>Kandinsky model not available.</strong> ' + reason + ' <button class="inline-link" type="button" data-model-settings>Open settings</button>' + detail;
}

function renderStudioSettings(data) {
  const engine = data.engine || {};
  const folder = data.model_dir || '';
  let message = '';
  let noteState = '';
  if (!folder) {
    message = 'No folder selected. Download the snapshot once, then paste its folder above.';
  } else if (!data.valid) {
    message = data.error || 'This folder does not look like a Kandinsky snapshot.';
    noteState = 'error';
  } else if (engine.state === 'ready') {
    message = 'Folder is valid. Kandinsky is loaded on ' + (engine.device || 'this machine') + '.';
    noteState = 'ok';
  } else if (engine.available) {
    message = 'Folder is valid. The runtime is ready; the model loads on your first render.';
    noteState = 'ok';
  } else if (engine.state === 'checking') {
    message = 'Folder is valid. Checking the Python runtime…';
  } else {
    message = 'Folder is valid, but the runtime still needs attention. ' + (engine.detail || 'Open Advanced for details.');
    noteState = 'error';
  }
  els.modelFormNote.textContent = message;
  els.modelFormNote.dataset.state = noteState;
  els.studioClear.hidden = !folder;
  if (data.download_command) els.modelCommand.textContent = data.download_command;
  if (data.model_card) els.modelCardLink.href = data.model_card;
}

async function openStudioSettings() {
  if (!els.studioDialog.open) els.studioDialog.showModal();
  els.modelFormNote.dataset.state = '';
  els.modelFormNote.textContent = 'Checking the current folder…';
  els.studioSave.disabled = true;
  els.studioClear.hidden = true;
  try {
    const data = await api('/settings');
    els.modelPathInput.value = data.model_dir || '';
    renderStudioSettings(data);
    els.studioSave.disabled = false;
    els.modelPathInput.focus();
    els.modelPathInput.setSelectionRange(0, 0);
    els.modelPathInput.scrollLeft = 0;
  } catch (error) {
    els.modelFormNote.dataset.state = 'error';
    els.modelFormNote.textContent = error.message;
  }
}

async function saveStudioFolder(value) {
  if (els.studioSave.disabled) return;
  const folder = String(value || '').trim();
  if (!folder && !confirm('Clear the model folder? Kandinsky will be unavailable until you choose it again.')) return;
  els.studioSave.disabled = true;
  els.studioClear.disabled = true;
  els.modelFormNote.dataset.state = '';
  els.modelFormNote.textContent = 'Checking the folder…';
  try {
    const data = await api('/settings', jsonBody('PUT', { model_dir: folder }));
    els.modelPathInput.value = data.model_dir || '';
    renderStudioSettings(data);
    els.studioDialog.close();
    await refreshHealth();
    toast(folder ? 'Model folder saved.' : 'Model folder cleared.', 'ok');
  } catch (error) {
    els.modelFormNote.dataset.state = 'error';
    els.modelFormNote.textContent = error.message;
  } finally {
    els.studioSave.disabled = false;
    els.studioClear.disabled = false;
  }
}

function renderEngine() {
  const engine = state.health && state.health.engine;
  if (!engine) {
    els.enginePill.dataset.state = 'checking';
    els.engineLabel.textContent = 'checking engine';
    els.enginePill.title = 'Checking the local model runtime…';
    return;
  }
  const status = engine.state || 'error';
  els.enginePill.dataset.state = status;
  let label = 'engine error';
  if (status === 'ready') label = 'Kandinsky · ' + (engine.device || 'ready');
  else if (status === 'installed') label = 'Kandinsky · runtime';
  else if (status === 'checking') label = 'checking engine';
  else if (status === 'missing') label = 'Lanczos fallback';
  else if (status === 'disabled') label = 'Lanczos · forced';
  els.engineLabel.textContent = label;
  els.enginePill.title = (engine.detail || status) + ' · click to choose the model folder';
  els.engineHint.textContent = status === 'ready' ? (engine.device || 'ready') : status;
  const folder = engine.model_configured ? (engine.model || '') : '';
  els.modelFolderHint.textContent = folder || 'not selected';
  els.modelFolderHint.title = folder || 'Choose the folder containing your downloaded Kandinsky snapshot';
}

function activeJob(kind) {
  return (state.jobs || []).find(function (job) {
    return job.kind === kind && (job.status === 'queued' || job.status === 'running');
  }) || null;
}

function updateRenderButton() {
  const busy = !!state.pendingRenderJob || !!activeJob('render');
  els.renderBtn.disabled = !state.project || busy;
  if (busy) {
    els.renderBtn.innerHTML = '<span>Rendering…</span>';
  } else {
    els.renderBtn.innerHTML = '<span>Render</span><kbd>⌘↵</kbd>';
  }
  if (state.project) {
    const settings = state.baseSettings;
    els.renderBtn.title = 'Render full image · ×' + settings.scale + ' · c' + settings.creativity;
  } else {
    els.renderBtn.title = 'Open an image first';
  }
}

function updateHud() {
  if (!state.project) {
    els.hudImage.textContent = '';
    els.hudSelection.textContent = '';
    return;
  }
  els.hudImage.textContent = fmtInt(state.project.source.width) + ' × ' + fmtInt(state.project.source.height) + ' px';
  if (state.selection) {
    const settings = currentSettings();
    els.hudSelection.textContent = fmtInt(state.selection.x) + ', ' + fmtInt(state.selection.y) + '  ·  ' +
      fmtInt(state.selection.w) + ' × ' + fmtInt(state.selection.h) + '  →  ' +
      fmtInt(state.selection.w * settings.scale) + ' × ' + fmtInt(state.selection.h * settings.scale);
  } else {
    els.hudSelection.textContent = '';
  }
}

function setRangeFill(input) {
  const min = Number(input.min) || 0;
  const max = Number(input.max) || 100;
  const value = Number(input.value) || 0;
  input.style.setProperty('--fill', ((value - min) / (max - min) * 100) + '%');
}

/* --------------------------------------------------------------- actions */

function patchSettings(patch) {
  const layer = currentLayer();
  const settings = layer ? layer.settings : state.baseSettings;
  Object.assign(settings, patch);
  settings.tile_size = 1024;
  if (layer) scheduleLayerSave();
  else persistBaseSettings();
  renderInspector();
  updateHud();
  requestDraw();
  updateRenderButton();
}

function selectLayer(id) {
  state.selectedLayerId = id;
  const layer = currentLayer();
  if (layer) state.selection = Object.assign({}, layer.rect);
  state.preview = null;
  renderLayers();
  renderInspector();
  updateHud();
  requestDraw();
  if (isNarrow()) openRail('setup');
}

function selectBase() {
  state.selectedLayerId = null;
  renderLayers();
  renderInspector();
  requestDraw();
  if (isNarrow()) openRail('setup');
}

async function addLayer() {
  if (!state.project) return;
  if (!state.selection) {
    toast('Draw a region first.', 'error');
    return;
  }
  await flushLayerSave();
  const settings = Object.assign({}, currentSettings());
  settings.tile_size = 1024;
  try {
    const project = await api('/projects/' + state.project.id + '/layers', jsonBody('POST', {
      name: 'Region ' + ((state.project.layers || []).length + 1),
      rect: state.selection,
      settings: settings,
      feather: 24,
      opacity: 1
    }));
    state.project = project;
    const last = project.layers[project.layers.length - 1];
    state.selectedLayerId = last ? last.id : null;
    if (last) state.selection = Object.assign({}, last.rect);
    state.preview = null;
    renderAll();
    if (isNarrow()) openRail('setup');
    toast('Layer added. Tune it, then preview.', 'ok');
  } catch (error) {
    toast(error.message, 'error');
  }
}

function toggleLayer(id) {
  const layer = state.project && state.project.layers.find(function (item) { return item.id === id; });
  if (!layer) return;
  const next = !layer.enabled;
  layer.enabled = next;
  renderLayers();
  renderInspector();
  api('/projects/' + state.project.id + '/layers/' + id, jsonBody('PATCH', { enabled: next }))
    .then(function (project) {
      state.project = project;
      renderLayers();
      renderInspector();
      requestDraw();
    })
    .catch(function (error) {
      layer.enabled = !next;
      renderLayers();
      renderInspector();
      toast(error.message, 'error');
    });
}

async function moveLayer(id, direction) {
  if (!state.project) return;
  try {
    const project = await api('/projects/' + state.project.id + '/layers/' + id + '/move', jsonBody('POST', { direction: direction }));
    state.project = project;
    renderLayers();
    renderInspector();
    requestDraw();
  } catch (error) {
    toast(error.message, 'error');
  }
}

async function deleteLayer() {
  const layer = currentLayer();
  if (!layer) return;
  if (!window.confirm('Delete layer “' + layer.name + '”?')) return;
  await flushLayerSave();
  try {
    const project = await api('/projects/' + state.project.id + '/layers/' + layer.id, { method: 'DELETE' });
    state.project = project;
    state.selectedLayerId = null;
    state.preview = null;
    renderAll();
    toast('Layer deleted.', 'ok');
  } catch (error) {
    toast(error.message, 'error');
  }
}

async function useSelectionForLayer() {
  const layer = currentLayer();
  if (!layer || !state.selection) return;
  layer.rect = Object.assign({}, state.selection);
  scheduleLayerSave();
  await flushLayerSave();
  toast('Layer region updated.', 'ok');
}

function layerBody(layer) {
  return {
    name: layer.name,
    rect: layer.rect,
    settings: layer.settings,
    enabled: layer.enabled,
    opacity: layer.opacity,
    feather: layer.feather
  };
}

function scheduleLayerSave() {
  const layer = currentLayer();
  if (!layer || !state.project) return;
  state.pendingLayerSave = {
    projectId: state.project.id,
    layerId: layer.id,
    body: layerBody(layer)
  };
  if (state.layerSaveTimer) clearTimeout(state.layerSaveTimer);
  state.layerSaveTimer = window.setTimeout(function () {
    state.layerSaveTimer = null;
    const pending = state.pendingLayerSave;
    state.pendingLayerSave = null;
    if (pending) state.layerSavePromise = saveLayerData(pending);
  }, 350);
}

async function saveLayerData(pending) {
  try {
    const project = await api('/projects/' + pending.projectId + '/layers/' + pending.layerId, jsonBody('PATCH', pending.body));
    if (!state.project || state.project.id !== pending.projectId) return;
    state.project = project;
    renderLayers();
    renderInspector();
    requestDraw();
  } catch (error) {
    toast('Could not save layer: ' + error.message, 'error');
  }
}

async function flushLayerSave() {
  if (state.layerSaveTimer) {
    clearTimeout(state.layerSaveTimer);
    state.layerSaveTimer = null;
  }
  if (state.pendingLayerSave) {
    const pending = state.pendingLayerSave;
    state.pendingLayerSave = null;
    state.layerSavePromise = saveLayerData(pending);
  }
  await state.layerSavePromise;
}

/* ------------------------------------------------------------------ jobs */

function validateOutput(rect, scale) {
  if (!rect) return true;
  const width = Math.round(rect.w * scale);
  const height = Math.round(rect.h * scale);
  if (width > MAX_OUTPUT_SIDE || height > MAX_OUTPUT_SIDE || width * height > MAX_OUTPUT_PIXELS) {
    toast('That output is too large: ' + fmtInt(width) + ' × ' + fmtInt(height) + '. The limit is ' +
      fmtInt(MAX_OUTPUT_SIDE) + ' px per side and 150 MP.', 'error');
    return false;
  }
  return true;
}

async function previewRegion() {
  if (!state.project) return;
  await flushLayerSave();
  const layer = currentLayer();
  const rect = layer ? Object.assign({}, layer.rect) : (state.selection ? Object.assign({}, state.selection) : null);
  if (!rect) {
    toast('Draw a region first.', 'error');
    return;
  }
  const settings = Object.assign({}, currentSettings());
  if (!validateOutput(rect, settings.scale)) return;
  try {
    const job = await api('/projects/' + state.project.id + '/jobs', jsonBody('POST', {
      kind: 'preview',
      rect: rect,
      settings: settings,
      include_layers: true
    }));
    state.pendingPreviewJob = job.id;
    state.preview = null;
    state.previewReveal = null;
    closeRails();
    requestDraw();
    renderInspector();
    updateRenderButton();
    toast('Preview queued. Working at ' + fmtInt(rect.w * settings.scale) + ' × ' + fmtInt(rect.h * settings.scale) + '.', 'ok');
    pollJobs();
  } catch (error) {
    toast(error.message, 'error');
  }
}

async function renderFull() {
  if (!state.project || state.pendingRenderJob || activeJob('render')) return;
  await flushLayerSave();
  const full = { x: 0, y: 0, w: state.project.source.width, h: state.project.source.height };
  const settings = Object.assign({}, state.baseSettings);
  if (!validateOutput(full, settings.scale)) return;
  try {
    const job = await api('/projects/' + state.project.id + '/jobs', jsonBody('POST', {
      kind: 'render',
      rect: null,
      settings: settings,
      include_layers: true
    }));
    state.pendingRenderJob = job.id;
    closeRails();
    updateRenderButton();
    toast('Full render queued at ' + fmtInt(full.w * settings.scale) + ' × ' + fmtInt(full.h * settings.scale) + '.', 'ok');
    pollJobs();
  } catch (error) {
    toast(error.message, 'error');
  }
}

async function runBatch() {
  if (!state.project) return;
  await flushLayerSave();
  const layer = currentLayer();
  const rect = layer ? layer.rect : state.selection;
  if (!rect) {
    toast('Draw a region first — variations need a place to work.', 'error');
    return;
  }
  const base = Object.assign({}, currentSettings());
  const creativities = Array.from(state.batchCreativity).sort(function (a, b) { return a - b; });
  if (!creativities.length) {
    toast('Pick at least one creativity value.', 'error');
    return;
  }
  const settings = creativities.map(function (value) {
    return Object.assign({}, base, { creativity: value, tile_size: 1024 });
  });
  for (let i = 0; i < settings.length; i += 1) {
    if (!validateOutput(rect, settings[i].scale)) return;
  }
  try {
    const response = await api('/projects/' + state.project.id + '/batches', jsonBody('POST', {
      rect: rect,
      settings: settings,
      include_layers: true,
      label: 'Variations'
    }));
    state.preview = null;
    state.previewReveal = null;
    requestDraw();
    closeRails();
    toast('Queued ' + response.jobs.length + ' variations. Compare them in Runs.', 'ok');
    pollJobs();
  } catch (error) {
    toast(error.message, 'error');
  }
}

async function pollJobs() {
  if (!state.project || state.polling) return;
  state.polling = true;
  try {
    const jobs = await api('/projects/' + state.project.id + '/jobs?limit=60');
    if (!state.project) return;
    state.jobs = jobs;
    const firstPoll = !state.jobsPrimed;
    let resultsChanged = false;

    for (let i = 0; i < jobs.length; i += 1) {
      const job = jobs[i];
      const terminal = job.status === 'done' || job.status === 'error';
      if (!terminal) continue;
      if (!state.notified.has(job.id)) {
        const isPending = job.id === state.pendingPreviewJob || job.id === state.pendingRenderJob;
        if (firstPoll && !isPending) {
          state.notified.add(job.id);
          if (job.status === 'done' && job.result && !state.results.some(function (item) { return item.id === job.result.id; })) {
            state.results.unshift(job.result);
            resultsChanged = true;
          }
          continue;
        }
        state.notified.add(job.id);
        if (job.status === 'done' && job.result) {
          if (!state.results.some(function (item) { return item.id === job.result.id; })) {
            state.results.unshift(job.result);
            if (state.project) {
              state.project.results = state.project.results || [];
              if (!state.project.results.some(function (item) { return item.id === job.result.id; })) {
                state.project.results.unshift(job.result);
              }
            }
            resultsChanged = true;
          }
          if (state.pendingPreviewJob === job.id) {
            state.pendingPreviewJob = null;
            showPreview(job.result);
          }
          if (state.pendingRenderJob === job.id) {
            state.pendingRenderJob = null;
            showResult(job.result);
            toast('Render ready.', 'ok');
          }
          if (job.batch_id && !state.notifiedBatches.has(job.batch_id)) {
            state.notifiedBatches.add(job.batch_id);
            toast('Variations ready — compare the new runs in Runs.', 'ok');
          }
        } else if (job.status === 'error') {
          if (state.pendingPreviewJob === job.id) state.pendingPreviewJob = null;
          if (state.pendingRenderJob === job.id) state.pendingRenderJob = null;
          toast(job.label + ': ' + (job.error || 'the job failed'), 'error');
        }
      }
    }
    state.jobsPrimed = true;
    if (resultsChanged) {
      renderFilmstrip();
      renderInspector();
    }
    updateQueue(jobs);
    updateRenderButton();
  } catch (error) {
    /* polling should stay quiet; transient network errors recover */
  } finally {
    state.polling = false;
  }
}

function showPreview(result) {
  if (!result || !result.rect) return;
  if (state.selection && !sameRect(state.selection, result.rect)) return;
  const image = new Image();
  state.preview = { result: result, img: null, rect: result.rect };
  image.onload = function () {
    if (state.preview && state.preview.result && state.preview.result.id === result.id) {
      state.preview.img = image;
      state.previewReveal = state.reduceMotion ? null : {
        id: result.id,
        started: performance.now(),
        duration: 720
      };
      startMotion();
      requestDraw();
    }
  };
  image.src = resultUrl(result, 'preview');
}

function updateQueue(jobs) {
  const active = jobs.filter(function (job) { return job.status === 'queued' || job.status === 'running'; });
  if (!active.length) {
    const wasActive = !!state.activity;
    state.activity = null;
    state.activityDisplay = 0;
    if (els.viewport) els.viewport.classList.remove('is-scaling');
    els.queueBar.hidden = true;
    if (wasActive) requestDraw();
    return;
  }
  const current = active.find(function (job) { return job.status === 'running'; }) || active[0];
  const stage = current.stage || (current.status === 'queued' ? 'queued' : 'working');
  const progress = clamp(current.progress || 0, 0, 1);
  const prefix = current.kind === 'render' ? 'full render · ' : '';
  const source = state.project ? state.project.source : null;
  const rect = current.rect || (source ? { x: 0, y: 0, w: source.width, h: source.height } : null);
  const previousId = state.activity && state.activity.id;
  state.activity = {
    id: current.id,
    kind: current.kind,
    status: current.status,
    stage: stage,
    progress: progress,
    scale: current.settings ? current.settings.scale : 4,
    rect: rect
  };
  if (previousId !== current.id) {
    state.activityDisplay = 0;
    state.motionLast = 0;
  }
  els.queueBar.hidden = false;
  els.viewport.classList.add('is-scaling');
  els.queueStage.textContent = prefix + (stage === 'tiles' ? 'scaling tiles' : stage);
  els.queueProgress.style.width = (progress * 100).toFixed(1) + '%';
  const percent = current.status === 'queued' ? 'queued' : Math.round(progress * 100) + '%';
  els.queueCount.textContent = percent + ' · ' + (active.length === 1 ? '1 job' : active.length + ' jobs');
  startMotion();
}

/* --------------------------------------------------------------- results */

function showResult(result) {
  state.dialogResult = result;
  const settings = result.settings || {};
  const engine = engineShort(result.engine);
  els.dialogKicker.textContent = result.kind === 'render' ? 'Full render' : 'Region preview';
  els.dialogTitle.textContent = result.label || 'Result';
  els.dialogMeta.innerHTML = fmtInt(result.width) + ' × ' + fmtInt(result.height) + ' · ' +
    fmtDuration(result.elapsed_ms) + ' · ' + engine +
    (result.cached ? ' · cache hit' : '') +
    '<br>#' + esc(String(result.hash || '').slice(0, 12)) + ' · ' + settingsLabel(normalizeSettings(settings)) +
    (result.rect ? ' · region ' + result.rect.x + ', ' + result.rect.y : ' · full image');
  els.afterImg.src = resultUrl(result, 'preview');
  els.beforeImg.src = makeBefore(result);
  els.downloadLink.href = resultUrl(result, 'full') + '?download=1';
  sizeCompare();
  setSplit(50);
  if (!els.resultDialog.open) els.resultDialog.showModal();
}

function sizeCompare() {
  const result = state.dialogResult;
  if (!result) return;
  const ratio = Math.max(0.2, Math.min(8, result.width / result.height));
  const targetHeight = Math.min(window.innerHeight * 0.64, 660);
  const maxWidth = Math.min(window.innerWidth * 0.93, 1180);
  const width = Math.max(280, Math.min(maxWidth, targetHeight * ratio));
  els.resultDialog.style.width = Math.round(width) + 'px';
  els.compare.style.aspectRatio = String(ratio);
}

function makeBefore(result) {
  if (!state.sourceImage) return state.sourceUrl;
  const rect = result.rect;
  if (!rect) return state.sourceUrl;
  const image = state.sourceImage;
  if (rect.x === 0 && rect.y === 0 && rect.w === image.naturalWidth && rect.h === image.naturalHeight) {
    return state.sourceUrl;
  }
  const max = 2800;
  const factor = Math.min(1, max / Math.max(rect.w, rect.h));
  const width = Math.max(1, Math.round(rect.w * factor));
  const height = Math.max(1, Math.round(rect.h * factor));
  const canvas = document.createElement('canvas');
  canvas.width = width;
  canvas.height = height;
  const ctx = canvas.getContext('2d');
  ctx.imageSmoothingQuality = 'high';
  ctx.drawImage(image, rect.x, rect.y, rect.w, rect.h, 0, 0, width, height);
  try {
    return canvas.toDataURL('image/jpeg', 0.92);
  } catch (ignored) {
    return state.sourceUrl;
  }
}

function setSplit(value) {
  const split = clamp(Number(value) || 0, 0, 100);
  state.split = split;
  els.afterImg.style.clipPath = 'inset(0 ' + (100 - split) + '% 0 0)';
  els.compareDivider.style.left = split + '%';
  els.compareRange.value = String(split);
  els.compareRange.style.setProperty('--fill', split + '%');
}

/* ---------------------------------------------------------------- recent */

function renderRecent() {
  if (!els.recentProjects) return;
  const projects = state.projects || [];
  els.recentProjects.hidden = projects.length === 0;
  let html = '';
  for (let i = 0; i < Math.min(projects.length, 6); i += 1) {
    const project = projects[i];
    html += '<button class="recent-item" data-project="' + esc(project.id) + '" type="button">' +
      esc(project.name) + ' · ' + project.source.width + '×' + project.source.height + '</button>';
  }
  els.recentList.innerHTML = html;
}

/* ------------------------------------------------------------------- ui */

function updateBatchUi() {
  const count = state.batchCreativity.size;
  const rect = targetRect();
  const settings = currentSettings();
  if (els.batchCount) els.batchCount.textContent = count + ' selected';
  if (els.batchMeta) {
    if (!state.project) {
      els.batchMeta.textContent = 'Open an image to compare creativity levels.';
    } else if (!rect) {
      els.batchMeta.textContent = 'Draw a region to compare creativity levels.';
    } else {
      els.batchMeta.textContent = count + (count === 1 ? ' preview · ' : ' previews · ') +
        fmtInt(rect.w * settings.scale) + ' × ' + fmtInt(rect.h * settings.scale) + ' px each';
    }
  }
  if (els.batchBtn) {
    els.batchBtn.textContent = count === 1 ? 'Preview 1 variation' : 'Preview ' + count + ' variations';
    els.batchBtn.disabled = !state.project || !rect;
  }
}

function buildChips() {
  let html = '';
  for (let i = 0; i <= 8; i += 1) {
    const active = state.batchCreativity.has(i);
    const note = i === 0 ? 'most faithful' : (i === 8 ? 'most inventive' : 'balanced');
    html += '<button class="chip ' + (active ? 'active' : '') + '" data-creativity="' + i + '" type="button" aria-pressed="' + active + '" title="Creativity ' + i + ' — ' + note + '">' + i + '</button>';
  }
  els.batchChips.innerHTML = html;
  els.batchChips.addEventListener('click', function (event) {
    const chip = event.target.closest('[data-creativity]');
    if (!chip) return;
    const value = Number(chip.dataset.creativity);
    if (state.batchCreativity.has(value)) {
      if (state.batchCreativity.size === 1) {
        toast('Keep at least one variation selected.', 'error');
        return;
      }
      state.batchCreativity.delete(value);
    } else {
      state.batchCreativity.add(value);
    }
    const active = state.batchCreativity.has(value);
    chip.classList.toggle('active', active);
    chip.setAttribute('aria-pressed', String(active));
    updateBatchUi();
  });
  updateBatchUi();
}

function setBusy(show, label) {
  els.busy.hidden = !show;
  if (label) els.busyLabel.textContent = label;
}

function toast(message, type) {
  if (!els.toast) return;
  if (state.toastTimer) clearTimeout(state.toastTimer);
  els.toast.textContent = message;
  els.toast.className = 'toast show' + (type ? ' ' + type : '');
  state.toastTimer = window.setTimeout(function () {
    els.toast.className = 'toast' + (type ? ' ' + type : '');
  }, type === 'error' ? 5200 : 3400);
}

if (typeof window !== 'undefined') window.__smu = state;

init();
