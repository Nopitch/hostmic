# hostmic

Open-source Windows virtual microphone driver fed by a user-mode host, in Rust. **`PLAN.md` is
the source of truth**: read it before proposing anything, update it when a decision changes.

## Rules

- Everything in English: code, comments, docs, commit messages, pull requests.
- One notion per pull request. Explain the why before the code.
- Every `unsafe` block has a `// SAFETY:` comment (enforced by clippy:
  `undocumented_unsafe_blocks`, `multiple_unsafe_ops_per_block`).
- Real-time paths (anything called per audio period): no allocation, no lock, no I/O.
- **The driver is only ever loaded in a test VM** (Hyper-V, test signing on, snapshot first),
  never on the maintainer's everyday machine (Secure Boot, anti-cheats).
- Before using a crate API, read its docs on docs.rs for the version in `Cargo.lock`.
- Rust is pinned in `rust-toolchain.toml`; bump it on purpose only.

## Build

`cargo wdk build` (cargo-wdk 0.2.0) from the repository root, with LLVM's `bin` on `PATH` and
`LIBCLANG_PATH` set to it. Output: `target/debug/hostmic_driver_package/` (`.sys`, `.inf`,
`.cat`, test certificate). `cargo make` is not used: it needs symbolic links (Developer Mode).
Lints: `cargo fmt --all --check` and `cargo clippy --all-targets -- -D warnings`.

## Git and CI

- Branches and pull requests; the maintainer merges them himself (`Protect main` ruleset:
  required checks `zizmor`, `secrets`, `driver`, `fuzz`, `dependencies` and `dco`, high or
  critical CodeQL alerts blocking, squash only, code-owner review, admin bypass through a pull
  request).
  Never stack pull requests.
- Every commit is signed off (`git commit -s`, Developer Certificate of Origin): the `dco` check
  rejects unsigned commits.
- No claude.ai session link in commits, pull requests or issues: the repository is public.
  `.claude/settings.json` turns off the one Claude Code adds by default.
- A pull request that touches the checks (`.github/`, the scanners' settings) can make them green
  without testing anything (SECURITY.md, "What a green check proves"): say so to the maintainer
  when it is ready to merge, and name the files to review.
- Merge command for the maintainer (PowerShell), waiting for the head and the 6 required checks,
  and asking for a confirmation when the pull request touches those files:
  `$h = gh pr view <n> --repo Nopitch/hostmic --json headRefOid -q .headRefOid; while ([int](gh pr checks <n> --repo Nopitch/hostmic --required --json name --jq length 2>$null) -lt 6) { Start-Sleep 10 }; gh pr checks <n> --repo Nopitch/hostmic --required --watch --fail-fast; if ($LASTEXITCODE -eq 0) { $f = gh api --paginate "repos/Nopitch/hostmic/pulls/<n>/files?per_page=100" --jq '.[] | .filename, .previous_filename // empty'; if ($LASTEXITCODE -eq 0) { $c = @(@($f) -match '^(\.github/|[^/]*(leaks|zizmor))'); if ($c) { Write-Host "Touches the checks, green proves nothing here: $c" }; if (-not $c -or (Read-Host 'Diff of these files reviewed? (yes)') -eq 'yes') { gh pr merge <n> --repo Nopitch/hostmic --squash --delete-branch --admin --match-head-commit $h } } }`
- Public repository: GitHub-hosted runners only, never self-hosted. Actions pinned by full
  commit SHA (enforced by the repository settings).
- `Protect tags`: `v*` tags can be neither moved nor deleted.
