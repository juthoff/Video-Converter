# 0003: GPL-3.0-or-later

Status: accepted (2026-12-09)

## Context

The repository is public and needs a license. The app will ship FFmpeg builds that include the
x264 and x265 encoders, which makes those builds GPL-licensed.

## Decision

Video Converter is licensed under the GNU General Public License, version 3 or (at your option)
any later version. The SPDX identifier is `GPL-3.0-or-later`.

## Consequences

- The app and the bundled FFmpeg are under compatible licenses, so they can be shipped together
  without separating them legally.
- Anyone may use, study, change and share the app. Changed versions that are distributed must be
  offered under the same license, with source.
- Dependencies must be GPL-compatible. MIT, BSD, Apache-2.0, MPL-2.0 and LGPL are; check anything
  else before adding it.
- Release builds must name the exact FFmpeg version and offer its source
  (`THIRD-PARTY-NOTICES.md`).
- "Or later" was chosen over "3.0 only" so that a future GPL version can be adopted without asking
  every contributor. Changing to "only" is trivial as long as there is a single author.
