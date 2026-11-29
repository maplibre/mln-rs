"""Unit tests for the CI PR summary comment renderer and parsers."""

from __future__ import annotations

import io
import pathlib
import tempfile
import unittest
import zipfile

from tools.ci.pr_comment import (
    MARKER,
    PatchCoverage,
    PreviewInfo,
    ReportData,
    compute_patch_coverage,
    format_line_ranges,
    merge_lcov,
    normalize_source_path,
    parse_lcov,
    parse_patch_added_lines,
    render_comment,
    safe_extract_zip,
    sanitize_preview_url,
)


class PathAndLcovTest(unittest.TestCase):
    def test_normalize_source_path_across_platforms(self) -> None:
        self.assertEqual(
            normalize_source_path("/home/runner/work/mln-rs/mln-rs/crates/mln_engine/src/lib.rs"),
            "crates/mln_engine/src/lib.rs",
        )
        self.assertEqual(
            normalize_source_path("/Users/runner/work/mln-rs/mln-rs/src/lib.rs"),
            "src/lib.rs",
        )
        self.assertEqual(
            normalize_source_path(r"D:\a\mln-rs\mln-rs\crates\mln_style\src\style.rs"),
            "crates/mln_style/src/style.rs",
        )
        self.assertEqual(
            normalize_source_path("./crates/mln_c/src/lib.rs"),
            "crates/mln_c/src/lib.rs",
        )

    def test_parse_and_merge_lcov_takes_max_hits(self) -> None:
        linux = "\n".join(
            [
                "SF:/home/runner/work/mln-rs/mln-rs/crates/mln_engine/src/a.rs",
                "DA:10,0",
                "DA:11,3",
                "DA:12,0",
                "end_of_record",
            ]
        )
        macos = "\n".join(
            [
                "SF:/Users/runner/mln-rs/crates/mln_engine/src/a.rs",
                "DA:10,2",
                "DA:11,1",
                "DA:12,0",
                "end_of_record",
            ]
        )
        merged = merge_lcov([parse_lcov(linux), parse_lcov(macos)])
        self.assertEqual(
            merged["crates/mln_engine/src/a.rs"], {10: 2, 11: 3, 12: 0}
        )


class PatchCoverageTest(unittest.TestCase):
    def test_parse_patch_added_lines(self) -> None:
        patch = "\n".join(
            [
                "@@ -10,3 +10,5 @@ fn foo() {",
                " context",
                "-removed",
                "+added1",
                "+added2",
                " context2",
                "+added3",
                "@@ -30,0 +33,2 @@ fn bar() {",
                "+bar1",
                "+bar2",
                "\\ No newline at end of file",
            ]
        )
        self.assertEqual(parse_patch_added_lines(patch), {11, 12, 14, 33, 34})

    def test_compute_patch_coverage_ignores_non_coverable_and_removed(self) -> None:
        lcov = {
            "crates/mln_engine/src/foo.rs": {11: 1, 12: 0, 14: 0},
            "crates/mln_engine/src/removed.rs": {1: 0},
        }
        changed_files = [
            {
                "filename": "crates/mln_engine/src/foo.rs",
                "status": "modified",
                "patch": "@@ -10,2 +10,5 @@\n ctx\n+a\n+b\n+comment_not_in_lcov\n+d\n",
            },
            {
                "filename": "crates/mln_engine/src/removed.rs",
                "status": "removed",
                "patch": "@@ -1,1 +0,0 @@\n-old\n",
            },
            {
                "filename": "README.md",
                "status": "modified",
                "patch": "@@ -1,1 +1,2 @@\n+# hello\n",
            },
        ]
        cov = compute_patch_coverage(changed_files, lcov)
        self.assertEqual(cov.covered, 1)
        self.assertEqual(cov.coverable, 3)
        self.assertEqual(cov.missed_by_file, {"crates/mln_engine/src/foo.rs": [12, 14]})
        self.assertEqual(cov.truncated_files, [])

    def test_format_line_ranges(self) -> None:
        self.assertEqual(
            format_line_ranges([4, 5, 6, 10, 12, 13]),
            [(4, 6), (10, 10), (12, 13)],
        )


class SanitizeAndRenderTest(unittest.TestCase):
    def test_sanitize_preview_url_enforces_pages_host(self) -> None:
        self.assertEqual(
            sanitize_preview_url("https://pr-42.mln-rs.pages.dev"),
            "https://pr-42.mln-rs.pages.dev",
        )
        self.assertEqual(
            sanitize_preview_url("https://mln-rs.pages.dev/"),
            "https://mln-rs.pages.dev/",
        )
        for bad in (
            "http://pr-42.mln-rs.pages.dev",
            "https://evil.example/mln-rs.pages.dev",
            "https://mln-rs.pages.dev.evil.example",
            "https://pr-42.mln-rs.pages.dev/foo) [bar](https://evil.example",
            "javascript:alert(1)",
            "",
            None,
        ):
            with self.subTest(bad=bad):
                self.assertIsNone(sanitize_preview_url(bad))

    def test_render_returns_none_when_empty(self) -> None:
        report = ReportData(
            repository="maplibre/mln-rs",
            pr_number=42,
            head_sha="abcdef1234567890",
            run_url="https://github.com/maplibre/mln-rs/actions/runs/1",
            is_fork=False,
        )
        self.assertIsNone(render_comment(report))

    def test_render_preview_and_partial_coverage(self) -> None:
        report = ReportData(
            repository="maplibre/mln-rs",
            pr_number=42,
            head_sha="abcdef1234567890",
            run_url="https://github.com/maplibre/mln-rs/actions/runs/1",
            is_fork=False,
            preview=PreviewInfo(
                alias_url="https://pr-42.mln-rs.pages.dev",
                deployment_url="https://deadbeef.mln-rs.pages.dev",
            ),
            coverage=PatchCoverage(
                covered=9,
                coverable=12,
                missed_by_file={"crates/mln_engine/src/a.rs": [10, 11, 20]},
                truncated_files=[],
            ),
        )
        body = render_comment(report)
        assert body is not None
        self.assertTrue(body.startswith(MARKER))
        self.assertIn("`abcdef1`", body)
        self.assertIn("[pr-42.mln-rs.pages.dev](https://pr-42.mln-rs.pages.dev)", body)
        self.assertIn("([commit](https://deadbeef.mln-rs.pages.dev))", body)
        self.assertIn("Patch **75.0%** (9/12 lines)", body)
        self.assertIn("https://app.codecov.io/gh/maplibre/mln-rs/pull/42", body)
        self.assertIn("Uncovered lines (3 lines in 1 file)", body)
        self.assertIn("[L10-L11](https://github.com/maplibre/mln-rs/blob/abcdef1234567890/crates/mln_engine/src/a.rs#L10-L11)", body)
        self.assertIn("[L20](https://github.com/maplibre/mln-rs/blob/abcdef1234567890/crates/mln_engine/src/a.rs#L20)", body)

    def test_render_fork_pr_omits_codecov_and_full_coverage_omits_details(self) -> None:
        report = ReportData(
            repository="maplibre/mln-rs",
            pr_number=42,
            head_sha="abcdef1234567890",
            run_url="https://github.com/maplibre/mln-rs/actions/runs/1",
            is_fork=True,
            coverage=PatchCoverage(
                covered=5,
                coverable=5,
                missed_by_file={},
                truncated_files=[],
            ),
        )
        body = render_comment(report)
        assert body is not None
        self.assertIn("Patch **100.0%** (5/5 lines)", body)
        self.assertNotIn("Codecov", body)
        self.assertNotIn("<details>", body)

    def test_safe_extract_zip_rejects_traversal(self) -> None:
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zf:
            zf.writestr("../escape.txt", "boom")
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                safe_extract_zip(buf.getvalue(), pathlib.Path(tmp))


if __name__ == "__main__":
    unittest.main()
