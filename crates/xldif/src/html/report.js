(function () {
  'use strict';
  var body = document.body, data = JSON.parse(document.getElementById('data').textContent);
  var tip = document.getElementById('tip'), pos = document.getElementById('pos');
  // The current change's description, apart from the tooltip, which
  // hovering refills with other changes.
  var desc = document.getElementById('desc');
  var sheets = [].slice.call(document.querySelectorAll('section.sheet'));
  var links = [].slice.call(document.querySelectorAll('nav a[data-t]'));
  var current = 0, stops = [], at = -1;
  // The element the pinned tooltip belongs to, and what it describes.
  var pinned = null, pinnedWith = null;

  // Each cell change shows only while its filter is on: formatting (1),
  // a calculated value (2), a typed value (4), a formula (8). `mask` is
  // the filters on, as the page's classes number them; `bit` decides as
  // the report's `filter_of` does.
  var filters = [[1, 'fmt', 'fmtck'], [2, 'res', 'resck'], [4, 'inp', 'inpck'], [8, 'frm', 'frmck']].map(function (f) {
    return { bit: f[0], cls: f[1], box: document.getElementById(f[2]) };
  });
  var mask = 0;
  filters.forEach(function (f) { if (body.classList.contains(f.cls)) mask |= f.bit; });
  var fmt = data.sheets.map(function (x) { var set = {}; (x.fmt || []).forEach(function (i) { set[i] = 1; }); return set; });
  function bit(s, i) { var c = data.sheets[s].changes[i]; return fmt[s][i] ? 1 : c.kind === 'value' ? (c.computed ? 2 : 4) : c.kind === 'formula' ? 8 : 0; }
  function shown(s, i) { if (!data.sheets[s] || !data.sheets[s].changes[i]) return true; var b = bit(s, i); return !b || (mask & b) !== 0; }
  // A row near a change the view shows.
  function near(tr) { return tr.classList.contains('x') || filters.some(function (f) { return (mask & f.bit) && tr.classList.contains('y' + f.bit); }); }

  var KIND = { value: '값', formula: '수식', format: '서식', row: '행', column: '열', merge: '병합', comment: '메모', validation: '데이터 유효성', conditionalFormat: '조건부 서식', hyperlink: '하이퍼링크', sheet: '시트', name: '이름 정의', theme: '테마', externalLink: '외부 연결' };
  var STATUS = { changed: '변경', onlyBase: '삭제', onlyOther: '추가', moved: '이동', same: '같음' };
  function kindOf(c) { return c.kind === 'value' ? (c.computed ? '계산값' : '입력값') : KIND[c.kind] || c.kind; }
  function statusOf(c) { return c.status === 'onlyBase' ? 'removed' : c.status === 'onlyOther' ? 'added' : c.status === 'moved' ? 'moved' : 'changed'; }

  function esc(s) { return String(s).replace(/[&<>"]/g, function (c) { return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]; }); }
  // A number as Excel's General shows it: no binary noise past 15 digits.
  function plain(n) { return String(Number(n.toPrecision(15))); }
  // One side of a value or formula change: the formula, else the text a
  // number shows (or its date), else the value. Marks index the formula
  // or text value, as the report's `shown` does.
  function val(l) {
    if (!l) return '';
    if (l.formula !== undefined) return '=' + l.formula;
    if (typeof l.value === 'number') return l.display || l.date || plain(l.value);
    if (l.value !== undefined) return typeof l.value === 'string' ? l.value : String(l.value);
    return l.text || '';
  }
  function raw(l) { return l && typeof l.value === 'number' ? plain(l.value) : ''; }
  function where(l) { if (!l) return '–'; return l.range || l.cell || (l.row !== undefined ? l.row + '행' : '') || (l.column ? l.column + '열' : '') || ''; }
  // Where a change is on each side, once when the two agree.
  function span(c) { var b = where(c.base), o = where(c.other); return b === o ? b : b + ' → ' + o; }
  function blank(t) { return t === '' || t == null ? '—' : String(t); }
  function isFormula(c) { return !!((c.base && c.base.formula !== undefined) || (c.other && c.other.formula !== undefined)); }

  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }
  // Text as code when it is a formula, so that its tokens line up.
  function textEl(tag, cls, text, code) {
    var e = el(tag, cls);
    if (code) e.appendChild(el('code', null, text)); else e.textContent = text;
    return e;
  }
  // The two texts as one (`parts` from the comparison: 0 both have it,
  // 1 only the base, 2 only the other): removed parts struck through,
  // added parts after them. The spoken labels stand in for the colours
  // where only the text is read.
  function merged(b, o, parts, code) {
    var p = el('p', 'tip-merged'), box = code ? p.appendChild(el('code')) : p;
    parts.forEach(function (m) {
      var text = m[0] === 2 ? o.slice(m[1], m[2]) : b.slice(m[1], m[2]);
      if (m[0] === 0) return box.appendChild(document.createTextNode(text));
      var old = m[0] === 1, edit = el(old ? 'del' : 'ins');
      edit.appendChild(el('span', 'spoken', old ? '[삭제: ' : '[추가: '));
      edit.appendChild(document.createTextNode(text));
      edit.appendChild(el('span', 'spoken', ']'));
      box.appendChild(edit);
    });
    return p;
  }
  // Two values: short ones on one line, a pair that shares enough as one
  // text with its changes marked, anything else as a before/after list.
  function values(box, a, b, parts, code) {
    var short = a.length <= 24 && b.length <= 24 && a.indexOf('\n') < 0 && b.indexOf('\n') < 0;
    if (short) {
      var line = el('div', 'tip-values');
      line.appendChild(textEl('span', 'tip-old', blank(a), code));
      line.appendChild(el('span', 'tip-arrow', '→'));
      line.appendChild(textEl('span', 'tip-new', blank(b), code));
      box.appendChild(line);
    } else if (parts) {
      box.appendChild(merged(a, b, parts, code));
    } else {
      var grid = el('dl', 'tip-long');
      grid.appendChild(el('dt', null, '이전'));
      grid.appendChild(textEl('dd', 'tip-old', blank(a), code));
      grid.appendChild(el('dt', null, '이후'));
      grid.appendChild(textEl('dd', 'tip-new', blank(b), code));
      box.appendChild(grid);
    }
  }
  function prop(table, name, a, b, code) {
    var tr = el('tr');
    tr.appendChild(el('th', null, name));
    tr.appendChild(textEl('td', 'tip-old', blank(a), code));
    tr.appendChild(el('td', 'tip-arrow', '→'));
    tr.appendChild(textEl('td', 'tip-new', blank(b), code));
    table.appendChild(tr);
  }
  // A change: its head (kind, status, where), then what changed. `s` is
  // its sheet, or -1 for a workbook change.
  function describe(c, s, i, box) {
    var sheet = data.sheets[s] || {}, marks = sheet.marks || {}, dif = (sheet.dif || {})[i];
    var row = el('div', 'tip-diff s-' + statusOf(c) + (c.kind === 'format' ? ' k-format' : ''));
    var head = el('div', 'tip-head');
    head.appendChild(el('span', 'tip-kind', kindOf(c)));
    head.appendChild(el('span', 'tip-status', STATUS[c.status] || c.status));
    head.appendChild(el('span', 'tip-at', s < 0 ? c.id : span(c)));
    row.appendChild(head);
    var table = el('table', 'tip-props');
    if (c.kind === 'value' || c.kind === 'formula') {
      values(row, val(c.base), val(c.other), marks[i], isFormula(c));
      if (dif) {
        var line = el('div', 'tip-dif');
        var d = line.appendChild(el('span', null, '차이 '));
        d.appendChild(el('b', null, dif.text));
        var p = line.appendChild(el('span', null, '증감률 '));
        p.appendChild(el('b', null, dif.pct || '—'));
        if (!dif.pct) p.appendChild(document.createTextNode(' (이전 값 0)'));
        row.appendChild(line);
      }
      // Two numbers whose formats show them alike (1,235 and 1,235 for
      // 1234.5 and 1235.4): the stored values say how they differ.
      var rb = raw(c.base), ro = raw(c.other);
      if ((rb || ro) && val(c.base) === val(c.other)) prop(table, '저장된 값', rb, ro);
      if (c.expected) prop(table, '예상 수식', '', '=' + c.expected, true);
    }
    (c.properties || []).forEach(function (p, k) {
      var parts = marks[i + '.' + k];
      if (parts) {
        var tr = el('tr'), td = el('td');
        tr.appendChild(el('th', null, p.name));
        td.colSpan = 3;
        td.appendChild(merged(String(p.base), String(p.other), parts)).style.margin = '0';
        tr.appendChild(td);
        table.appendChild(tr);
      } else {
        prop(table, p.name, p.base, p.other);
      }
    });
    if (s < 0 && !(c.properties || []).length) {
      var t = (c.other && (c.other.text || val(c.other))) || (c.base && (c.base.text || val(c.base)));
      if (t) prop(table, '내용', c.base ? val(c.base) || c.base.text : '', c.other ? val(c.other) || c.other.text : '');
    } else if (!(c.properties || []).length && c.kind !== 'value' && c.kind !== 'formula') {
      var text = (c.other && c.other.text) || (c.base && c.base.text);
      if (text) { var tr2 = el('tr'); tr2.appendChild(el('th', null, '내용')); var td2 = el('td', null, text); td2.colSpan = 3; tr2.appendChild(td2); table.appendChild(tr2); }
    }
    if (table.rows.length) row.appendChild(table);
    box.appendChild(row);
  }
  // The selected cell as each grid has it, where that adds to the changes
  // `cs` described above it: its address when no heading names it, and its
  // formula when no change shows one.
  function formulaOf(td) { return td.getAttribute('data-f') || (td.tip ? td.formula : td.title) || ''; }
  function cell(stop, cs, box) {
    if (!stop || stop.row < 0 || stop.col < 1) return;
    var view = sheets[current].view, sides = { b: null, o: null };
    (view.rows[stop.row] || []).forEach(function (tr) {
      var td = tr.children[stop.col];
      if (!td || td.classList.contains('void') || tr.classList.contains('fold')) return;
      var head = tr.closest('table').tHead.rows[0].children[stop.col];
      sides[tr.closest('.pane').classList.contains('b') ? 'b' : 'o'] = { at: head.textContent + tr.firstChild.textContent, formula: formulaOf(td), text: td.textContent };
    });
    if (!sides.b && !sides.o) return;
    function get(side, key) { return sides[side] ? blank(sides[side][key]) : '—'; }
    var table = el('table', 'tip-props');
    if (!cs.some(function (c) { return where(c.base) === get('b', 'at') || where(c.other) === get('o', 'at'); })) prop(table, '셀', get('b', 'at'), get('o', 'at'));
    var vf = cs.filter(function (c) { return c.kind === 'value' || c.kind === 'formula'; });
    // A value change on a formula cell (its result moved) has no formula,
    // and a change folded over a range has its first cell's.
    if (((sides.b && sides.b.formula) || (sides.o && sides.o.formula)) && !vf.some(function (c) { return isFormula(c) && blank(val(c.base)) === get('b', 'formula') && blank(val(c.other)) === get('o', 'formula'); })) {
      prop(table, '수식', get('b', 'formula'), get('o', 'formula'), true);
    }
    // What the cell shows, when no value above says it: a changed
    // formula's result.
    var tb = get('b', 'text'), to = get('o', 'text');
    if ((tb !== '—' || to !== '—') && !vf.some(function (c) { return blank(val(c.base)) === tb && blank(val(c.other)) === to; })) prop(table, '표시', tb, to);
    if (!table.rows.length) return;
    var wrap = el('div', 'tip-cell');
    wrap.appendChild(table);
    box.appendChild(wrap);
  }
  // Fills the tooltip with changes `ids` of sheet `s` (-1: the workbook's)
  // and puts it by `anchor`.
  function fill(ids, s, stop) {
    tip.textContent = '';
    var list = s < 0 ? data.objects : data.sheets[s] ? data.sheets[s].changes : [];
    // A hover shows a few; the pinned tooltip scrolls, so it holds more.
    var room = tip.classList.contains('pinned') ? 50 : 4;
    ids.slice(0, room).forEach(function (i) { describe(list[i], s, i, tip); });
    if (ids.length > room) tip.appendChild(el('div', 'tip-more', '외 ' + (ids.length - room) + '건' + (room < 50 ? ' (클릭하면 더 보입니다)' : '')));
    if (s >= 0) cell(stop, ids.map(function (i) { return list[i]; }), tip);
  }
  function place(anchor) {
    var r = anchor.getBoundingClientRect();
    // An anchor scrolled out of its pane takes its tooltip with it, which
    // would otherwise float over the band and block its controls.
    var pane = anchor.closest('.pane, ul.off');
    if (pane) {
      var p = pane.getBoundingClientRect();
      if (r.bottom <= p.top || r.top >= p.bottom || r.right <= p.left || r.left >= p.right) { tip.hidden = true; return; }
    }
    tip.hidden = false;
    var w = tip.offsetWidth, h = tip.offsetHeight;
    var x = Math.min(Math.max(8, r.left), window.innerWidth - w - 8);
    var y = r.bottom + 8;
    if (y + h > window.innerHeight - 8) y = Math.max(8, r.top - h - 8);
    tip.style.left = x + 'px';
    tip.style.top = y + 'px';
  }
  function hide() { tip.hidden = true; tip.classList.remove('pinned'); }
  function unpin() {
    if (pinned) pinned.removeAttribute('aria-describedby');
    pinned = null; pinnedWith = null;
    hide();
  }
  function pin(anchor, ids, s, stop) {
    if (pinned) pinned.removeAttribute('aria-describedby');
    pinned = anchor; pinnedWith = [ids, s, stop];
    tip.classList.add('pinned');
    fill(ids, s, stop);
    place(anchor);
    desc.textContent = tip.innerText;
    anchor.setAttribute('aria-describedby', 'desc');
  }
  function restore() {
    if (!pinned) return hide();
    tip.classList.add('pinned');
    fill(pinnedWith[0], pinnedWith[1], pinnedWith[2]);
    place(pinned);
  }

  // The list of changes with no place in a cell, under the grids.
  function line(c, i, s) {
    var detail = s < 0 ? (c.properties || []).map(function (p) { return p.name + ': ' + p.base + ' → ' + p.other; }).join('; ') || val(c.other) || val(c.base) : '';
    return '<li data-n="' + i + '" data-s="' + statusOf(c) + '"><b>' + esc(kindOf(c)) + '</b>' + esc(s < 0 ? c.id : span(c)) + '<span class="status">' + esc(STATUS[c.status] || c.status) + '</span>' + (detail ? '<span class="detail">' + esc(detail) + '</span>' : '') + '</li>';
  }
  function offList(s) {
    var sec = sheets[s], ul = sec.querySelector('ul.off');
    var title = sec.querySelector('.off-title');
    if (title) title.remove();
    if (sec.classList.contains('wb')) {
      ul.innerHTML = data.objects.map(function (c, i) { return line(c, i, -1); }).join('');
      ul.hidden = !data.objects.length;
      return;
    }
    // Every change the grid does not mark (sheet properties, formatting
    // of rows with no values, changes too large to mark) is listed here.
    var sheet = data.sheets[s], all = sec.querySelector('[data-nogrid]'), rest = [], marked = load(sec, s).marked;
    (sheet ? sheet.changes : []).forEach(function (c, i) { if ((all || !marked[i]) && shown(s, i)) rest.push(i); });
    ul.innerHTML = rest.map(function (i) { return line(sheet.changes[i], i, s); }).join('');
    ul.hidden = !rest.length;
    if (rest.length) ul.insertAdjacentHTML('beforebegin', '<p class="off-title">' + (all ? '이 시트의 변경' : '셀에 표시되지 않은 변경') + ' ' + rest.length + '건</p>');
  }

  // A sheet's content waits in a <template> until the sheet is first
  // opened; its grids are then read once into `sec.view`:
  // - stops: every place a change shows, on either side (column headers,
  //   row headers, cells), top to bottom, left to right. A place on both
  //   sides is one stop (the other side's element); a change only on the
  //   base side (a removed comment) still gets a stop.
  // - index: 'row:col' → its stop; rows: row → its <tr> in each pane;
  //   heads: each pane's header row; marked: the changes the grid marks.
  // Only the changes shown count, so a sheet has one view for each set of
  // filters; `sec.view` is the one in use.
  function load(sec, s) {
    sec.views = sec.views || {};
    var mode = mask;
    if (sec.views[mode]) return sec.view = sec.views[mode];
    var t = sec.querySelector('template');
    if (t) { sec.insertBefore(t.content, t); sec.removeChild(t); }
    var view = sec.view = sec.views[mode] = { stops: [], index: {}, rows: {}, heads: [], marked: {} }, seen = {};
    function add(e, owner, row, col) {
      var ids = owner.getAttribute('data-c').split(' ').filter(function (i) { return shown(s, Number(i)); });
      if (!ids.length) return;
      ids.forEach(function (i) { view.marked[i] = 1; });
      var k = row + ':' + col; if (seen[k]) return; seen[k] = 1; view.stops.push({ el: e, row: row, col: col });
    }
    ['.pane.o', '.pane.b'].forEach(function (p) {
      var pane = sec.querySelector(p); if (!pane) return;
      var head = pane.querySelector('thead tr'); view.heads.push(head);
      [].forEach.call(head.children, function (th, col) { if (th.hasAttribute('data-c')) add(th, th, -1, col); });
      [].forEach.call(pane.querySelectorAll('tbody tr'), function (tr) {
        var i = Number(tr.getAttribute('data-i'));
        (view.rows[i] = view.rows[i] || []).push(tr);
        if (tr.hasAttribute('data-c')) add(tr.firstChild, tr, i, 0);
        // Only a changed row has marked cells.
        if (tr.classList.contains('chg')) [].forEach.call(tr.children, function (td, col) { if (td.hasAttribute('data-c')) add(td, td, i, col); });
      });
    });
    view.stops.sort(function (a, b) { return a.row - b.row || a.col - b.col; });
    view.stops.forEach(function (st, k) { view.index[st.row + ':' + st.col] = k; });
    return view;
  }
  function counter() { pos.textContent = (at < 0 ? '–' : at + 1) + ' / ' + stops.length; }
  function open(s) {
    current = s;
    unpin();
    sheets.forEach(function (x, i) { x.classList.toggle('on', i === s); });
    links.forEach(function (a, i) {
      a.classList.toggle('here', i === s);
      if (i === s) {
        a.setAttribute('aria-current', 'page');
        var run = a.closest('details'); if (run) run.open = true;
        a.scrollIntoView({ block: 'nearest' });
      } else {
        a.removeAttribute('aria-current');
      }
    });
    var sec = sheets[s];
    stops = sec && !sec.classList.contains('wb') ? load(sec, s).stops : [];
    hot(null);
    at = -1;
    counter();
    if (sec) offList(s);
    var o = sec && sec.querySelector('.pane.o'), b = sec && sec.querySelector('.pane.b');
    if (o && b && !o.linked) { o.linked = true; follow(o, b); follow(b, o); }
  }
  function follow(src, dst) {
    src.addEventListener('scroll', function () {
      if (pinned) place(pinned);
      var echo = src.echo; src.echo = null;
      if (echo && echo[0] === src.scrollTop && echo[1] === src.scrollLeft) return;
      if (dst.scrollTop !== src.scrollTop || dst.scrollLeft !== src.scrollLeft) { dst.scrollTop = src.scrollTop; dst.scrollLeft = src.scrollLeft; dst.echo = [dst.scrollTop, dst.scrollLeft]; }
    }, { passive: true });
  }
  // The elements of a place in the grid, on both sides.
  function places(row, col) {
    var view = sheets[current].view, out = [];
    if (!view) return out;
    (row < 0 ? view.heads : view.rows[row] || []).forEach(function (tr) { var c = tr.children[col]; if (c) out.push(c); });
    return out;
  }
  var lit = [];
  function hot(stop) {
    lit.forEach(function (x) { x.classList.remove('hot'); }); lit = [];
    [].forEach.call(document.querySelectorAll('ul.off li.cur'), function (li) { li.classList.remove('cur'); });
    if (!stop) return;
    lit = places(stop.row, stop.col);
    lit.forEach(function (c) { c.classList.add('hot'); });
  }
  var hovered = [];
  function hov(list) {
    hovered.forEach(function (x) { x.classList.remove('hov'); });
    hovered = list;
    list.forEach(function (x) { x.classList.add('hov'); });
  }
  function ids(e) { return (e.getAttribute('data-c') || (e.parentNode && e.parentNode.getAttribute('data-c')) || '').split(' ').filter(Boolean).map(Number).filter(function (i) { return shown(current, i); }); }
  // A grid element's place: its row (-1 for the header) and column.
  function placeOf(e) {
    var tr = e.parentNode, row = tr.parentNode.tagName === 'THEAD' ? -1 : Number(tr.getAttribute('data-i'));
    return { row: row, col: [].indexOf.call(tr.children, e) };
  }
  function select(k) {
    if (!stops.length) return;
    at = (k + stops.length) % stops.length;
    var stop = stops[at], e = stop.el, pane = e.closest('.pane');
    var tr = e.closest('tr');
    if (stop.row >= 0 && body.classList.contains('only') && !near(tr)) document.getElementById('only').click();
    var r = e.getBoundingClientRect(), p = pane.getBoundingClientRect();
    if (stop.row >= 0) pane.scrollTop += r.top - p.top - pane.clientHeight / 3;
    if (r.left < p.left || r.right > p.right) pane.scrollLeft += r.left - p.left - pane.clientWidth / 3;
    hot(stop);
    counter();
    pin(e, ids(e), current, stop);
  }
  // Next or previous mark (`d` is 1 or -1). Past the sheet's last mark, or
  // before its first, the next sheet with changes in that direction opens
  // at its first mark (last going back). A sheet whose changes the grid
  // does not mark opens with nothing selected and its list showing; with
  // no other changed sheet the marks wrap around this one.
  // A station's `data-t`: 0 the same, 1 changed whatever the filters, 2
  // changed in a view that shows one of its changes.
  function count(s) { var n = 0, cs = data.sheets[s] ? data.sheets[s].changes : []; for (var i = 0; i < cs.length; i++) if (shown(s, i)) n++; return n; }
  function changed(s) { var t = links[s].getAttribute('data-t'); return t === '1' || (t === '2' && count(s) > 0); }
  // The stations' counts and the sheets changed, for the view.
  var nsheets = document.getElementById('nsheets');
  function tally() {
    var n = nsheets ? Number(nsheets.getAttribute('data-n')) : 0;
    links.forEach(function (a, s) {
      if (sheets[s] && sheets[s].classList.contains('wb')) return;
      var on = changed(s), pill = a.querySelector('.n');
      a.classList.toggle('c', !on);
      if (pill) { var k = count(s); pill.textContent = k ? k : ''; }
      if (!on && a.getAttribute('data-t') === '2') n--;
    });
    if (nsheets) { nsheets.querySelector('b').textContent = n; nsheets.hidden = n === 0; }
  }
  function step(d) {
    var k = at < 0 ? (d > 0 ? 0 : -1) : at + d;
    if (k >= 0 && k < stops.length) return select(k);
    for (var j = 1; j <= links.length; j++) {
      var s = ((current + d * j) % links.length + links.length) % links.length;
      if (!changed(s)) continue;
      open(s);
      if (stops.length) select(d > 0 ? 0 : stops.length - 1);
      return;
    }
  }
  // The first mark of the next changed sheet in direction `d` (Shift+J,
  // Shift+K), skipping the rest of this one's marks: going back too, the
  // previous sheet opens at its first mark. With no other changed sheet,
  // this one's first mark.
  function stepSheet(d) {
    for (var j = 1; j <= links.length; j++) {
      var s = ((current + d * j) % links.length + links.length) % links.length;
      if (!changed(s)) continue;
      open(s);
      if (stops.length) select(0);
      return;
    }
  }
  document.getElementById('next').onclick = function () { step(1); };
  document.getElementById('prev').onclick = function () { step(-1); };
  document.getElementById('only').onchange = function (e) { body.classList.toggle('only', e.target.checked); if (pinned) place(pinned); };
  filters.forEach(function (f) {
    f.box.checked = (mask & f.bit) !== 0;
    f.box.onchange = function () {
      mask = f.box.checked ? mask | f.bit : mask & ~f.bit;
      body.classList.toggle(f.cls, f.box.checked);
      tally();
      // Keep the selected place when the other view has a stop there too.
      var was = at >= 0 ? stops[at] : null;
      open(current);
      var k = was && sheets[current].view ? sheets[current].view.index[was.row + ':' + was.col] : undefined;
      if (k !== undefined) select(k);
    };
  });
  links.forEach(function (a, i) { a.onclick = function (e) { e.preventDefault(); open(i); }; });

  // The grid element a pointer event is on: a marked cell, a marked
  // header, a marked row's number, or a folded run.
  function target(e) {
    var t = e.target.closest && e.target.closest('td[data-c], th[data-c], tr[data-c] th.rn');
    var fold = !t && e.target.closest && e.target.closest('tr.fold[data-c]');
    if (fold) t = fold.firstChild;
    return t && t.closest('section.sheet') ? t : null;
  }
  document.addEventListener('click', function (e) {
    var t = target(e);
    if (t) {
      var p = placeOf(t), k = sheets[current].view.index[p.row + ':' + p.col];
      if (k !== undefined) select(k);
      else if (ids(t).length) pin(t, ids(t), current, p);
      return;
    }
    var li = e.target.closest && e.target.closest('ul.off li[data-n]');
    if (li) {
      hot(null);
      li.classList.add('cur');
      var wb = sheets[current].classList.contains('wb');
      pin(li, [Number(li.getAttribute('data-n'))], wb ? -1 : current, null);
    }
  });
  // Hover: the change and its counterpart on the other side light up, and
  // the tooltip shows it until the pointer leaves.
  document.addEventListener('mouseover', function (e) {
    if (tip.contains(e.target)) return;
    var t = target(e), li = !t && e.target.closest && e.target.closest('ul.off li[data-n]');
    if (t && ids(t).length) {
      var p = placeOf(t);
      hov(places(p.row, p.col));
      tip.classList.remove('pinned');
      fill(ids(t), current, p);
      place(t);
      return;
    }
    if (li) {
      hov([li]);
      tip.classList.remove('pinned');
      fill([Number(li.getAttribute('data-n'))], sheets[current].classList.contains('wb') ? -1 : current, null);
      place(li);
      return;
    }
    if (hovered.length) { hov([]); restore(); }
    // A cell too narrow for its text shows all of it as the browser's
    // tooltip, above its formula.
    var td = e.target;
    if (td.tagName !== 'TD' || td.tip || td.hasAttribute('data-c') || !td.closest('.grid') || td.scrollWidth <= td.clientWidth) return;
    td.tip = 1; td.formula = td.title; td.title = td.textContent + (td.formula ? '\n' + td.formula : '');
  });
  window.addEventListener('resize', function () { if (pinned && !tip.hidden) place(pinned); });

  // The letter typed, or with a Korean input method on (which reports J
  // as ㅓ or Process) the key's place on the keyboard. A focused checkbox
  // (a filter, once clicked) takes no text, so it keeps the shortcuts.
  function letter(e) { return /^[a-z]$/i.test(e.key) ? e.key.toLowerCase() : /^Key[A-Z]$/.test(e.code || '') ? e.code.slice(3).toLowerCase() : ''; }
  function typing(t) { return t.isContentEditable || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || (t.tagName === 'INPUT' && t.type !== 'checkbox'); }
  document.addEventListener('keydown', function (e) {
    if (typing(e.target) || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === 'Escape') { unpin(); return; }
    var k = letter(e);
    // Shift is read from the event, so Caps Lock does not change the step.
    var go = e.shiftKey ? stepSheet : step;
    if (k === 'j') go(1);
    else if (k === 'k') go(-1);
    else { var f = { f: 1, c: 2, v: 4, x: 8 }[k]; if (f) filters.forEach(function (x) { if (x.bit === f) x.box.click(); }); else return; }
    e.preventDefault();
  });
  tally();
  var first = links.findIndex(function (a, s) { return changed(s); });
  open(first < 0 ? 0 : first);
})();
