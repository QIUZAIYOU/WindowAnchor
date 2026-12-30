import { bottomFittedRect, centeredOrigin, layoutPreview, monitorWindowRect, planMiniGrid, previewLabelOwners, previewMonitorRect, topologyLabelLayout } from "./geometry.js";

const tauri = window.__TAURI__;
const invoke = tauri.core.invoke;
const listen = tauri.event.listen;
const $ = (sel, root = document) => root.querySelector(sel);
const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
const esc = (value) => String(value ?? "").replace(/[&<>"']/g, (c) => ({"&":"&amp;","<":"&lt;",">":"&gt;","\"":"&quot;","'":"&#39;"}[c]));
const icon = (name, cls = "") => `<svg class="icon ${cls}" aria-hidden="true"><use href="icons.svg#ic-tabler-${name}-outline"></use></svg>`;
const clone = (value) => JSON.parse(JSON.stringify(value));

const THEME_LABEL = { system: "跟随系统", light: "浅色", dark: "深色" };
let appliedTheme = null;
function applyTheme(pref) {
  const next = window.WATheme?.normalize(pref) || "system";
  const resolved = window.WATheme ? window.WATheme.apply(next) : (next === "dark" ? "dark" : "light");
  document.documentElement.dataset.theme = resolved;
  document.documentElement.dataset.themePref = next;
  document.documentElement.style.colorScheme = resolved;
  try { localStorage.setItem("wa-theme", next); } catch (_) {}
  if (resolved !== appliedTheme) {
    appliedTheme = resolved;
    try { const win = tauri?.window?.getCurrentWindow?.(); if (win?.setTheme) win.setTheme(resolved).catch(() => {}); } catch (_) {}
  }
  return resolved;
}
function currentThemePref() { const value = state.snapshot?.settings?.theme; return value === "light" || value === "dark" ? value : "system"; }
function syncTheme() { return applyTheme(currentThemePref()); }

const state = {
  route: "rules", snapshot: null, update: null, loadError: null,
  selectedExe: null, search: "", filter: "all", showAllActivity: false,
  draft: null, draftDirty: false, fieldErrors: {}, ruleBusy: null, captureBusy: null, capture: null, captureCancelling: false, storageBusy: false,
  targetMenu: false, moreMenu: false, targetMenuInModal: false,
  modal: null, uiTick: 0, promptUpdate: false, lastUpdatePhase: null, focusPicker: false,
  history: [], live: { exe: null, status: undefined, error: false },
  programStatus: { loaded: false, running: new Set(), checked: new Set() },
  programIcons: new Map(), programIconsPending: new Set(), programIconsMissing: new Set(),
};
let liveInFlight = false;
let programsInFlight = false;
window.WATheme?.media?.addEventListener?.("change", () => { if (currentThemePref() === "system") applyTheme("system"); });
// WebView2 shows its browser menu (refresh, save as, print, more tools) on right-click; this is a desktop app, not a page.
document.addEventListener("contextmenu", (event) => event.preventDefault());

const PHASE_LABEL = { idle: "尚未检查", checking: "正在检查", upToDate: "已是最新版本", available: "发现新版本", downloading: "正在下载", installing: "正在安装", error: "更新遇到问题" };
function downloadProgressHTML(u) {
  const total = Number.isFinite(u.total) && u.total > 0 ? u.total : null;
  const downloaded = Math.max(0, Number(u.downloaded) || 0);
  const pct = total != null && Number.isFinite(u.progress) ? Math.max(0, Math.min(100, Math.round(Number(u.progress)))) : null;
  const fill = pct == null ? "<i class=\"progress-fill\"></i>" : `<i class="progress-fill" style="width:${pct}%"></i>`;
  const bar = `<div class="progress-track${pct == null ? " is-indeterminate" : ""}" role="progressbar" aria-label="下载进度" aria-valuemin="0" aria-valuemax="100"${pct == null ? "" : ` aria-valuenow="${pct}"`} aria-valuetext="${pct == null ? "正在下载" : pct + "%"}">${fill}</div>`;
  const size = total != null ? `${(downloaded / 1048576).toFixed(1)} / ${(total / 1048576).toFixed(1)} MB` : `已下载 ${(downloaded / 1048576).toFixed(1)} MB`;
  return bar + `<div class="progress-line"><span>${size}</span><span>${pct == null ? "正在下载" : pct + "%"}</span></div>`;
}

function fmtClock(ms) { const d = new Date(ms); return [d.getHours(), d.getMinutes(), d.getSeconds()].map((n) => String(n).padStart(2, "0")).join(":"); }
function fmtHM(ms) { const d = new Date(ms); return [d.getHours(), d.getMinutes()].map((n) => String(n).padStart(2, "0")).join(":"); }
function fmtDuration(totalSeconds) { const s = Math.max(0, Math.floor(totalSeconds)); const h = Math.floor(s / 3600); const m = Math.floor((s % 3600) / 60); const sec = s % 60; return [h, m, sec].map((n) => String(n).padStart(2, "0")).join(":"); }
function fmtRecorded(ms) { if (!ms) return "较早记录"; const d = new Date(ms); const today = new Date(); const yest = new Date(); yest.setDate(today.getDate() - 1); const hm = fmtHM(ms); if (d.toDateString() === today.toDateString()) return `今天 ${hm} 记录`; if (d.toDateString() === yest.toDateString()) return `昨天 ${hm} 记录`; return `${d.getMonth() + 1} 月 ${d.getDate()} 日 ${hm} 记录`; }
function fmtShort(ms) { if (!ms) return "较早"; const d = new Date(ms); const today = new Date(); return d.toDateString() === today.toDateString() ? `今天 ${fmtHM(ms)}` : `${d.getMonth() + 1} 月 ${d.getDate()} 日 ${fmtHM(ms)}`; }
function fmtDay(ms) { const d = new Date(ms); const today = new Date(); const y = new Date(); y.setDate(today.getDate() - 1); if (d.toDateString() === today.toDateString()) return `今天 · ${d.getMonth() + 1} 月 ${d.getDate()} 日`; if (d.toDateString() === y.toDateString()) return `昨天 · ${d.getMonth() + 1} 月 ${d.getDate()} 日`; return `${d.getFullYear()} 年 ${d.getMonth() + 1} 月 ${d.getDate()} 日`; }
function sameDay(a, b) { return new Date(a).toDateString() === new Date(b).toDateString(); }
function scalePct(dpi) { return Math.round((dpi || 96) / 96 * 100); }
function nameFromExe(exe) { return String(exe).split("\\").pop().replace(/\.exe$/i, ""); }
function prettyName(name, exe = "") { let base = String(name || nameFromExe(exe)).replace(/\.exe$/i, "").trim(); if (!base) return String(name || ""); return base.replace(/[_-]+/g, " ").replace(/\b[a-z]/g, (c) => c.toUpperCase()); }
function programLabel(name, exe = "") { const value = String(name ?? "").trim(); return value || prettyName("", exe); }
function fileFromExe(exe) { return String(exe).split("\\").pop(); }

function tileInfo(name, exe = "") {
  const key = `${name} ${exe}`.toLowerCase();
  const known = [[/chrome|msedge|firefox|brave|opera/, "tile-chrome"], [/code\b|devenv|idea|rustrover|sublime/, "tile-code"], [/figma/, "tile-figma"], [/spotify|music/, "tile-spotify"], [/notion|obsidian|word|excel|powerpnt/, "tile-notion"]];
  let cls = null; for (const [re, c] of known) { if (re.test(key)) { cls = c; break; } }
  if (!cls) { let h = 0; for (const ch of key) h = (h * 31 + ch.codePointAt(0)) >>> 0; cls = `tile-generic-${h % 6}`; }
  const base = String(name || nameFromExe(exe)).replace(/\.exe$/i, "").trim();
  let mark = ""; if (base.includes("Google Chrome")) mark = "C"; else { const words = base.split(/[\s_-]+/).filter(Boolean); mark = words.length > 1 ? (words[0][0] + words[1][0]).toUpperCase() : base.slice(0, 2).toUpperCase(); }
  return { cls, mark: mark || "A" };
}
function tile(name, exe, cls = "app-tile") { const t = tileInfo(name, exe); return `<span class="${cls} ${t.cls}" data-program-icon="${esc(exeKey(exe))}">${esc(t.mark)}</span>`; }
function applyProgramIcons() {
  for (const slot of $$("[data-program-icon]")) { const url = state.programIcons.get(slot.dataset.programIcon); if (!url || slot.classList.contains("has-real-icon")) continue; slot.classList.add("has-real-icon"); slot.innerHTML = `<img class="program-icon-img" src="${esc(url)}" alt="" aria-hidden="true" draggable="false">`; }
}
function syncProgramIcons() {
  applyProgramIcons();
  const missing = [...new Set($$("[data-program-icon]").map((slot) => slot.dataset.programIcon).filter((key) => key && !state.programIcons.has(key) && !state.programIconsMissing.has(key) && !state.programIconsPending.has(key)))];
  if (!missing.length) return;
  missing.forEach((key) => state.programIconsPending.add(key));
  call("get_program_icons", { exes: missing }).then((icons) => {
    for (const key of missing) { state.programIconsPending.delete(key); const data = icons && typeof icons[key] === "string" && /^data:image\/png;base64,[A-Za-z0-9+/=]+$/.test(icons[key]) ? icons[key] : null; if (data) state.programIcons.set(key, data); else state.programIconsMissing.add(key); }
    applyProgramIcons();
  }).catch(() => { for (const key of missing) { state.programIconsPending.delete(key); state.programIconsMissing.add(key); } });
}
const ICON_NAMES = { placed: "check", adapted: "check", degraded: "alert-triangle", failed: "x", skipped: "player-skip-forward" };
const OUTCOME_TEXT = { placed: "已归位", adapted: "已适配", degraded: "已降级摆放", failed: "未能归位", skipped: "已跳过广告" };

function monitors() { return state.snapshot?.monitors || []; }
function rules() { return state.snapshot?.rules || []; }
function selectedRule() { return rules().find((r) => r.exe === state.selectedExe) || null; }
function exeKey(path) { return String(path ?? "").trim().replace(/^"|"$/g, "").replace(/^\\\\\?\\/, "").replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase(); }
function programTone(exe) { const key = exeKey(exe); const status = state.programStatus; if (!status.loaded || !status.checked.has(key)) return "unknown"; return status.running.has(key) ? "running" : "stopped"; }
function programRunning(exe) { return programTone(exe) === "running"; }
function programDotTitle(exe) { return { running: "正在运行", stopped: "未运行", unknown: "正在确认运行状态" }[programTone(exe)]; }
function applyButtonTitle(rule) { if (!programRunning(rule.exe)) return state.programStatus.loaded ? "程序未运行，启动后才能立即应用" : "正在确认程序运行状态，确认运行后可立即应用"; return "按保存后的规则调整当前程序的一个窗口一次；窗口最小化时保持最小化并更新还原位置，不闪过中间状态"; }
function findMonitorByKey(key) { if (!key) return null; return monitors().find((m) => (key.hardware_key && m.hardware_key === key.hardware_key) || m.device_path === key.device_path) || null; }
function findMonitorByPath(path) { return monitors().find((m) => m.device_path === path) || null; }
function keyOfMonitor(m) { return { device_path: m.device_path, hardware_key: m.hardware_key ?? null, label: m.label }; }
function monitorName(draft) { const m = findMonitorByKey(draft.monitor); return m ? m.label : draft.monitor.label; }
function monitorIsPrimary(draft) { const m = findMonitorByKey(draft.monitor); return !!m?.primary; }
function targetLabel(rule) { return rule.connected ? rule.monitor.label : `${rule.monitor.label} · 未连接`; }
function pendingRules() { return rules().filter((r) => r.enabled && !r.connected); }
const DEFAULT_ARRANGE_GAP = 20;
const MAX_ARRANGE_GAP = 1000;
function canArrange(item) { return item?.arrangeSupported === true || (item?.arrangeSupported === undefined && item?.name === "微信小程序"); }
function policyDraft(rule) { return { bottomMargin: rule.bottomMargin == null ? "" : String(rule.bottomMargin), arrangeEnabled: canArrange(rule) && !!rule.arrange, gap: String(rule.arrange?.gap ?? DEFAULT_ARRANGE_GAP), skipAdsEnabled: canArrange(rule) && !!rule.skipAds }; }
function draftFromRule(rule) { return { monitor: clone(rule.monitor), state: rule.state, x: String(rule.window.x), y: String(rule.window.y), w: String(rule.window.w), h: String(rule.window.h), ...policyDraft(rule) }; }
function draftFromPlacement(src) { return { monitor: clone(src.monitor), state: src.state, x: String(src.window.x), y: String(src.window.y), w: String(src.window.w), h: String(src.window.h), bottomMargin: "", arrangeEnabled: false, gap: String(DEFAULT_ARRANGE_GAP), skipAdsEnabled: false }; }
function clampDraft(draft, monitor) { const ww = Math.max(1, monitor.work.right - monitor.work.left); const wh = Math.max(1, monitor.work.bottom - monitor.work.top); let w = Math.min(ww, Math.max(1, parseInt(draft.w, 10) || 1)); let h = Math.min(wh, Math.max(1, parseInt(draft.h, 10) || 1)); let x = Math.min(Math.max(0, ww - w), Math.max(0, parseInt(draft.x, 10) || 0)); let y = Math.min(Math.max(0, wh - h), Math.max(0, parseInt(draft.y, 10) || 0)); draft.w = String(w); draft.h = String(h); draft.x = String(x); draft.y = String(y); return draft; }
function centeringUnavailable(draft) { const target = findMonitorByKey(draft.monitor); if (!target) return "目标显示器未连接，暂时无法计算居中位置"; if (draft.state === "maximized") return "最大化窗口已经铺满工作区，切换到普通窗口后可居中"; return ""; }
function centerActionHTML(draft, action, busy) { const unavailable = busy ? "正在处理，请稍候" : centeringUnavailable(draft); const hint = unavailable || "保持当前宽度和高度，把可见外框放到所选屏幕工作区的中央"; return `<button class="reset-link field-action" type="button" data-action="${action}" title="${esc(hint)}" aria-label="在所选屏幕居中${unavailable ? `：${esc(unavailable)}` : ""}" ${unavailable ? "disabled" : ""}>在所选屏幕居中</button>`; }
function centeredDraftOrigin(draft) { const target = findMonitorByKey(draft.monitor); if (!target || draft.state === "maximized") return null; const workW = target.work.right - target.work.left; const workH = target.work.bottom - target.work.top; const parsed = parseFields(draft); const errors = {}; if (parsed.errors.w) errors.w = parsed.errors.w; if (parsed.errors.h) errors.h = parsed.errors.h; const w = parsed.values.w; const h = parsed.values.h; if (!errors.w && w <= 0) errors.w = "窗口宽度必须是大于 0 的整数。"; else if (!errors.w && w > workW) errors.w = `这块屏幕的工作区只有 ${workW} px 宽，请把宽度改小。`; if (!errors.h && h <= 0) errors.h = "窗口高度必须是大于 0 的整数。"; else if (!errors.h && h > workH) errors.h = `这块屏幕的工作区只有 ${workH} px 高，请把高度改小。`; if (Object.keys(errors).length) return { errors }; const origin = centeredOrigin(workW, workH, w, h); return origin ? { x: String(origin.x), y: String(origin.y) } : null; }
function toast(message, tone = "success") {
  const host = document.getElementById("toasts"); if (!host) return;
  const el = document.createElement("div"); el.className = `toast is-${tone}`;
  el.innerHTML = `${icon(tone === "error" ? "alert-triangle" : "circle-check")}<span>${esc(message)}</span>`;
  host.appendChild(el); setTimeout(() => { el.style.opacity = "0"; el.style.transition = "opacity 160ms"; setTimeout(() => el.remove(), 180); }, tone === "error" ? 5200 : 3200);
}
async function call(name, args) { try { return await invoke(name, args); } catch (error) { throw new Error(typeof error === "string" ? error : (error?.message || String(error))); } }

function railVersionHTML() {
  const version = state.snapshot?.version || "";
  const u = state.update;
  let cls = ""; let iconName = "refresh"; let title = "点击检查更新"; let aria = `当前版本 v${version}，点击检查更新`; let disabled = false; let percent = null; let downloading = false;
  if (u?.phase === "checking") {
    cls = " is-checking"; title = "正在检查更新…"; aria = "正在检查更新"; disabled = true;
  } else if (u?.phase === "downloading") {
    const known = u.total != null && u.progress != null;
    const next = u.version ? ` v${u.version}` : "";
    downloading = true; cls = " is-downloading"; iconName = "download";
    if (known) {
      percent = Math.max(0, Math.min(100, Math.round(Number(u.progress))));
      title = `正在下载${next}：${percent}%`; aria = `正在下载${next}，已下载 ${percent}%，点击查看进度`;
    } else { title = `正在下载${next}…`; aria = `正在下载${next}，点击查看进度`; }
  } else if (u && (u.phase === "available" || u.phase === "downloaded" || (u.phase === "error" && u.version))) {
    const next = `v${u.version || ""}`;
    cls = " has-offer";
    iconName = u.phase === "error" ? "alert-triangle" : "download";
    title = u.phase === "downloaded" ? `${next} 已下载完成，点击查看` : u.phase === "available" ? `发现新版本 ${next}，点击查看` : "更新没有完成，点击查看";
    aria = title;
  }
  const pct = percent == null ? "" : `<span class="rail-version-pct">${percent}%</span>`;
  const dot = cls === " has-offer" ? `<span class="rail-version-dot" aria-hidden="true"></span>` : "";
  const bar = downloading ? `<span class="rail-version-progress${percent == null ? " is-indeterminate" : ""}" aria-hidden="true">${percent == null ? "<i></i>" : `<i style="width:${percent}%"></i>`}</span>` : "";
  return `<button class="rail-version${cls}" id="rail-version" type="button" data-action="rail-update" title="${esc(title)}" aria-label="${esc(aria)}"${disabled ? " disabled" : ""}><span class="rail-version-row">${icon(iconName)}<span>${esc("v" + version)}</span>${pct}${dot}</span>${bar}</button>`;
}
function patchRailVersion() { const el = document.getElementById("rail-version"); if (el && state.snapshot) el.outerHTML = railVersionHTML(); }
function railHTML(active) {
  const s = state.snapshot; const paused = !!s?.paused; const count = s ? s.rules.length : 0; const displays = s ? s.monitors.length : 0;
  return `<aside class="rail" data-active="${active}">
    <a class="brand" href="#rules" data-route="rules" aria-label="WindowAnchor 窗口规则首页">
      <span class="brand-mark" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none"><rect x="4" y="5" width="16" height="14" rx="2.3" stroke="#14281F" stroke-width="2"/><path d="M4 9.6h16" stroke="#14281F" stroke-width="2"/><circle cx="7.4" cy="7.35" r="1" fill="#14281F"/><circle cx="17.6" cy="16" r="2.1" fill="#14281F"/><path d="M17.6 14.2v3.6M15.8 16h3.6" stroke="#D2F36B" stroke-width="1.25" stroke-linecap="round"/></svg></span>
      <span class="brand-copy"><span class="brand-name">WindowAnchor</span><span class="brand-sub">窗口归位</span></span>
    </a>
    <p class="nav-label">工作区</p>
    <nav class="nav" aria-label="主要导航">
      <a class="nav-item n-rules" href="#rules" data-route="rules">${icon("layout-grid")}<span>窗口规则</span><span class="nav-count">${count}</span></a>
      <a class="nav-item n-displays" href="#displays" data-route="displays">${icon("device-desktop")}<span>显示设备</span><span class="nav-count">${displays}</span></a>
      <a class="nav-item n-activity" href="#activity" data-route="activity">${icon("clock")}<span>运行记录</span>${paused ? "" : `<span class="live-mini" aria-label="实时"></span>`}</a>
    </nav>
    <div class="rail-spacer"></div>
    <div class="rail-status ${paused ? "is-paused" : ""}">
      <div class="rail-status-title"><span class="live-dot"></span><span>${paused ? "已暂停监听" : "正在监听"}</span></div>
      <p>${paused ? "新窗口暂时不会被摆放。<br>继续后，只处理之后新打开的窗口。" : "留意新打开的主窗口，<br>每扇窗口只摆放一次。"}</p>
      <button class="rail-pause" type="button" data-action="toggle-pause">${icon(paused ? "player-play" : "player-pause")}<span>${paused ? "继续监听" : "暂停监听"}</span></button>
    </div>
    <div class="rail-foot"><a class="rail-settings" href="#settings" data-route="settings">${icon("settings")}<span>设置</span></a>${railVersionHTML()}</div>
  </aside>`;
}
const WINDOW_GLYPHS = {
  minimize: '<path d="M2 6h8"/>',
  maximize: '<rect x="2" y="2" width="8" height="8" rx=".9"/>',
  restore: '<rect x="1.8" y="4" width="6.2" height="6.2" rx=".8"/><path d="M4 4V2.7c0-.5.3-.8.8-.8h4.5c.5 0 .8.3.8.8v4.5c0 .5-.3.8-.8.8H8"/>',
  close: '<path d="M2.4 2.4l7.2 7.2M9.6 2.4 2.4 9.6"/>',
};
function windowGlyph(name) { return `<svg viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.05" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${WINDOW_GLYPHS[name]}</svg>`; }
function windowControlsHTML() {
  return `<div class="window-controls" role="group" aria-label="窗口控制"><button class="window-control-btn" type="button" data-window-action="minimize" aria-label="最小化窗口" title="最小化">${windowGlyph("minimize")}</button><button class="window-control-btn" type="button" data-window-action="toggle-maximize" aria-label="最大化窗口" title="最大化">${windowGlyph("maximize")}</button><button class="window-control-btn is-close" type="button" data-window-action="close" aria-label="关闭窗口" title="关闭">${windowGlyph("close")}</button></div>`;
}
function topbarHTML(section, meta, tone = "normal") { return `<header class="topbar" data-tone="${tone}" data-tauri-drag-region><div class="crumbs"><span>WindowAnchor</span><span class="crumb-sep">/</span><span class="crumb-current">${esc(section)}</span></div><div class="topbar-side"><div class="topmeta" id="topmeta">${esc(meta)}</div>${windowControlsHTML()}</div></header>`; }
function shell(active, section, meta, tone, main) { return `<div class="app">${railHTML(active)}<div class="workspace">${topbarHTML(section, meta, tone)}${main}</div></div>`; }

function onboardingHTML() {
  return `<main class="page onboarding-page"><div class="onboard-layout">
    <section class="onboard-copy" aria-labelledby="onboard-title"><p class="eyebrow">第一次使用</p>
      <h1 class="onboard-title" id="onboard-title"><span class="title-line">把常用的窗口，</span><span class="title-line">放回<span class="onboard-accent">熟悉的位置</span>。</span></h1>
      <p class="onboard-sub">WindowAnchor 记住应用窗口所在的屏幕、大小和位置。以后重新打开时，它会把新窗口放回你安排的样子。已经打开的窗口和手动还原不会被打扰。</p>
      <div class="onboard-actions"><button class="btn btn-signal btn-onboard" type="button" data-action="record">${icon("plus")}记录第一个窗口</button><button class="btn btn-onboard-alt" type="button" data-action="open-picker">${icon("layout-grid")}选择运行中的程序</button></div>
      <p class="onboard-micro">${icon("mouse")}点“记录窗口”再切到目标应用，点它上面的浮动按钮就能记录；选择列表则不用切换窗口，直接挑一个正在打开的程序来配置。</p>
      <ol class="onboard-steps">
        <li class="onboard-step"><span class="step-num">01</span><div><span class="step-title">先把窗口摆好</span><p class="step-desc">把它移到想放的屏幕，拖到舒服的大小和位置。</p></div></li>
        <li class="onboard-step"><span class="step-num">02</span><div><span class="step-title">点一下，让工具看一眼</span><p class="step-desc">点“记录第一个窗口”再切过去，或者直接从运行中的程序列表选择。</p></div></li>
        <li class="onboard-step"><span class="step-num">03</span><div><span class="step-title">重新打开时自动归位</span><p class="step-desc">每扇新打开的主窗口只处理一次。已经合适就不动，最小化或还原也不会再搬动。</p></div></li>
      </ol></section>
    <section class="onboard-art" aria-label="记录内容示意：一扇普通窗口被摆在主显示器上"><div class="guide-canvas">
      <div class="guide-top"><span class="guide-kicker"><i class="sq"></i>你摆好的那一扇窗口</span><span class="guide-rule">示例 · 规则 01</span></div>
      <div class="guide-monitor"><div class="guide-mon-label"><span class="guide-mon-name">DELL U2723QE</span><span class="guide-role">主显示器</span><span class="guide-mon-res">2560 × 1440 · 150%</span></div>
        <div class="guide-window"><div class="gw-top"><span class="gw-mark">C</span><span class="gw-title">Google Chrome</span></div><div class="gw-meta"><span>普通窗口</span><span class="gw-size">1500 × 930</span></div><i class="guide-handle tl"></i><i class="guide-handle tr"></i><i class="guide-handle bl"></i><i class="guide-handle br"></i></div></div>
      <div class="guide-bottom"><p class="guide-note">${icon("arrow-right")}下次重新打开 Chrome 时，新窗口回到这组位置。</p><div class="guide-readouts" aria-label="记录的外框参数"><div class="guide-readout"><span>左边距 X</span><strong>160 px</strong></div><div class="guide-readout"><span>上边距 Y</span><strong>170 px</strong></div><div class="guide-readout"><span>窗口外框</span><strong>1500 × 930</strong></div></div></div>
    </div></section></div></main>`;
}

function formErrorHTML(errors) { const list = Object.values(errors || {}).filter(Boolean); return list.length ? `<p class="form-error" role="alert">${esc(list[0])}</p>` : ""; }
function targetOptionsHTML(draft, inModal) {
  return monitors().map((m) => { const selected = findMonitorByKey(draft.monitor)?.device_path === m.device_path; return `<button class="select-option" type="button" role="option" aria-selected="${selected}" data-action="choose-target" data-modal="${inModal ? "1" : "0"}" data-device="${esc(m.device_path)}"><span class="opt-main"><strong>${esc(m.label)}</strong><small>${m.primary ? "主显示器" : "扩展屏幕"} · ${m.bounds.right - m.bounds.left} × ${m.bounds.bottom - m.bounds.top} · ${scalePct(m.dpi)}%</small></span>${selected ? icon("check", "opt-check") : ""}</button>`; }).join("");
}

function virtualBounds(ms) { let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity; for (const m of ms) { minX = Math.min(minX, m.bounds.left); minY = Math.min(minY, m.bounds.top); maxX = Math.max(maxX, m.bounds.right); maxY = Math.max(maxY, m.bounds.bottom); } return { minX, minY, maxX, maxY, w: maxX - minX, h: maxY - minY }; }
function winMarkup(name, exe, sizeText, extra = "") { const t = tileInfo(name, exe); return `<span class="win-top"><span class="win-monogram">${esc(t.mark.slice(0, 1))}</span><span class="win-name">${esc(name)}</span></span><span class="win-size">${esc(sizeText)}</span>${extra}`; }

function offlineMapHTML(rule, draft, ms) {
  const primary = ms.find((m) => m.primary) || ms[0];
  if (!primary) return `<div class="map-caption"><span>桌面预览 · 0 台显示器在线</span><span class="on-dark is-alert">没有可用屏幕</span></div><div class="empty-map">${icon("alert-triangle")}<span>现在没有可用的显示器。<br>连接屏幕后再试。</span></div>`;
  const name = programLabel(rule.name, rule.exe); const t = tileInfo(name, rule.exe); const max = draft.state === "maximized"; const full = previewMonitorRect(primary);
  return `<div class="map-caption"><span>桌面预览 · ${ms.length} 台显示器在线</span><span class="on-dark is-alert">目标屏幕未连接</span></div>
    <div class="off-label">${esc(primary.label)}<span class="role-pill">当前主屏</span><span class="res">${primary.bounds.right - primary.bounds.left} × ${primary.bounds.bottom - primary.bounds.top}</span></div>
    <div class="off-label is-saved">原定目标 · ${esc(rule.monitor.label)}<span class="res">${rule.layout.width} × ${rule.layout.height}</span></div>
    <div class="online-monitor"><div class="win is-fallback ${max ? "is-maximized" : ""}"><span class="win-top"><span class="win-monogram">${esc(t.mark.slice(0, 1))}</span><span class="win-name">${esc(name)}</span></span><span class="win-size">${max ? (full ? `${full.width} × ${full.height}` : "最大化") : "临时按主屏适配"}</span><span class="win-tag">${max ? "最大化 · 临时按主屏适配" : "不会写回原规则"}</span></div></div>
    <div class="offline-target">${icon("alert-triangle")}<strong>${esc(rule.monitor.label)} 未连接</strong><span>原规则仍保存在这里</span></div>`;
}

function previewMapHTML(rule, draft) {
  const ms = monitors();
  if (!ms.length) return `<div class="map-caption"><span>桌面预览 · 0 台显示器在线</span><span class="on-dark">没有可用屏幕</span></div><div class="empty-map">${icon("device-desktop")}<span>现在没有检测到显示器。<br>接上屏幕后，这里会显示它的位置。</span></div>`;
  const target = findMonitorByKey(draft.monitor);
  if (!target) return offlineMapHTML(rule, draft, ms);
  const mapW = 620, topBase = 52, availH = 158, availW = 566; const vb = virtualBounds(ms); const layout = layoutPreview(ms, { width: availW, height: availH, gap: 12 }); const sc = layout.scale;
  const placements = new Map(ms.map((m, i) => [m.device_path, layout.rectangles[i]])); const shift = (m) => placements.get(m?.device_path) || { shiftX: 0, shiftY: 0 };
  const offX = (mapW - layout.width) / 2; const offY = topBase + (availH - layout.height) / 2;
  const pxPct = (v) => (v / mapW * 100).toFixed(3);
  let html = `<div class="map-caption"><span>桌面预览 · ${vb.w} × ${vb.h}</span><span class="on-dark">${ms.length} 台显示器在线</span></div>`;
  for (const m of ms) {
    const placed = placements.get(m.device_path); const left = offX + placed.left; const top = offY + placed.top; const w = placed.width; const h = placed.height;
    html += `<div class="monitor ${m.primary ? "is-main" : ""}" style="left:${pxPct(left)}%;top:${top.toFixed(1)}px;width:${pxPct(w)}%;height:${h.toFixed(1)}px"></div>`;
    html += `<div class="monitor-label" style="left:${pxPct(left + 2)}%;top:${(top - 22).toFixed(1)}px">${m.primary ? `<span class="main-pip"></span>` : ""}${esc(m.label)}<span class="res">${m.bounds.right - m.bounds.left} × ${m.bounds.bottom - m.bounds.top}</span></div>`;
  }
  let color = 0; const palette = ["is-blue", "is-warm", "is-ghost"]; const ghosts = [];
  for (const other of rules()) {
    if (other.exe === rule.exe || !other.enabled || !other.connected || !other.effective) continue;
    const e = other.effective; const m = findMonitorByPath(e.targetDevicePath); const full = m ? previewMonitorRect(m) : null;
    let rect = { left: e.left, top: e.top, width: e.width, height: e.height }, stateText = "";
    if (e.maximized && full) { rect = full; stateText = " · 最大化"; }
    ghosts.push({ other, e, rect, stateText, screenBounds: m?.bounds || null });
  }
  // Overlapping background rules share a screen; only one of them may draw text on it.
  const labelOwners = previewLabelOwners(ghosts.map((g) => ({ screenBounds: g.screenBounds, maximized: g.e.maximized, area: g.rect.width * g.rect.height })), target.bounds);
  ghosts.forEach((g, index) => {
    const { other, e, rect, stateText } = g; const ownerShift = shift(findMonitorByPath(e.targetDevicePath));
    const left = offX + (rect.left - vb.minX) * sc + ownerShift.shiftX; const top = offY + (rect.top - vb.minY) * sc + ownerShift.shiftY; const w = Math.max(18, rect.width * sc); const h = Math.max(14, rect.height * sc);
    const labeled = labelOwners.has(index); const compact = w < 132 || h < 68 ? " is-compact" : "";
    const content = labeled ? winMarkup(programLabel(other.name, other.exe), other.exe, `${rect.width} × ${rect.height}${stateText}`) : "";
    html += `<div class="win ${palette[color++ % palette.length]} ${e.maximized ? "is-maximized" : ""}${labeled ? compact : " is-silhouette"}" style="left:${pxPct(left)}%;top:${top.toFixed(1)}px;width:${pxPct(w)}%;height:${h.toFixed(1)}px" aria-hidden="true">${content}</div>`;
  });
  let x = parseInt(draft.x, 10), y = parseInt(draft.y, 10), w = parseInt(draft.w, 10), h = parseInt(draft.h, 10); if (![x, y, w, h].every(Number.isFinite)) { x = rule.window.x; y = rule.window.y; w = rule.window.w; h = rule.window.h; }
  const maximized = draft.state === "maximized";
  // The preview shows a maximized rule filling its whole screen element, including the taskbar edge.
  // Actual placement and restored-window coordinates still use the work area.
  const screen = previewMonitorRect(target);
  const workW = target.work.right - target.work.left, workH = target.work.bottom - target.work.top;
  const marginRaw = String(draft.bottomMargin ?? "").trim();
  const marginValid = /^\d+$/.test(marginRaw) && Number.isSafeInteger(Number(marginRaw));
  const margin = marginValid ? Number(marginRaw) : null;
  const fitted = maximized ? null : bottomFittedRect({ x, y, w, h }, workW, workH, margin);
  if (maximized) { w = screen.width; h = screen.height; }
  else if (fitted) { x = fitted.x; y = fitted.y; w = fitted.w; h = fitted.h; }
  const t = tileInfo(rule.name, rule.exe);
  const shiftOfTarget = shift(target);
  const handles = maximized ? "" : `<i class="win-handle tl"></i><i class="win-handle tr"></i><i class="win-handle bl"></i><i class="win-handle br"></i>`;
  const gapRaw = String(draft.gap ?? "").trim();
  const gapValid = /^\d+$/.test(gapRaw) && Number(gapRaw) <= 1000;
  if (!maximized && fitted && draft.arrangeEnabled && canArrange(rule) && gapValid) {
    const plan = planMiniGrid({ tile: { x: parseInt(draft.x, 10), y: parseInt(draft.y, 10), w: parseInt(draft.w, 10), h: parseInt(draft.h, 10) }, workWidth: workW, workHeight: workH, gap: Number(gapRaw), margin, count: 3 });
    if (plan) {
      for (let i = 0; i < plan.cells.length; i++) {
        const cell = plan.cells[i]; const left = offX + (target.work.left + cell.x - vb.minX) * sc + shiftOfTarget.shiftX; const top = offY + (target.work.top + cell.y - vb.minY) * sc + shiftOfTarget.shiftY;
        const cw = Math.max(8, cell.w * sc), ch = Math.max(8, cell.h * sc), compactCell = cw < 132 || Math.max(20, ch) < 68 ? " is-compact" : "";
        const tag = i === 0 ? `当前规则 · 自动排列${plan.scaled ? " · 已等比缩小" : ""}` : "示意 · 同组自动排列";
        html += `<div class="win ${i === 0 ? "is-active" : "is-sample"}${compactCell}" ${i === 0 ? 'data-state="normal"' : 'aria-hidden="true"'} style="left:${pxPct(left)}%;top:${top.toFixed(1)}px;width:${pxPct(cw)}%;height:${Math.max(20, ch).toFixed(1)}px"><span class="win-top"><span class="win-monogram">${esc(t.mark.slice(0, 1))}</span><span class="win-name">${esc(programLabel(rule.name, rule.exe))}</span></span><span class="win-size">${cell.w} × ${cell.h}</span><span class="win-tag">${tag}</span>${i === 0 ? handles : ""}</div>`;
      }
      return html;
    }
  }
  const absL = maximized ? screen.left : target.work.left + x; const absT = maximized ? screen.top : target.work.top + y;
  const winL = offX + (absL - vb.minX) * sc + shiftOfTarget.shiftX; const winT = offY + (absT - vb.minY) * sc + shiftOfTarget.shiftY; const winW = Math.max(8, w * sc); const winH = Math.max(8, h * sc);
  const compact = winW < 132 || Math.max(20, winH) < 68 ? " is-compact" : "";
  const normalTag = margin != null && fitted ? `当前规则 · 底边距 ${margin} px` : "当前规则 · 普通窗口";
  html += `<div class="win is-active${compact} ${maximized ? "is-maximized" : ""}" data-state="${maximized ? "maximized" : "normal"}" style="left:${pxPct(winL)}%;top:${winT.toFixed(1)}px;width:${pxPct(winW)}%;height:${Math.max(20, winH).toFixed(1)}px"><span class="win-top"><span class="win-monogram">${esc(t.mark.slice(0, 1))}</span><span class="win-name">${esc(programLabel(rule.name, rule.exe))}</span></span><span class="win-size">${w} × ${h}</span><span class="win-tag">${maximized ? "当前规则 · 最大化" : normalTag}</span>${handles}</div>`;
  return html;
}

function layoutOptionFeedback(draft, target) {
  if (draft.state === "maximized") return { margin: "最大化时铺满工作区，底边距暂不生效；切回普通窗口后恢复。", grid: "自动排列只用于普通窗口，切回后恢复这里的选择。" };
  if (!target) return { margin: "目标显示器未连接，暂时无法预览缩放结果。", grid: "" };
  const workW = target.work.right - target.work.left, workH = target.work.bottom - target.work.top;
  const marginRaw = String(draft.bottomMargin ?? "").trim();
  const parsed = parseFields(draft);
  if (parsed.errors.w || parsed.errors.h || parsed.errors.x || parsed.errors.y) return { margin: "修正位置或大小后，这里会显示等比缩放结果。", grid: "" };
  let margin = null;
  if (marginRaw !== "") { if (!/^\d+$/.test(marginRaw) || !Number.isSafeInteger(Number(marginRaw))) return { margin: "底边距需要是非负整数；留空表示不启用。", grid: "" }; margin = Number(marginRaw); }
  const rect = { x: parsed.values.x, y: parsed.values.y, w: parsed.values.w, h: parsed.values.h };
  const fitted = bottomFittedRect(rect, workW, workH, margin);
  if (!fitted) return { margin: margin == null ? "" : "这个底边距留不出可用高度，或会让窗口超出屏幕；请调整底边距、Y 或窗口大小。", grid: "" };
  const marginText = margin == null ? `保持配置大小：${rect.w} × ${rect.h} px。` : `等比调整后：${fitted.w} × ${fitted.h} px，底边在任务栏上方 ${margin} px。`;
  let gridText = "";
  if (draft.arrangeEnabled) {
    const gapRaw = String(draft.gap ?? "").trim();
    if (!parsed.errors.gap) {
      const plan = planMiniGrid({ tile: rect, workWidth: workW, workHeight: workH, gap: parsed.values.arrange.gap, margin, count: 3 });
      if (plan) gridText = `3 扇示意：${plan.cols} 列 × ${plan.rows} 排，每扇 ${plan.tileW} × ${plan.tileH} px${plan.scaled ? "（容量不足，已等比缩小）" : ""}，间距 ${plan.gap} px。`;
      else gridText = "按当前大小和间距，3 扇窗口在最多缩小到 50% 时仍排不下。";
    } else gridText = "填写有效的窗口间距后，这里会显示排列示意。";
  }
  return { margin: marginText, grid: gridText };
}
function marginMetricHTML(draft, prefix, busy) {
  const locked = busy || draft.state === "maximized"; const err = state.fieldErrors.bottomMargin;
  return `<label class="metric metric-margin ${err ? "is-invalid" : ""}" for="${prefix}-bottomMargin"><span class="metric-label">底边距 <span>距任务栏上沿</span></span><span class="metric-value"><input id="${prefix}-bottomMargin" type="text" inputmode="numeric" autocomplete="off" placeholder="留空保持大小" value="${esc(draft.bottomMargin)}" aria-invalid="${!!err}" ${locked ? "disabled" : ""}><span class="unit">px</span></span></label>`;
}
function layoutOptionsHTML(item, draft, prefix, busy) {
  const maxed = draft.state === "maximized"; const locked = busy || maxed; const feedback = layoutOptionFeedback(draft, findMonitorByKey(draft.monitor)); const errors = state.fieldErrors || {};
  if (!canArrange(item)) return "";
  const gapInput = `<label class="metric layout-metric ${errors.gap ? "is-invalid" : ""}" for="${prefix}-gap"><span class="metric-label">窗口间距 <span>相邻可见外框之间</span></span><span class="metric-value"><input id="${prefix}-gap" type="text" inputmode="numeric" autocomplete="off" value="${esc(draft.gap)}" aria-invalid="${!!errors.gap}" ${locked || !draft.arrangeEnabled ? "disabled" : ""}><span class="unit">px</span></span></label>`;
  const arrangeCard = `<section class="layout-option ${draft.arrangeEnabled ? "is-on" : ""}"><div class="layout-option-head"><div class="layout-option-title">自动排列 <span class="option-badge">仅微信小程序</span><button class="switch" type="button" role="switch" aria-checked="${!!draft.arrangeEnabled}" aria-label="自动排列微信小程序窗口" data-action="toggle-arrange" ${locked ? "disabled" : ""}></button></div><p class="option-help">打开多个小程序时，按配置大小和间距排开。第一扇附近放不下，会移动整组来腾位置；数量超过容量才整组等比缩小补位，最多到基准大小的 50%，间距保持不变。底边距开启时最下一排贴住该边线，更多排向上展开。</p></div><div class="layout-option-control">${gapInput}<p class="option-feedback">${esc(feedback.grid)}</p></div></section>`;
  const skipCard = `<section class="layout-option is-wide ${draft.skipAdsEnabled ? "is-on" : ""}"><div class="layout-option-head"><div class="layout-option-title">跳过广告 <span class="option-badge">仅微信小程序</span><button class="switch" type="button" role="switch" aria-checked="${!!draft.skipAdsEnabled}" aria-label="跳过这个微信小程序的广告" data-action="toggle-skip-ads" ${busy ? "disabled" : ""}></button></div><p class="option-help">开启后后台持续读取这个程序的页面内容：“跳过”出现立即点；“关闭”要等同一行的广告倒计时结束、页面显示已获得奖励后才点，所以不会中途放弃奖励。只发送后台鼠标消息，不移动真实光标，也不抢焦点。</p></div></section>`;
  return `<div class="layout-options" aria-label="布局选项">${arrangeCard}${skipCard}</div>`;
}
function marginFeedbackText(draft, target) {
  const fbk = layoutOptionFeedback(draft, target);
  const raw = String(draft.bottomMargin ?? "").trim();
  if (raw !== "" && fbk.margin) return `${fbk.margin} · 保存后影响下次重新打开。`;
  return "按可见外框相对所选屏幕工作区的左上角计算，不含外侧的透明拖动边框和阴影 · 保存后影响下次重新打开。";
}
function ruleInspectorHTML(rule) {
  const draft = state.draft; const t = tileInfo(rule.name, rule.exe); const target = findMonitorByKey(draft.monitor); const targetOnline = !!target;
  const isAdapted = rule.connected && rule.effective?.adapted && target && target.device_path === rule.effective.targetDevicePath;
  let status = `<span class="map-status">${icon("circle-check")}与当前布局匹配</span>`;
  if (!rule.enabled) status = `<span class="map-status is-paused">${icon("player-pause")}规则已停用</span>`;
  else if (!targetOnline) status = `<span class="map-status is-warning">${icon("alert-triangle")}目标显示器未连接</span>`;
  else if (state.draftDirty) status = `<span class="map-status">${icon("circle-check")}预览 · 保存后用于下次打开</span>`;
  else if (isAdapted) status = `<span class="map-status is-warning">${icon("alert-triangle")}屏幕布局已变化，将自动适配</span>`;
  const opts = state.targetMenu ? `<div class="select-menu" role="listbox" aria-label="选择目标显示器">${targetOptionsHTML(draft, false)}</div>` : "";
  const more = state.moreMenu ? `<div class="more-menu" role="menu"><button class="more-item" type="button" role="menuitem" data-action="recapture">${icon("refresh")}重新记录这个窗口</button><button class="more-item" type="button" role="menuitem" data-action="copy-exe">${icon("copy")}复制程序路径</button><div class="more-sep"></div><button class="more-item is-danger" type="button" role="menuitem" data-action="delete-prompt">${icon("trash")}删除规则…</button></div>` : "";
  const offline = !targetOnline;
  const policy = offline ? `<div class="policy is-warning">${icon("alert-triangle")}<span><strong>目标屏未连接时，下次打开会先按当前主屏适配。</strong> “立即应用”也只使用当前连接的屏幕，不会等待目标屏回来；它不会追回平时已经打开的窗口，原规则仍指向 ${esc(rule.monitor.label)}，这里的数值不会被改写。</span></div>` : `<div class="policy">${icon("circle-check")}<span><strong>规则会随屏幕适配。</strong> 显示器不在或布局改变时，窗口会按新屏幕缩放并收进工作区，原规则不会丢。</span></div>`;
  const selectedOpts = monitors(); const currentOnline = selectedOpts.some((m) => m.device_path === target?.device_path);
  const busy = !!state.ruleBusy;
  const applyStopped = !programRunning(rule.exe); const applyDisabled = busy || applyStopped; const applyTitle = applyButtonTitle(rule);
  return `<section class="inspector-wrap" aria-label="${esc(programLabel(rule.name, rule.exe))} 规则详情"><article class="inspector">
    <header class="insp-head">${tile(programLabel(rule.name, rule.exe), rule.exe)}<div class="insp-title"><h2>${esc(programLabel(rule.name, rule.exe))}</h2><p class="insp-path"><code>${esc(fileFromExe(rule.exe))}</code><span class="path-dot"></span><span>${esc(fmtRecorded(rule.recordedAtMs))}</span></p></div>
      <div class="insp-controls"><button class="switch" type="button" role="switch" aria-checked="${rule.enabled}" aria-label="启用 ${esc(programLabel(rule.name, rule.exe))} 规则" data-action="toggle-rule" data-exe="${esc(rule.exe)}" ${state.draftDirty || busy ? "disabled" : ""}></button><div class="more-wrap"><button class="icon-btn" type="button" aria-label="更多规则操作" aria-haspopup="menu" data-action="toggle-more">${icon("dots")}</button>${more}</div></div></header>
    <div class="map-area"><div class="map-head"><span class="map-title">${icon("device-desktop")}启动位置预览</span>${status}</div><div class="layout-map ${offline ? "off-map" : ""}" id="rule-map" role="img" aria-label="当前规则的启动位置预览">${previewMapHTML(rule, draft)}</div></div>
    <div id="live-status" class="live-slot">${liveStatusInnerHTML(rule)}</div>
    <div class="insp-form"><div class="form-row"><div><div class="field-label"><span>目标显示器</span></div><div class="select-wrap"><button class="select-control ${offline ? "is-offline" : ""}" type="button" aria-haspopup="listbox" aria-expanded="${state.targetMenu}" aria-label="选择目标显示器，当前为 ${esc(targetLabel(rule))}" data-action="open-target" ${busy ? "disabled" : ""}>${icon("device-desktop")}<span>${esc(draft.monitor.label)}</span><span class="sub">· ${offline ? "未连接" : (target?.primary ? "主显示器" : "扩展屏幕")}</span>${icon("chevron-down", "chev")}</button>${opts}</div></div>
      <div><div class="field-label"><span>窗口状态</span></div><div class="segmented" role="group" aria-label="启动时的窗口状态"><button class="seg-btn ${draft.state !== "maximized" ? "is-active" : ""}" type="button" aria-pressed="${draft.state !== "maximized"}" data-action="set-mode" data-mode="normal" ${busy ? "disabled" : ""}>普通窗口</button><button class="seg-btn ${draft.state === "maximized" ? "is-active" : ""}" type="button" aria-pressed="${draft.state === "maximized"}" data-action="set-mode" data-mode="maximized" ${busy ? "disabled" : ""}>最大化</button></div></div></div>
      <div class="metrics metrics-wide" aria-label="窗口外框参数">
        ${[["x", "X", "距左边"], ["y", "Y", "距顶部"], ["w", "W", "窗口宽度"], ["h", "H", "窗口高度"]].map(([k, label, sub]) => `<label class="metric ${state.fieldErrors[k] ? "is-invalid" : ""}" for="pos-${k}"><span class="metric-label">${label} <span>${sub}</span></span><span class="metric-value"><input id="pos-${k}" type="text" inputmode="numeric" autocomplete="off" value="${esc(draft[k])}" aria-invalid="${!!state.fieldErrors[k]}" ${busy ? "disabled" : ""}><span class="unit">px</span></span></label>`).join("")}
        ${marginMetricHTML(draft, "pos", busy)}
      </div>${formErrorHTML(state.fieldErrors)}
      ${layoutOptionsHTML(rule, draft, "pos", busy)}
      <div class="field-meta"><span>${draft.state === "maximized" ? `最大化时铺满 ${esc(monitorName(draft))} 的工作区；下方数值是还原窗口时使用的大小。` : `${esc(marginFeedbackText(draft, target))}`}</span><div class="field-actions">${centerActionHTML(draft, "center-draft", busy)}<button class="reset-link" type="button" data-action="reset-draft" ${rule.recorded && !busy ? "" : "disabled"}>恢复记录值</button></div></div>
      ${policy}</div>
    <footer class="insp-foot"><span class="foot-note">保存只更新规则；“立即应用”会按保存后的规则调整当前窗口一次。窗口最小化时会直接更新还原位置，不展开窗口，也不会先闪到旧位置。</span><button class="btn btn-quiet" type="button" data-action="cancel-draft" ${state.draftDirty && !busy ? "" : "disabled"}>取消更改</button><button class="btn btn-outline" type="button" data-action="save-rule" ${state.draftDirty && !busy ? "" : "disabled"}>保存规则</button><button class="btn btn-primary apply-now-btn ${applyStopped && !busy ? "is-program-stopped" : ""}" type="button" data-action="apply-rule" title="${esc(applyTitle)}" ${applyDisabled ? "disabled" : ""}>${icon("arrow-right")}${state.ruleBusy === "apply" ? "正在应用…" : "立即应用"}</button></footer>
  </article></section>`;
}

function filteredRules() { const q = state.search.trim().toLowerCase(); return rules().slice().sort((a, b) => (b.recordedAtMs || 0) - (a.recordedAtMs || 0)).filter((r) => !q || r.name.toLowerCase().includes(q) || r.exe.toLowerCase().includes(q)); }
function rulesPageHTML() {
  const all = rules(); const paused = !!state.snapshot.paused; const pending = pendingRules(); const sel = selectedRule(); const filtered = filteredRules(); const enabledCount = all.filter((r) => r.enabled).length;
  let meta = state.draftDirty ? "有未保存的更改" : "配置已保存"; let tone = "normal"; if (pending.length) { tone = "warning"; meta = `发现 ${pending.length} 条待适配规则`; } else if (paused) { tone = "paused"; meta = state.draftDirty ? "有未保存的更改 · 监听已暂停" : "监听已暂停"; }
  const list = filtered.length ? filtered.map((r) => { const t = tileInfo(r.name, r.exe); const warn = r.connected ? "" : "is-warning"; const metaRight = r.enabled ? `${r.window.w} × ${r.window.h}` : `<span class="paused-label">已停用</span>`; const runtime = programTone(r.exe); return `<li><button class="rule-item ${sel?.exe === r.exe ? "is-selected" : ""} ${r.enabled ? "" : "is-disabled"} ${warn} is-program-${runtime}" type="button" data-action="select-rule" data-exe="${esc(r.exe)}">${tile(r.name, r.exe)}<span class="rule-main"><span class="rule-name">${esc(programLabel(r.name, r.exe))}</span><span class="rule-meta">${icon("device-desktop")}${esc(r.monitor.label)}<span class="meta-dot"></span>${metaRight}</span></span><span class="rule-tail"><span class="rule-state-dot" title="${programDotTitle(r.exe)}" aria-label="${programDotTitle(r.exe)}"></span>${icon("chevron-right")}</span></button></li>`; }).join("") : `<li><div class="list-empty">${all.length ? "没有找到匹配的规则。<br>换一个程序名或路径试试。" : "这里还没有规则。"}</div></li>`;
  const alert = pending.length ? `<div class="list-alert">${icon("alert-triangle")}<span><strong>${pending.length} 条规则的目标屏未连接。</strong> 重新打开时会先适配到当前主屏，原规则不会改写。</span></div>` : "";
  const main = `<main class="page rules-layout"><section class="rule-list-pane" aria-label="规则列表"><div class="pane-head"><div><p class="eyebrow">工作台</p><h1>窗口规则</h1></div></div><div class="rule-actions"><button class="btn btn-signal btn-add" type="button" data-action="record">${icon("plus")}记录窗口</button><button class="btn btn-pick" type="button" data-action="open-picker">${icon("layout-grid")}选择运行中的程序</button></div><p class="pane-sub">重新打开程序时，第一扇新窗口回到你安排的位置。最小化或移动现有窗口不会触发。</p>
    <div class="list-tools"><label class="search">${icon("search")}<input id="rule-search" type="search" placeholder="搜索程序或路径" aria-label="搜索规则" value="${esc(state.search)}"><kbd>Ctrl K</kbd></label></div><div class="list-meta"><span>${all.length} 个程序 · ${enabledCount} 条已启用</span><span class="list-sort">最近记录${icon("chevron-down")}</span></div>${alert}
    <ul class="rules">${list}</ul>
    <div class="capture-tip"><div class="tip-head"><span>怎样记录一扇窗口？</span><span class="tip-kbd">3 步</span></div><p>点“记录窗口”后，切到想固定的程序。它在最前面时会出现浮动按钮，点一下才会记录。</p><div class="capture-flow" aria-label="切到目标应用，点击浮动按钮记录窗口，核对并保存"><span class="flow-step"><b>1</b>切到目标应用</span><i class="flow-arrow"></i><span class="flow-step"><b>2</b>点浮动按钮</span><i class="flow-arrow"></i><span class="flow-step"><b>3</b>核对并保存</span></div></div>
    </section>${sel ? ruleInspectorHTML(sel) : ""}</main>`;
  return { html: shell("rules", "窗口规则", meta, tone, main), title: "窗口规则 · WindowAnchor" };
}

function displaysPageHTML() {
  const ms = monitors(); const paused = !!state.snapshot.paused; const vb = ms.length ? virtualBounds(ms) : null; const enabled = rules().filter((r) => r.enabled);
  const events = state.snapshot.activity || []; const latestSuccess = [...events].reverse().find((e) => e.outcome === "placed" || e.outcome === "adapted");
  const worldW = 942, availH = 280, topBase = 102; let topology = `<div class="topology-card" aria-label="当前桌面部署预览"><div class="topology-top"><span class="topo-kicker">${icon("device-desktop")}桌面部署预览${vb ? ` · ${vb.w} × ${vb.h} px` : ""}</span><span class="topo-legend"><span class="legend-item"><i class="legend-key is-focus"></i>最近归位的窗口</span><span class="legend-item"><i class="legend-key is-planned"></i>其他已安排窗口</span></span></div>`;
  if (!ms.length) { topology += `<div class="empty-map">${icon("device-desktop")}<span>没有检测到显示器</span></div>`; }
  else {
    const layout = layoutPreview(ms, { width: worldW, height: availH, gap: 20 }); const sc = layout.scale; const wh = layout.height; const leftPad = (worldW - layout.width) / 2;
    topology += `<div class="topology-world" style="left:50%;margin-left:-${worldW / 2}px;width:${worldW}px;height:${wh}px;top:${topBase + (availH - wh) / 2}px">`;
    let colors = 0; const palette = ["is-blue", "is-warm", "is-ghost"];
    for (const m of ms) {
      const placed = layout.rectangles[ms.indexOf(m)]; const mw = placed.width; const mh = placed.height; const ml = leftPad + placed.left; const mt = placed.top;
      topology += `<div class="disp-shape ${m.primary ? "is-main" : ""}" style="left:${ml}px;top:${mt}px;width:${mw}px;height:${mh}px"><div class="disp-label"><span class="disp-name">${esc(m.label)}</span><span class="disp-role ${m.primary ? "is-main" : ""}">${m.primary ? "主显示器" : "扩展屏幕"}</span><span class="disp-res">${m.bounds.right - m.bounds.left} × ${m.bounds.bottom - m.bounds.top} · ${scalePct(m.dpi)}%</span></div>`;
      const assigned = enabled.filter((r) => r.connected && r.effective && r.effective.targetDevicePath === m.device_path);
      for (const r of assigned) {
        const rect = monitorWindowRect(r.effective, m); if (!rect) continue; const wl = rect.left * sc; const wt = rect.top * sc; const ww2 = rect.width * sc; const wh2 = rect.height * sc; const active = latestSuccess && latestSuccess.exe === r.exe && latestSuccess.atMs <= Date.now();
        const shape = topologyLabelLayout(ww2, wh2, { active: !!active, maximized: rect.maximized }); const fit = shape.density === "mark" ? " is-compact is-tiny" : shape.density === "compact" ? " is-compact" : ""; const cls = active ? "is-active" : palette[colors++ % palette.length]; const t = tileInfo(r.name, r.exe); const name = programLabel(r.name, r.exe); const size = rect.maximized ? `${m.work.right - m.work.left} × ${m.work.bottom - m.work.top}` : `${rect.width} × ${rect.height}`; const position = active && !rect.maximized ? `X ${r.effective.localX} · Y ${r.effective.localY}` : ""; const tag = active ? `最近归位 · ${fmtHM(latestSuccess.atMs)}` : ""; const description = [name, rect.maximized ? "最大化 · 工作区" : "", size, !rect.maximized ? position : "", tag].filter(Boolean).join(" · ");
        topology += `<div class="win ${cls}${rect.maximized ? " is-maximized" : ""}${fit}" data-label-layout="${shape.density}" title="${esc(description)}" aria-label="${esc(description)}" style="left:${wl}px;top:${wt}px;width:${ww2}px;height:${wh2}px">${shape.header ? `<span class="win-top"><span class="win-monogram">${esc(t.mark.slice(0, 1))}</span><span class="win-name">${esc(name)}</span></span>` : ""}${shape.state ? `<span class="win-state">最大化 · 工作区</span>` : ""}${shape.size ? `<span class="win-size">${size}</span>` : ""}${shape.position ? `<span class="win-pos">${position}</span>` : ""}${shape.tag ? `<span class="win-tag">${tag}</span>` : ""}</div>`;
      }
      topology += `</div>`;
    }
    topology += `</div>`;
  }
  topology += `<div class="topology-foot"><span class="topo-live"><i class="live-dot"></i>${paused ? "已暂停监听 · 新窗口暂时不会自动摆放" : "正在监听 · 新打开的主窗口只摆放一次"}</span><span>已启用 ${enabled.length} 条规则${enabled.length !== enabled.filter((r) => r.connected).length ? ` · ${enabled.filter((r) => !r.connected).length} 条目标屏离线` : ""}</span></div></div>`;
  const primary = ms.find((m) => m.primary);
  const cards = ms.map((m) => { const w = m.bounds.right - m.bounds.left, h = m.bounds.bottom - m.bounds.top; let pos; if (m.primary) pos = `原点 (${m.bounds.left}, ${m.bounds.top})`; else if (primary) { if (m.bounds.right <= primary.bounds.left) pos = "位于主屏左侧"; else if (m.bounds.left >= primary.bounds.right) pos = "位于主屏右侧"; else if (m.bounds.bottom <= primary.bounds.top) pos = "位于主屏上方"; else if (m.bounds.top >= primary.bounds.bottom) pos = "位于主屏下方"; else pos = "与主屏部分重叠"; } else pos = `原点 (${m.bounds.left}, ${m.bounds.top})`; const count = enabled.filter((r) => r.connected && r.effective && r.effective.targetDevicePath === m.device_path).length; return `<article class="display-card ${m.primary ? "is-main" : ""}"><span class="display-glyph">${icon("device-desktop")}</span><div class="display-copy"><div class="display-name-row"><h3 title="${esc(m.label)}">${esc(m.label)}</h3><span class="role-chip">${m.primary ? "主显示器" : "扩展屏幕"}</span></div><p class="display-specs" title="工作区 ${m.work.left}, ${m.work.top} · ${m.work.right - m.work.left} × ${m.work.bottom - m.work.top}"><span class="mono">${w} × ${h}</span> · ${scalePct(m.dpi)}% 缩放 · ${pos}${m.rotation !== 1 ? ` · ${m.rotation}° 旋转` : ""}</p></div><div class="display-count"><strong>${count}</strong><span>条规则</span></div></article>`; }).join("");
  const main = `<main class="page display-page"><header class="page-heading"><div><p class="eyebrow">硬件身份</p><h1>显示设备</h1><p class="page-lede">每块屏幕有自己的位置与缩放；窗口跟着屏幕身份走，而不是接口编号。</p></div><div class="heading-actions"><span class="status-chip"><i class="live-dot"></i>${ms.length} 台在线</span><button class="btn btn-outline" type="button" data-action="refresh-displays">${icon("refresh")}重新检测</button></div></header>${topology}${ms.length ? `<section class="display-cards" aria-label="显示器列表">${cards}</section>` : `<div class="empty-card" style="margin-top:16px">没有检测到显示器。接上屏幕后点“重新检测”。</div>`}<p class="display-note">${icon("map-pin")}<span>显示器身份优先取自 EDID 的厂商、型号与序列号；没有唯一序列号时使用 Windows 设备路径。换一个接口仍是同一块屏幕；拔掉屏幕时，规则只作临时适配，不会被改写。工作区已扣除任务栏等系统占用区域。</span></p></main>`;
  return { html: shell("displays", "显示设备", ms.length ? `${ms.length} 台显示器在线` : "没有检测到显示器", ms.length ? "normal" : "warning", main), title: "显示设备 · WindowAnchor" };
}

function eventDescription(e) {
  const monitor = e.monitorLabel ? `<strong>${esc(e.monitorLabel)}</strong>` : ""; const size = e.width && e.height ? `<span class="mono">${e.width} × ${e.height}</span>` : "";
  if (e.outcome === "placed") return `放到 ${monitor}<span class="dot-sep">·</span>${size}<span class="dot-sep">·</span>位置误差 1 px`;
  if (e.outcome === "adapted") return `显示器布局有变化，已换算并收进工作区<span class="dot-sep">·</span>${monitor}<span class="dot-sep">·</span>${size}`;
  if (e.outcome === "degraded") return `<span class="warn-text">${esc(e.message)}</span><span class="dot-sep">·</span>原规则保留`;
  if (e.outcome === "skipped") return `${esc(e.message)}<span class="dot-sep">·</span>只发送后台点击，窗口位置不变`;
  return `<span class="error-text">${esc(e.message)}</span>`;
}
function logRowHTML(e) {
  const good = e.outcome === "placed" || e.outcome === "adapted" || e.outcome === "skipped"; const cls = e.outcome === "failed" ? "is-error" : (e.outcome === "degraded" ? "is-warning" : "");
  return `<article class="log-row"><time class="log-time" datetime="${esc(new Date(e.atMs).toISOString())}">${fmtClock(e.atMs)}</time><div class="log-track"><span class="log-node ${cls}">${icon(ICON_NAMES[e.outcome] || "info-circle")}</span></div><div class="log-body"><div class="log-title-line">${tile(prettyName(e.name, e.exe), e.exe, "mini-tile")}<h3>${esc(prettyName(e.name, e.exe))}</h3><span class="state-tag ${good ? "is-ok" : (e.outcome === "failed" ? "is-error" : "is-warn")}">${OUTCOME_TEXT[e.outcome] || "已处理"}</span></div><p class="log-desc">${eventDescription(e)}</p></div></article>`;
}
function activityPageHTML() {
  const s = state.snapshot; const all = [...(s.activity || [])].sort((a, b) => b.atMs - a.atMs); const success = all.filter((e) => e.outcome === "placed" || e.outcome === "adapted"); const attention = all.filter((e) => e.outcome === "degraded" || e.outcome === "failed"); const skips = all.filter((e) => e.outcome === "skipped"); const counts = { all: all.length, placed: success.length, attention: attention.length, skipped: skips.length };
  const pool = state.filter === "placed" ? success : (state.filter === "attention" ? attention : (state.filter === "skipped" ? skips : all)); const shown = state.showAllActivity ? pool : pool.slice(0, 5); const now = Date.now();
  let rows = ""; let lastDay = ""; for (const e of shown) { const day = new Date(e.atMs).toDateString(); if (day !== lastDay) { rows += `<div class="log-day">${esc(fmtDay(e.atMs))}</div>`; lastDay = day; } rows += logRowHTML(e); }
  if (!shown.length) rows = `<div class="log-empty"><div class="log-empty-icon">${icon(all.length ? "inbox" : "clock")}</div><strong>${all.length ? "这一类暂时没有记录" : "还没有运行记录"}</strong><p>${all.length ? "换一个筛选看看。" : "保持监听。WindowAnchor 下次把新出现的窗口放回规则位置时，会在这里留下一条看得懂的记录，失败的尝试也会记下来。"}</p></div>`;
  const today = all.filter((e) => sameDay(e.atMs, now)); const sessionEvents = all.filter((e) => e.atMs >= s.startedAtMs); const hour = new Date(now).getHours(); const startHour = Math.max(0, hour - 6); const hourly = []; for (let h = startHour; h <= hour; h++) hourly.push({ h, count: today.filter((e) => new Date(e.atMs).getHours() === h).length }); const maxCount = Math.max(1, ...hourly.map((x) => x.count));
  const bars = hourly.map((x) => `<div class="bar-col ${x.h === hour ? "is-current" : ""}"><i class="bar-fill" style="height:${x.count ? Math.max(8, Math.round(x.count / maxCount * 58)) : 2}px"></i><span class="bar-label">${String(x.h).padStart(2, "0")}</span></div>`).join("");
  const groups = new Map(); for (const e of today) { const g = groups.get(e.exe) || { exe: e.exe, name: e.name, count: 0 }; g.count++; g.name = e.name; groups.set(e.exe, g); } const hits = [...groups.values()].sort((a, b) => b.count - a.count).slice(0, 6); const maxHit = Math.max(1, ...hits.map((h) => h.count)); const fills = ["", "is-blue", "is-warm", "is-mint", "is-violet", "is-amber"];
  const hitsHTML = hits.length ? hits.map((h, i) => `<div class="hit-row">${tile(prettyName(h.name, h.exe), h.exe, "mini-tile")}<span class="hit-name" title="${esc(prettyName(h.name, h.exe))}">${esc(prettyName(h.name, h.exe))}</span><span class="hit-track"><i class="hit-fill ${fills[i % fills.length]}" style="width:${Math.max(6, Math.round(h.count / maxHit * 100))}%"></i></span><span class="hit-count">${h.count}</span></div>`).join("") : `<div class="hits-empty">今天还没有命中规则。<br>有窗口成功归位后，这里会按程序计数。</div>`;
  const paused = s.paused; const attentionToday = today.filter((e) => e.outcome === "degraded" || e.outcome === "failed").length;
  const main = `<main class="page activity-page"><header class="page-heading"><div><p class="eyebrow">活动</p><h1>运行记录</h1><p class="page-lede">每次归位、适配和失败，都会留下一条能看懂的记录。</p></div><div class="heading-actions"><span class="status-chip ${paused ? "is-paused" : ""}"><i class="live-dot"></i>${paused ? "已暂停" : "监听中"}</span><button class="btn btn-outline" type="button" data-action="open-log">查看原始日志${icon("arrow-right")}</button></div></header>
    <div class="activity-layout"><section class="log-card" aria-label="运行记录"><div class="log-toolbar"><div class="filter-tabs" role="tablist" aria-label="按结果筛选"><button class="filter-tab ${state.filter === "all" ? "is-active" : ""}" type="button" role="tab" aria-selected="${state.filter === "all"}" data-action="select-filter" data-filter="all">全部 <span>${counts.all}</span></button><button class="filter-tab ${state.filter === "placed" ? "is-active" : ""}" type="button" role="tab" aria-selected="${state.filter === "placed"}" data-action="select-filter" data-filter="placed">已归位 <span>${counts.placed}</span></button><button class="filter-tab ${state.filter === "attention" ? "is-active" : ""}" type="button" role="tab" aria-selected="${state.filter === "attention"}" data-action="select-filter" data-filter="attention">需留意 <span>${counts.attention}</span></button><button class="filter-tab ${state.filter === "skipped" ? "is-active" : ""}" type="button" role="tab" aria-selected="${state.filter === "skipped"}" data-action="select-filter" data-filter="skipped">已跳过广告 <span>${counts.skipped}</span></button></div><span class="log-order">${all.some((e) => !sameDay(e.atMs, now)) ? "本地时间 · 新的在前" : `${fmtDay(now)}${icon("chevron-down")}`}</span></div>
    <div class="log-list">${rows}</div><div class="log-pagination">${pool.length > 5 ? `<button class="log-pager-btn" type="button" data-action="toggle-activity">${state.showAllActivity ? "收起到最近 5 条" : `显示全部 ${pool.length} 条`}</button>` : `<span>${all.length ? `显示最近 ${pool.length} 条` : "暂无记录"}</span>`}<span>共 ${counts[state.filter]} 条</span></div></section>
    <aside class="activity-aside" aria-label="本次运行摘要"><section class="session-card"><div class="session-top"><span class="dark-kicker">本次运行</span><span class="dark-live ${paused ? "is-paused" : ""}"><i class="live-dot"></i>${paused ? "已暂停" : "监听中"}</span></div><div class="session-time" id="session-time">${fmtDuration((now - s.startedAtMs) / 1000)}</div><p class="session-sub">自 ${fmtHM(s.startedAtMs)} 启动<span class="dot-sep">·</span>已处理 <strong>${sessionEvents.length}</strong> 次</p>
      <div class="chart-head"><span>今日处理 · 按小时</span><strong>${today.length} 次</strong></div><div class="chart-bars ${hourly.length < 6 ? "is-sparse" : ""}" role="img" aria-label="今日 ${startHour} 点到 ${hour} 点各小时的记录次数">${bars}</div>
      <div class="session-metrics"><div class="session-metric"><strong>按需<small>唤醒</small></strong><span>监听方式</span></div><div class="session-metric"><strong>1<small>px</small></strong><span>位置容差</span></div><div class="session-metric"><strong>${attentionToday}</strong><span>今日需留意</span></div></div></section>
      <section class="hits-card"><div class="hits-head"><h2>规则命中</h2><span>今日 · 共 ${today.length} 次</span></div><div class="hits-list">${hitsHTML}</div></section></aside></div></main>`;
  return { html: shell("activity", "运行记录", "只保存在这台电脑上", "normal", main), title: "运行记录 · WindowAnchor" };
}

function updateRegionHTML() {
  const s = state.snapshot; const st = s.settings || {}; const u = state.update || { phase: "idle", currentVersion: s.version }; const checked = u.checkedAtMs || st.lastUpdateCheckMs;
  let iconName = "refresh"; let title = "检查更新"; let sub = checked ? `上次检查：${fmtShort(checked)}。更新包来自 GitHub Releases，安装时校验签名后重启。` : "从 GitHub Releases 获取新版本；安装时校验签名后重启。"; let action = `<button class="row-btn" type="button" data-action="check-update">${icon("refresh")}检查更新</button>`; let bar = "";
  if (u.phase === "checking") { title = "正在检查更新"; sub = "正在向 GitHub Releases 查询最新版本…"; action = `<button class="row-btn" type="button" disabled>${icon("refresh")}检查中</button>`; }
  else if (u.phase === "upToDate") { title = `已是最新版本 <span class="version-chip">v${esc(s.version)}</span>`; sub = `当前没有可用更新${checked ? ` · 上次检查 ${fmtShort(checked)}` : ""}。更新包来自 GitHub Releases，安装时校验签名后重启。`; action = `<button class="row-btn" type="button" data-action="check-update">${icon("refresh")}重新检查</button>`; }
  else if (u.phase === "available") { iconName = "download"; title = `发现新版本 <span class="version-chip">v${esc(u.version)}</span>`; sub = `当前 v${esc(s.version)} · 下载并安装后会自动重启。`; action = `<button class="row-btn is-primary" type="button" data-action="install-update">${icon("download")}下载并安装</button>`; }
  else if (u.phase === "downloading") { iconName = "download"; title = `正在下载 v${esc(u.version || "")}`; sub = "下载完成后会校验发布签名，再交给你确认安装。"; action = ""; bar = downloadProgressHTML(u); }
  else if (u.phase === "downloaded") { iconName = "download"; title = `v${esc(u.version || "")} 已下载完成`; sub = "安装包已通过签名校验，可以开始安装。"; action = `<button class="row-btn is-primary" type="button" data-action="install-update">${icon("arrow-right")}立即安装</button>`; }
  else if (u.phase === "installing") { title = "正在安装，应用会重新启动"; sub = "更新包已经下载并通过签名校验，请稍候。"; action = ""; bar = `<div class="progress-track" role="progressbar" aria-valuemin="0" aria-valuemax="100" aria-valuenow="100"><i class="progress-fill" style="width:100%"></i></div>`; }
  else if (u.phase === "error") { iconName = "alert-triangle"; title = "更新没有完成"; sub = `<span class="update-error">${esc(u.error || "请稍后重试。")}</span>`; action = u.version ? `<button class="row-btn is-primary" type="button" data-action="install-update">${icon("download")}重试安装</button>` : `<button class="row-btn" type="button" data-action="check-update">${icon("refresh")}重试</button>`; }
  const toggle = (on, key, label, dataAction, note) => `<div class="setting-row"><span class="row-icon">${icon(key)}</span><div class="row-copy"><div class="row-title">${label}</div><p>${note}</p></div><button class="switch" type="button" role="switch" aria-checked="${!!on}" aria-label="${label}" data-action="${dataAction}"></button></div>`;
  return `<div class="setting-rows" id="update-region"><div class="setting-row"><span class="row-icon">${icon(iconName)}</span><div class="row-copy"><div class="row-title">${title}</div><p>${sub}</p>${bar}</div>${action}</div>`
    + toggle(st.autoCheckUpdates, "clock", "自动检查更新", "toggle-auto-update", "约每 24 小时在后台查询一次新版本，只提示，不自动安装。")
    + toggle(st.autoDownloadUpdates, "download", "自动下载更新", "toggle-auto-download", "发现新版本后在后台下载并校验；按流量计费的网络不会自动下载。")
    + toggle(st.showUpdateNotification, "bell", "显示更新通知", "toggle-update-notify", "发现新版本或下载完成时通过系统通知提醒。")
    + toggle(st.showReleaseNotesAfterUpdate, "report", "更新后显示更新内容", "toggle-release-notes", "更新到新版本后，自动打开一次更新内容。")
    + `</div>`;
}
function settingsPageHTML() {
  const s = state.snapshot; const paused = s.paused; const a = s.settings;
  const autoCard = `<section class="autostart-card ${s.autostart ? "" : "is-off"}" aria-labelledby="auto-title"><div class="auto-top"><div><p class="auto-label">启动选项</p><h2 class="auto-title" id="auto-title">登录 Windows 后，自动守候。</h2></div><div class="auto-switch"><span class="auto-state">${s.autostart ? "已开启" : "已关闭"}</span><button class="switch" type="button" role="switch" aria-checked="${s.autostart}" aria-label="登录 Windows 后自动在后台运行" data-action="toggle-autostart"></button></div></div><p class="auto-desc">开启后，电脑登录时会以管理员身份在后台启动，只驻留系统托盘，不弹出设置窗口。Windows 显示确认时请允许，之后出现的新窗口会按规则放到你安排的位置。</p><div class="auto-flow" aria-label="登录后先在托盘驻留，再开始监听新窗口"><span class="auto-step"><span class="step-index">01</span>Windows 登录</span><i class="auto-link"></i><span class="auto-step is-key"><i class="live-dot"></i>静默驻留托盘</span><i class="auto-link"></i><span class="auto-step"><span class="step-index">03</span>开始监听</span></div><p class="auto-foot">程序以管理员身份运行，登录启动时 Windows 也可能请求确认；随时可以关闭。</p>${s.autostartError ? `<p class="auto-foot auto-error" role="alert">${esc(s.autostartError)}</p>` : ""}</section>`;
  const runtime = `<section class="settings-card runtime-card" aria-labelledby="runtime-title"><div class="card-head"><h2 id="runtime-title">运行时行为</h2><span class="head-note">${icon("check")}${a.applyRulesOnStartup ? "启动时先应用已有规则" : "只处理新打开的主窗口"}</span></div><div class="setting-rows"><div class="setting-row"><span class="row-icon">${icon(paused ? "player-play" : "player-pause")}</span><div class="row-copy"><div class="row-title">${paused ? "已暂停监听" : "正在监听"}${paused ? "" : `<span class="inline-live"></span>`}</div><p>${paused ? "暂停期间新打开的窗口不会应用规则。继续监听后，只处理那之后新打开的窗口。" : "有新窗口时立即检查，空闲时安静等待。最小化、还原或移动现有窗口不会触发。"}</p></div><button class="row-btn" type="button" data-action="toggle-pause">${icon(paused ? "player-play" : "player-pause")}${paused ? "继续监听" : "暂停监听"}</button></div><div class="setting-row"><span class="row-icon">${icon("inbox")}</span><div class="row-copy"><div class="row-title">关闭窗口后留在托盘</div><p>${a.closeToTray ? "关闭这个设置窗口不会退出监听。要停止程序，请从任务栏托盘菜单选择“退出”。" : "关闭这个设置窗口会退出程序，之后出现的窗口不会再自动归位。"}</p></div><button class="switch" type="button" role="switch" aria-checked="${a.closeToTray}" aria-label="关闭窗口后留在托盘" data-action="toggle-close-tray"></button></div><div class="setting-row"><span class="row-icon">${icon("refresh")}</span><div class="row-copy"><div class="row-title">启动时立即应用已有规则</div><p>开启后，每次启动会先把已经打开、有已启用规则的窗口按规则摆好一次；关闭时只处理之后新开的窗口。</p></div><button class="switch" type="button" role="switch" aria-checked="${!!a.applyRulesOnStartup}" aria-label="启动时立即应用已有规则" data-action="toggle-apply-on-startup"></button></div><div class="setting-row"><span class="row-icon is-soft-lime">${icon("arrows-maximize")}</span><div class="row-copy"><div class="row-title">窗口位置容差</div><p>还原后允许 1 px 误差；每扇新窗口只调整一次，不反复争抢。</p></div><span class="row-value">1 px</span></div></div></section>`;
  const updateCard = `<section class="settings-card update-card" aria-labelledby="update-title"><div class="card-head"><h2 id="update-title">更新</h2><span class="head-note">${icon("shield-check")}安装前校验发布签名</span></div>${updateRegionHTML()}</section>`;
  const storageKinds = [
    { kind: "data", label: "运行数据", key: "dataDir", icon: "folder", desc: "活动记录保存在这里，坏行会被跳过。更改位置时只迁移这一类文件，其他两类留在原处。" },
    { kind: "config", label: "配置文件", key: "configDir", icon: "folder", desc: "规则、显示器身份和窗口位置都在 <code>config.json</code>；保存前留一份 <code>.bak</code>，主文件损坏时从备份读取。" },
    { kind: "logs", label: "运行日志", key: "logDir", icon: "report", desc: "只记程序路径、显示器名称和落位结果，不含窗口标题、文档正文或屏幕内容。超过 512 KB 自动轮换。" },
  ];
  const busyAttr = state.storageBusy ? "disabled" : "";
  const storageBlocks = storageKinds.map((k) => `<div class="storage-row"><div class="storage-top"><div class="data-title">${icon(k.icon)}${k.label}</div><div class="data-actions"><button class="data-btn" type="button" data-action="choose-storage-folder" data-kind="${k.kind}" ${busyAttr}>${icon("folder")}更改位置…</button><button class="data-btn" type="button" data-action="open-storage-folder" data-kind="${k.kind}">${icon("folder")}打开文件夹</button>${k.kind === "config" ? `<button class="icon-action" type="button" aria-label="复制配置文件路径" title="复制配置文件路径" data-action="copy-config">${icon("copy")}</button>` : k.kind === "logs" ? `<button class="icon-action" type="button" aria-label="打开日志文件" title="打开日志文件" data-action="open-log">${icon("report")}</button><button class="icon-action" type="button" aria-label="复制日志文件路径" title="复制日志文件路径" data-action="copy-log">${icon("copy")}</button>` : `<button class="icon-action" type="button" aria-label="复制运行数据文件夹路径" title="复制运行数据文件夹路径" data-action="copy-data-dir">${icon("copy")}</button>`}</div></div><code class="data-path" title="${esc(s.paths[k.key])}">${esc(s.paths[k.key])}</code><p class="data-desc">${k.desc}</p></div>`).join("");
  const data = `<section class="settings-card data-card" aria-labelledby="data-title"><div class="card-head"><h2 id="data-title">数据与日志</h2><span class="local-chip">${icon("shield-check")}仅保存在本机</span></div>${storageBlocks}<p class="privacy-note">${icon("shield-check")}<span>规则、活动记录和日志只在本机。只有检查更新时会连接 GitHub，不会上传规则、窗口信息或日志。</span></p></section>`;
  const about = `<section class="settings-card about-card" aria-labelledby="about-title"><div class="about-top"><span class="about-mark" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none"><rect x="4" y="5" width="16" height="14" rx="2.3" stroke="#14281F" stroke-width="2"/><path d="M4 9.6h16" stroke="#14281F" stroke-width="2"/><circle cx="7.4" cy="7.35" r="1" fill="#14281F"/><circle cx="17.6" cy="16" r="2.1" fill="#14281F"/><path d="M17.6 14.2v3.6M15.8 16h3.6" stroke="#D2F36B" stroke-width="1.25" stroke-linecap="round"/></svg></span><div class="about-heading"><div class="about-name-row"><span class="about-name" id="about-title">WindowAnchor</span><span class="version-chip">v${esc(s.version)}</span></div><p class="about-tagline">一个只做窗口归位的本地工具。</p><p class="about-meta">开发者 QIUZAIYOU · MIT 许可</p></div><button class="icon-action" type="button" aria-label="复制版本号" title="复制版本号" data-action="copy-version">${icon("copy")}</button></div><div class="about-facts"><div class="about-fact"><span>平台</span><strong>Windows 10/11 · x64</strong></div><div class="about-fact"><span>分发</span><strong>NSIS 安装版</strong></div><div class="about-fact"><span>数据</span><strong>仅当前用户</strong></div></div><div class="about-foot"><span class="foot-caption">${icon("info-circle")}更新包来自 GitHub Releases，并校验发布签名。</span><button class="about-link" type="button" data-action="open-help">查看使用说明${icon("arrow-right")}</button></div></section>`;
  const pref = ["system", "light", "dark"].includes(a.theme) ? a.theme : "system";
  const themeChoices = [["system", "device-desktop", "跟随系统"], ["light", "sun", "浅色"], ["dark", "moon", "深色"]];
  const appearance = `<section class="settings-card appearance-card" aria-labelledby="appearance-title"><div class="card-head"><h2 id="appearance-title">外观</h2><span class="head-note">${icon(pref === "dark" ? "moon" : pref === "light" ? "sun" : "device-desktop")}${THEME_LABEL[pref]}</span></div><div class="theme-options" role="group" aria-label="界面主题">${themeChoices.map(([value, name, label]) => `<button class="theme-option ${pref === value ? "is-active" : ""}" type="button" aria-pressed="${pref === value}" data-action="set-theme" data-theme="${value}">${icon(name)}<span>${label}</span></button>`).join("")}</div></section>`;
  const header = `<header class="page-heading"><div><p class="eyebrow">首选项</p><h1>设置</h1><p class="page-lede">决定它何时开始工作，以及规则和记录放在哪里。</p></div><div class="heading-actions"><span class="status-chip ${paused ? "is-paused" : ""}"><i class="live-dot"></i>${paused ? "已暂停监听" : "运行正常"}</span></div></header>`;
  const main = `<main class="page settings-page">${header}<div class="settings-layout"><div class="settings-col">${autoCard}${runtime}${updateCard}</div><div class="settings-col">${appearance}${data}${about}</div></div></main>`;
  return { html: shell("settings", "设置", "仅保存在本机", "normal", main), title: "设置 · WindowAnchor" };
}
function pickerDialogHTML(m) {
  const q = String(m.query || "").trim().toLowerCase();
  const pool = (m.items || []).filter((p) => !q || `${p.name} ${p.exe}`.toLowerCase().includes(q));
  let body = "";
  if (m.loading) body = `<div class="picker-state">${icon("refresh")}<strong>正在读取打开的程序…</strong><span>只读取程序路径、显示器和窗口位置，不会移动窗口。</span></div>`;
  else if (m.error) body = `<div class="picker-state is-error">${icon("alert-triangle")}<strong>没能读取运行中的程序</strong><span>${esc(m.error)}</span><button class="btn btn-outline" type="button" data-action="refresh-picker">${icon("refresh")}重试</button></div>`;
  else if (!(m.items || []).length) body = `<div class="picker-state">${icon("inbox")}<strong>没有其他打开的程序</strong><span>先打开想配置的浏览器、编辑器或其他程序，再点刷新。</span><button class="btn btn-outline" type="button" data-action="refresh-picker">${icon("refresh")}刷新列表</button></div>`;
  else if (!pool.length) body = `<div class="picker-state">${icon("search")}<strong>没有找到匹配的程序</strong><span>换一个程序名、文件名或路径里的词试试。</span></div>`;
  else body = `<div class="picker-list" role="listbox" aria-label="正在运行的程序">${pool.map((p) => { const existing = rules().some((r) => r.exe === p.exe); const name = programLabel(p.name, p.exe); const state = p.minimized ? "已最小化" : (p.state === "maximized" ? "已最大化" : "普通窗口"); return `<button class="picker-row ${existing ? "is-configured" : ""}" type="button" role="option" data-action="pick-program" data-exe="${esc(p.exe)}">${tile(name, p.exe)}<span class="picker-main"><span class="picker-name">${esc(name)}</span><span class="picker-path">${esc(p.exe)}</span></span><span class="picker-status">${p.state === "maximized" && !p.minimized ? icon("arrows-maximize") : ""}${state}</span>${existing ? `<span class="picker-existing">${icon("check")}已有规则</span>` : `<span class="picker-enter">${icon("chevron-right")}</span>`}</button>`; }).join("")}</div>`;
  return `<div class="capture-scrim"><section class="capture-dialog picker-dialog" role="dialog" aria-modal="true" aria-labelledby="picker-title"><header class="capture-head"><span class="capture-check picker-check" aria-hidden="true">${icon("layout-grid")}</span><div class="capture-heading"><h2 id="picker-title">选择运行中的程序</h2><p>挑一个当前打开的程序。已有规则的会打开现有设置；新的程序可以马上安排位置。</p></div><button class="capture-close" type="button" aria-label="关闭程序列表" data-action="cancel-modal">${icon("x")}</button></header><div class="picker-tools"><label class="picker-search">${icon("search")}<input id="picker-search" type="text" autocomplete="off" placeholder="搜索程序名、文件名或路径" aria-label="搜索运行中的程序" value="${esc(m.query || "")}"></label><button class="picker-refresh" type="button" data-action="refresh-picker" ${m.loading ? "disabled" : ""}>${icon("refresh")}刷新</button></div><div class="picker-body">${body}</div><footer class="picker-foot"><span>${icon("info-circle")}只列出可配置的主窗口；最小化或缩放它们都不会触发规则。</span><button class="btn btn-quiet" type="button" data-action="cancel-modal">关闭</button></footer></section></div>`;
}

function captureDialogHTML(m) {
  const busy = !!state.captureBusy;
  const rule = m.rule; const draft = m.draft; const picked = !!m.picked; const t = tileInfo(rule.name, rule.exe); const target = findMonitorByKey(draft.monitor); const targetName = target?.label || draft.monitor.label; const exeLabel = fileFromExe(rule.exe);
  const menu = state.targetMenuInModal ? `<div class="select-menu is-up" role="listbox" aria-label="选择目标显示器">${targetOptionsHTML(draft, true)}</div>` : "";
  const fields = [["x", "X", "距左边"], ["y", "Y", "距顶部"], ["w", "W", "窗口宽度"], ["h", "H", "窗口高度"]].map(([k, label, sub]) => `<label class="metric ${state.fieldErrors[k] ? "is-invalid" : ""}" for="cap-${k}"><span class="metric-label">${label} <span>${sub}</span></span><span class="metric-value"><input id="cap-${k}" type="text" inputmode="numeric" autocomplete="off" value="${esc(draft[k])}" aria-invalid="${!!state.fieldErrors[k]}" ${busy ? "disabled" : ""}><span class="unit">px</span></span></label>`).join("");
  return `<div class="capture-scrim"><section class="capture-dialog" role="dialog" aria-modal="true" aria-labelledby="capture-title"><header class="capture-head"><span class="capture-check" aria-hidden="true">${icon("check")}</span><div class="capture-heading"><h2 id="capture-title">${picked ? "设置启动规则" : "窗口已记录"}</h2><p>${picked ? `为 ${esc(programLabel(rule.name, rule.exe))} 安排打开时的位置。保存后，下次重新打开时自动应用，也可以立即应用一次。` : `确认要固定的位置。保存后，下次打开 ${esc(programLabel(rule.name, rule.exe))} 时自动归位，也可以立即应用一次。`}</p></div><button class="capture-close" type="button" aria-label="关闭并放弃本次配置" data-action="cancel-capture">${icon("x")}</button></header>${captureStepsHTML(3)}
    <div class="capture-hero"><div class="capture-app">${tile(rule.name, rule.exe, "app-tile capture-tile")}<div><div class="capture-app-name">${esc(programLabel(rule.name, rule.exe))}</div><div class="capture-app-meta"><code>${esc(exeLabel)}</code><span class="meta-dot"></span><span>${picked ? "从运行中的程序选择" : `刚刚 ${fmtHM(rule.recordedAtMs || Date.now())} 记录`}</span></div></div></div><div class="capture-preview" aria-hidden="true"><div class="capture-monitor"><div class="capture-window ${draft.state === "maximized" ? "is-maximized" : ""}">${esc(t.mark.slice(0, 1))}</div></div></div></div>
    <div class="capture-fields"><div class="form-row"><div><div class="field-label"><span>目标显示器</span></div><div class="select-wrap"><button class="select-control" type="button" aria-haspopup="listbox" aria-expanded="${state.targetMenuInModal}" aria-label="选择目标显示器，当前为 ${esc(targetName)}" data-action="open-capture-target" ${busy ? "disabled" : ""}>${icon("device-desktop")}<span>${esc(targetName)}</span><span class="sub">· ${target?.primary ? "主显示器" : "扩展屏幕"}</span>${icon("chevron-down", "chev")}</button>${menu}</div></div>
      <div><div class="field-label"><span>窗口状态</span></div><div class="segmented" role="group" aria-label="启动时的窗口状态"><button class="seg-btn ${draft.state !== "maximized" ? "is-active" : ""}" type="button" aria-pressed="${draft.state !== "maximized"}" data-action="set-capture-mode" data-mode="normal" ${busy ? "disabled" : ""}>普通窗口</button><button class="seg-btn ${draft.state === "maximized" ? "is-active" : ""}" type="button" aria-pressed="${draft.state === "maximized"}" data-action="set-capture-mode" data-mode="maximized" ${busy ? "disabled" : ""}>最大化</button></div></div></div>
      <div class="metrics metrics-wide" aria-label="启动位置的参数">${fields}${marginMetricHTML(draft, "cap", busy)}</div>
      <div class="field-meta capture-field-meta"><span>${String(draft.bottomMargin ?? "").trim() === "" ? "居中只改动当前草稿；保存或立即应用后生效。" : esc(marginFeedbackText(draft, target)) + " 居中只改动当前草稿。"}</span><div class="field-actions">${centerActionHTML(draft, "center-capture", busy)}</div></div>${formErrorHTML(state.fieldErrors)}${layoutOptionsHTML(rule, draft, "cap", busy)}
      <p class="capture-note">${icon("circle-check")}<span><strong>${picked ? "这是一份新规则。" : `这是 ${esc(programLabel(rule.name, rule.exe))} 的第一条规则。`}</strong> “保存规则”只写入配置，不会移动已经打开的窗口；“立即应用”会保存后按这份规则调整当前窗口一次，目标最小化时保持最小化并更新还原位置，不会先闪到旧位置。</span></p></div>
    <footer class="capture-foot"><button class="btn btn-quiet" type="button" data-action="recapture" ${busy ? "disabled" : ""}>${picked ? `${icon("layout-grid")}换一个程序` : `${icon("refresh")}重新记录`}</button><span class="foot-note"></span><button class="btn btn-quiet" type="button" data-action="cancel-capture" ${busy ? "disabled" : ""}>暂不保存</button><button class="btn btn-outline" type="button" data-action="save-capture" ${busy ? "disabled" : ""}>保存规则</button><button class="btn btn-signal" type="button" data-action="apply-capture" title="保存这份规则，并调整当前程序的一个窗口一次；窗口最小化时保持最小化并更新还原位置" ${busy ? "disabled" : ""}>${icon("arrow-right")}${state.captureBusy === "apply" ? "正在应用…" : "立即应用"}</button></footer></section></div>`;
}

function replaceDialogHTML(m) {
  const old = m.old; const fresh = m.rule; if (!old) return ""; const tOld = tileInfo(old.name, old.exe); const tNew = tileInfo(fresh.name, fresh.exe); const oldMon = findMonitorByKey(old.monitor); const newMon = findMonitorByKey(fresh.monitor);
  const oldSpec = `<div class="spec-list"><div class="spec-line"><span>目标屏幕</span><strong>${esc(old.monitor.label)}${oldMon ? ` · ${oldMon.primary ? "主显示器" : "扩展屏幕"}` : " · 未连接"}</strong></div><div class="spec-line"><span>窗口外框</span><strong class="mono">${old.window.w} × ${old.window.h}</strong></div><div class="spec-line"><span>左上角</span><strong class="mono">X ${old.window.x} · Y ${old.window.y}</strong></div><div class="spec-line"><span>窗口状态</span><strong>${old.state === "maximized" ? "最大化" : "普通窗口"}</strong></div></div>`;
  const newSpec = `<div class="spec-list"><div class="spec-line"><span>目标屏幕</span><strong>${esc(fresh.monitor.label)}${newMon ? ` · ${newMon.primary ? "主显示器" : "扩展屏幕"}` : ""}</strong></div><div class="spec-line"><span>窗口外框</span><strong class="mono">${fresh.window.w} × ${fresh.window.h}</strong></div><div class="spec-line"><span>左上角</span><strong class="mono">X ${fresh.window.x} · Y ${fresh.window.y}</strong></div><div class="spec-line"><span>窗口状态</span><strong>${fresh.state === "maximized" ? "最大化" : "普通窗口"}</strong></div></div>`;
  return `<div class="capture-scrim"><section class="capture-dialog replace-dialog" role="dialog" aria-modal="true" aria-labelledby="replace-title"><header class="capture-head"><span class="capture-check replace-icon" aria-hidden="true">${icon("arrow-back-up")}</span><div class="capture-heading"><h2 id="replace-title">更新 ${esc(programLabel(old.name, old.exe))} 的规则？</h2><p>已经为 ${esc(fileFromExe(old.exe))} 保存过一条规则。继续会用这次记录替换原来的屏幕、位置、大小和状态。</p></div><button class="capture-close" type="button" aria-label="关闭并保留原规则" data-action="cancel-replace">${icon("x")}</button></header>${captureStepsHTML(3)}
    <div class="replace-body"><div class="compare-grid"><article class="compare-card" aria-label="原规则"><div class="compare-head"><span class="compare-label"><i class="marker"></i>原规则</span><span class="compare-time">${esc(fmtShort(old.recordedAtMs))}</span></div><div class="compare-app">${tile(old.name, old.exe)}<div><strong>${esc(programLabel(old.name, old.exe))}</strong><code>${esc(fileFromExe(old.exe))}</code></div></div>${oldSpec}</article>
      <article class="compare-card is-new" aria-label="本次记录"><div class="compare-head"><span class="compare-label"><i class="marker"></i>本次记录</span><span class="compare-time">刚刚 ${fmtHM(fresh.recorded_at_ms || Date.now())}</span></div><div class="compare-app">${tile(fresh.name, fresh.exe)}<div><strong>${esc(programLabel(fresh.name, fresh.exe))}</strong><code>${esc(fileFromExe(fresh.exe))}</code></div></div>${newSpec}</article></div>
      <p class="replace-note">${icon("alert-triangle")}<span><strong>覆盖后无法从界面撤销。</strong> 原规则的位置和屏幕会被这次记录替换；已经打开的 ${esc(programLabel(old.name, old.exe))} 窗口不会移动。</span></p></div>
    <footer class="replace-foot"><button class="btn btn-quiet" type="button" data-action="recapture">${icon("refresh")}重新记录</button><span class="foot-note"></span><button class="btn btn-outline" type="button" data-action="cancel-replace">保留原规则</button><button class="btn btn-danger" type="button" data-action="replace-confirm">覆盖为新规则</button></footer></section></div>`;
}

function confirmDialogHTML(m) {
  if (m.type === "confirm-delete") { const r = m.rule; const t = tileInfo(r.name, r.exe); return `<div class="capture-scrim"><section class="capture-dialog confirm-dialog" role="dialog" aria-modal="true" aria-labelledby="confirm-title"><header class="capture-head"><span class="capture-check" aria-hidden="true">${icon("trash")}</span><div class="capture-heading"><h2 id="confirm-title">删除 ${esc(programLabel(r.name, r.exe))} 的规则？</h2><p>WindowAnchor 以后不再摆放这个程序的窗口。已经放在桌面上的窗口不会移动。</p></div><button class="capture-close" type="button" aria-label="关闭" data-action="cancel-modal">${icon("x")}</button></header><div class="confirm-body"><div class="confirm-target">${tile(r.name, r.exe)}<div class="target-copy"><strong>${esc(programLabel(r.name, r.exe))}</strong><code>${esc(r.exe)}</code></div></div></div><footer class="confirm-foot"><span class="foot-note">删除后无法从界面恢复。</span><button class="btn btn-quiet" type="button" data-action="cancel-modal">留着这条规则</button><button class="btn btn-danger" type="button" data-action="confirm-delete">删除规则</button></footer></section></div>`; }
  if (m.type === "discard") { return `<div class="capture-scrim"><section class="capture-dialog confirm-dialog" role="dialog" aria-modal="true" aria-labelledby="discard-title"><header class="capture-head"><span class="capture-check replace-icon" aria-hidden="true">${icon("alert-triangle")}</span><div class="capture-heading"><h2 id="discard-title">放弃未保存的更改？</h2><p>右侧的屏幕、位置或窗口状态还没有写入规则。离开后，这些修改会丢失。</p></div><button class="capture-close" type="button" aria-label="关闭并继续编辑" data-action="cancel-modal">${icon("x")}</button></header><div class="confirm-body">原来的规则没有被改动，你仍可以回去继续编辑。</div><footer class="confirm-foot"><span class="foot-note">只有“保存并应用”才会写入。</span><button class="btn btn-quiet" type="button" data-action="cancel-modal">继续编辑</button><button class="btn btn-danger" type="button" data-action="confirm-discard">放弃更改</button></footer></section></div>`; }
  return "";
}

function helpDialogHTML() {
  return `<div class="capture-scrim"><section class="capture-dialog help-dialog" role="dialog" aria-modal="true" aria-labelledby="help-title"><header class="capture-head"><span class="capture-check" aria-hidden="true">${icon("info-circle")}</span><div class="capture-heading"><h2 id="help-title">使用说明</h2><p>让 WindowAnchor 记住程序首次出现时的屏幕、大小和位置。</p></div><button class="capture-close" type="button" aria-label="关闭使用说明" data-action="close-help">${icon("x")}</button></header><div class="help-body">
    <h3>记录一扇窗口</h3><p>先把程序窗口移到想要的屏幕，拖到合适的大小和位置。回到规则页点“记录窗口”，按引导切到目标应用。目标成为活动窗口后，它上面会出现“记录窗口”浮动按钮，点一下才会读取位置和大小；没有倒计时，可以先调整好再记录。核对屏幕、窗口状态和 X/Y/W/H 后再保存规则。只支持可见、无所有者的普通 Win32 或 Electron 主窗口；最小化、独占全屏、由系统宿主代持的界面不记录。</p>
    <h3>什么时候归位</h3><p>WindowAnchor 默认只在你打开新窗口时立即检查：程序没有打开的主窗口时，第一扇新打开的主窗口会按规则摆放一次；同一会话里的后续窗口、已经打开的窗口以及最小化或还原都不会触发定位。在设置里开启「启动时立即应用已有规则」后，每次启动还会把当时已经打开、有已启用规则的窗口按规则应用一次（效果和「立即应用」相同；开启自动排列的微信小程序规则会排好当前所有小程序窗口），之后仍只处理新开的窗口。如果窗口已经在目标位置或已经是目标最大化状态，就不去动它。需要调整时只执行一次，之后只核对结果，允许 1 px 的普通窗口误差；应用保留自己的位置时不会反复争抢。它不会启动应用，也不会改变应用自己的启动设置。需要马上重排当前窗口时，点「立即应用」即可只处理一次。窗口已经最小化时会直接更新还原位置，全程留在任务栏；需要临时测量时窗口会保持不可见，不会闪出旧位置。</p>
    <h3>屏幕不在或布局变了</h3><p>目标显示器在线且布局未变时，恢复记录的像素位置和大小。分辨率、缩放或排列改变时，按新布局换算并收进工作区。目标屏离线时先临时摆到当前主屏，原规则继续指向原来的屏幕，不会写回，也不会在屏幕回来后追回已经打开的窗口。</p>
    <h3>暂停、托盘与开机启动</h3><p>暂停只影响本次运行，继续后只处理之后出现的窗口。开启“关闭窗口后留在托盘”时，点关闭只是隐藏窗口，要从托盘菜单选择“退出”才会停止监听。开机启动只写入当前用户的 Windows 启动项。登录后由 Windows 启动，届时也需要确认管理员权限，设置页随时可以关闭。</p>
    <h3>数据与更新</h3><p>配置、备份、活动记录和日志默认放在安装目录下的 <code>data</code>、<code>config</code>、<code>logs</code>。可以在“设置 → 数据与日志”里分别更改保存位置，WindowAnchor 会把对应类别的现有文件一起迁移，并把之后的读写切换到新文件夹。诊断日志超过 512 KB 会轮换，不含窗口标题、文档内容或屏幕画面。检查更新会访问 GitHub Releases：默认每约 24 小时在后台查一次（失败后约 2 小时重试）；可选的“自动下载更新”会在后台下载并校验签名，但不会在按流量计费的网络上自动下载；安装前仍会询问你。点击左侧底部的版本号也可以检查更新；有新版本会直接弹窗，下载时会显示进度条。</p>
  </div><div class="help-foot"><button class="btn btn-primary" type="button" data-action="close-help">知道了</button></div></section></div>`;
}

function releaseNotesDialogHTML(m) {
  const notes = String(m.notes || "").trim();
  return `<div class="capture-scrim"><section class="capture-dialog update-dialog" role="dialog" aria-modal="true" aria-labelledby="notes-title"><header class="capture-head"><span class="capture-check" aria-hidden="true">${icon("bell")}</span><div class="capture-heading"><h2 id="notes-title">已更新到 v${esc(m.version || "")}</h2><p>这一版的更新内容。</p></div><button class="capture-close" type="button" aria-label="关闭更新内容" data-action="close-notes">${icon("x")}</button></header><div class="update-body"><div class="update-notes">${esc(notes)}</div></div><div class="update-foot"><button class="btn btn-primary" type="button" data-action="close-notes">知道了</button></div></section></div>`;
}

function updateDialogHTML() {
  if (!state.promptUpdate) return ""; const u = state.update; if (!u || !["available", "downloading", "downloaded", "installing", "error"].includes(u.phase)) return ""; if (u.phase === "error" && !u.version) return "";
  const s = state.snapshot; let title = `发现新版本 v${u.version || ""}`; if (u.phase === "downloading") title = `正在下载 v${u.version || ""}`; if (u.phase === "downloaded") title = `v${u.version || ""} 已下载完成`; if (u.phase === "installing") title = "正在安装更新"; if (u.phase === "error") title = "更新没有完成";
  let iconName = "download"; if (u.phase === "error") iconName = "alert-triangle"; if (u.phase === "installing") iconName = "refresh";
  let content = `<div class="update-version-line"><span class="version-chip">v${esc(s.version)}</span>${icon("arrow-right")}<span class="version-chip">v${esc(u.version || "")}</span></div>`;
  if (u.notes) content += `<div class="update-notes">${esc(u.notes)}</div>`;
  if (u.phase === "downloading") content += downloadProgressHTML(u);
  if (u.phase === "downloaded") content += `<p style="margin-top:10px">安装包已通过签名校验，可以开始安装。安装程序会替换程序文件并重新打开 WindowAnchor，规则和运行历史会保留。</p>`;
  if (u.phase === "installing") content += `<div class="progress-track"><i class="progress-fill" style="width:100%"></i></div><p style="margin-top:9px">更新包已经下载并通过签名校验。安装程序会替换程序文件并重新打开 WindowAnchor，规则和运行历史会保留。</p>`;
  if (u.phase === "error") content += `<p style="margin-top:10px" class="update-error">${esc(u.error || "请稍后重试。")}</p><p style="margin-top:6px">当前 v${esc(s.version)} 仍可继续使用。${u.version ? "下载好的安装包会再次经过签名校验。" : ""}</p>`;
  if (u.phase === "available") content += `<p style="margin-top:10px">下载与安装需要网络。安装程序会短暂关闭并重新打开 WindowAnchor，不会改动你的规则。</p>`;
  let footer = ""; if (u.phase === "available") footer = `<button class="btn btn-quiet" type="button" data-action="dismiss-update">稍后</button><button class="btn btn-primary" type="button" data-action="install-update">${icon("download")}下载并安装</button>`;
  else if (u.phase === "downloading") footer = `<span class="foot-note" style="margin-right:auto">隐藏这个窗口不会取消下载，可以在设置里看进度。</span><button class="btn btn-quiet" type="button" data-action="dismiss-update">后台下载</button>`;
  else if (u.phase === "downloaded") footer = `<button class="btn btn-quiet" type="button" data-action="dismiss-update">稍后</button><button class="btn btn-primary" type="button" data-action="install-update">${icon("arrow-right")}立即安装</button>`;
  else if (u.phase === "installing") footer = `<span class="foot-note">请稍等，不用关闭程序。</span>`;
  else if (u.phase === "error") footer = `<button class="btn btn-quiet" type="button" data-action="dismiss-update">关闭</button><button class="btn btn-primary" type="button" data-action="${u.version ? "install-update" : "check-update"}">${u.version ? "重试安装" : "重新检查"}</button>`;
  return `<div class="capture-scrim"><section class="capture-dialog update-dialog" role="dialog" aria-modal="true" aria-labelledby="update-title"><header class="capture-head"><span class="capture-check" aria-hidden="true">${icon(iconName)}</span><div class="capture-heading"><h2 id="update-title">${esc(title)}</h2><p>来自 GitHub Releases 的稳定版本，安装前会校验发布签名。</p></div>${(u.phase === "available" || u.phase === "downloaded" || u.phase === "error") ? `<button class="capture-close" type="button" aria-label="关闭" data-action="dismiss-update">${icon("x")}</button>` : ""}</header><div class="update-body">${content}</div><div class="update-foot">${footer}</div></section></div>`;
}

function captureStepsHTML(activeStep) {
  const steps = [["切到目标应用", "点一下想记录的程序"], ["点浮窗“记录窗口”", "目标在最前面时出现"], ["核对并保存", "检查位置、大小和状态"]];
  return `<ol class="capture-steps" aria-label="记录窗口的步骤">${steps.map(([title, hint], i) => { const number = i + 1; const status = number < activeStep ? "is-done" : number === activeStep ? "is-current" : ""; return `<li class="capture-step ${status}"${number === activeStep ? ` aria-current="step"` : ""}><span class="capture-step-mark" aria-hidden="true">${number < activeStep ? icon("check") : number}</span><div><strong>${title}</strong><span>${hint}</span></div></li>`; }).join(`<span class="capture-step-line" aria-hidden="true"></span>`)}</ol>`;
}
function captureGuideHTML() {
  const ready = state.capture?.phase === "ready"; const name = state.capture?.targetName ? `“${esc(state.capture.targetName)}”` : "目标窗口";
  const title = ready ? "目标已找到" : "切到想记录的应用";
  const description = ready ? `${name} 已经成为活动窗口。点它右下角的“记录窗口”浮动按钮，就会带回位置和大小。` : "点一下想记录的程序窗口，或用 Alt+Tab 切过去。它在最前面时，步骤会往前走，窗口上也会出现浮动按钮。";
  return `<div class="capture-scrim"><section class="capture-dialog capture-guide${ready ? " is-ready" : ""}" role="dialog" aria-modal="true" aria-labelledby="capture-guide-title" aria-describedby="capture-guide-desc"><header class="capture-head"><span class="capture-check guide-mark" aria-hidden="true">${icon(ready ? "mouse" : "layout-grid")}</span><div class="capture-heading"><h2 id="capture-guide-title">记录窗口</h2><p>跟着步骤操作，准备好了再记录。</p></div><button class="capture-close" type="button" aria-label="取消记录" data-action="cancel-guide">${icon("x")}</button></header>${captureStepsHTML(ready ? 2 : 1)}<div class="capture-guide-copy" role="status" aria-live="polite"><span class="guide-status-dot" aria-hidden="true"></span><div><h3>${title}</h3><p id="capture-guide-desc">${description}</p></div></div><footer class="capture-guide-foot"><span>没有倒计时，只有点击“记录窗口”才会读取窗口。</span><button class="btn btn-outline" type="button" data-action="cancel-guide">取消记录</button></footer></section></div>`;
}

function storageMeta(kind) {
  const map = { data: { label: "运行数据", key: "dataDir" }, config: { label: "配置文件", key: "configDir" }, logs: { label: "运行日志", key: "logDir" } };
  return map[kind];
}
function storageMoveDialogHTML(m) {
  const info = storageMeta(m.kind); const busy = !!m.busy; const current = state.snapshot.paths[info.key];
  return `<div class="capture-scrim"><section class="capture-dialog storage-dialog" role="dialog" aria-modal="true" aria-labelledby="storage-title" aria-describedby="storage-desc"><header class="capture-head"><span class="capture-check storage-icon" aria-hidden="true">${icon("folder")}</span><div class="capture-heading"><h2 id="storage-title">把${info.label}移到新位置？</h2><p id="storage-desc">确认后只迁移${info.label}的文件，再把这一类的读写位置切过去。</p></div><button class="capture-close" type="button" aria-label="关闭并保留原位置" data-action="cancel-modal" ${busy ? "disabled" : ""}>${icon("x")}</button></header>
    <div class="storage-move-body"><div class="storage-route"><div class="storage-location"><span class="storage-location-label">现在</span><code>${esc(current)}</code></div><span class="storage-route-arrow" aria-hidden="true">${icon("arrow-right")}</span><div class="storage-location is-new"><span class="storage-location-label">${icon("folder")}新位置</span><code>${esc(m.target)}</code></div></div>
    <p class="storage-note">${icon("info-circle")}<span>新位置需要是一个空的独立文件夹。其他两类文件夹不受影响，也不需要重新设置规则。</span></p>
    ${m.error ? `<div class="storage-error" role="alert">${icon("alert-triangle")}<span><strong>还没有迁移</strong>${esc(m.error)}</span></div>` : ""}
    <div class="storage-progress" role="status" aria-live="polite" ${busy ? "" : "hidden"}>${icon("refresh")}<span>正在复制并核对${info.label}，请稍候…</span></div></div>
    <footer class="confirm-foot"><span class="foot-note">${busy ? "迁移期间请不要关闭程序。" : "确认前不会改动原位置。"}</span><button class="btn btn-quiet" type="button" data-action="cancel-modal" ${busy ? "disabled" : ""}>先不移动</button><button class="btn btn-primary" type="button" data-action="confirm-move-storage" ${busy ? "disabled" : ""}>${icon("folder")}${busy ? "正在迁移…" : "确认并迁移"}</button></footer></section></div>`;
}
function overlayHTML() {
  let html = ""; if (state.capture) html += captureGuideHTML(); else { if (state.modal) { const m = state.modal; if (m.type === "capture") html += captureDialogHTML(m); else if (m.type === "picker") html += pickerDialogHTML(m); else if (m.type === "replace") html += replaceDialogHTML(m); else if (m.type === "confirm-delete" || m.type === "discard") html += confirmDialogHTML(m); else if (m.type === "help") html += helpDialogHTML(); else if (m.type === "storage-move") html += storageMoveDialogHTML(m); else if (m.type === "release-notes") html += releaseNotesDialogHTML(m); }
  if (!state.modal) html += updateDialogHTML(); }
  if (state.snapshot?.warning) html += `<div class="app-notice" role="status">${icon("alert-triangle")}<div class="notice-copy">${esc(state.snapshot.warning)}</div><button class="notice-close" type="button" aria-label="关闭配置提示" data-action="dismiss-warning">${icon("x")}</button></div>`;
  return html;
}

let refreshSeq = 0;
function currentView() { if (state.route === "displays") return displaysPageHTML(); if (state.route === "activity") return activityPageHTML(); if (state.route === "settings") return settingsPageHTML(); if (!rules().length) return { html: shell("rules", "窗口规则", "还没有规则", "normal", onboardingHTML()), title: "开始使用 · WindowAnchor" }; return rulesPageHTML(); }
function renderApp() {
  const host = document.getElementById("app"); if (!host) return;
  if (!state.snapshot) { host.innerHTML = state.loadError ? `<div class="boot-error"><h1>WindowAnchor 没有启动完成</h1><p>${esc(state.loadError)}</p><button class="btn btn-primary" type="button" data-action="retry-load">重试</button></div>` : `<div class="boot-screen">正在打开 WindowAnchor…</div>`; return; }
  try { const view = currentView(); document.title = view.title; host.innerHTML = view.html; } catch (error) { host.innerHTML = `<div class="boot-error"><h1>这个页面没有画出来</h1><p>${esc(error?.message || String(error))}</p><button class="btn btn-primary" type="button" data-action="retry-load">重试</button></div>`; console.error(error); }
  if (state.focusSearch) { state.focusSearch = false; requestAnimationFrame(() => { const input = document.getElementById("rule-search"); if (input) { input.focus(); const end = input.value.length; try { input.setSelectionRange(end, end); } catch (_) {} } }); }
  if (state.snapshot) queueMicrotask(() => { if (state.route === "rules") pollProgramStatuses(); if (document.getElementById("live-status")) pollLiveStatus(); });
  syncProgramIcons();
}
function renderOverlays() { const host = document.getElementById("overlay-root"); if (host) { host.innerHTML = overlayHTML(); syncProgramIcons(); } if (state.focusPicker) { state.focusPicker = false; requestAnimationFrame(() => { const input = document.getElementById("picker-search"); if (input) { input.focus(); const end = input.value.length; try { input.setSelectionRange(end, end); } catch (_) {} } }); } }
function renderAll() { renderApp(); renderOverlays(); }
function safeDraftInit() { const r = selectedRule(); state.draft = r ? draftFromRule(r) : null; }
function syncSelection() { const list = rules(); if (!list.some((r) => r.exe === state.selectedExe)) state.selectedExe = list[0]?.exe || null; if (!state.draftDirty) safeDraftInit(); }
async function refresh(render = true) { const seq = ++refreshSeq; const snap = await call("get_snapshot"); if (seq !== refreshSeq) return state.snapshot; state.snapshot = snap; state.loadError = null; syncTheme(); syncSelection(); if (render && !(state.draftDirty && state.route === "rules")) renderAll(); return snap; }
function selectedByExe(exe) { return rules().find((r) => r.exe === exe) || null; }
async function chooseStorageFolder(kind) {
  if (state.storageBusy || !storageMeta(kind)) return;
  try { const target = await call("choose_storage_folder", { kind }); if (target) { state.modal = { type: "storage-move", kind, target, busy: false, error: null }; renderOverlays(); } }
  catch (error) { toast(error.message, "error"); }
}
async function confirmMoveStorage() {
  const m = state.modal; if (!m || m.type !== "storage-move" || state.storageBusy) return;
  state.storageBusy = true; m.busy = true; m.error = null; renderOverlays();
  try { const result = await call("migrate_storage_folder", { kind: m.kind, path: m.target }); state.snapshot = result.snapshot; state.modal = null; state.storageBusy = false; syncSelection(); renderAll(); toast(result.message || "已迁移到新位置"); }
  catch (error) { m.busy = false; m.error = error.message || String(error); state.storageBusy = false; renderOverlays(); }
}

function recordedDraft(rule) { const rec = rule.recorded; if (!rec) return draftFromRule(rule); return { ...draftFromRule(rule), monitor: clone(rec.monitor), state: rec.state, x: String(rec.window.x), y: String(rec.window.y), w: String(rec.window.w), h: String(rec.window.h) }; }
function sameDraft(a, b) { if (!a || !b) return a === b; const sameM = a.monitor.device_path === b.monitor.device_path && (a.monitor.hardware_key || null) === (b.monitor.hardware_key || null); const norm = (value) => { const raw = String(value ?? "").trim(); return /^-?\d+$/.test(raw) ? String(parseInt(raw, 10)) : raw; }; return sameM && a.state === b.state && ["x", "y", "w", "h"].every((k) => /^-?\d+$/.test(String(a[k]).trim()) && parseInt(a[k], 10) === parseInt(b[k], 10)) && norm(a.bottomMargin) === norm(b.bottomMargin) && !!a.arrangeEnabled === !!b.arrangeEnabled && (!a.arrangeEnabled || norm(a.gap) === norm(b.gap)) && !!a.skipAdsEnabled === !!b.skipAdsEnabled; }
function recomputeDirty() { const r = selectedRule(); state.draftDirty = !!r && !!state.draft && !sameDraft(state.draft, draftFromRule(r)); }
function rulesTopStatus() { const paused = !!state.snapshot.paused; const pending = pendingRules(); if (pending.length) return { meta: state.draftDirty ? `有未保存的更改 · 发现 ${pending.length} 条待适配规则` : `发现 ${pending.length} 条待适配规则`, tone: "warning" }; if (paused) return { meta: state.draftDirty ? "有未保存的更改 · 监听已暂停" : "监听已暂停", tone: "paused" }; return { meta: state.draftDirty ? "有未保存的更改" : "配置已保存", tone: "normal" }; }
function patchApplyAvailabilityUI() {
  const rule = selectedRule(); const applyNow = document.querySelector(`[data-action="apply-rule"]`); if (!rule || !applyNow) return;
  const stopped = !programRunning(rule.exe); const busy = !!state.ruleBusy;
  applyNow.disabled = busy || stopped; applyNow.classList.toggle("is-program-stopped", stopped && !busy); applyNow.title = applyButtonTitle(rule);
}
function patchProgramStatusesUI() {
  if (state.route !== "rules") return;
  $$(".rule-item[data-exe]").forEach((el) => {
    const tone = programTone(el.dataset.exe);
    el.classList.toggle("is-program-running", tone === "running"); el.classList.toggle("is-program-stopped", tone === "stopped"); el.classList.toggle("is-program-unknown", tone === "unknown");
    const dot = $(".rule-state-dot", el); if (dot) { const title = programDotTitle(el.dataset.exe); dot.title = title; dot.setAttribute("aria-label", title); }
  });
  patchApplyAvailabilityUI();
}
async function pollProgramStatuses() {
  if (programsInFlight || document.hidden || state.route !== "rules" || !state.snapshot) return;
  const exes = Array.from(new Set(rules().map((r) => r.exe).filter(Boolean))); if (!exes.length) { state.programStatus = { loaded: true, running: new Set(), checked: new Set() }; return; }
  programsInFlight = true;
  try {
    const running = await call("get_running_programs", { exes });
    const known = new Set(rules().map((r) => exeKey(r.exe)));
    state.programStatus = { loaded: true, running: new Set(running.map(exeKey).filter((exe) => known.has(exe))), checked: new Set(exes.map(exeKey)) };
  } catch (_) {
    state.programStatus = { loaded: false, running: new Set(), checked: new Set() };
  } finally { programsInFlight = false; patchProgramStatusesUI(); }
}
function patchDirtyUI() { const top = document.getElementById("topmeta"); if (top) { const st = rulesTopStatus(); top.textContent = st.meta; const bar = top.closest(".topbar"); if (bar) bar.dataset.tone = st.tone; } const save = document.querySelector(`[data-action="save-rule"]`); const cancel = document.querySelector(`[data-action="cancel-draft"]`); if (save) save.disabled = !state.draftDirty || !!state.ruleBusy; if (cancel) cancel.disabled = !state.draftDirty || !!state.ruleBusy; patchApplyAvailabilityUI(); const sw = document.querySelector(`.insp-controls [data-action="toggle-rule"]`); if (sw) sw.disabled = state.draftDirty || !!state.ruleBusy; const r = selectedRule(); const map = document.getElementById("rule-map"); if (map && r && state.draft) map.innerHTML = previewMapHTML(r, state.draft); }
function applyDraftValue(key, value, prefix) { if (state.ruleBusy || state.captureBusy) return; if (prefix === "cap") { if (!state.modal?.draft) return; state.modal.draft[key] = value; const box = document.querySelector(".capture-fields"); const old = box?.querySelector(".form-error"); if (old) old.remove(); } else { if (!state.draft) return; state.draft[key] = value; } delete state.fieldErrors[key]; const el = document.getElementById(`${prefix}-${key}`); if (el) { const m = el.closest(".metric"); if (m) m.classList.remove("is-invalid"); el.setAttribute("aria-invalid", "false"); } if (prefix !== "cap") { recomputeDirty(); patchDirtyUI(); } }
function parseFields(draft) { const errors = {}; const out = {}; for (const k of ["x", "y", "w", "h"]) { const raw = String(draft[k]).trim(); if (!/^-?\d+$/.test(raw)) { errors[k] = `${k === "x" ? "X" : k === "y" ? "Y" : k === "w" ? "窗口宽度" : "窗口高度"}必须是整数。`; } else { const n = Number(raw); if (!Number.isSafeInteger(n) || n < -2147483648 || n > 2147483647) errors[k] = "这个数字超出了范围。"; else out[k] = n; } } const marginRaw = String(draft.bottomMargin ?? "").trim(); if (marginRaw === "") out.bottomMargin = null; else if (!/^\d+$/.test(marginRaw) || !Number.isSafeInteger(Number(marginRaw)) || Number(marginRaw) > 2147483647) errors.bottomMargin = "底边距必须是非负整数；留空表示不启用。"; else out.bottomMargin = Number(marginRaw); if (draft.arrangeEnabled) { const gapRaw = String(draft.gap ?? "").trim(); if (!/^\d+$/.test(gapRaw) || !Number.isSafeInteger(Number(gapRaw)) || Number(gapRaw) > MAX_ARRANGE_GAP) errors.gap = `窗口间距必须是 0 到 ${MAX_ARRANGE_GAP} 之间的整数。`; else out.arrange = { gap: Number(gapRaw) }; } else out.arrange = null; out.skipAds = !!draft.skipAdsEnabled; return { errors, values: out }; }
function applyServerError(error) { const msg = error?.message || String(error); const m = /^([A-Za-z]+):\s*(.*)$/s.exec(msg); if (m && ["x", "y", "w", "h", "bottomMargin", "gap", "monitor", "exe"].includes(m[1])) { state.fieldErrors = { [m[1]]: m[2] }; if (state.route === "rules" && !state.modal) patchErrorsUI(); return; } toast(msg, "error"); }
function patchErrorsUI() { if (state.route !== "rules") return; const form = document.querySelector(".insp-form"); if (!form) return; $$(".metric.is-invalid", form).forEach((m) => m.classList.remove("is-invalid")); $$(".metric input", form).forEach((i) => i.setAttribute("aria-invalid", "false")); for (const k of Object.keys(state.fieldErrors)) { const input = document.getElementById(`pos-${k}`); if (input) { input.closest(".metric")?.classList.add("is-invalid"); input.setAttribute("aria-invalid", "true"); } } const old = form.querySelector(".form-error"); if (old) old.remove(); const html = formErrorHTML(state.fieldErrors); if (html) { const meta = form.querySelector(".field-meta"); if (meta) meta.insertAdjacentHTML("beforebegin", html); } }
function navigate(route, skipGuard = false) { if (state.ruleBusy || state.captureBusy || state.storageBusy || state.capture) return; if (route === state.route) { state.targetMenu = false; state.moreMenu = false; renderAll(); return; } if (!skipGuard && state.route === "rules" && state.draftDirty) { state.modal = { type: "discard", next: { kind: "route", route } }; renderOverlays(); return; } if (state.route === "rules") { state.draftDirty = false; state.draft = null; } state.route = route; state.targetMenu = false; state.moreMenu = false; state.fieldErrors = {}; state.modal = null; if (route === "rules") { syncSelection(); safeDraftInit(); } renderAll(); }
async function togglePause() { try { await call("set_paused", { paused: !state.snapshot.paused }); await refresh(); } catch (error) { toast(error.message, "error"); } }
async function toggleRule(exe) { const r = selectedByExe(exe); if (!r) return; try { await call("set_rule_enabled", { exe, enabled: !r.enabled }); toast(!r.enabled ? `已启用 ${programLabel(r.name, r.exe)}` : `已停用 ${programLabel(r.name, r.exe)}`); await refresh(); } catch (error) { toast(error.message, "error"); await refresh(); } }
async function refreshDisplays() { try { const snap = await call("recheck_displays"); state.snapshot = snap; syncSelection(); renderAll(); toast("已重新检测显示器"); } catch (error) { toast(error.message, "error"); } }
async function copyKind(kind, message) { try { await call("copy_path", { kind }); toast(message); } catch (error) { toast(error.message, "error"); } }
async function openSystem(kind) { try { await call(kind === "log" ? "open_log_file" : "open_storage_folder", kind === "log" ? undefined : { kind }); } catch (error) { toast(error.message, "error"); } }
async function toggleSetting(action) {
  try {
    const a = state.snapshot.settings || {};
    if (action === "toggle-autostart") { const next = !state.snapshot.autostart; await call("set_autostart", { enabled: next }); toast(next ? "已开启登录后自动开始监听" : "已关闭开机启动"); }
    else if (action === "toggle-close-tray") { const next = !a.closeToTray; await call("set_close_to_tray", { enabled: next }); toast(next ? "关闭窗口后会留在托盘" : "关闭窗口会退出程序"); }
    else if (action === "toggle-apply-on-startup") { const next = !a.applyRulesOnStartup; await call("set_apply_rules_on_startup", { enabled: next }); toast(next ? "已开启：启动时会立即应用已有规则" : "已关闭启动时立即应用已有规则"); }
    else if (action === "toggle-auto-update") { const next = !a.autoCheckUpdates; await call("set_auto_check_updates", { enabled: next }); toast(next ? "会自动检查更新" : "已关闭自动检查更新"); }
    else if (action === "toggle-auto-download") { const next = !a.autoDownloadUpdates; await call("set_auto_download_updates", { enabled: next }); toast(next ? "发现新版本后会自动在后台下载" : "已关闭自动下载更新"); }
    else if (action === "toggle-update-notify") { const next = !a.showUpdateNotification; await call("set_show_update_notification", { enabled: next }); toast(next ? "发现新版本会弹出系统通知" : "已关闭更新通知"); }
    else if (action === "toggle-release-notes") { const next = !a.showReleaseNotesAfterUpdate; await call("set_show_release_notes_after_update", { enabled: next }); toast(next ? "更新后会自动打开更新内容" : "已关闭更新后显示更新内容"); }
    await refresh();
  } catch (error) { toast(error.message, "error"); await refresh(); }
}
async function setTheme(pref) {
  const next = pref === "light" || pref === "dark" ? pref : "system";
  if (next === currentThemePref()) return;
  try { await call("set_theme", { theme: next }); applyTheme(next); toast(`界面主题：${THEME_LABEL[next]}`); await refresh(); }
  catch (error) { toast(error.message, "error"); }
}
async function openRailUpdate() {
  const u = state.update;
  if (u && (u.phase === "available" || u.phase === "downloading" || u.phase === "downloaded" || (u.phase === "error" && u.version))) { state.promptUpdate = true; renderOverlays(); return; }
  if (u?.phase === "checking") { toast("正在检查更新…"); return; }
  await checkUpdate(true);
}
async function checkUpdate(manual) { try { const result = await call("check_for_update", { manual }); state.update = result; state.lastUpdatePhase = result.phase; if (result.phase === "available") state.promptUpdate = true; await refresh(); renderUpdateArea(); if (manual && result.phase === "upToDate") toast("已经是最新版本"); } catch (error) { try { state.update = await call("get_update_state"); } catch (_) {} state.lastUpdatePhase = state.update?.phase || "error"; if (manual) await refresh(); renderUpdateArea(); if (manual) toast(error.message, "error"); } }
async function installUpdate() { state.promptUpdate = true; renderOverlays(); try { const result = await call("install_update"); state.update = result; state.lastUpdatePhase = result.phase; renderUpdateArea(); } catch (error) { try { state.update = await call("get_update_state"); } catch (_) {} renderUpdateArea(); toast(error.message, "error"); } }
function renderUpdateArea() { patchRailVersion(); if (state.route === "settings" && state.snapshot) { const old = document.getElementById("update-region"); if (old) old.outerHTML = updateRegionHTML(); } renderOverlays(); }
async function maybeAutoCheck() {
  const s = state.snapshot; if (!s || !s.settings || !s.settings.autoCheckUpdates) return;
  const ph = state.update && state.update.phase;
  if (ph && !["idle", "upToDate", "error"].includes(ph)) return;
  const last = s.settings.lastUpdateCheckMs || 0;
  // A definitive answer waits a day; a failed check retries in two hours.
  const wait = state.lastUpdatePhase === "error" ? 2 * 3600 * 1000 : 24 * 3600 * 1000;
  if (last && Date.now() - last < wait) return;
  await checkUpdate(false);
}
// An offer that is still waiting (dialog open or dismissed) is re-checked every few minutes, so a
// release published after the last check replaces the stale version instead of being installed later.
const OFFER_REFRESH_MS = 5 * 60 * 1000;
async function refreshOfferedUpdate() {
  const u = state.update;
  if (!u || (u.phase !== "available" && u.phase !== "downloaded")) return;
  if (Date.now() - (u.checkedAtMs || 0) < OFFER_REFRESH_MS) return;
  try {
    const view = await call("refresh_update");
    if (!view) return;
    state.update = view; state.lastUpdatePhase = view.phase;
    renderUpdateArea();
  } catch (_) {}
}

function discardDraft() { state.draftDirty = false; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; const r = selectedRule(); state.draft = r ? draftFromRule(r) : null; }
function beginCapture(force = false) {
  if (state.ruleBusy || state.captureBusy || state.capture) return; state.captureBusy = null;
  if (!force && state.draftDirty) { state.modal = { type: "discard", next: { kind: "capture" } }; renderOverlays(); return; }
  state.modal = null; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; state.promptUpdate = false; state.captureCancelling = false;
  state.capture = { phase: "waiting", targetName: null, starting: true }; renderOverlays();
  call("begin_capture").then((view) => applyCaptureState(view)).catch((error) => { state.capture = null; toast(error.message, "error"); renderOverlays(); });
}
function applyCaptureState(view) {
  if (!view || !state.capture) return;
  if (view.phase === "inactive") { state.capture = null; state.captureCancelling = false; renderOverlays(); return; }
  state.capture = { phase: view.phase === "ready" ? "ready" : "waiting", targetName: view.targetName || null }; renderOverlays();
}
async function cancelCaptureGuide() {
  if (!state.capture || state.captureCancelling) return; state.captureCancelling = true; const current = state.capture;
  try { await call("cancel_capture"); if (state.capture === current) { state.capture = null; renderOverlays(); } }
  catch (error) { toast(error.message, "error"); }
  finally { state.captureCancelling = false; }
}
async function handleCapture(payload) { state.capture = null; state.captureCancelling = false; if (!payload?.ok) { toast(payload?.error || "这次没有记录到窗口。", "error"); await refresh().catch(() => {}); renderOverlays(); return; } try { await refresh(false); } catch (_) {} const rule = payload.rule; const old = selectedByExe(rule.exe); state.fieldErrors = {}; state.targetMenuInModal = false; state.draftDirty = false; if (old) state.modal = { type: "replace", rule, old: clone(old) }; else state.modal = { type: "capture", rule, draft: draftFromPlacement(rule) }; syncSelection(); renderAll(); }
function ruleInputFromDraft(r, draft, values) { return { exe: r.exe, name: r.name, monitor: draft.monitor, state: draft.state, ...values }; }
function appliedToast(r, report) { return [`${programLabel(r.name, r.exe)}：${report.message}`, report.outcome === "degraded" ? "warning" : "success"]; }
function liveStatusInnerHTML(rule) {
  const live = state.live; const loading = `<div class="live-status is-loading" aria-busy="true"><span class="live-kicker"><span class="live-indicator" aria-hidden="true"></span>当前状态</span><span class="live-empty">正在读取…</span></div>`;
  if (live.error) return `<div class="live-status is-error"><span class="live-kicker"><span class="live-indicator" aria-hidden="true"></span>当前状态</span><span class="live-empty">${icon("alert-triangle")}暂时无法读取</span><span class="live-note">稍后自动重试</span></div>`;
  if (live.exe !== rule.exe || live.status === undefined) return loading;
  const s = live.status;
  if (!s) return `<div class="live-status is-idle"><span class="live-kicker"><span class="live-indicator" aria-hidden="true"></span>当前状态</span><span class="live-empty">${icon("minus")}未检测到目标的主窗口</span><span class="live-note">程序未运行，或只在托盘中</span></div>`;
  const minimized = s.state === "minimized"; const maximized = s.state === "maximized";
  const stateLabel = minimized ? (s.restoreMaximized ? "已最小化 · 还原后最大化" : "已最小化") : maximized ? "已最大化" : "普通窗口";
  const stateIcon = minimized ? "minus" : maximized ? "arrows-maximize" : "circle-check";
  const geometryTitle = minimized ? "还原位置" : "当前位置";
  const geometry = [["X", s.x], ["Y", s.y], ["W", s.w], ["H", s.h]].map(([label, value]) => `<span class="live-geo" aria-label="${label} ${value} 像素"><small>${label}</small><b>${value}</b></span>`).join("");
  const detail = [minimized ? "点击“立即应用”会在窗口保持最小化的同时更新还原位置，手动还原后就是新位置。它不会为了摆放先闪出来。" : "", s.windows > 1 ? `检测到 ${s.windows} 扇主窗口，这里显示最前方的一扇。` : ""].filter(Boolean).join(" ");
  const busy = !!state.ruleBusy || !!state.captureBusy;
  const saveCurrent = `<button class="btn btn-outline live-save" type="button" data-action="save-current" title="把目标窗口当前的位置、大小和状态写入规则，不移动窗口"${busy ? " disabled" : ""}>${state.ruleBusy === "current" ? "正在保存…" : "按当前状态保存"}</button>`;
  return `<div class="live-status is-${minimized ? "minimized" : maximized ? "maximized" : "running"}"><div class="live-main"><span class="live-kicker"><span class="live-indicator" aria-hidden="true"></span>当前状态</span><span class="live-state">${icon(stateIcon)}${esc(stateLabel)}</span><span class="live-monitor" title="窗口当前所在的显示器">${icon("device-desktop")}${esc(s.monitor)}</span></div><div class="live-actions"><div class="live-geometry" title="窗口可见外框相对其当前所在显示器工作区的距离，单位 px" aria-label="${geometryTitle}，相对当前显示器工作区的可见外框，单位像素"><span class="live-geo-title">${geometryTitle}</span>${geometry}</div>${saveCurrent}</div>${detail ? `<p class="live-detail">${esc(detail)}</p>` : ""}</div>`;
}

function patchLiveStatusUI() {
  const host = document.getElementById("live-status"); const rule = selectedRule(); if (!host || !rule) return;
  const html = liveStatusInnerHTML(rule); if (host.dataset.html === html) return;
  host.innerHTML = html; host.dataset.html = html;
}

async function pollLiveStatus() {
  if (liveInFlight || document.hidden || state.route !== "rules" || state.modal) return;
  const rule = selectedRule(); if (!rule) return;
  const exe = rule.exe; liveInFlight = true;
  if (state.live.exe !== exe) { state.live = { exe, status: undefined, error: false }; patchLiveStatusUI(); }
  try {
    const status = await call("get_target_status", { exe });
    if (state.route !== "rules" || selectedRule()?.exe !== exe) return;
    state.live = { exe, status, error: false }; patchLiveStatusUI();
  } catch (_) {
    if (state.route === "rules" && selectedRule()?.exe === exe && state.live.exe === exe) { state.live = { exe, status: undefined, error: true }; patchLiveStatusUI(); }
  } finally { liveInFlight = false; if (state.route === "rules" && selectedRule()?.exe !== exe) queueMicrotask(() => pollLiveStatus()); }
}

async function saveRule() {
  const r = selectedRule(); const draft = state.draft; if (!r || !draft || state.ruleBusy) return;
  const parsed = parseFields(draft); if (Object.keys(parsed.errors).length) { state.fieldErrors = parsed.errors; renderAll(); return; }
  state.ruleBusy = "save"; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; renderAll();
  try {
    await call("update_rule", { exe: r.exe, input: ruleInputFromDraft(r, draft, parsed.values) });
    state.ruleBusy = null; state.draftDirty = false; toast("规则已保存，下次重新打开时自动生效"); await refresh();
  } catch (error) { state.ruleBusy = null; applyServerError(error); if (!state.modal) renderAll(); }
}
async function saveCurrentAsRule() {
  const r = selectedRule(); if (!r || state.ruleBusy || state.captureBusy) return;
  if (state.live.exe !== r.exe || !state.live.status) { toast("现在没有可保存的目标窗口状态，规则没有改动。", "error"); return; }
  state.ruleBusy = "current"; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; renderAll();
  try {
    await call("save_rule_from_status", { exe: r.exe });
    state.ruleBusy = null; state.draftDirty = false; toast("已按当前状态保存规则，下次重新打开时自动生效"); await refresh();
  } catch (error) { state.ruleBusy = null; applyServerError(error); if (!state.modal) renderAll(); }
}
async function applyRule() {
  if (state.ruleBusy) return;
  const r = selectedRule(); const draft = state.draft; if (!r || !draft) return;
  if (!programRunning(r.exe)) { patchProgramStatusesUI(); return; }
  const parsed = parseFields(draft); if (Object.keys(parsed.errors).length) { state.fieldErrors = parsed.errors; renderAll(); return; }
  const needsSave = state.draftDirty;
  state.ruleBusy = "apply"; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; renderAll();
  if (needsSave) {
    try { await call("update_rule", { exe: r.exe, input: ruleInputFromDraft(r, draft, parsed.values) }); state.draftDirty = false; }
    catch (error) { state.ruleBusy = null; applyServerError(error); if (!state.modal) renderAll(); return; }
  }
  let report;
  try { report = await call("apply_rule_now", { exe: r.exe }); }
  catch (error) {
    state.ruleBusy = null; try { await refresh(); } catch (_) { renderAll(); }
    const message = error?.message || String(error); toast(needsSave ? `规则已保存，但没有应用：${message}` : `没有应用：${message}`, "error"); return;
  }
  state.ruleBusy = null; try { await refresh(); } catch (_) { renderAll(); }
  toast(...appliedToast(r, report));
}
async function commitCapture(alsoApply) {
  const m = state.modal; if (!m || m.type !== "capture" || state.captureBusy) return;
  const parsed = parseFields(m.draft); if (Object.keys(parsed.errors).length) { state.fieldErrors = parsed.errors; renderOverlays(); return; }
  const r = m.rule;
  state.captureBusy = alsoApply ? "apply" : "save"; state.fieldErrors = {}; state.targetMenuInModal = false; renderOverlays();
  try { await call("create_rule", { input: ruleInputFromDraft(r, m.draft, parsed.values) }); }
  catch (error) {
    state.captureBusy = null;
    if (/already_exists/.test(error?.message || "")) { state.modal = null; state.selectedExe = r.exe; state.draftDirty = false; await refresh(); toast("这个程序已有规则，已打开现有规则。"); }
    else { applyServerError(error); renderOverlays(); }
    return;
  }
  state.modal = null; state.captureBusy = null; state.fieldErrors = {}; state.targetMenuInModal = false; state.selectedExe = r.exe; state.draftDirty = false;
  if (!alsoApply) { toast(`${programLabel(r.name, r.exe)} 的启动规则已保存，下次重新打开时自动生效`); await refresh(); return; }
  state.ruleBusy = "apply";
  let report;
  try { report = await call("apply_rule_now", { exe: r.exe }); }
  catch (error) { state.ruleBusy = null; try { await refresh(); } catch (_) { renderAll(); } toast(`规则已保存，但没有应用：${error?.message || String(error)}`, "error"); return; }
  state.ruleBusy = null; try { await refresh(); } catch (_) { renderAll(); }
  toast(...appliedToast(r, report));
}
function saveCapture() { return commitCapture(false); }
function applyCapture() { return commitCapture(true); }
async function confirmReplace() { const m = state.modal; if (!m || m.type !== "replace") return; const r = m.rule; try { await call("replace_rule", { exe: m.old.exe, input: { exe: r.exe, name: r.name, monitor: r.monitor, state: r.state, x: r.window.x, y: r.window.y, w: r.window.w, h: r.window.h, bottomMargin: m.old.bottomMargin ?? null, arrange: m.old.arrange ?? null, skipAds: m.old.skipAds ?? false } }); state.modal = null; state.selectedExe = r.exe; state.draftDirty = false; toast(`已更新 ${programLabel(r.name, r.exe)} 的规则`); await refresh(); } catch (error) { toast(error.message, "error"); } }
async function loadPicker(m) {
  m.loading = true; m.error = ""; if (state.modal === m) renderOverlays();
  try { const items = await call("list_open_programs"); if (state.modal === m) { m.items = items; m.loading = false; } }
  catch (error) { if (state.modal === m) { m.loading = false; m.error = error?.message || String(error); } }
  if (state.modal === m) renderOverlays();
}
function openPicker(force = false) {
  if (!force && state.draftDirty) { state.modal = { type: "discard", next: { kind: "picker" } }; renderOverlays(); return; }
  const m = { type: "picker", items: [], query: "", loading: true, error: "" };
  state.modal = m; state.focusPicker = true; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; state.targetMenuInModal = false; renderAll();
  loadPicker(m).catch((error) => { m.loading = false; m.error = error?.message || String(error); renderOverlays(); });
}
function chooseOpenProgram(exe) {
  const m = state.modal; if (!m || m.type !== "picker") return; const p = m.items.find((item) => item.exe === exe); if (!p) return;
  const existing = selectedByExe(p.exe); state.fieldErrors = {}; state.targetMenuInModal = false;
  if (existing) { state.modal = null; state.draftDirty = false; state.selectedExe = existing.exe; safeDraftInit(); renderAll(); toast(`已打开 ${programLabel(existing.name, existing.exe)} 的现有规则`); return; }
  const rule = { exe: p.exe, name: p.name, monitor: p.monitor, layout: p.layout, window: p.window, state: p.state, recordedAtMs: Date.now() };
  state.modal = { type: "capture", rule, draft: draftFromPlacement(p), picked: true }; renderAll();
}
async function recapture() { const wasPicked = state.modal?.picked; state.modal = null; state.fieldErrors = {}; state.targetMenuInModal = false; if (wasPicked) openPicker(true); else beginCapture(true); }
async function deleteConfirmed() { const m = state.modal; if (!m || m.type !== "confirm-delete") return; try { await call("delete_rule", { exe: m.rule.exe }); const name = m.rule.name; state.modal = null; state.selectedExe = null; state.draftDirty = false; toast(`已删除 ${programLabel(name, m.rule.exe)} 的规则`); await refresh(); } catch (error) { toast(error.message, "error"); await refresh(); } }
async function discardConfirmed() { const next = state.modal?.next; state.modal = null; discardDraft(); syncSelection(); if (!next || next.kind === "route") { if (next?.route) navigate(next.route, true); else renderAll(); return; } if (next.kind === "select") { state.selectedExe = next.exe; state.fieldErrors = {}; safeDraftInit(); renderAll(); return; } if (next.kind === "capture") { beginCapture(true); return; } if (next.kind === "recapture") { recapture(); return; } if (next.kind === "picker") { openPicker(true); return; } renderAll(); }

async function handleAction(action, el) {
  if (state.ruleBusy || state.captureBusy || state.storageBusy) return;
  if (state.capture) { if (action === "cancel-guide") cancelCaptureGuide(); return; }
  switch (action) {
    case "retry-load": location.reload(); return;
    case "record": beginCapture(); return;
    case "open-picker": openPicker(); return;
    case "refresh-picker": if (state.modal?.type === "picker") loadPicker(state.modal); return;
    case "pick-program": chooseOpenProgram(el.dataset.exe); return;
    case "toggle-pause": togglePause(); return;
    case "select-rule": { const exe = el.dataset.exe; if (exe === state.selectedExe) return; if (state.draftDirty) { state.modal = { type: "discard", next: { kind: "select", exe } }; renderOverlays(); return; } state.selectedExe = exe; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; safeDraftInit(); renderAll(); return; }
    case "toggle-rule": toggleRule(el.dataset.exe); return;
    case "toggle-more": state.moreMenu = !state.moreMenu; state.targetMenu = false; renderApp(); return;
    case "open-target": state.targetMenu = !state.targetMenu; state.moreMenu = false; renderApp(); return;
    case "choose-target": { const m = findMonitorByPath(el.dataset.device); if (!m) return; if (el.dataset.modal === "1") { if (state.modal?.type === "capture") { state.modal.draft.monitor = keyOfMonitor(m); clampDraft(state.modal.draft, m); } state.targetMenuInModal = false; state.fieldErrors = {}; renderAll(); } else { if (!state.draft) return; state.draft.monitor = keyOfMonitor(m); clampDraft(state.draft, m); state.targetMenu = false; state.fieldErrors = {}; recomputeDirty(); renderAll(); } return; }
    case "set-mode": if (!state.draft) return; state.draft.state = el.dataset.mode; state.targetMenu = false; state.fieldErrors = {}; recomputeDirty(); renderAll(); return;
    case "toggle-arrange": { const draft = state.modal ? state.modal.draft : state.draft; if (!draft || draft.state === "maximized") return; draft.arrangeEnabled = !draft.arrangeEnabled; delete state.fieldErrors.gap; if (state.modal) renderOverlays(); else { recomputeDirty(); renderAll(); } return; }
    case "toggle-skip-ads": {
      // The per-rule ad-skip switch lives inside the mini-program rule inspector. It is saved
      // immediately, so it can be flipped while the app is already running.
      if (state.modal?.type === "capture") { const draft = state.modal.draft; if (!draft || !canArrange(state.modal.rule)) return; draft.skipAdsEnabled = !draft.skipAdsEnabled; renderOverlays(); return; }
      const draft = state.draft; const r = selectedRule(); if (!draft || !r || !canArrange(r) || state.ruleBusy) return;
      const next = !draft.skipAdsEnabled;
      try { await call("set_rule_skip_ads", { exe: r.exe, enabled: next }); toast(next ? "已开启这个微信小程序的跳过广告" : "已关闭这个微信小程序的跳过广告"); state.draft.skipAdsEnabled = next; await refresh(); recomputeDirty(); renderAll(); }
      catch (error) { toast(error.message, "error"); }
      return;
    }
    case "reset-draft": { const r = selectedRule(); if (!r?.recorded) return; state.draft = recordedDraft(r); state.fieldErrors = {}; state.targetMenu = false; recomputeDirty(); renderAll(); return; }
    case "center-draft": { if (!state.draft) return; const origin = centeredDraftOrigin(state.draft); if (!origin) return; if (origin.errors) { state.fieldErrors = { ...state.fieldErrors, ...origin.errors }; renderAll(); return; } state.draft.x = origin.x; state.draft.y = origin.y; state.fieldErrors = {}; state.targetMenu = false; state.moreMenu = false; recomputeDirty(); renderAll(); return; }
    case "center-capture": { const draft = state.modal?.type === "capture" ? state.modal.draft : null; if (!draft) return; const origin = centeredDraftOrigin(draft); if (!origin) return; if (origin.errors) { state.fieldErrors = { ...state.fieldErrors, ...origin.errors }; renderAll(); return; } draft.x = origin.x; draft.y = origin.y; state.fieldErrors = {}; state.targetMenuInModal = false; renderAll(); return; }
    case "cancel-draft": discardDraft(); renderAll(); return;
    case "save-rule": saveRule(); return;
    case "save-current": saveCurrentAsRule(); return;
    case "apply-rule": applyRule(); return;
    case "recapture": if (state.draftDirty) { state.moreMenu = false; state.modal = { type: "discard", next: { kind: "recapture" } }; renderOverlays(); } else recapture(); return;
    case "copy-exe": { const r = selectedRule(); if (r) { state.moreMenu = false; try { await navigator.clipboard.writeText(r.exe); toast("程序路径已复制"); } catch (_) { toast("没有复制成功。", "error"); } renderApp(); } return; }
    case "delete-prompt": { const r = selectedRule(); state.moreMenu = false; if (r) { state.modal = { type: "confirm-delete", rule: clone(r) }; renderOverlays(); } return; }
    case "confirm-delete": deleteConfirmed(); return;
    case "cancel-capture": case "cancel-replace": case "cancel-modal": state.modal = null; state.focusPicker = false; state.fieldErrors = {}; state.targetMenuInModal = false; state.targetMenu = false; state.moreMenu = false; renderAll(); return;
    case "save-capture": saveCapture(); return;
    case "apply-capture": applyCapture(); return;
    case "replace-confirm": confirmReplace(); return;
    case "confirm-discard": discardConfirmed(); return;
    case "open-capture-target": state.targetMenuInModal = !state.targetMenuInModal; renderAll(); return;
    case "set-capture-mode": if (state.modal?.type === "capture") { state.modal.draft.state = el.dataset.mode; state.targetMenuInModal = false; renderAll(); } return;
    case "refresh-displays": refreshDisplays(); return;
    case "select-filter": state.filter = el.dataset.filter; state.showAllActivity = false; renderAll(); return;
    case "toggle-activity": state.showAllActivity = !state.showAllActivity; renderAll(); return;
    case "open-log": openSystem("log"); return;
    case "open-storage-folder": openSystem(el.dataset.kind); return;
    case "copy-config": copyKind("config", "配置文件路径已复制"); return;
    case "copy-log": copyKind("log", "日志文件路径已复制"); return;
    case "copy-data-dir": copyKind("data", "运行数据文件夹路径已复制"); return;
    case "choose-storage-folder": chooseStorageFolder(el.dataset.kind); return;
    case "confirm-move-storage": confirmMoveStorage(); return;
    case "toggle-autostart": case "toggle-close-tray": case "toggle-apply-on-startup": case "toggle-auto-update": case "toggle-auto-download": case "toggle-update-notify": case "toggle-release-notes": toggleSetting(action); return;
    case "set-theme": setTheme(el.dataset.theme); return;
    case "rail-update": openRailUpdate(); return;
    case "check-update": checkUpdate(true); return;
    case "install-update": installUpdate(); return;
    case "dismiss-update": state.promptUpdate = false; renderOverlays(); return;
    case "copy-version": { const v = state.snapshot?.version || ""; try { await navigator.clipboard.writeText(v); toast("版本号已复制"); } catch (_) { toast("没有复制成功。", "error"); } return; }
    case "open-help": state.modal = { type: "help" }; state.promptUpdate = false; renderOverlays(); return;
    case "close-help": state.modal = null; renderOverlays(); return;
    case "close-notes": state.modal = null; renderOverlays(); return;
    case "dismiss-warning": try { await call("dismiss_warning"); } catch (_) {} await refresh(); return;
    default: return;
  }
}

function onUpdateEvent(view) {
  const prev = state.lastUpdatePhase; state.update = view; state.lastUpdatePhase = view.phase;
  if (view.phase === "available" && prev === "checking") state.promptUpdate = true;
  if (view.phase === "downloaded" && prev === "downloading") state.promptUpdate = true;
  if (view.phase === "error" && (prev === "downloading" || prev === "installing") && !state.promptUpdate) toast(view.error || "更新没有完成。", "error");
  patchRailVersion();
  if (state.route === "settings" && state.snapshot) { const old = document.getElementById("update-region"); if (old) old.outerHTML = updateRegionHTML(); } renderOverlays();
}
function tick() { if (state.route === "activity" && state.snapshot) { const el = document.getElementById("session-time"); if (el) el.textContent = fmtDuration((Date.now() - state.snapshot.startedAtMs) / 1000); } }
function closeTopModal() {
  if (state.ruleBusy || state.captureBusy || state.storageBusy) return;
  if (state.capture) { cancelCaptureGuide(); return; }
  const m = state.modal; if (m) { if (m.type === "capture" || m.type === "replace") handleAction("cancel-capture"); else if (m.type === "help") handleAction("close-help"); else if (m.type === "release-notes") handleAction("close-notes"); else handleAction("cancel-modal"); return; }
  const u = state.update; if (state.promptUpdate && u && (u.phase === "available" || u.phase === "error" || u.phase === "downloading" || u.phase === "downloaded")) { state.promptUpdate = false; renderOverlays(); return; }
  if (state.targetMenu || state.moreMenu || state.targetMenuInModal) { state.targetMenu = false; state.moreMenu = false; state.targetMenuInModal = false; renderAll(); }
}
document.addEventListener("click", (event) => {
  const actionEl = event.target.closest("[data-action]"); if (actionEl) { if (actionEl.disabled) return; const action = actionEl.dataset.action; Promise.resolve(handleAction(action, actionEl)).catch((error) => { console.error(error); toast(error?.message || String(error), "error"); }); return; }
  const routeEl = event.target.closest("[data-route]"); if (routeEl) { event.preventDefault(); navigate(routeEl.dataset.route); return; }
  if (state.targetMenu && !event.target.closest(".select-wrap")) { state.targetMenu = false; renderApp(); }
  if (state.moreMenu && !event.target.closest(".more-wrap")) { state.moreMenu = false; renderApp(); }
  if (state.targetMenuInModal && !event.target.closest(".select-wrap")) { state.targetMenuInModal = false; renderAll(); }
});
document.addEventListener("visibilitychange", () => { if (!document.hidden) { pollProgramStatuses(); pollLiveStatus(); refreshOfferedUpdate(); } });
document.addEventListener("input", (event) => {
  const target = event.target; if (!target || !target.id) return; const id = target.id;
  if (id === "rule-search") { state.search = target.value; state.focusSearch = true; renderApp(); return; }
  if (id === "picker-search") { if (state.modal?.type === "picker") { state.modal.query = target.value; state.focusPicker = true; renderOverlays(); } return; }
  if (/^pos-(x|y|w|h|bottomMargin|gap)$/.test(id)) { applyDraftValue(id.slice(4), target.value, "pos"); return; }
  if (/^cap-(x|y|w|h|bottomMargin|gap)$/.test(id)) { applyDraftValue(id.slice(4), target.value, "cap"); return; }
});
document.addEventListener("keydown", (event) => {
  if (state.capture) { if (event.key === "Escape") { event.preventDefault(); cancelCaptureGuide(); } return; }
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === "k") { event.preventDefault(); if (state.route !== "rules") navigate("rules"); if (state.snapshot && !state.modal) { const input = document.getElementById("rule-search"); if (input) { input.focus(); input.select(); } } return; }
  if (event.key === "Escape") { if (state.modal || state.promptUpdate || state.targetMenu || state.moreMenu || state.targetMenuInModal) { event.preventDefault(); closeTopModal(); } }
});
const nativeWindow = tauri?.window?.getCurrentWindow?.();
let windowControlsBound = false;
async function syncMaximizeControl() {
  if (!nativeWindow) return;
  try {
    const maximized = await nativeWindow.isMaximized(); const button = document.querySelector('[data-window-action="toggle-maximize"]'); if (!button) return;
    button.innerHTML = windowGlyph(maximized ? "restore" : "maximize"); button.title = maximized ? "还原" : "最大化"; button.setAttribute("aria-label", maximized ? "还原窗口" : "最大化窗口"); button.setAttribute("aria-pressed", String(maximized));
  } catch (_) {}
}
function bindWindowControls() {
  if (!nativeWindow || windowControlsBound) return; windowControlsBound = true;
  document.addEventListener("click", (event) => {
    const control = event.target.closest?.("[data-window-action]"); if (!control) return;
    event.preventDefault(); event.stopPropagation();
    const action = control.dataset.windowAction;
    if (action === "minimize") nativeWindow.minimize().catch(() => {});
    else if (action === "close") nativeWindow.close().catch(() => {});
    else if (action === "toggle-maximize") nativeWindow.toggleMaximize().then(syncMaximizeControl).catch(() => {});
  });
  nativeWindow.onResized(() => { syncMaximizeControl(); }).catch(() => {});
  syncMaximizeControl();
}
async function boot() {
  if (!tauri) { state.loadError = "没有找到桌面运行时。请从安装后的 WindowAnchor.exe 打开，而不是直接双击网页文件。"; renderApp(); return; }
  bindWindowControls();
  try {
    await listen("state-changed", () => { refresh(true).catch((error) => console.error("refresh", error)); });
    await listen("capture-state", (event) => applyCaptureState(event.payload));
    await listen("capture-ready", (event) => { handleCapture(event.payload).catch((error) => { state.capture = null; toast(error.message, "error"); renderOverlays(); }); });
    await listen("update-state", (event) => onUpdateEvent(event.payload));
    const [snap, update] = await Promise.all([call("get_snapshot"), call("get_update_state")]); state.snapshot = snap; state.update = update; state.lastUpdatePhase = update.phase; syncTheme(); syncSelection(); renderAll();
    if (snap.settings?.showReleaseNotesAfterUpdate !== false) { call("take_pending_release_notes").then((pending) => { if (pending && pending.notes && !state.modal) { state.modal = { type: "release-notes", version: pending.version, notes: pending.notes }; renderOverlays(); } }).catch(() => {}); }
    setInterval(tick, 1000); setInterval(() => { pollProgramStatuses(); pollLiveStatus(); }, 500); setTimeout(() => { maybeAutoCheck().catch((error) => console.error("auto update", error)); }, 3500); setInterval(() => { maybeAutoCheck().catch(() => {}); }, 3600 * 1000); setInterval(() => { refreshOfferedUpdate(); }, 60 * 1000);
  } catch (error) { state.loadError = error?.message || String(error); console.error(error); renderApp(); }
}
boot();
