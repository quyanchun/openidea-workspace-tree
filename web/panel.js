const byId = (id) => document.getElementById(id);
const viewport = byId('viewport');
const tree = byId('projects');
const menu = byId('options');
const editor = byId('editor');
const nameInput = byId('edit-value');
const targetSelect = byId('move-target');
const status = byId('status');
const rootDrop = byId('root-drop');
const expanded = new Set();
const bridge = window.openidea;
let nodes = [];
let selected = null;
let loaded = false;
let sequence = 0;
let pending = null;
let editing = null;
let drag = null;
let noticeTimer = null;

function make(tag, classes, text) {
  const element = document.createElement(tag);
  if (classes) element.className = classes;
  if (text !== undefined) element.textContent = text;
  return element;
}

function icon(name, classes = '') {
  const img = make('img', classes);
  img.src = `icons/${name}.svg`;
  img.alt = '';
  img.draggable = false;
  return img;
}

function iconButton(name, label, classes) {
  const button = make('button', `icon-button ${classes}`);
  button.type = 'button';
  button.title = label;
  button.setAttribute('aria-label', label);
  button.append(icon(name));
  return button;
}

function tell(message = '', error = false) {
  clearTimeout(noticeTimer);
  status.hidden = !message;
  status.textContent = message;
  status.classList.toggle('error', error);
  if (message && !error) noticeTimer = setTimeout(() => tell(), 2400);
}

function request(op, payload = {}) {
  if (!bridge || pending) return;
  tell();
  const id = String(++sequence);
  const timeout = op !== 'addProject' && setTimeout(() => {
    if (pending?.id !== id) return;
    pending = null;
    if (!loaded) byId('empty').textContent = '未能读取项目树。请确认当前工程已受信任，然后重新打开侧栏。';
    else tell('操作未收到确认。请重新打开侧栏刷新。', true);
  }, 15000);
  pending = { id, op, timeout };
  bridge.postMessage(JSON.stringify({ id, op, ...payload }));
}

function receive(text) {
  let reply;
  try { reply = JSON.parse(text); } catch { return; }
  if (!pending || reply.id !== pending.id) return;
  clearTimeout(pending.timeout);
  const { op } = pending;
  pending = null;
  if (reply.error) {
    tell(reply.error, true);
    if (!loaded) byId('empty').textContent = '无法读取项目树。';
    return;
  }
  nodes = reply.nodes;
  if (!loaded) {
    const first = nodes.find((node) => node.kind === 'group' && node.parent === null);
    if (first) expanded.add(first.id);
  }
  loaded = true;
  if (op === 'importRecent') {
    tell(reply.imported > 0 ? `已导入 ${reply.imported} 个最近工程。` : '没有新的最近工程可导入。');
  }
  if (op === 'remove' && !nodes.some((node) => node.id === selected)) selected = null;
  if (reply.selected !== null) {
    const node = nodes.find((item) => item.id === reply.selected);
    if (node && node.parent !== null) expanded.add(node.parent);
    if (node?.kind === 'group' && op === 'newGroup') expanded.add(node.id);
    if (node?.kind === 'project') selected = node.id;
  }
  render();
}

function closeMenu(restoreFocus = false) {
  menu.hidden = true;
  menu.anchor?.setAttribute('aria-expanded', 'false');
  if (restoreFocus) menu.anchor?.focus();
  menu.anchor = null;
}

function nodeActions(node) {
  return node.kind === 'group'
    ? [
        ['新建子分组', () => editName('newGroup', node)],
        ['添加工程', () => request('addProject', { parent: node.id })],
        ['重命名分组', () => editName('rename', node)],
      ]
    : [
        ['修改显示名', () => editName('rename', node)],
        ['移动到分组…', () => moveDialog(node)],
        ['从项目树移除', () => request('remove', { node: node.id })],
      ];
}

function showMenu(actions, anchor, point) {
  if (!point && menu.anchor === anchor && !menu.hidden) return closeMenu(true);
  closeMenu();
  menu.replaceChildren(...actions.map(([label, run]) => {
    const button = make('button', '', label);
    button.type = 'button';
    button.addEventListener('click', () => {
      closeMenu();
      anchor.focus();
      run();
    });
    return button;
  }));
  const rect = anchor.getBoundingClientRect();
  menu.anchor = anchor;
  anchor.setAttribute('aria-expanded', 'true');
  menu.hidden = false;
  const left = point?.x ?? (anchor === treeOptions ? rect.left : rect.right - menu.offsetWidth);
  const top = point?.y ?? rect.bottom + 2;
  menu.style.left = `${Math.max(6, Math.min(left, innerWidth - menu.offsetWidth - 6))}px`;
  menu.style.top = `${Math.max(5, Math.min(top, innerHeight - menu.offsetHeight - 5))}px`;
  menu.firstElementChild.focus();
}

function moreButton(node, row) {
  const button = iconButton('more', `${node.name}的操作`, 'more');
  button.dataset.focus = `menu-${node.id}`;
  button.setAttribute('aria-expanded', 'false');
  button.addEventListener('click', () => showMenu(nodeActions(node), button));
  row.addEventListener('contextmenu', (event) => {
    event.preventDefault();
    event.stopPropagation();
    const point = event.clientX || event.clientY ? { x: event.clientX, y: event.clientY } : undefined;
    showMenu(nodeActions(node), button, point);
  });
  return button;
}

function projectCard(node) {
  const card = make('div', `card${node.id === selected ? ' selected' : ''}`);
  const grip = iconButton('grip', `长按拖动 ${node.name}，或按回车移动`, 'grip');
  grip.addEventListener('pointerdown', (event) => startDrag(event, node, card, grip));
  grip.addEventListener('keydown', (event) => {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    event.preventDefault();
    moveDialog(node);
  });
  const content = make('div', 'card-content');
  const name = make('span', 'title', node.name);
  const folder = make('span', 'folder', node.folder);
  name.title = node.name;
  folder.title = node.path;
  content.append(name);
  if (node.stack) {
    const className = node.stack.toLowerCase().replaceAll(' ', '-');
    content.append(make('span', `tech ${className}`, node.stack));
  }
  const open = iconButton('open', `在新窗口打开 ${node.name}`, 'open-project');
  open.dataset.focus = `open-${node.id}`;
  content.append(folder, open);
  content.addEventListener('click', (event) => {
    if (open.contains(event.target)) return;
    selected = node.id;
    tree.querySelector('.card.selected')?.classList.remove('selected');
    card.classList.add('selected');
  });
  open.addEventListener('click', () => request('open', { node: node.id }));
  card.append(grip, content, moreButton(node, card));
  return card;
}

function render() {
  closeMenu();
  const focused = document.activeElement?.dataset.focus;
  const query = byId('search').value.trim().toLowerCase();
  const children = new Map();
  for (const node of nodes) {
    if (!children.has(node.parent)) children.set(node.parent, []);
    children.get(node.parent).push(node);
  }

  function renderLevel(parent, showAll) {
    const rows = [];
    const level = children.get(parent) ?? [];
    for (const node of level) {
      const match = [node.name, node.folder, node.stack].some((name) => name?.toLowerCase().includes(query));
      const row = make('li', 'tree-row');
      row.dataset.node = String(node.id);
      if (node.kind === 'project') {
        if (!showAll && !match) continue;
        row.append(projectCard(node));
      } else {
        const descendants = query ? renderLevel(node.id, showAll || match) : null;
        if (!showAll && !match && !descendants?.length) continue;
        const isOpen = Boolean(query) || expanded.has(node.id);
        const group = make('div', 'group');
        const toggle = make('button', 'group-toggle');
        toggle.type = 'button';
        toggle.title = node.directory ?? node.name;
        toggle.dataset.focus = `group-${node.id}`;
        toggle.setAttribute('aria-expanded', String(isOpen));
        toggle.append(icon('chevron', 'arrow'), icon('folder'), make('span', 'group-title', node.name));
        toggle.addEventListener('click', () => {
          if (query) byId('search').value = '';
          if (isOpen && !query) expanded.delete(node.id);
          else expanded.add(node.id);
          render();
        });
        group.append(toggle, moreButton(node, group));
        row.append(group);
        if (isOpen) {
          const branch = make('ul', 'branch');
          const items = descendants ?? renderLevel(node.id, true);
          if (!items.length) {
            const entry = make('li', '', '拖入工程，或从分组菜单添加');
            entry.className = 'empty';
            branch.append(entry);
          } else branch.append(...items);
          row.append(branch);
        }
      }
      rows.push(row);
    }
    return rows;
  }

  const rows = renderLevel(null, !query);
  tree.replaceChildren(...rows);
  const empty = byId('empty');
  empty.hidden = rows.length > 0;
  empty.textContent = query ? '没有匹配的工程或分组。' : '新建分组，或添加一个本地工程。';
  if (focused) tree.querySelector(`[data-focus="${focused}"]`)?.focus({ preventScroll: true });
}

function editName(op, node = null) {
  editing = { op, node };
  byId('edit-title').textContent = op === 'newGroup'
    ? (node ? '新建子分组' : '新建分组')
    : (node.kind === 'group' ? '重命名分组' : '修改显示名');
  byId('edit-label').textContent = node?.kind === 'project' ? '显示名称' : '分组名称';
  nameInput.hidden = false;
  nameInput.required = node?.kind !== 'project';
  targetSelect.hidden = true;
  nameInput.value = op === 'rename' ? node.name : '';
  byId('edit-hint').textContent = node?.kind === 'project' ? `原文件夹：${node.folder}。留空恢复默认。` : '';
  byId('edit-submit').textContent = op === 'newGroup' ? '创建' : '保存';
  editor.showModal();
  nameInput.select();
}

function moveDialog(node) {
  editing = { op: 'move', node };
  byId('edit-title').textContent = `移动「${node.name}」`;
  byId('edit-label').textContent = '目标分组';
  byId('edit-label').htmlFor = 'move-target';
  byId('edit-hint').textContent = '';
  byId('edit-submit').textContent = '移动';
  nameInput.hidden = true;
  nameInput.required = false;
  targetSelect.hidden = false;
  const options = [new Option('未分组', '')];
  const groups = new Map(nodes.filter((item) => item.kind === 'group').map((item) => [item.id, item]));
  for (const group of groups.values()) {
    const path = [group.name];
    let parent = group.parent;
    while (parent !== null) {
      const ancestor = groups.get(parent);
      if (!ancestor) break;
      path.unshift(ancestor.name);
      parent = ancestor.parent;
    }
    options.push(new Option(path.join(' › '), String(group.id)));
  }
  targetSelect.replaceChildren(...options);
  targetSelect.value = node.parent === null ? '' : String(node.parent);
  editor.showModal();
  targetSelect.focus();
}

function startDrag(event, node, card, grip) {
  if (event.button !== 0 || drag || pending) return;
  event.preventDefault();
  closeMenu();
  grip.setPointerCapture(event.pointerId);
  const controller = new AbortController();
  const state = { node, card, grip, id: event.pointerId, x: event.clientX, y: event.clientY, controller };
  const startX = state.x;
  const startY = state.y;
  drag = state;
  const { signal } = controller;
  grip.addEventListener('pointermove', (move) => {
    state.x = move.clientX;
    state.y = move.clientY;
    if (!state.preview && Math.hypot(state.x - startX, state.y - startY) >= 5) beginDrag(state);
  }, { signal });
  grip.addEventListener('pointerup', (up) => {
    if (state.preview) {
      state.x = up.clientX;
      state.y = up.clientY;
    }
    stopDrag(true);
  }, { signal });
  grip.addEventListener('pointercancel', () => stopDrag(false), { signal });
  grip.addEventListener('lostpointercapture', () => stopDrag(false), { signal });
  state.hold = setTimeout(() => beginDrag(state), 260);
}

function beginDrag(state) {
  clearTimeout(state.hold);
  state.preview = make('div', 'drag-preview', state.node.name);
  state.hint = make('span', 'drag-hint');
  state.preview.append(state.hint);
  document.body.append(state.preview);
  rootDrop.hidden = state.node.parent === null;
  state.card.classList.add('drag-source');
  drawDrag(state);
}

function siblingDrop(row, side, moving) {
  const item = nodes.find((node) => node.id === Number(row.dataset.node));
  if (!item || item.id === moving.id) return null;
  const after = side === 'after';
  const before = after ? nodes.slice(nodes.indexOf(item) + 1)
    .find((node) => node.parent === item.parent && node.id !== moving.id)?.id ?? null : item.id;
  return {
    element: row, style: `drop-${side}`, parent: item.parent, before,
    hint: `排在「${item.name}」${after ? '后面' : '前面'}`,
  };
}

function dropPosition(state) {
  const hit = document.elementFromPoint(state.x, state.y);
  if (hit && rootDrop.contains(hit)) {
    return { element: rootDrop, style: 'drop-target', parent: null, before: null, hint: '移到根层末尾' };
  }
  if (!hit || !viewport.contains(hit)) return null;
  const surface = hit.closest('.group, .card');
  if (surface) {
    const row = surface.closest('.tree-row');
    const bounds = surface.getBoundingClientRect();
    const fraction = (state.y - bounds.top) / bounds.height;
    if (surface.classList.contains('group') && fraction >= 0.28 && fraction <= 0.72) {
      const parent = Number(row.dataset.node);
      return {
        element: surface, style: 'drop-target', parent, before: null,
        hint: `移入「${surface.querySelector('.group-title').textContent}」`,
      };
    }
    return siblingDrop(row, fraction < 0.5 ? 'before' : 'after', state.node);
  }
  const list = hit.closest('.tree, .branch') ?? tree;
  const rows = [...list.children].filter((row) => row.dataset.node && Number(row.dataset.node) !== state.node.id);
  const next = rows.find((row) => row.getBoundingClientRect().top > state.y);
  if (next) return siblingDrop(next, 'before', state.node);
  const last = rows.at(-1);
  return last ? siblingDrop(last, 'after', state.node) : null;
}

function drawDrag(state) {
  const bounds = viewport.getBoundingClientRect();
  if (state.y > bounds.bottom - 28 && state.y <= bounds.bottom) viewport.scrollTop += 7;
  else if (state.y < bounds.top + 28 && state.y >= bounds.top) viewport.scrollTop -= 7;
  const target = dropPosition(state);
  if (target?.element !== state.target?.element || target?.style !== state.target?.style) {
    if (state.target) state.target.element.classList.remove(state.target.style);
    if (target) target.element.classList.add(target.style);
    state.hint.textContent = target?.hint ?? '';
    state.target = target;
  }
  state.preview.style.left = `${Math.max(5, Math.min(state.x + 10, innerWidth - state.preview.offsetWidth - 5))}px`;
  state.preview.style.top = `${Math.max(5, Math.min(state.y + 10, innerHeight - state.preview.offsetHeight - 5))}px`;
  state.frame = requestAnimationFrame(() => drawDrag(state));
}

function stopDrag(commit) {
  const state = drag;
  if (!state) return;
  drag = null;
  clearTimeout(state.hold);
  cancelAnimationFrame(state.frame);
  state.controller.abort();
  if (state.grip.hasPointerCapture(state.id)) state.grip.releasePointerCapture(state.id);
  const target = commit && state.preview ? dropPosition(state) : null;
  state.preview?.remove();
  if (state.target) state.target.element.classList.remove(state.target.style);
  state.card.classList.remove('drag-source');
  rootDrop.hidden = true;
  if (target) request('move', { node: state.node.id, parent: target.parent, before: target.before });
}

const treeOptions = byId('tree-options');
treeOptions.addEventListener('click', () => showMenu([
  ['新建分组', () => editName('newGroup')],
  ['添加工程…', () => request('addProject', { parent: null })],
  ['导入最近项目', () => request('importRecent')],
], treeOptions));
byId('search').addEventListener('input', () => { if (loaded) render(); });
byId('edit-cancel').addEventListener('click', () => editor.close());
byId('edit-form').addEventListener('submit', (event) => {
  event.preventDefault();
  const { op, node } = editing;
  const name = nameInput.value.trim();
  if (op !== 'move' && !name && nameInput.required) {
    nameInput.value = name;
    nameInput.reportValidity();
    return;
  }
  const payload = op === 'move'
    ? { node: node.id, parent: targetSelect.value ? Number(targetSelect.value) : null }
    : op === 'rename' ? { node: node.id, name } : { name, parent: node?.id ?? null };
  editor.close();
  if (op === 'move' && payload.parent === node.parent) return;
  request(op, payload);
});
editor.addEventListener('close', () => { byId('edit-label').htmlFor = 'edit-value'; });
document.addEventListener('pointerdown', (event) => {
  if (!menu.hidden && !menu.contains(event.target) && !menu.anchor?.contains(event.target)) closeMenu();
});
document.addEventListener('keydown', (event) => {
  if (event.key === 'Escape') {
    if (!menu.hidden) closeMenu(true);
    if (drag) stopDrag(false);
  }
  if (!menu.hidden && menu.contains(event.target) && ['ArrowDown', 'ArrowUp'].includes(event.key)) {
    const step = event.key === 'ArrowDown' ? 1 : -1;
    const buttons = [...menu.children];
    buttons[(buttons.indexOf(event.target) + step + buttons.length) % buttons.length]?.focus();
    event.preventDefault();
  }
});
viewport.addEventListener('scroll', () => closeMenu());
window.addEventListener('blur', () => closeMenu());
if (bridge) {
  bridge.onMessage(receive);
  request('load');
} else {
  byId('empty').textContent = '请在 OpenIDEA 的项目树工具窗口中打开。';
}
