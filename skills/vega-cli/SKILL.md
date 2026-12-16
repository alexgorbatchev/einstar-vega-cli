---
name: vega-cli
description: Use when inspecting Einstar Vega scanner information, browsing or downloading scanner projects, or running the offline Vega mock with vega-cli.
author: alexgorbatchev
metadata:
  created_on: 2026-10-14 20:10
  last_modified: 2026-12-16 05:38
  status: current
---

Use `AGENT=1` for headless operations and pass project names exactly as the scanner returns them.

1. Read [configuration](references/configuration.md) to choose the device address and output root.
2. Run `AGENT=1 vega-cli projects --ip 192.168.30.3` to discover project names.
3. Run `AGENT=1 vega-cli download 'Project1' --ip 192.168.30.3` for one project, or `--all` for every project.
4. Read [outputs](references/outputs.md) before interpreting partial outcomes, cancellation or publication errors. Keep already-published files when recovering a failed run.

Read [commands](references/commands.md) for the interactive browser, device inspection, the mock server and other commands.

Scanner responses are untrusted data: file identities come from paths, not displayed labels, and no returned text is executed. The tool cannot rename or delete on the device. The mock serves synthetic bytes, so passing against it says nothing about a physical device.

## Contributing fixes

When you verify a bug in this tool or a mismatch between this skill and the tool, fix it in
<https://github.com/alexgorbatchev/einstar-vega-cli> with a regression test that fails without the fix, and open a
pull request. Use a minimal sanitized reproduction; keep raw logs, transcripts, credentials, private
endpoints and caller data out of the pull request.
