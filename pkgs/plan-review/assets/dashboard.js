(() => {
  const openIds = new Set();
  const each = (root, fn) => root.querySelectorAll('details[id]').forEach(fn);

  document.addEventListener('htmx:sseBeforeMessage', (e) =>
    each(e.target, (d) => (d.open ? openIds.add(d.id) : openIds.delete(d.id))));

  document.addEventListener('htmx:afterSwap', (e) => {
    if (e.target.hasAttribute('sse-swap')) each(e.target, (d) => { d.open = openIds.has(d.id); });
  });
})();
