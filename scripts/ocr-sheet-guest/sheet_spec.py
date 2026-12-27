"""Shared fixture spec and independent OCR-text / Calc-layout scoring.

No GUI, clipboard or expectation substitution. OCR text comes only from the
application's result.json.words; layout comes only from real LibreOffice Calc
paste evidence. The expected table is stored separately for comparison.
"""
import collections
import json


def load_spec(path):
    with open(path, "r", encoding="utf-8") as stream:
        return json.load(stream)


def expected_words(spec):
    return list(spec["expected_words"])


def expected_calc_grid(spec):
    """Expected A1:C4 readback. B1/C1 are blank because A1:C1 is merged."""
    grid = [list(row) for row in spec["grid"]]
    grid[0] = [grid[0][0], "", ""]
    return grid


def norm(value):
    return " ".join(str(value or "").strip().upper().split())


def a1_col(index):
    name = ""
    index += 1
    while index:
        index, rem = divmod(index - 1, 26)
        name = chr(65 + rem) + name
    return name


def a1_of(merge):
    sr, sc, er, ec = merge
    first = a1_col(sc) + str(sr + 1)
    last = a1_col(ec) + str(er + 1)
    return first if first == last else first + ":" + last


def normalize_merge(merges):
    seen = set()
    for item in merges or []:
        if isinstance(item, (list, tuple)) and len(item) == 4 and all(isinstance(v, int) for v in item):
            seen.add(tuple(item))
    return [list(item) for item in sorted(seen)]


def _text_score(spec, words):
    expected = [norm(w) for w in expected_words(spec)]
    actual = [norm(w) for w in words if isinstance(w, str) and norm(w)]
    want = collections.Counter(expected)
    got = collections.Counter(actual)
    matched = sum((want & got).values())
    return {
        "text_score": round(matched / len(expected), 4),
        "text_matched": matched,
        "text_expected": len(expected),
        "text_missing": list((want - got).elements()),
        "text_unexpected": sorted((got - want).elements()),
    }


def _layout_score(spec, calc):
    grid = calc.get("grid") or []
    types = calc.get("types") or []
    merges = normalize_merge(calc.get("merged_ranges"))
    title_merge = tuple(spec["title_merge"])
    expected = expected_calc_grid(spec)
    # Coverage is defined by the fixture. A broken paste cannot remove scored positions.
    covered = {(r, c) for r, row in enumerate(spec["grid"]) for c, val in enumerate(row) if val is None}

    cell_matches, cell_total = 0, 0
    mismatches = []
    for r in range(len(expected)):
        for c in range(len(expected[r])):
            if (r, c) in covered and (r, c) != title_merge[:2]:
                continue
            cell_total += 1
            actual = norm(grid[r][c]) if r < len(grid) and c < len(grid[r]) else ""
            want = norm(expected[r][c])
            if actual == want:
                cell_matches += 1
            else:
                mismatches.append({"cell": a1_col(c) + str(r + 1), "expected": want, "actual": actual})

    blanks = [(r, c) for r, row in enumerate(expected) for c, val in enumerate(row)
              if val == "" and (r, c) not in covered]
    blank_matches = 0
    for r, c in blanks:
        raw = grid[r][c] if r < len(grid) and c < len(grid[r]) else ""
        cell_type = str(types[r][c]).upper() if r < len(types) and c < len(types[r]) else ""
        if r < len(grid) and c < len(grid[r]) and norm(raw) == "" and cell_type == "EMPTY":
            blank_matches += 1
    blank_total = len(blanks)
    span_ok = merges == [list(title_merge)]
    cell_ratio = cell_matches / cell_total if cell_total else 0.0
    blank_ratio = blank_matches / blank_total
    span_ratio = 1.0 if span_ok else 0.0
    return {
        "layout_score": round((cell_ratio + blank_ratio + span_ratio) / 3, 4),
        "cell_ratio": round(cell_ratio, 4),
        "cell_matches": cell_matches,
        "cell_total": cell_total,
        "blank_ratio": round(blank_ratio, 4),
        "blank_matches": blank_matches,
        "blank_total": blank_total,
        "span_ok": span_ok,
        "title_span": a1_of(merges[0]) if merges else "none",
        "cell_mismatches": mismatches,
    }


def score_sheet(spec, result, calc, png_sha256_before, png_sha256_after, runner=None):
    """Return a self-contained evidence report; never mutate OCR or Calc inputs."""
    png_unchanged = bool(png_sha256_before) and png_sha256_before.lower() == str(png_sha256_after or "").lower()
    result = result if isinstance(result, dict) else {}
    calc = calc if isinstance(calc, dict) else {}
    structured_ok = (
        result.get("structured") is True
        and result.get("rows") == len(spec["grid"])
        and result.get("columns") == len(spec["grid"][0])
    )
    paste_ok = calc.get("paste_executed") is True and not calc.get("error") and isinstance(calc.get("grid"), list)

    scores = _text_score(spec, result.get("words", []))
    scores.update(_layout_score(spec, calc) if paste_ok else {
        "layout_score": 0.0, "cell_ratio": 0.0, "cell_matches": 0, "cell_total": 10,
        "blank_ratio": 0.0, "blank_matches": 0, "blank_total": 2,
        "span_ok": False, "title_span": "none", "cell_mismatches": [],
    })

    if not png_unchanged:
        status, reason = "BLOCK", "Input PNG SHA256 changed during application run"
    elif not structured_ok:
        status, reason = "unsupported", "result.json structured/rows/columns do not declare the 4x3 table"
    elif not paste_ok:
        status, reason = "unsupported", "LibreOffice Calc real clipboard paste did not complete: " + str(calc.get("error") or "no paste evidence")
    elif (scores["text_score"] == 1.0 and not scores["text_unexpected"]
          and scores["layout_score"] == 1.0 and calc.get("clipboard_has_html") is True):
        status, reason = "pass", "OCR words and real Calc A1:C4 grid with A1:C1 merge match the synthetic table"
    else:
        status = "approximate"
        reason = (
            "text_score={text_score} layout_score={layout_score} missing={text_missing} "
            "unexpected={text_unexpected} blanks={blank_matches}/{blank_total} span_ok={span_ok}"
        ).format(**scores)

    return {
        "version": 1,
        "status": status,
        "reason": reason,
        "runner": runner or {},
        "input": {
            "png_sha256_before": png_sha256_before,
            "png_sha256_after": png_sha256_after,
            "png_unchanged": png_unchanged,
        },
        "ocr_result": result,
        "calc_paste": calc,
        "scores": scores,
        "expected": {
            "words": expected_words(spec),
            "grid": expected_calc_grid(spec),
            "title_span": a1_of(tuple(spec["title_merge"])),
        },
        "sources": {
            "text": "result.json.words (production WinRT OCR)",
            "layout": "LibreOffice Calc .uno:Paste A1:C4 readback and merged ranges",
            "no_expectation_substitution": True,
        },
    }


def main(argv=None):
    import argparse
    parser = argparse.ArgumentParser(description="Score OCR words and real Calc paste evidence into sheet.json")
    parser.add_argument("--spec", required=True)
    parser.add_argument("--result", required=True)
    parser.add_argument("--calc", required=True)
    parser.add_argument("--png-before", required=True)
    parser.add_argument("--png-after", required=True)
    parser.add_argument("--runner-json", default="{}")
    parser.add_argument("--out", required=True)
    args = parser.parse_args(argv)
    spec = load_spec(args.spec)
    with open(args.result, "r", encoding="utf-8") as stream:
        result = json.load(stream)
    with open(args.calc, "r", encoding="utf-8") as stream:
        calc = json.load(stream)
    with open(args.runner_json, "r", encoding="utf-8") as stream:
        runner = json.load(stream)
    report = score_sheet(spec, result, calc, args.png_before, args.png_after, runner)
    with open(args.out, "w", encoding="utf-8", newline="\n") as stream:
        json.dump(report, stream, ensure_ascii=False, indent=2)
    print("SHEET_STATUS=" + report["status"] + " " + report["reason"])
    return 0 if report["status"] == "pass" else 2


if __name__ == "__main__":
    raise SystemExit(main())
