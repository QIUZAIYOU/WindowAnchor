/**
 * Return a relative origin that centers a visible rectangle in its work area.
 * The caller supplies already validated integer dimensions that fit the area.
 */
export function centeredOrigin(workWidth, workHeight, width, height) {
  const values = [workWidth, workHeight, width, height];
  if (!values.every(Number.isSafeInteger) || workWidth <= 0 || workHeight <= 0 || width <= 0 || height <= 0 || width > workWidth || height > workHeight) return null;
  return { x: Math.floor((workWidth - width) / 2), y: Math.floor((workHeight - height) / 2) };
}

/**
 * The rectangle shown in previews relative to its monitor's physical top-left.
 * Ordinary windows use their placed geometry; maximized previews fill the whole display frame.
 * Actual placement still uses the work area, so the displayed working dimensions stay separate.
 */
export function monitorWindowRect(effective, monitor) {
  if (!effective || !monitor?.bounds || !monitor?.work) return null;
  const bounds = monitor.bounds;
  if (effective.maximized) {
    const full = previewMonitorRect(monitor);
    return full ? { left: 0, top: 0, width: full.width, height: full.height, maximized: true } : null;
  }
  const values = [effective.left, effective.top, effective.width, effective.height];
  if (!values.every(Number.isSafeInteger) || effective.width <= 0 || effective.height <= 0) return null;
  return { left: effective.left - bounds.left, top: effective.top - bounds.top, width: effective.width, height: effective.height, maximized: false };
}

/**
 * Choose which lines fit in a scaled topology tile. Only the label changes with these tiers;
 * the tile keeps the exact rectangle supplied by monitorWindowRect.
 */
export function topologyLabelLayout(width, height, { active = false, maximized = false } = {}) {
  const none = { density: "mark", header: false, state: false, size: false, position: false, tag: false };
  if (![width, height].every(Number.isFinite) || width <= 0 || height <= 0) return none;
  if (width < 36 || height < 24) return none;
  // Widths cover the longest numeric line plus padding and monogram at the current font sizes.
  if (width < (maximized ? 144 : 120) || height < (maximized ? 84 : 64)) return { density: "compact", header: true, state: false, size: false, position: false, tag: false };
  const detailed = active && width >= 144 && height >= 98;
  return { density: detailed ? "full" : "summary", header: true, state: maximized, size: true, position: detailed && !maximized, tag: detailed };
}

/** Full physical screen rectangle in virtual-desktop pixels, used by the startup preview. */
export function previewMonitorRect(monitor) {
  const b = monitor?.bounds;
  if (!b || ![b.left, b.top, b.right, b.bottom].every(Number.isSafeInteger) || b.right <= b.left || b.bottom <= b.top) return null;
  return { left: b.left, top: b.top, width: b.right - b.left, height: b.bottom - b.top };
}

/**
 * Pick at most one labelled background window per visible screen shape. The selected rule's
 * screen is omitted because its opaque active window already owns the label there. Normal
 * windows win over maximized backdrops; within a tier the smaller (more inset) window wins.
 */
export function previewLabelOwners(windows, hiddenScreen = null) {
  const key = (b) => `${b.left}:${b.top}:${b.right}:${b.bottom}`;
  const hidden = hiddenScreen ? key(hiddenScreen) : null;
  const groups = new Map();
  windows.forEach((window, index) => {
    const screen = window?.screenBounds;
    if (!screen || key(screen) === hidden) return;
    const groupKey = key(screen);
    if (!groups.has(groupKey)) groups.set(groupKey, []);
    groups.get(groupKey).push(index);
  });
  const owners = new Set();
  for (const indices of groups.values()) {
    const normals = indices.filter((index) => !windows[index].maximized);
    const pool = normals.length ? normals : indices;
    pool.sort((a, b) => windows[a].area - windows[b].area || a - b);
    owners.add(pool[0]);
  }
  return owners;
}
/**
 * Presentation-only preview layout. Touching screens receive a fixed pixel gap at each abutment;
 * the whole group is then fitted into the original canvas. Real monitor and window coordinates
 * are never changed. Each returned rectangle is relative to the fitted group's top-left corner.
 */
export function layoutPreview(monitors, { width, height, gap = 0 } = {}) {
  if (!Array.isArray(monitors) || !(width > 0) || !(height > 0) || !Number.isFinite(width) || !Number.isFinite(height) || !Number.isFinite(gap) || gap < 0) return null;
  const rects = [];
  monitors.forEach((monitor, index) => {
    const rect = previewMonitorRect(monitor);
    if (rect) rects.push({ index, left: rect.left, top: rect.top, right: rect.left + rect.width, bottom: rect.top + rect.height, width: rect.width, height: rect.height });
  });
  if (!rects.length) return null;
  const spans = (list, start, end) => ({ min: Math.min(...list.map((r) => r[start])), max: Math.max(...list.map((r) => r[end])) });
  const originalX = spans(rects, "left", "right");
  const originalY = spans(rects, "top", "bottom");
  const originalW = originalX.max - originalX.min;
  const originalH = originalY.max - originalY.min;
  const dx = new Array(rects.length).fill(0);
  const dy = new Array(rects.length).fill(0);
  if (gap > 0) {
    // Contacts form directed acyclic graphs: left -> right and top -> bottom both increase coordinates.
    const byLeft = rects.map((_, i) => i).sort((a, b) => rects[a].left - rects[b].left || a - b);
    for (const i of byLeft) for (let j = 0; j < rects.length; j++) {
      const a = rects[i], b = rects[j];
      if (a.right === b.left && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0) dx[j] = Math.max(dx[j], dx[i] + gap);
    }
    const byTop = rects.map((_, i) => i).sort((a, b) => rects[a].top - rects[b].top || a - b);
    for (const i of byTop) for (let j = 0; j < rects.length; j++) {
      const a = rects[i], b = rects[j];
      if (a.bottom === b.top && Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0) dy[j] = Math.max(dy[j], dy[i] + gap);
    }
  }
  const shifted = rects.map((r, i) => ({ ...r, dx: dx[i], dy: dy[i] }));
  const laidOutX = { min: Math.min(...shifted.map((r) => r.left + r.dx)), max: Math.max(...shifted.map((r) => r.right + r.dx)) };
  const laidOutY = { min: Math.min(...shifted.map((r) => r.top + r.dy)), max: Math.max(...shifted.map((r) => r.bottom + r.dy)) };
  const extraX = Math.max(0, (laidOutX.max - laidOutX.min) - originalW);
  const extraY = Math.max(0, (laidOutY.max - laidOutY.min) - originalH);
  // The gaps stay in CSS pixels, so remove them before scaling the physical sizes.
  const scale = Math.max(0.0001, Math.min((width - extraX) / originalW, (height - extraY) / originalH));
  const usedW = originalW * scale + extraX;
  const usedH = originalH * scale + extraY;
  const rectangles = monitors.map(() => null);
  for (const r of shifted) {
    rectangles[r.index] = {
      left: (r.left - originalX.min) * scale + r.dx,
      top: (r.top - originalY.min) * scale + r.dy,
      width: r.width * scale,
      height: r.height * scale,
      shiftX: r.dx,
      shiftY: r.dy,
    };
  }
  return { scale, width: usedW, height: usedH, rectangles };
}

/**
 * Preview mirror of the backend's universal bottom margin. Input/output are visible-frame pixels
 * relative to the work area. A present margin scales around the configured top-left, possibly
 * growing as well as shrinking, so the bottom lands exactly margin px above the taskbar.
 */
export function bottomFittedRect(rect, workWidth, workHeight, margin) {
  const values = [rect?.x, rect?.y, rect?.w, rect?.h, workWidth, workHeight];
  if (!values.every(Number.isSafeInteger) || workWidth <= 0 || workHeight <= 0 || rect.w <= 0 || rect.h <= 0 || rect.x < 0 || rect.y < 0 || rect.x + rect.w > workWidth || rect.y + rect.h > workHeight) return null;
  if (margin == null) return { x: rect.x, y: rect.y, w: rect.w, h: rect.h, adjusted: false };
  if (!Number.isSafeInteger(margin) || margin < 0) return null;
  const height = workHeight - margin - rect.y;
  if (height <= 0) return null;
  let width = Math.max(1, Math.round(rect.w * height / rect.h));
  if (width > workWidth) width = workWidth;
  let x = rect.x;
  if (x + width > workWidth) x = workWidth - width;
  x = Math.min(Math.max(0, x), workWidth - width);
  return { x, y: rect.y, w: width, h: height, adjusted: true };
}

/**
 * Presentation-only mirror of the mini-program arranger, used for the illustrative grid. The
 * Rust planner remains authoritative for real windows. Returns null when nothing legal fits.
 */
export function planMiniGrid({ tile, workWidth, workHeight, gap, margin = null, count = 3 }) {
  if (!tile || ![tile.x, tile.y, tile.w, tile.h, workWidth, workHeight, gap, count].every(Number.isSafeInteger) || !(count >= 1 && count <= 100) || gap < 0) return null;
  const preferred = bottomFittedRect(tile, workWidth, workHeight, margin);
  if (!preferred) return null;
  const areaH = workHeight - (margin ?? 0);
  if (areaH <= 0) return null;
  let best = null;
  for (let rows = 1; rows <= count; rows++) {
    const cols = Math.ceil(count / rows);
    const gapsW = (cols - 1) * gap, gapsH = (rows - 1) * gap;
    if (gapsW >= workWidth || gapsH >= areaH) continue;
    const maxW = Math.floor((workWidth - gapsW) / cols), maxH = Math.floor((areaH - gapsH) / rows);
    if (maxW <= 0 || maxH <= 0) continue;
    const scale = Math.min(1, maxW / preferred.w, maxH / preferred.h);
    if (scale + 1e-9 < 0.5) continue;
    const tileW = Math.min(maxW, Math.max(1, Math.round(preferred.w * scale)));
    const tileH = Math.min(maxH, Math.max(1, Math.round(preferred.h * scale)));
    if (!best || scale > best.scale + 1e-9 || (Math.abs(scale - best.scale) <= 1e-9 && rows < best.rows)) best = { scale, rows, cols, tileW, tileH };
  }
  if (!best) return null;
  const { rows, cols, tileW, tileH } = best;
  const totalW = cols * tileW + (cols - 1) * gap, totalH = rows * tileH + (rows - 1) * gap;
  const cells = [];
  for (let index = 0; index < count; index++) {
    let x, y;
    if (margin != null) {
      const bottom = workHeight - margin;
      const rowFromBottom = Math.floor(index / cols), col = index % cols;
      x = Math.min(preferred.x, workWidth - totalW) + col * (tileW + gap);
      y = bottom - tileH - rowFromBottom * (tileH + gap);
    } else {
      x = Math.min(Math.max(0, preferred.x), workWidth - totalW) + (index % cols) * (tileW + gap);
      y = Math.min(Math.max(0, preferred.y), workHeight - totalH) + Math.floor(index / cols) * (tileH + gap);
    }
    cells.push({ x, y, w: tileW, h: tileH });
  }
  return { rows, cols, gap, tileW, tileH, scaled: tileW < preferred.w || tileH < preferred.h, bottomAnchored: margin != null, cells };
}
