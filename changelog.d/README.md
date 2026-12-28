# Changelog notes

Each user-visible change adds one new file here instead of editing [CHANGELOG.md](../CHANGELOG.md), so changes made at the same time never conflict. `just release` moves the notes into the changelog.

1. Name the file after the change, starting with the part of Overtone it affects, in lowercase words joined by hyphens: `quick-double-waveform-zoom.md`. Notes are gathered in file name order, so a shared first word keeps related ones together. The name must not be taken, so don't use a general one such as `fixes.md`.

2. Write one bullet per change, for the people using Overtone. Put each bullet on one line, start it with `-` and a space, and add no headings:

   ```markdown
   - **Quick Double** now zooms the waveform when you pinch.
   ```

3. Link to a file in this repository as `../docs/quick-double.md`, which is corrected when the note moves, or to a website with its full URL.

To fix a note that hasn't been released yet, edit its file. If it was already gathered, edit its bullet in `CHANGELOG.md`.

The commit hook and CI check the format. To check it yourself, run `scripts/changelog_notes.py check`. To read all unreleased notes together, run `just gather-notes --dry-run`.
