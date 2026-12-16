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
