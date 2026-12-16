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
