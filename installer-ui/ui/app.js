'use strict';
// The setup window is also a WebView2 host; suppress its built-in browser context menu.
document.addEventListener("contextmenu", (event) => event.preventDefault());
const { invoke } = window.__TAURI__.core;
const $ = (s, root=document) => root.querySelector(s);
const $$ = (s, root=document) => Array.from(root.querySelectorAll(s));
const screens = { ready: $('.is-ready'), progress: $('.is-progress'), complete: $('.is-complete') };
const state = { info: null, busy: false, percent: 0, finished: false };
let last = { percent: 0, stage: 'prepare', title: '', caption: '' };
function show(name) { for (const [key, el] of Object.entries(screens)) el.hidden = key !== name; }
function setText(root, selector, text) { const el = $(selector, root); if (el) el.textContent = text; }
function statusBadges(stage) {
  const rows = $$('.inst-step', screens.progress);
  const rank = { close: 0, replace: 1, register: 2 };
  rows.forEach((row, index) => {
    const current = rank[stage] ?? 2;
    const done = stage === 'done' || index < current;
    const now = stage !== 'done' && index === current;
    row.className = 'inst-step' + (done ? ' is-done' : now ? ' is-now' : '');
    setText(row, '.step-state', done ? '完成' : now ? '进行中' : '等待');
  });
}
function renderReady(info) {
  state.info = info;
  const ready = screens.ready, isNew = info.mode === 'install';
  const copy = {
    install: ['安装程序 · 全新安装','准备好安装了。','新版会安装到这台电脑，无需先卸载任何东西。','立即安装','此电脑','首次安装'],
    repair: ['安装程序 · 修复安装','准备好修复安装了。','已安装的这个版本会按原样覆盖一次，不需要先卸载。','修复安装','当前',''],
    update: ['安装程序 · 覆盖更新','准备好更新了。','新版本会在原位置覆盖旧版本，不需要先卸载。现有规则会原样保留。','覆盖更新','当前',''],
    downgrade: ['安装程序 · 版本检查','已有更新的版本。','这台电脑上的版本比安装程序更新，为避免降级，安装已暂停。','无法安装','当前','']
  }[info.mode] || ['安装程序','准备好安装了。','','安装','当前',''];
  setText(ready,'.inst-eyebrow',copy[0]); setText(ready,'.inst-title',copy[1]); setText(ready,'.inst-lede',copy[2]);
  setText(ready,'.inst-primary',copy[3]); setText(ready,'.version-label',copy[4]); setText(ready,'.version-value',isNew ? copy[5] : 'v'+(info.installedVersion || info.version));
  const fresh = $('.version-new', ready); if (fresh && fresh.firstChild) fresh.firstChild.nodeValue = 'v' + info.version + ' ';
  setText(ready,'.version-location .mono',info.target);
  const note = $('.running-note',ready); note.hidden = !info.running;
  setText(note,'span:last-child','检测到 WindowAnchor 正在运行。开始安装后会自动关闭它，再继续覆盖。');
  const primary = $('.inst-primary',ready); primary.disabled = info.mode === 'downgrade';
  $('.inst-check input',ready).disabled = info.mode === 'downgrade';
  $('.inst-check input',ready).checked = true;
}
function resetProgress() {
  for (const el of $$('.inst-step',screens.progress)) { el.className='inst-step'; setText(el,'.step-state','等待'); }
  $('.progress-fill',screens.progress).style.width='0%'; $('.progress-number',screens.progress).innerHTML='0<small>%</small>'; $('.progress-track',screens.progress).setAttribute('aria-valuenow','0');
  $('#error-panel').hidden = true;
}
function startProgress() {
  state.finished = false; resetProgress(); show('progress');
  const info = state.info;
  setText(screens.progress,'.inst-lede', info.mode === 'update' ? '从 v'+info.installedVersion+' 更新到 v'+info.version+'，旧版本会在替换前自动关闭。' : info.mode === 'install' ? '正在把 v'+info.version+' 安装到 '+info.target+'。' : '正在重新写入 v'+info.version+' 的程序文件和界面资源。');
}
function renderProgress(p) {
  last = p; state.percent = p.percent;
  const view = screens.progress;
  $('.progress-number',view).innerHTML = String(p.percent)+'<small>%</small>';
  $('.progress-fill',view).style.width = p.percent+'%';
  $('.progress-title',view).textContent = p.title; $('.progress-caption',view).textContent = p.caption;
  const track=$('.progress-track',view); track.setAttribute('aria-valuenow',String(p.percent)); track.setAttribute('aria-label',p.title);
  setText(view,'.progress-meta span:first-child',p.title); setText(view,'.progress-meta .is-current',p.percent >= 100 ? '已完成' : p.stage === 'prepare' ? '等待确认' : '正在写入');
  statusBadges(p.stage);
}
function showError(message) {
  state.busy = false; $('#error-text').textContent = message; $('#error-panel').hidden = false;
  $('.is-current',screens.progress).textContent='已暂停';
}
function renderComplete() {
  const info=state.info, finish=screens.complete;
  if (info.mode === 'install') {
    setText(finish,'.inst-eyebrow','安装程序 · 已完成'); setText(finish,'.inst-title','已经准备好了。');
    setText(finish,'.inst-lede','WindowAnchor 已安装到这个位置，桌面和开始菜单都可以打开它。');
    $('.success-copy strong',finish).innerHTML='已安装 <span class="mono">v'+info.version+'</span>'; setText(finish,'.success-copy strong + span','程序文件已就位，可以开始记住每个窗口的位置了。');
  } else {
    setText(finish,'.inst-eyebrow','安装程序 · 已完成'); setText(finish,'.inst-title',info.mode === 'repair' ? '已经准备好了。' : '已经更新好了。');
    setText(finish,'.inst-lede',info.mode === 'repair' ? 'WindowAnchor 已修复完成，你的规则、运行记录和日志都还保存在各自的数据文件夹里。' : 'WindowAnchor 已更新完成。你的规则、运行记录和日志都还保存在各自的数据文件夹里。');
    $('.success-copy strong',finish).innerHTML=(info.mode === 'repair' ? '已修复 ' : '已更新到 ')+'<span class="mono">v'+info.version+'</span>'; setText(finish,'.success-copy strong + span','程序文件已替换，原有规则与数据保持不变。');
  }
  $('.inst-options input',finish).checked=true; show('complete'); screens.complete.dataset.mode=info.mode;
}
async function boot() {
 try { renderReady(await invoke('probe')); } catch (e) { renderReady({version:'1.6.3',target:'D:\\QIAN\\WindowAnchor',installedVersion:null,mode:'install',running:false}); showError('无法读取本机安装状态：'+e); }
  $$('a').forEach(a=>a.addEventListener('click',e=>e.preventDefault()));
  $('#ready-primary')?.addEventListener('click',()=>{});
}

const readyPrimary = $('.inst-primary',screens.ready);
readyPrimary.addEventListener('click', async () => {
  if (state.busy || !state.info || state.info.mode === 'downgrade') return;
  state.busy = true; startProgress();
  try { await invoke('start_install',{ desktop: $('.inst-check input',screens.ready).checked }); }
  catch (e) { showError(String(e)); }
});
$('.inst-secondary',screens.ready).addEventListener('click',()=>invoke('close_setup'));
$('.inst-primary',screens.complete).addEventListener('click',async()=>{
  const run = $('.inst-check input',screens.complete).checked;
  if (run) { try { await invoke('launch_app'); } catch(e) { alert(String(e)); } }
  await invoke('close_setup');
});
$('#error-retry').addEventListener('click',async()=>{ await invoke('reset_gate'); state.busy=false; renderReady(await invoke('probe')); show('ready'); });
$('#error-close').addEventListener('click',()=>invoke('close_setup'));
document.addEventListener('keydown',e=>{ if(e.key==='Escape' && !screens.ready.hidden) invoke('close_setup'); });
async function poll() {
  if (screens.progress.hidden) return;
  try {
    const p = await invoke('poll_progress');
    if (!p) return;
    if (p.state === 'failed') { if ($('#error-panel').hidden) showError(p.message || '安装没有完成，请重试。'); return; }
    if (p.state === 'complete') { if (!state.finished) { state.finished = true; state.busy = false; await invoke('reset_gate'); renderComplete(); } return; }
    if (p.state === 'running') renderProgress(p);
  } catch (e) { if ($('#error-panel').hidden) showError('无法读取安装进度：' + e); }
}
setInterval(poll, 80);
boot();
