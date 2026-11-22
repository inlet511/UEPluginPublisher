# Changelog

## Unreleased

- Share platform descriptor analysis between submission inspection and release preflight, including field placement, legacy conflicts, duplicate entries, allow/deny overlaps and target support.
- Distinguish root, module and dependency-reference empty-list semantics; report build/runtime ambiguities and preserve intentional editor/optional-module differences.
- Stop automatically populating unspecified module platform allow lists during packaging.

- Decode native Windows compiler/linker log lines using the local code page when they are not UTF-8, and buffer incomplete lines to preserve split multibyte characters.
- Request UTF-8 output from AutomationTool while preserving the raw build log.

- Added per-file exclusions and a root README shortcut in the publishing UI.
- Added FilterPlugin diagnostics, before/after previews, and optional source configuration write-back with backups.
- Synchronize Filter rules with retained submission files without generating negative rules for removed files.
- Report duplicate FilterPlugin sections/rules and retained-file exclusion conflicts during standalone inspection.

## 0.2.0

- Added a desktop interface alongside the CLI, including multiple plugin profiles, engine discovery, per-plugin settings, and live task logs.
- Added source submission inspection for ZIPs and plugin folders, result filtering, and JSON / Markdown reports.
- Added optional compilation validation, source and binary archives, file inventories, and SHA256 verification.
- Added low-memory compilation settings and a force-stop control for the tool's build process tree.
- Applied a consistent dark palette across both pages and improved text contrast and auxiliary text size.

## 0.1.0

- Initial command-line engine discovery, profile setup, and plugin packaging workflow.
