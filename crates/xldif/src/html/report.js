(function () {
  'use strict';
  var body = document.body, data = JSON.parse(document.getElementById('data').textContent);
  var tip = document.getElementById('tip'), pos = document.getElementById('pos');
  // The current change's description, apart from the card, which hovering
  // refills with other changes.
  var desc = document.getElementById('desc');
  var sheets = [].slice.call(document.querySelectorAll('section.sheet'));
  var links = [].slice.call(document.querySelectorAll('nav a[data-t]'));
  // The open sheet, its stops in order (the first place in its grids of
  // every change shown, then each change listed under them), the current
  // stop, and the place selected for it: the stop's own, or another cell
  // of its change that was clicked. A stop's place in `stops` is its
  // number, on its tags and its card.
  var current = 0, stops = [], at = -1, chosen = null;
  // The element the pinned card belongs to, and what it describes.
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

  var KIND = { value: '값', formula: '수식', format: '서식', row: '행', column: '열', merge: '병합', comment: '메모', validation: '데이터 유효성', conditionalFormat: '조건부 서식', hyperlink: '하이퍼링크', table: '표', sheet: '시트', name: '이름 정의', theme: '테마', externalLink: '외부 연결' };
  // What a change's property is called. That of a row or column's own format
  // begins with `style.`.
  var PROP = {
    ranges: '적용 범위', rule: '규칙', priority: '우선순위', text: '내용', author: '작성자', refersTo: '참조 대상', target: '연결한 파일',
    visibility: '표시 상태', height: '높이', width: '너비', hidden: '숨김', resolved: '해결됨', arrayRange: '배열 수식 범위', 'text.runs': '일부 글자 서식', protection: '시트 보호',
    name: '이름', range: '범위', headerRow: '머리글 행', columns: '열', totalsRow: '요약 행',
    numberFormat: '표시 형식', style: '스타일', 'protection.locked': '잠금', 'protection.hidden': '수식 숨김',
    'font.name': '글꼴', 'font.size': '글꼴 크기', 'font.bold': '굵게', 'font.italic': '기울임꼴', 'font.underline': '밑줄', 'font.strike': '취소선', 'font.vertAlign': '첨자', 'font.color': '글꼴 색',
    'fill.pattern': '채우기 무늬', 'fill.fg': '채우기 색', 'fill.bg': '채우기 배경색', 'fill.gradient': '그라데이션',
    'border.left': '왼쪽 테두리', 'border.right': '오른쪽 테두리', 'border.top': '위쪽 테두리', 'border.bottom': '아래쪽 테두리', 'border.diagonal': '대각선', 'border.diagonalUp': '상향 대각선', 'border.diagonalDown': '하향 대각선',
    'alignment.horizontal': '가로 맞춤', 'alignment.vertical': '세로 맞춤', 'alignment.wrap': '자동 줄 바꿈', 'alignment.indent': '들여쓰기', 'alignment.rotation': '글자 방향', 'alignment.shrink': '셀에 맞춤', 'alignment.readingOrder': '텍스트 방향', 'alignment.justifyLastLine': '마지막 줄 균등 분할'
  };
  function propOf(p) { return PROP[p.name.replace(/^style\./, '')] || p.name; }
  // What a property says: the comparison's own words are put in Korean, and
  // what the workbook's author wrote stays as it is.
  var SAID = { yes: '예', no: '아니요', none: '없음', 'default': '기본값', visible: '보임', hidden: '숨김', veryhidden: '숨김(VBA로만 표시)' };
  var WRITTEN = ['ranges', 'rule', 'text', 'author', 'refersTo', 'target', 'name', 'range', 'columns'];
  function sayOf(p, text) { return WRITTEN.indexOf(p.name) < 0 && SAID.hasOwnProperty(text) ? SAID[text] : text; }
  var STATUS = { changed: '변경', onlyBase: '삭제', onlyOther: '추가', moved: '이동', same: '같음' };
  function kindOf(c) { return c.kind === 'value' ? (c.computed ? '계산값' : '입력값') : KIND[c.kind] || c.kind; }
  function statusOf(c) { return c.status === 'onlyBase' ? 'removed' : c.status === 'onlyOther' ? 'added' : c.status === 'moved' ? 'moved' : 'changed'; }
  // A change's tone: formatting has its own, as on the grid.
  function toneOf(c, s, i) { return s >= 0 && fmt[s] && fmt[s][i] ? 'fmt' : statusOf(c); }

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
  function where(l) { if (!l) return ''; return l.range || l.cell || (l.row !== undefined ? l.row + '행' : '') || (l.column ? l.column + '열' : '') || ''; }
  // Where a change is on each side, once when the two agree or one side
  // has none.
  function span(c) { return apart(where(c.base), where(c.other)); }
  function apart(b, o) { return !b || !o || b === o ? b || o : b + ' → ' + o; }
  // What a change of the workbook is about: a name, or the number by which
  // formulas name a linked file.
  function subject(c) {
    if (c.kind === 'name') return c.id.slice('name:'.length);
    if (c.kind !== 'externalLink') return '';
    var numbers = c.id.split(':').slice(1).map(function (n) { return n === '-' ? '' : '[' + n + ']'; });
    return apart(numbers[0], numbers[1]);
  }
  // A block's first row and column and its size, or null for one cell and
  // for an object's ranges, which are the object's own. Changes that repeat
  // over a block are folded into one, which names its first cell too.
  function columnNumber(col) { return col.split('').reduce(function (n, x) { return n * 26 + x.charCodeAt(0) - 64; }, 0); }
  function columnName(n) { var s = ''; for (; n > 0; n = Math.floor((n - 1) / 26)) s = String.fromCharCode(65 + (n - 1) % 26) + s; return s; }
  function block(l) {
    var m = l && l.cell && l.range && /^([A-Z]+)(\d+):([A-Z]+)(\d+)$/.exec(l.range);
    return m ? { row: +m[2], col: columnNumber(m[1]), rows: m[4] - m[2] + 1, cols: columnNumber(m[3]) - columnNumber(m[1]) + 1 } : null;
  }
  // Change `i` of sheet `s` as the card shows it at a cell, which `sides`
  // gives as each grid has it (none for a listed change: its first cell).
  // A folded change holds its first cell's address, formulas, `expected`,
  // and marks; here they are the cell's own, and `group` says what it is
  // part of.
  function seenAt(c, s, i, sides) {
    var sheet = data.sheets[s] || {}, marks = (sheet.marks || {})[i];
    var b = block(c.base), o = block(c.other), size = o || b;
    if (!size) return { c: c, i: i, marks: marks };
    // The cell's place in the block, row by row, from whichever side has it.
    function placeIn(l, side) {
      var m = l && side && /^([A-Z]+)(\d+)$/.exec(side.at);
      return m ? (m[2] - l.row) * l.cols + columnNumber(m[1]) - l.col : -1;
    }
    var n = Math.max(0, placeIn(o, sides && sides.o), placeIn(b, sides && sides.b));
    function own(l, from, side) {
      if (!from) return l;
      var x = { cell: columnName(from.col + n % from.cols) + (from.row + Math.floor(n / from.cols)) };
      if (l.formula !== undefined) x.formula = n && side ? side.formula.slice(1) : l.formula;
      return x;
    }
    var cells = (sheet.cells || {})[i] || {}, it = Object.assign({}, c, { base: own(c.base, b, sides && sides.b), other: own(c.other, o, sides && sides.o) });
    if (n && cells.expected) it.expected = cells.expected[n - 1];
    (cells.marks || []).forEach(function (m) { if (m[0] <= n) marks = m[1]; });
    return { c: it, i: i, marks: marks, group: span(c) + ', 같은 변경 ' + (size.rows * size.cols).toLocaleString('en-US') + '개' };
  }
  var NONE = '(없음)';
  function blank(t) { return t === '' || t == null ? NONE : String(t); }
  // What the later side of a rule or a name says: a changed rule has it as a
  // property, beside the ranges it covers.
  function saidNow(c) { var said = (c.properties || []).filter(function (p) { return p.name === 'rule'; })[0]; return said ? said.other : c.other && c.other.text; }
  function isFormula(c) { return !!((c.base && c.base.formula !== undefined) || (c.other && c.other.formula !== undefined)); }

  function el(tag, cls, text) {
    var e = document.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  }
  // Read out but not seen: what the strike and the weight say by sight.
  function spoken(text) { return el('span', 'spoken', text); }
  // One side of a pair, as code when it is a formula so that its tokens
  // line up.
  function side(tag, cls, text, code, said) {
    var e = el(tag, cls);
    if (said) e.appendChild(spoken(said));
    e.appendChild(code ? el('code', null, text) : document.createTextNode(text));
    return e;
  }
  // The two texts as one (`parts` from the comparison: 0 both have it,
  // 1 only the base, 2 only the other): removed parts struck through,
  // added parts after them. The spoken labels stand in for the marks
  // where only the text is read.
  function merged(b, o, parts, code) {
    var p = el('p', 'tip-merged'), box = code ? p.appendChild(el('code')) : p;
    parts.forEach(function (m) {
      var text = m[0] === 2 ? o.slice(m[1], m[2]) : b.slice(m[1], m[2]);
      if (m[0] === 0) return box.appendChild(document.createTextNode(text));
      var old = m[0] === 1, edit = el(old ? 'del' : 'ins');
      edit.appendChild(spoken(old ? '[삭제: ' : '[추가: '));
      edit.appendChild(document.createTextNode(text));
      edit.appendChild(spoken(']'));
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
      line.appendChild(side('span', 'tip-old', blank(a), code, '이전 '));
      line.appendChild(side('span', 'tip-new', blank(b), code, '이후 '));
      box.appendChild(line);
    } else if (parts) {
      box.appendChild(merged(a, b, parts, code));
    } else {
      var grid = el('dl', 'tip-long');
      grid.appendChild(el('dt', null, '이전'));
      grid.appendChild(side('dd', 'tip-old', blank(a), code));
      grid.appendChild(el('dt', null, '이후'));
      grid.appendChild(side('dd', 'tip-new', blank(b), code));
      box.appendChild(grid);
    }
  }
  // A named row of the table under a change, over both sides' columns.
  function across(table, name, content) {
    var tr = el('tr'), td = el('td');
    tr.appendChild(el('th', null, name));
    td.colSpan = 2;
    td.appendChild(content);
    tr.appendChild(td);
    table.appendChild(tr);
  }
  function plainly(text, code) { return code ? el('code', null, text) : document.createTextNode(text); }
  // The two sides of one thing. Where they agree it is said once, plainly:
  // struck out and repeated in bold, an amount would read as one that changed.
  function prop(table, name, a, b, code) {
    a = blank(a); b = blank(b);
    if (a === b) return across(table, name, plainly(a, code));
    var tr = el('tr');
    tr.appendChild(el('th', null, name));
    tr.appendChild(side('td', 'tip-old', a, code, '이전 '));
    tr.appendChild(side('td', 'tip-new', b, code, '이후 '));
    table.appendChild(tr);
  }
  // What Excel's own adjustment makes of the base side. Neither side says
  // it; where the later one does, the adjustment is all that happened there.
  function expect(row, table, name, expected, now, code) {
    if (expected !== now) return across(table, name, plainly((code ? '=' : '') + expected, code));
    row.appendChild(el('p', 'tip-note', '참조하던 셀이 삭제되어 Excel이 자동으로 바꾼 것입니다.'));
  }
  // A change as `seenAt` gives it: its head (number, kind, status, the
  // cell, the group it is part of), then what changed. `s` is its sheet, or
  // -1 for a workbook change; `n` its number, where the card shows it.
  function describe(seen, s, box, n) {
    var c = seen.c, i = seen.i, sheet = data.sheets[s] || {}, marks = sheet.marks || {}, alike = sheet.alike || {}, dif = (sheet.dif || {})[i];
    var row = el('div', 'tip-diff tone ' + toneOf(c, s, i));
    var head = el('div', 'tip-head');
    if (n) head.appendChild(el('span', 'tag', n));
    head.appendChild(el('span', 'tip-kind', kindOf(c)));
    head.appendChild(el('span', 'tip-status', STATUS[c.status] || c.status));
    var loc = s < 0 ? subject(c) : span(c);
    if (loc) head.appendChild(el('span', 'tip-at', loc));
    if (seen.group) head.appendChild(el('span', 'tip-group', '(' + seen.group + ')'));
    row.appendChild(head);
    var table = el('table', 'tip-props');
    if (c.kind === 'value' || c.kind === 'formula') {
      values(row, val(c.base), val(c.other), seen.marks, isFormula(c));
      if (alike[i]) row.appendChild(el('p', 'tip-note', alike[i]));
      if (dif) {
        var line = el('div', 'tip-dif');
        var d = line.appendChild(el('span', null, '차이 '));
        d.appendChild(el('b', null, dif.text));
        var p = line.appendChild(el('span', null, '증감률 '));
        p.appendChild(el('b', null, dif.pct || '계산 불가'));
        if (!dif.pct) p.appendChild(document.createTextNode(' (이전 값 0)'));
        row.appendChild(line);
      }
      // Two numbers whose formats show them alike (1,235 and 1,235 for
      // 1234.5 and 1235.4): the stored values say how they differ.
      var rb = raw(c.base), ro = raw(c.other);
      if ((rb || ro) && val(c.base) === val(c.other)) prop(table, '저장된 값', rb, ro);
      if (c.expected) expect(row, table, '예상 수식', c.expected, c.other && c.other.formula, true);
    }
    (c.properties || []).forEach(function (p, k) {
      var parts = marks[i + '.' + k];
      if (parts) across(table, propOf(p), merged(String(p.base), String(p.other), parts));
      else prop(table, propOf(p), sayOf(p, p.base), sayOf(p, p.other));
      if (alike[i + '.' + k]) across(table, '', plainly(alike[i + '.' + k]));
    });
    if (c.expected && c.kind !== 'value' && c.kind !== 'formula') expect(row, table, '예상', c.expected, saidNow(c));
    if (s < 0 && !(c.properties || []).length) {
      var t = (c.other && (c.other.text || val(c.other))) || (c.base && (c.base.text || val(c.base)));
      if (t) prop(table, '내용', c.base ? val(c.base) || c.base.text : '', c.other ? val(c.other) || c.other.text : '');
    } else if (!(c.properties || []).length && c.kind !== 'value' && c.kind !== 'formula') {
      var text = (c.other && c.other.text) || (c.base && c.base.text);
      if (text) across(table, '내용', plainly(text));
    }
    if (table.rows.length) row.appendChild(table);
    box.appendChild(row);
  }
  // A cell as each grid has it: its address, formula, and text.
  function formulaOf(td) { return td.getAttribute('data-f') || (td.tip ? td.formula : td.title) || ''; }
  function sidesOf(stop) {
    if (!stop || stop.row < 0 || stop.col < 1) return null;
    var view = sheets[current].view, sides = { b: null, o: null };
    (view.rows[stop.row] || []).forEach(function (tr) {
      var td = tr.children[stop.col];
      if (!td || td.classList.contains('void') || tr.classList.contains('fold')) return;
      var head = tr.closest('table').tHead.rows[0].children[stop.col];
      sides[tr.closest('.pane').classList.contains('b') ? 'b' : 'o'] = { at: head.textContent + tr.firstChild.textContent, formula: formulaOf(td), text: td.textContent };
    });
    return sides.b || sides.o ? sides : null;
  }
  // The selected cell, where it adds to the changes `cs` described above
  // it: its address when no heading names it, and its formula when no
  // change shows one.
  function cell(sides, cs, box) {
    function get(s, key) { return blank(sides[s] && sides[s][key]); }
    var table = el('table', 'tip-props');
    if (!cs.some(function (c) { return where(c.base) === get('b', 'at') || where(c.other) === get('o', 'at'); })) prop(table, '셀', get('b', 'at'), get('o', 'at'));
    var vf = cs.filter(function (c) { return c.kind === 'value' || c.kind === 'formula'; });
    // A value change on a formula cell (its result moved) has no formula.
    if (((sides.b && sides.b.formula) || (sides.o && sides.o.formula)) && !vf.some(function (c) { return isFormula(c) && blank(val(c.base)) === get('b', 'formula') && blank(val(c.other)) === get('o', 'formula'); })) {
      prop(table, '수식', get('b', 'formula'), get('o', 'formula'), true);
    }
    // What the cell shows, when no value above says it: a changed
    // formula's result.
    var tb = get('b', 'text'), to = get('o', 'text');
    if ((tb !== NONE || to !== NONE) && !vf.some(function (c) { return blank(val(c.base)) === tb && blank(val(c.other)) === to; })) prop(table, '표시', tb, to);
    if (!table.rows.length) return;
    var wrap = el('div', 'tip-cell');
    wrap.appendChild(table);
    box.appendChild(wrap);
  }
  // Fills the card with changes `ids` of sheet `s` (-1: the workbook's),
  // each with its number where it differs from the one above it; `n` is
  // the number of a listed change.
  function fill(ids, s, stop, n) {
    tip.textContent = '';
    var list = s < 0 ? data.objects : data.sheets[s] ? data.sheets[s].changes : [];
    // A hover shows a few; the pinned card scrolls, so it holds more.
    var room = tip.classList.contains('pinned') ? 50 : 4;
    var sides = s >= 0 ? sidesOf(stop) : null, last = null;
    var seen = ids.map(function (i) { return seenAt(list[i], s, i, sides); });
    seen.slice(0, room).forEach(function (x) {
      var no = stop ? sheets[s].view.numbers[x.i] : n;
      describe(x, s, tip, no === last ? null : no);
      last = no;
    });
    if (ids.length > room) tip.appendChild(el('div', 'tip-more', '외 ' + (ids.length - room) + '건' + (room < 50 ? ' (클릭하면 더 보입니다)' : '')));
    if (sides) cell(sides, seen.map(function (x) { return x.c; }), tip);
  }
  function place(anchor) {
    var r = anchor.getBoundingClientRect();
    // An anchor scrolled out of its pane takes its card with it, which
    // would otherwise float over the header and block its controls.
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
  function pin(anchor, ids, s, stop, n) {
    if (pinned) pinned.removeAttribute('aria-describedby');
    pinned = anchor; pinnedWith = [ids, s, stop, n];
    tip.classList.add('pinned');
    fill(ids, s, stop, n);
    place(anchor);
    desc.textContent = tip.innerText;
    anchor.setAttribute('aria-describedby', 'desc');
  }
  function restore() {
    if (!pinned) return hide();
    tip.classList.add('pinned');
    fill(pinnedWith[0], pinnedWith[1], pinnedWith[2], pinnedWith[3]);
    place(pinned);
  }

  // The list of changes with no place in a cell, under the grids, numbered
  // on from the grid's `first` stops. Returns its items in order.
  function line(c, i, s, n) {
    var detail = s < 0 ? (c.properties || []).map(function (p) { return propOf(p) + ': ' + sayOf(p, p.base) + ' → ' + sayOf(p, p.other); }).join('; ') || val(c.other) || val(c.base) : '';
    return '<li class="tone ' + toneOf(c, s, i) + '" data-x="' + i + '"><span class="tag">' + n + '</span><b>' + esc(kindOf(c)) + '</b>' + esc(s < 0 ? subject(c) : span(c)) + '<span class="status">' + esc(STATUS[c.status] || c.status) + '</span>' + (detail ? '<span class="detail">' + esc(detail) + '</span>' : '') + '</li>';
  }
  function offList(s, first) {
    var sec = sheets[s], ul = sec.querySelector('ul.off');
    var title = sec.querySelector('.off-title');
    if (title) title.remove();
    var rest = [];
    if (sec.classList.contains('wb')) {
      ul.innerHTML = data.objects.map(function (c, i) { return line(c, i, -1, first + i + 1); }).join('');
    } else {
      // Every change the grid does not mark (sheet properties, formatting
      // of rows with no values, changes too large to mark) is listed here.
      var sheet = data.sheets[s], all = sec.querySelector('[data-nogrid]'), marked = load(sec, s).numbers;
      (sheet ? sheet.changes : []).forEach(function (c, i) { if ((all || !marked[i]) && shown(s, i)) rest.push(i); });
      ul.innerHTML = rest.map(function (i, k) { return line(sheet.changes[i], i, s, first + k + 1); }).join('');
      if (rest.length) ul.insertAdjacentHTML('beforebegin', '<p class="off-title">' + (all ? '이 시트의 변경' : '셀에 표시되지 않은 변경') + ' ' + rest.length + '건</p>');
    }
    ul.hidden = !ul.children.length;
    return [].slice.call(ul.children);
  }

  // A sheet's content waits in a <template> until the sheet is first
  // opened (or searched); its grids are then read once into `sec.view`:
  // - places: 'row:col' → a place a change shows, on either side (column
  //   headers, row headers, cells). A place on both sides is one (the other
  //   side's element); a change only on the base side (a removed comment)
  //   still has one.
  // - stops: the places, top to bottom and left to right, where a change
  //   shows first. A change over several cells is one stop, at its first
  //   cell, unless another change starts at one of the others.
  // - numbers: change → its stop's number; a place's `n` is its stop's, or
  //   else that of the first change it shows.
  // - rows: row → its <tr> in each pane; heads: each pane's header row.
  // Only the changes shown count, so a sheet has one view for each set of
  // filters; `sec.view` is the one in use.
  function unfold(sec) {
    var t = sec.querySelector('template');
    if (t) { sec.insertBefore(t.content, t); sec.removeChild(t); }
  }
  function load(sec, s) {
    sec.views = sec.views || {};
    var mode = mask;
    if (sec.views[mode]) return sec.view = sec.views[mode];
    unfold(sec);
    var view = sec.view = sec.views[mode] = { stops: [], places: {}, numbers: {}, rows: {}, heads: [] };
    function add(e, owner, row, col) {
      var ids = owner.getAttribute('data-c').split(' ').filter(function (i) { return shown(s, Number(i)); });
      if (!ids.length) return;
      var k = row + ':' + col, p = view.places[k] = view.places[k] || { el: e, row: row, col: col, ids: [] };
      p.ids = p.ids.concat(ids.map(Number));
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
    Object.keys(view.places).map(function (k) { return view.places[k]; }).sort(function (a, b) { return a.row - b.row || a.col - b.col; }).forEach(function (p) {
      var fresh = p.ids.filter(function (i) { return !view.numbers[i]; });
      if (fresh.length) view.stops.push(p);
      fresh.forEach(function (i) { view.numbers[i] = view.stops.length; });
      p.n = fresh.length ? view.stops.length : view.numbers[Math.min.apply(null, p.ids)];
    });
    return view;
  }
  // A sheet changed as a whole (added, removed, renamed, moved; html.rs's
  // `sheet_event`) and with no stops says so.
  function counter() {
    var whole = sheets[current] && sheets[current].getAttribute('data-w');
    pos.textContent = stops.length ? (at < 0 ? '-' : at + 1) + ' / ' + stops.length : whole || '변경 없음';
  }
  function open(s) {
    current = s;
    unpin();
    hov([]);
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
    var grid = sec && !sec.classList.contains('wb') ? load(sec, s).stops : [];
    var items = sec ? offList(s, grid.length) : [];
    stops = grid.concat(items.map(function (li) { return { el: li, li: true }; }));
    hot(null);
    at = -1;
    chosen = null;
    counter();
    rows();
    // Opened during a search, not by it: Enter goes on from this sheet.
    if (words && !(hit >= 0 && hits[hit].c.s === s)) { hit = -1; from = firstHit(s); unspot(); foundLine(); }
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
  // The current place, lit and numbered on both sides; a listed change is
  // ringed instead.
  var lit = [];
  function hot(stop, n) {
    lit.forEach(function (x) { x.classList.remove('hot'); if (!x.classList.contains('hov')) x.removeAttribute('data-n'); });
    lit = [];
    [].forEach.call(document.querySelectorAll('ul.off li.cur'), function (li) { li.classList.remove('cur'); });
    if (!stop) return;
    if (stop.li) return stop.el.classList.add('cur');
    lit = places(stop.row, stop.col);
    lit.forEach(function (c) { c.classList.add('hot'); c.setAttribute('data-n', n); });
  }
  // The hovered place, lit and numbered on both sides.
  var hovered = [];
  function hov(list, n) {
    hovered.forEach(function (x) { x.classList.remove('hov'); if (!x.classList.contains('hot')) x.removeAttribute('data-n'); });
    hovered = list;
    list.forEach(function (x) { x.classList.add('hov'); if (n && x.closest('.grid')) x.setAttribute('data-n', n); });
  }
  function ids(e) { return (e.getAttribute('data-c') || (e.parentNode && e.parentNode.getAttribute('data-c')) || '').split(' ').filter(Boolean).map(Number).filter(function (i) { return shown(current, i); }); }
  // Every shown change at a place, from both sides: a change one side alone
  // has there (a removed comment) shares the place's number and card. Those
  // of the place's own number lead, before a group it is also part of.
  function placeIds(p) {
    var seen = {}, out = [];
    places(p.row, p.col).forEach(function (x) { ids(x).forEach(function (i) { if (!seen[i]) { seen[i] = 1; out.push(i); } }); });
    var n = numberAt(p), numbers = sheets[current].view.numbers;
    return out.sort(function (a, b) { return (numbers[b] === n) - (numbers[a] === n) || a - b; });
  }
  // A grid element's place: its row (-1 for the header) and column.
  function placeOf(e) {
    var tr = e.parentNode, row = tr.parentNode.tagName === 'THEAD' ? -1 : Number(tr.getAttribute('data-i'));
    return { row: row, col: [].indexOf.call(tr.children, e) };
  }
  // The place in the grid at a row and column, if a change shows there, and
  // its number.
  function known(p) { var view = sheets[current].view; return view && view.places[p.row + ':' + p.col]; }
  function numberAt(p) { var k = known(p); return k ? k.n : null; }
  // Selects stop `k`, at its own place or at another of its places.
  function select(k, place) {
    if (!stops.length) return;
    at = (k + stops.length) % stops.length;
    var stop = chosen = place || stops[at], e = stop.el, n = at + 1;
    unspot();
    hot(stop, n);
    counter();
    if (stop.li) {
      e.scrollIntoView({ block: 'nearest' });
      pin(e, [Number(e.getAttribute('data-x'))], sheets[current].classList.contains('wb') ? -1 : current, null, n);
      return;
    }
    var pane = e.closest('.pane'), tr = e.closest('tr');
    if (stop.row >= 0 && body.classList.contains('only') && !near(tr)) only.click();
    var r = e.getBoundingClientRect(), p = pane.getBoundingClientRect();
    if (stop.row >= 0) pane.scrollTop += r.top - p.top - pane.clientHeight / 3;
    if (r.left < p.left || r.right > p.right) pane.scrollLeft += r.left - p.left - pane.clientWidth / 3;
    pin(e, placeIds(stop), current, stop, n);
  }
  // Next or previous stop (`d` is 1 or -1). Past the sheet's last stop, or
  // before its first, the next sheet with changes in that direction opens
  // at its first stop (last going back); with no other changed sheet the
  // stops wrap around this one.
  // A link's `data-t`: 0 the same, 1 changed whatever the filters, 2
  // changed in a view that shows one of its changes.
  function count(s) { var n = 0, cs = data.sheets[s] ? data.sheets[s].changes : []; for (var i = 0; i < cs.length; i++) if (shown(s, i)) n++; return n; }
  function changed(s) { var t = links[s].getAttribute('data-t'); return t === '1' || (t === '2' && count(s) > 0); }
  // The links' counts and the sheets changed, for the view.
  var nsheets = document.getElementById('nsheets');
  function tally() {
    var n = nsheets ? Number(nsheets.getAttribute('data-n')) : 0;
    links.forEach(function (a, s) {
      if (sheets[s] && sheets[s].classList.contains('wb')) return;
      var on = changed(s), k = a.querySelector('.k');
      a.classList.toggle('c', !on);
      if (k) { var c = count(s); k.textContent = c ? c : ''; }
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
  // The first stop of the next changed sheet in direction `d` (Shift+J,
  // Shift+K), skipping the rest of this one's: going back too, the
  // previous sheet opens at its first stop. With no other changed sheet,
  // this one's first stop.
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
  filters.forEach(function (f) {
    f.box.checked = (mask & f.bit) !== 0;
    f.box.onchange = function () {
      mask = f.box.checked ? mask | f.bit : mask & ~f.bit;
      body.classList.toggle(f.cls, f.box.checked);
      tally();
      // Keep the selected place when the other view has a stop there too.
      var was = at >= 0 && !chosen.li ? chosen : null;
      open(current);
      var p = was && known(was);
      if (p) select(p.n - 1, p);
      // Only a search of changed cells depends on the filters.
      if (words && within.checked) search();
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
  function item(e) { return e.target.closest && e.target.closest('ul.off li[data-x]'); }
  document.addEventListener('click', function (e) {
    var t = target(e);
    if (t) {
      var p = placeOf(t), to = known(p);
      if (to) select(to.n - 1, to);
      else if (ids(t).length) pin(t, placeIds(p), current, p, null);
      return;
    }
    var li = item(e);
    if (li) { var k = stops.findIndex(function (st) { return st.el === li; }); if (k >= 0) select(k); }
  });
  // Hover: the change and its counterpart on the other side light up, and
  // the card shows it until the pointer leaves.
  document.addEventListener('mouseover', function (e) {
    if (tip.contains(e.target)) return;
    var t = target(e), li = !t && item(e);
    if (t && ids(t).length) {
      var p = placeOf(t), n = numberAt(p);
      hov(places(p.row, p.col), n);
      tip.classList.remove('pinned');
      fill(placeIds(p), current, p, n);
      place(t);
      return;
    }
    if (li) {
      var k = stops.findIndex(function (st) { return st.el === li; });
      hov([li]);
      tip.classList.remove('pinned');
      fill([Number(li.getAttribute('data-x'))], sheets[current].classList.contains('wb') ? -1 : current, null, k < 0 ? null : k + 1);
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

  // Which rows show. A search of every cell decides that for as long as it
  // lasts, so the switch waits; on a sheet where it would hide no row (no
  // grid, or every row near a change the view shows) it has nothing to do.
  var only = document.getElementById('only'), onlyTitle = only.parentNode.title;
  function rows() {
    var all = !!words && !within.checked, sec = sheets[current];
    var idle = !sec || ![].some.call(sec.querySelectorAll('.grid tbody tr'), function (tr) { return !near(tr); });
    body.classList.toggle('only', only.checked && !all);
    only.disabled = all || idle;
    only.parentNode.title = all ? '검색하는 동안은 모든 행을 봅니다' : idle ? '이 시트에는 숨길 행이 없습니다' : onlyTitle;
    if (pinned) place(pinned);
  }
  only.onchange = rows;

  // The panel: hidden, the grids take its width.
  var panel = document.getElementById('panel');
  panel.onclick = function () {
    var hidden = body.classList.toggle('no-panel');
    panel.setAttribute('aria-expanded', String(!hidden));
    if (pinned && !tip.hidden) place(pinned);
  };

  // Search: every cell the report draws, on both sides of every sheet, that
  // has the words, or only the changed ones. Commas in figures do not
  // matter, nor does case. The matches are coloured in place, the list
  // shows the sheets that have them, and Enter steps through them. A sheet
  // with no changes has no grid, and a large one only its changed rows, so
  // neither is searched beyond what it draws (DESIGN.md).
  var query = document.getElementById('find'), within = document.getElementById('findin'), found = document.getElementById('found');
  // `hit`: the match looked at, or -1 for none yet; then Enter goes to
  // `from`, the first match on or after the open sheet.
  var words = '', hits = [], hit = -1, from = 0, spot = null, split = '';
  function firstHit(s) { for (var i = 0; i < hits.length; i++) if (hits[i].c.s >= s) return i; return hits.length; }
  // Every drawn cell, read once from the sheets' templates (whose nodes
  // move into the page as they are), in reading order.
  var cells = null;
  function corpus() {
    if (cells) return cells;
    cells = [];
    sheets.forEach(function (sec, s) {
      if (sec.classList.contains('wb')) return;
      var t = sec.querySelector('template'), root = t ? t.content : sec;
      [].forEach.call(root.querySelectorAll('.pane tbody td:not(.void)'), function (td) {
        var tr = td.parentNode;
        if (tr.classList.contains('fold')) return;
        cells.push({ el: td, s: s, row: Number(tr.getAttribute('data-i')), col: td.cellIndex, side: td.closest('.pane').classList.contains('b') ? 0 : 1, text: null });
      });
    });
    cells.sort(function (a, b) { return a.s - b.s || a.row - b.row || a.col - b.col || a.side - b.side; });
    return cells;
  }
  // The text as searched, and where each of its characters stands.
  function letters(root, withMap) {
    // Most cells do not match, so only a match is mapped back to its text
    // nodes: `map[k]` is [node, offset] of the text's kth character.
    var chars = '', map = withMap ? [] : null;
    if (withMap) {
      var walk = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      for (var node = walk.nextNode(); node; node = walk.nextNode()) {
        chars += node.data;
        for (var i = 0; i < node.length; i++) map.push([node, i]);
      }
    } else {
      chars = root.textContent;
    }
    var out = '', kept = withMap ? [] : null;
    for (var c = 0; c < chars.length; c++) {
      if (chars[c] === ',' && /\d/.test(chars[c - 1] || '') && /\d/.test(chars[c + 1] || '')) continue;
      var low = chars[c].toLowerCase();
      out += low.length === 1 ? low : chars[c];
      if (kept) kept.push(map[c]);
    }
    return { text: out, map: kept };
  }
  // A cell is changed where a change the view shows marks it, or where its
  // row or column came or went; one that only moved has the same text.
  function changedCell(c) {
    var td = c.el, tr = td.parentNode;
    if (tr.classList.contains('rb') || tr.classList.contains('ro') || td.classList.contains('cb') || td.classList.contains('co')) return true;
    return (td.getAttribute('data-c') || '').split(' ').filter(Boolean).some(function (i) { return shown(c.s, Number(i)); });
  }
  function paint(name, ranges) {
    if (!window.Highlight || !CSS.highlights) return;
    var lit = new Highlight();
    ranges.forEach(function (r) { lit.add(r); });
    CSS.highlights.set(name, lit);
  }
  function unspot() {
    if (!spot) return;
    spot.classList.remove('spot');
    spot = null;
    paint('spot', []);
  }
  // Typing searches once it pauses; whatever needs the result now asks for it.
  var waiting = 0;
  function later() {
    clearTimeout(waiting);
    waiting = setTimeout(search, 150);
  }
  function search() {
    clearTimeout(waiting);
    waiting = 0;
    words = query.value.trim().toLowerCase().replace(/(\d),(?=\d)/g, '$1');
    body.classList.toggle('finding', !!words);
    hits = [];
    hit = -1;
    unspot();
    var old = 0, now = 0, per = {};
    if (words) corpus().forEach(function (c) {
      if (c.text === null) c.text = letters(c.el, false).text;
      var i = c.text.indexOf(words);
      if (i < 0 || within.checked && !changedCell(c)) return;
      var map = letters(c.el, true).map;
      for (; i >= 0; i = c.text.indexOf(words, i + words.length)) {
        var from = map[i], to = map[i + words.length - 1];
        // Static, as a live range would slow every later change to the page.
        hits.push({ c: c, range: new StaticRange({ startContainer: from[0], startOffset: from[1], endContainer: to[0], endOffset: to[1] + 1 }) });
        if (c.side) now++; else old++;
        per[c.s] = (per[c.s] || 0) + 1;
      }
    });
    split = '이전 ' + old + ', 이후 ' + now;
    from = firstHit(current);
    paint('found', hits.map(function (h) { return h.range; }));
    // The list: how many matches each sheet has, and only those with any.
    [].forEach.call(document.querySelectorAll('nav .f'), function (e) { e.remove(); });
    links.forEach(function (a, s) {
      a.classList.toggle('hit', !!per[s]);
      if (per[s]) a.appendChild(el('span', 'f', per[s]));
    });
    foundLine();
    rows();
  }
  function foundLine() {
    body.classList.toggle('matched', hits.length > 0);
    if (!words) return void (found.textContent = '');
    found.textContent = !hits.length ? '없음' : (hit < 0 ? '' : (hit + 1) + ' / ' + hits.length + '  ') + split;
  }
  function seek(delta) {
    if (waiting) search();
    if (!hits.length) return;
    hit = ((hit < 0 ? (delta > 0 ? from : from - 1) : hit + delta) + hits.length) % hits.length;
    var h = hits[hit];
    if (h.c.s !== current) open(h.c.s); else { unpin(); hot(null); at = -1; counter(); }
    unspot();
    spot = h.c.el;
    spot.classList.add('spot');
    paint('spot', [h.range]);
    var pane = spot.closest('.pane'), r = spot.getBoundingClientRect(), p = pane.getBoundingClientRect();
    pane.scrollTop += r.top - p.top - pane.clientHeight / 2;
    if (r.left < p.left || r.right > p.right) pane.scrollLeft += r.left - p.left - pane.clientWidth / 3;
    foundLine();
  }
  query.oninput = later;
  within.onchange = search;
  var ended = false, ending = 0;
  query.addEventListener('compositionend', function () {
    if (ended) ending = setTimeout(function () { seek(1); }, 60);
    ended = false;
  });
  query.onkeydown = function (e) {
    // An Enter that ends a Korean syllable also searches. Some input methods
    // send a plain Enter after it, which then stands for both.
    if (e.isComposing) {
      ended = e.key === 'Enter' || e.code === 'Enter';
      return;
    }
    clearTimeout(ending);
    if (e.key === 'Enter') seek(e.shiftKey ? -1 : 1);
    else if (e.key === 'Escape') {
      query.value = '';
      search();
      query.blur();
    } else return;
    e.preventDefault();
    e.stopPropagation();
  };

  // Keys, by the physical key, so that Caps Lock and a Korean input method
  // do not change them; Shift is read from the event. A focused switch
  // (once clicked) takes no text, so it keeps the keys.
  var toggles = { KeyO: 'only', KeyV: 'inpck', KeyC: 'resck', KeyX: 'frmck', KeyF: 'fmtck', KeyB: 'panel' };
  function typing(t) { return t.isContentEditable || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || (t.tagName === 'INPUT' && t.type !== 'checkbox'); }
  document.addEventListener('keydown', function (e) {
    // Ctrl+B is the panel's key in other programs, so it answers here too.
    if (e.code === 'KeyB' && (e.ctrlKey || e.metaKey) && !e.altKey && !e.shiftKey) {
      e.preventDefault();
      return panel.click();
    }
    // The search's scope changes from inside its field too, so its key is
    // one that types nothing.
    if (e.code === 'KeyC' && e.altKey && !e.ctrlKey && !e.metaKey && !e.shiftKey) {
      e.preventDefault();
      return within.click();
    }
    if (typing(e.target) || e.ctrlKey || e.metaKey || e.altKey) return;
    var k = e.key, go = e.shiftKey ? stepSheet : step;
    if (e.code === 'KeyJ') go(1);
    else if (e.code === 'KeyK') go(-1);
    else if (toggles[e.code] && !e.shiftKey) document.getElementById(toggles[e.code]).click();
    else if ((k === 'ArrowDown' || k === 'ArrowUp' || k === 'PageDown' || k === 'PageUp') && pinned && !tip.hidden && tip.scrollHeight > tip.clientHeight) {
      // A long pinned card scrolls from the keyboard.
      var by = k.indexOf('Page') === 0 ? tip.clientHeight - 24 : 40;
      tip.scrollBy(0, k === 'ArrowDown' || k === 'PageDown' ? by : -by);
    }
    // The slash key, or a slash typed where a layout puts it elsewhere.
    else if ((e.code === 'Slash' && !e.shiftKey) || k === '/') { query.focus(); query.select(); }
    else if (k === 'Escape') {
      if (words || waiting) {
        query.value = '';
        search();
      }
      unpin();
    }
    else return;
    e.preventDefault();
  });

  tally();
  var first = links.findIndex(function (a, s) { return changed(s); });
  open(first < 0 ? 0 : first);
})();
