# Working notes

Discoveries go here. Changes to intended behavior go in the spec.

## Scaffold (2026-12-28)

- The seed was unpacked to the repository root: `CLAUDE.md`, `fixtures/`, and `lab/` at the
  root; the spec, screens, and HTML study under `design_docs/`. Path references in `CLAUDE.md`
  and spec section 4 were updated to match.
- Development host: Ubuntu 24.04.5, kernel 6.8.0-163, ordinary user without passwordless sudo.
  mdadm, blkid, and udevadm are installed; zpool is not. Rust 1.101.0 from rustup, with the
  `x86_64-unknown-linux-musl` target.
- The workspace has one crate per component of spec section 9, plus a thin `dockhand` binary
  crate that the component table does not list. Its budget is proposed in Phase 0.
