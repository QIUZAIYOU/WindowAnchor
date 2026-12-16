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
 * The rectangle a rule will actually place relative to its monitor's physical top-left.
 * Maximized rules fill the work area, not the saved normal rectangle used when restoring.
 */
export function monitorWindowRect(effective, monitor) {
  if (!effective || !monitor?.bounds || !monitor?.work) return null;
  const bounds = monitor.bounds;
  if (effective.maximized) {
    const width = monitor.work.right - monitor.work.left;
    const height = monitor.work.bottom - monitor.work.top;
    if (![monitor.work.left, monitor.work.top, width, height].every(Number.isSafeInteger) || width <= 0 || height <= 0) return null;
    return { left: monitor.work.left - bounds.left, top: monitor.work.top - bounds.top, width, height, maximized: true };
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
