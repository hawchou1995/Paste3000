"""Offline acceptance tests for the OCR table guest CI harness.

Pure-Python only: no GUI, no clipboard, no LibreOffice, no network.
Run: python -B scripts/ocr-sheet-guest/test_sheet_acceptance.py
"""
import copy
import json
import os
import sys
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

from sheet_spec import (  # noqa: E402
    a1_of,
    expected_calc_grid,
    expected_words,
    load_spec,
    normalize_merge,
    score_sheet,
)

SPEC = load_spec(os.path.join(HERE, "sheet_spec.json"))
BEFORE = "a" * 64
AFTER = BEFORE


def perfect_result():
    return {
        "structured": True,
        "rows": 4,
        "columns": 3,
        "words": list(expected_words(SPEC)),
        "tsv": "INVOICE\t\t\nITEM\tQTY\tCOST\n\t12\t45\nBOOK\t\t90",
        "html": "<table><tr><td colspan='3'>INVOICE</td></tr>"
        "<tr><td>ITEM</td><td>QTY</td><td>COST</td></tr>"
        "<tr><td></td><td>12</td><td>45</td></tr>"
        "<tr><td>BOOK</td><td></td><td>90</td></tr></table>",
    }


def perfect_calc():
    return {
        "paste_executed": True,
        "grid": expected_calc_grid(SPEC),
        "types": [
            ["TEXT", "EMPTY", "EMPTY"],
            ["TEXT", "TEXT", "TEXT"],
            ["EMPTY", "VALUE", "VALUE"],
            ["TEXT", "EMPTY", "VALUE"],
        ],
        "merged_ranges": [[0, 0, 0, 2]],
        "clipboard_formats": [{"id": 49383, "name": "HTML Format"}, {"id": 13, "name": "CF_UNICODETEXT"}],
        "clipboard_has_html": True,
    }


class SheetAcceptance(unittest.TestCase):
    def test_spec_matches_requested_table(self):
        self.assertEqual(SPEC["grid"][0][0], "INVOICE")
        self.assertEqual(SPEC["grid"][1:], [
            ["ITEM", "QTY", "COST"],
            ["", "12", "45"],
            ["BOOK", "", "90"],
        ])
        self.assertEqual(expected_words(SPEC), ["INVOICE", "ITEM", "QTY", "COST", "12", "45", "BOOK", "90"])
        self.assertEqual(a1_of((0, 0, 0, 2)), "A1:C1")
        self.assertEqual(normalize_merge([[0, 0, 0, 2], [0, 0, 0, 2]]), [[0, 0, 0, 2]])

    def test_perfect_ocr_and_real_calc_paste_passes(self):
        result = perfect_result()
        report = score_sheet(SPEC, result, perfect_calc(), BEFORE, AFTER)
        self.assertEqual(report["status"], "pass")
        self.assertEqual(report["scores"]["text_score"], 1.0)
        self.assertEqual(report["scores"]["layout_score"], 1.0)
        self.assertTrue(report["input"]["png_unchanged"])
        self.assertEqual(report["ocr_result"], result)

    def test_text_and_layout_are_scored_independently(self):
        result = perfect_result()
        result["words"] = ["invoice", "item", "QTY", "cost", "12", "45", "NOISE", "90"]
        report = score_sheet(SPEC, result, perfect_calc(), BEFORE, AFTER)
        self.assertEqual(report["status"], "approximate")
        self.assertEqual(report["scores"]["text_score"], 0.875)
        self.assertEqual(report["scores"]["layout_score"], 1.0)
        self.assertEqual(report["scores"]["text_missing"], ["BOOK"])
        self.assertEqual(report["scores"]["text_unexpected"], ["NOISE"])
        # Expected words must never be injected back into OCR output.
        self.assertNotIn("BOOK", result["words"])
        self.assertEqual(report["ocr_result"], result)

    def test_blank_cells_and_title_span_are_checked(self):
        calc = perfect_calc()
        calc["grid"][2][0] = "PEN"
        calc["types"][2][0] = "TEXT"
        calc["merged_ranges"] = [[0, 0, 0, 1]]
        report = score_sheet(SPEC, perfect_result(), calc, BEFORE, AFTER)
        self.assertEqual(report["status"], "approximate")
        self.assertEqual(report["scores"]["text_score"], 1.0)
        self.assertLess(report["scores"]["layout_score"], 1.0)
        self.assertEqual(report["scores"]["blank_matches"], 1)
        self.assertFalse(report["scores"]["span_ok"])
        self.assertEqual(report["scores"]["title_span"], "A1:B1")

    def test_changed_png_hash_blocks(self):
        report = score_sheet(SPEC, perfect_result(), perfect_calc(), BEFORE, "b" * 64)
        self.assertEqual(report["status"], "BLOCK")
        self.assertFalse(report["input"]["png_unchanged"])
        self.assertIn("PNG", report["reason"])

    def test_unstructured_result_is_unsupported(self):
        for field, value in (("structured", False), ("rows", 3), ("columns", 2)):
            result = perfect_result()
            result[field] = value
            report = score_sheet(SPEC, result, perfect_calc(), BEFORE, AFTER)
            self.assertEqual(report["status"], "unsupported")
            self.assertEqual(report["scores"]["text_score"], 1.0)

    def test_extra_token_or_missing_blank_evidence_cannot_pass(self):
        extra = perfect_result()
        extra["words"].append("NOISE")
        self.assertEqual(score_sheet(SPEC, extra, perfect_calc(), BEFORE, AFTER)["status"], "approximate")
        missing = perfect_calc()
        missing["types"][2] = []
        self.assertEqual(score_sheet(SPEC, perfect_result(), missing, BEFORE, AFTER)["status"], "approximate")

    def test_missing_real_paste_is_unsupported(self):
        calc = perfect_calc()
        calc["paste_executed"] = False
        calc["error"] = "UNO bridge unavailable"
        report = score_sheet(SPEC, perfect_result(), calc, BEFORE, AFTER)
        self.assertEqual(report["status"], "unsupported")
        self.assertEqual(report["scores"]["layout_score"], 0.0)
        self.assertIn("UNO bridge unavailable", report["reason"])

    def test_report_schema_and_no_expectation_substitution(self):
        result = perfect_result()
        calc = perfect_calc()
        frozen_result = copy.deepcopy(result)
        frozen_calc = copy.deepcopy(calc)
        report = score_sheet(SPEC, result, calc, BEFORE, AFTER)
        self.assertEqual(report["ocr_result"], frozen_result)
        self.assertEqual(report["calc_paste"], frozen_calc)
        for key in (
            "version", "status", "reason", "input", "ocr_result", "calc_paste",
            "scores", "expected", "sources",
        ):
            self.assertIn(key, report)
        self.assertTrue(report["sources"]["no_expectation_substitution"])
        json.dumps(report, ensure_ascii=False)


if __name__ == "__main__":
    unittest.main(verbosity=2)
