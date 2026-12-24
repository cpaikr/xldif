#!/usr/bin/env python3
"""Checks the HTML report's own script in a headless Chrome or Edge.

Usage: python -I scripts/report_check.py XLDIF_EXE BASE OTHER

BASE and OTHER are the fixtures report-1.xlsx and report-2.xlsx
(`xldif_fixtures::report_book`). The report is opened twice: as it is, so that
its policy must allow its own script, and as a copy with a script that presses
the keys a reader would and writes down what the cards say, which is compared
with CARDS and REST below. Prints each difference, what is expected first; exit
status 1 when there is any, 3 when there is no browser. XLDIF_BROWSER names one
that is not where it usually is.
"""

from __future__ import annotations

import base64
import hashlib
import html
import itertools
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

NO_BROWSER = 3
DELETED = "참조하던 셀이 삭제되어 Excel이 자동으로 바꾼 것입니다."
# What each card says, in the order J steps through them, as DRIVE writes it:
# the heading, the two sides set against each other, the notes, and the rows of
# the table (a name, then one text over both columns or the two sides). Removed
# words stand in [-…-] and added ones in {+…+}.
RANGES, RULE = ["적용 범위", "B2:[-B3-]{+B4+}"], ["규칙", "수식 =B2>[-$B$4-]{+#REF!+}\n서식 굵게"]
CARDS = [
    [
        "1 조건부 서식 변경 B2:B3 → B2:B4 메모 변경 B2",
        [],
        [],
        [
            RANGES,
            RULE,
            ["", DELETED],
            ["내용", "감사인:\n은행조회서 회신 대기 중", "감사인:\n은행조회서와 일치함"],
            ["표시", "1,204,500,000"],
        ],
    ],
    [
        "2 데이터 유효성 변경 E2:E3",
        [],
        [],
        [["규칙", '목록 "정상,담보{+,소송+}"\n공백 무시, 오류 메시지 표시, 설명 메시지 표시'], ["셀", "E2"]],
    ],
    [
        "3 수식 변경 F2",
        ["=C2:C5*0.1", "=C2:C4*0.1"],
        [],
        [["배열 수식 범위", "F2:[-F3-]{+F4+}"], ["표시", "98,030,000"]],
    ],
    [
        "4 입력값 변경 B3 1 조건부 서식 변경 B2:B3 → B2:B4",
        ["3,310,882,400", "3,298,382,400"],
        [],
        [RANGES, RULE, ["", DELETED]],
    ],
    ["5 입력값 변경 C3", ["2,987,001,200", "2,987,001,200"], [], [["데이터 형식", "숫자", "텍스트"]]],
    ["6 행 삭제 4행", [], [], []],
    ["7 입력값 변경 D5 → D4", ["실사 완료", "실사 완료 "], ["글자는 같고 끝의 공백이나 줄 바꿈만 다릅니다."], []],
    ["8 수식 변경 B6 → B5", ["=B2+B3+B4+B5", "=B2+B3+#REF!+B4"], [DELETED], [["표시", "6,418,282,400", "#REF!"]]],
    ["9 수식 변경 B7 → B6", ["=B5*0.3", "=B4*0.5"], [], [["예상 수식", "=B4*0.3"], ["표시", "567,120,000", "945,200,000"]]],
    ["10 입력값 변경 B8 → B7", ["0.3", "0.3"], [], [["저장된 값", "0.3", "0.30000000000000004"]]],
    ["1 이름 정의 변경 중요성", [], [], [["참조 대상", "재무상태표!$B$4", "재무상태표!#REF!"], ["", DELETED]]],
]
# What else DRIVE finds: how many changes the sheet has to step through and how
# many the sheet list counts, with the formulas' switch on and off; what a search
# for an amount finds; the amounts that their columns cut; and what went wrong on
# the way.
REST = {"stops": ["1 / 10", "1 / 7"], "counts": ["14", "9"], "found": "1 / 2  이전 1, 이후 1", "cut": [], "wrong": []}
# What a report writes that had no room for two formulas and an object: the sheet
# list counts them too.
LEFT = ('"sheets":[{', '"sheets":[{"left":{"0":1,"8":2},')
# Runs before the page's own script: what goes wrong is written down too.
LISTEN = """var wrong = [];
addEventListener('error', function (e) { wrong.push('error: ' + e.message); });
document.addEventListener('securitypolicyviolation', function (e) { wrong.push('policy: ' + e.violatedDirective + ' ' + e.blockedURI); });"""
# Runs after it.
DRIVE = """(function () {
  var tip = document.getElementById('tip'), out = { cards: [], wrong: wrong };
  function press(code, more) { document.dispatchEvent(new KeyboardEvent('keydown', Object.assign({ code: code, key: code.slice(-1).toLowerCase(), bubbles: true, cancelable: true }, more))); }
  // A text without what only a screen reader says, its marked words in marks.
  function text(e) {
    e = e.cloneNode(true);
    [].forEach.call(e.querySelectorAll('.spoken'), function (x) { x.remove(); });
    [].forEach.call(e.querySelectorAll('del, ins'), function (x) { x.textContent = x.tagName === 'DEL' ? '[-' + x.textContent + '-]' : '{+' + x.textContent + '+}'; });
    return e.textContent;
  }
  function texts(of) { return [].map.call(tip.querySelectorAll(of), text); }
  function card() {
    return [texts('.tip-head > *').join(' '), texts('.tip-values > *, .tip-long dd, .tip-diff > .tip-merged'), texts('.tip-note'),
      [].map.call(tip.querySelectorAll('tr'), function (tr) { return [].map.call(tr.children, text); })];
  }
  function count() { return document.getElementById('pos').textContent; }
  var first = null;
  for (var i = 0; i < 100; i++) {
    press('KeyJ');
    var at = document.querySelector('nav a.here').title + ' ' + count();
    if (at === first) break;
    first = first || at;
    out.cards.push(card());
  }
  // A number without its end is another number.
  out.cut = [].filter.call(document.querySelectorAll('section.on td.num'), function (td) { return td.scrollWidth > td.clientWidth; }).map(text);
  function listed() { return document.querySelector('nav a.here .k').textContent; }
  out.stops = [count()];
  out.counts = [listed()];
  press('KeyX');
  out.stops.push(count());
  out.counts.push(listed());
  var find = document.getElementById('find');
  find.value = '1204500000';
  find.dispatchEvent(new Event('input'));
  find.dispatchEvent(new KeyboardEvent('keydown', { code: 'Enter', key: 'Enter' }));
  out.found = document.getElementById('found').textContent;
  document.documentElement.textContent = JSON.stringify(out);
})();"""


def browser() -> str | None:
    """A Chromium that can run without a window, where one usually is."""
    if named := os.environ.get("XLDIF_BROWSER"):
        return named
    programs = [os.environ.get(name) for name in ("ProgramFiles", "ProgramFiles(x86)", "LocalAppData")]
    places = [
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        *(rf"{p}\{app}" for p in programs if p for app in (r"Google\Chrome\Application\chrome.exe", r"Microsoft\Edge\Application\msedge.exe")),
    ]
    found = [p for p in places if Path(p).is_file()]
    return next(iter(found), None) or shutil.which("google-chrome") or shutil.which("chromium")


def dump(chrome: str, page: Path, profile: Path) -> str:
    """The page's document once its scripts have run."""
    args = [chrome, "--headless=new", "--disable-gpu", "--no-first-run", f"--user-data-dir={profile}", "--window-size=1600,1000"]
    proc = subprocess.run([*args, "--virtual-time-budget=2000", "--dump-dom", page.as_uri()], capture_output=True, timeout=120)
    return proc.stdout.decode("utf-8", "replace")


def with_scripts(report: str, *scripts: tuple[str, str]) -> str:
    """The report with each (tag it goes after, script) added to it, and
    allowed by its policy."""
    for after, script in scripts:
        at = report.rindex(after) + len(after)
        report = f"{report[:at]}<script>{script}</script>{report[at:]}"
        allowed = base64.b64encode(hashlib.sha256(script.encode()).digest()).decode()
        report = report.replace("script-src ", f"script-src 'sha256-{allowed}' ", 1)
    return report


def main() -> int:
    exe, *books = sys.argv[1:]
    chrome = browser()
    if chrome is None:
        return NO_BROWSER
    wrong: list[str] = []
    folder = Path(tempfile.mkdtemp(prefix="xldif-report-"))
    try:
        report, driven, profile = folder / "report.html", folder / "driven.html", folder / "profile"
        env = {**os.environ, "XLDIF_NO_UPDATE_CHECK": "1"}
        subprocess.run([exe, "compare", *books, "--format", "html", "-o", str(report)], check=True, capture_output=True, env=env)
        text = report.read_text(encoding="utf-8").replace(*LEFT, 1)
        driven.write_text(with_scripts(text, ("</head>", LISTEN), ("</script>", DRIVE)), encoding="utf-8")
        if 'aria-current="page"' not in dump(chrome, report, profile):
            wrong.append("the report's script did not run under its own policy")
        said = re.search(r"<html[^>]*>(.*)</html>", dump(chrome, driven, profile), re.S)
    finally:
        # The browser may still hold a file of its profile for a moment.
        shutil.rmtree(folder, ignore_errors=True)
    try:
        seen = json.loads(html.unescape(said[1]))
    except (TypeError, ValueError):
        wrong.append("the script that drives the report did not finish")
        seen = {"cards": CARDS, **REST}
    pairs = [("card", want, got) for want, got in itertools.zip_longest(CARDS, seen["cards"])]
    pairs += [(name, want, seen[name]) for name, want in REST.items()]
    for name, want, got in pairs:
        if want != got:
            wrong.append("\n  ".join([f"{name}:", *(json.dumps(x, ensure_ascii=False) for x in (want, got))]))
    for line in wrong:
        print(line)
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
