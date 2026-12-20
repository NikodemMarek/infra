(() => {
  const openIds = new Set();
  const kept = new Map();
  const each = (root, fn) => root.querySelectorAll('details[id]').forEach(fn);
  const fields = (root, selector) => [...root.querySelectorAll(selector)];

  const record = (root) => {
    const active = document.activeElement;
    return {
      radios: fields(root, 'input[type=radio]:checked').map((r) => [r.name, r.value]),
      texts: fields(root, 'textarea[name]').filter((t) => t.value).map((t) => [t.name, t.value]),
      focus: root.contains(active) && active.name
        ? { name: active.name, start: active.selectionStart, end: active.selectionEnd }
        : null,
    };
  };

  const restore = (root, state) => {
    state.radios.forEach(([name, value]) => {
      const radio = fields(root, 'input[type=radio]').find((r) => r.name === name && r.value === value);
      if (radio) radio.checked = true;
    });
    state.texts.forEach(([name, value]) => {
      const text = fields(root, 'textarea[name]').find((t) => t.name === name);
      if (text) text.value = value;
    });
    const target = state.focus && fields(root, 'input[name],textarea[name]')
      .find((f) => f.name === state.focus.name && (f.type !== 'radio' || f.checked));
    if (target) {
      target.focus();
      if (state.focus.start !== null && target.setSelectionRange) {
        target.setSelectionRange(state.focus.start, state.focus.end);
      }
    }
  };

  document.addEventListener('htmx:sseBeforeMessage', (e) => {
    each(e.target, (d) => (d.open ? openIds.add(d.id) : openIds.delete(d.id)));
    kept.set(e.target.id, record(e.target));
  });

  document.addEventListener('htmx:afterSwap', (e) => {
    if (!e.target.hasAttribute('sse-swap')) return;
    each(e.target, (d) => { d.open = openIds.has(d.id); });
    const state = kept.get(e.target.id);
    if (state) restore(e.target, state);
  });

  document.addEventListener('submit', async (e) => {
    const form = e.target;
    if (!form.matches('form.answer')) return;
    e.preventDefault();
    const answers = {};
    const labels = {};
    fields(form, 'input[type=radio]:checked, textarea[name]')
      .filter((f) => f.value.trim())
      .forEach((f) => {
        answers[f.name] = f.value;
        labels[f.name] = form.dataset.label;
      });
    const note = form.querySelector('.note');
    const send = form.querySelector('button[type=submit]');
    send.disabled = true;
    try {
      const response = await fetch(form.dataset.submit, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ notes: [], answers, labels, message: '' }),
      });
      const body = await response.json().catch(() => ({}));
      note.textContent = response.ok ? 'Sent.' : body.error || `Error ${response.status}`;
      send.disabled = response.ok;
    } catch (error) {
      note.textContent = String(error);
      send.disabled = false;
    }
  });
})();
