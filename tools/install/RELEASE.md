# Releasing the guided installer

The installer is the v3 executable itself. Users need neither Node nor Cargo. These instructions are for the release owner, from the repository root, with Git and Node 20+ on the packaging machine. There is no automatic publication or update service.

## 1. Freeze the source

Select one reviewed **full** Git commit and a new version in `rust/Cargo.toml` and `rust/Cargo.lock`. Do not retag or replace published artifacts. Every host builds the same clean commit. The output directories below must not exist. Use a private staging location outside the files being released.

```sh
COMMIT=$(git rev-parse HEAD)
node tools/install/release.mjs source --commit "$COMMIT" --out "$WORK/source"
```

The source command only archives that commit, including the license, migrations, lockfile, hidden agent assets, references and `rust/models/blink-8M-int8/` payload. Keep the original model and JSON bytes (no line-ending conversion or Git LFS pointers). Compare the three archived SHA-256 values with `NOTICE.txt`. It does not build a binary. The release builder reads the exact Git blobs, not unstaged files. Stage and verify on the same packaging host; retain the exact archive, not a separately regenerated tarball.

## 2. Collect the native executables

Build from `rust/` using `cargo build --release --locked --bin hexmem`. Check `--version` and `setup --dry-run --json` on each target. Use thin native executables, not archives, wrappers or universal Mach-O containers. Names are `hexmem-VERSION-TARGET` plus `.exe` on Windows. Valid targets are `linux-x64`, `linux-arm64`, `macos-x64`, `macos-arm64`, `windows-x64` and `windows-arm64`. Leave out every target without independent native evidence.

- **Linux:** use a GNU libc baseline build host. Inspect ELF machine type and all `GLIBC_` requirements, then run on the declared minimum distribution and a current one. Record the actual libc floor as `major.minor`. Do not infer compatibility from a successful build on a recent workstation.
- **macOS:** sign the CLI using Developer ID with hardened runtime and secure timestamp. Submit the signed contents in a ZIP to the Apple notary service with `xcrun notarytool submit ... --wait`. Require Accepted; verify `codesign --verify --strict --verbose=2` and Gatekeeper first launch of those same bytes. Keep the ZIP out of the raw executable slot. Set `signer` to the 10-character team ID and `minSystem` to the validated major.minor macOS version. Include translated-shell selection.
- **Windows:** sign and timestamp the final executable with Authenticode. Require `signtool verify /pa /all /v`, a valid publisher in `Get-AuthenticodeSignature`, and successful launch from Windows PowerShell 5.1 and PowerShell 7 on Windows 11. Use the uppercase SHA-256 digest of the signer's DER certificate bytes, not its subject or SHA-1 thumbprint. Set `minSystem` to the native Windows build floor, e.g. `10.0.22000` only if qualified. Check x64 emulation separately.

For each target, place its final binary and `TARGET.proof.json` in `$WORK/artifacts`. The proof is a **maintainer attestation**, not self-certification by the code. Record the underlying command output and signed/notarized identities privately. No secrets, personal paths or conversations belong in the public catalog.

| Field | Required evidence |
| --- | --- |
| `target`, `commit`, `version` | Exact target, full source SHA and Cargo version without `v`. |
| `kit` | The complete `kit` object from that exact binary’s `setup --dry-run --json`. |
| `sha256`, `signer`, `minSystem` | Lowercase SHA-256 of final bytes, platform identity (empty string for Linux), tested OS/libc floor. |
| `clients` | Only successful client IDs (`hermes`, `codex`, `opencode`, `claude`) mapped to actual version strings. At least one required. |
| `checks` | Boolean confirmations below. A missing, false or string value must not qualify. |

Every target requires `native`, `minimumSystem`, `install`, `twoWindows`, `repeat`, `rollback`, `recall`, `isolation`, `disconnect`. Apple and Windows also require `signatures`, Apple `notarized`, Windows `powershell51` and `powershell7`. Test both a clean account and an existing install with spaces and non-ASCII paths, v2 ahead on PATH, modified settings and multiple clients. Confirm cancellation and no terminal produce no installation. Prove an interrupted update preserves unrelated edits and a repeat run produces no duplicates. Exercise a fresh chat in disposable memory: save the payroll CSV decision, recover the Friday dependency and original citation without prompting for memory, deny another profile, then correct it without a reason and check `unknown`. Ensure uninstall/reconnect preserves the record. A server listing alone is insufficient.

For each target, run `hexmem model-info` on the delivered executable and match the revision and hashes to `rust/models/blink-8M-int8/NOTICE.txt`. In a disposable offline store with no model cache, save the statement `automobile` and wait for `index_status` to return `done`. With the query `car`, `search` must have no keyword hits while `contextualize` returns the saved reference with `semantic: ready`. Reopen from another window and verify the same reference after owner handoff. This is a functional check, not a throughput benchmark. Include the model and runtime notices with the distribution.

## 3. Seal the release

```sh
node tools/install/release.mjs prepare --commit "$COMMIT" --artifacts "$WORK/artifacts" --out "$WORK/release"
```

Compare the generated `release.json` with the independent records. Sign those exact bytes with the owner's offline Ed25519 key. Produce the raw 64-byte detached signature at `release.json.sig` (for example with OpenSSL `pkeyutl -sign -rawin`). Never place the private key in the source tree, artifacts or terminal history. Keep the public verification key and its SHA-256 fingerprint (over SPKI DER) in an independently controlled channel, not solely on the install site. A checksum on the same compromised page as a download is not a trust anchor. Do not use test keys or the test fixture module for releases.

```sh
node tools/install/release.mjs verify --commit "$COMMIT" --dir "$WORK/release" --key "$PUBLIC_KEY" --fingerprint "$PIN"
node tools/install/site.mjs --commit "$COMMIT" --dir "$WORK/release" --key "$PUBLIC_KEY" --fingerprint "$PIN" --out "$WORK/site"
```

This rechecks source, license, kit, native architecture headers, file sizes, final byte hashes, pinned key and signature. It does not validate an untrusted operator's claims that tests were run. Keep release-candidate testing separate from promotion. The site renderer must not publish anything or generate a button for a missing platform.

## 4. Promotion and recovery

Run the repository Rust checks from `rust/` and `node --test tools/install/*.test.mjs` from the root. Check the actual command copied on both PowerShell editions and the supported POSIX shells. Test a changed artifact, wrong signer, short transfer, HTTP error, redirect downgrade, restrictive host policy and missing verifier. No invalid bytes may run. Validate keyboard and plain-text flows, no-JavaScript manual download, clipboard denial and existing demo links.

Only after explicit release authorization, publish the corresponding Git commit, matching `vVERSION` release, binaries, license, source tar, catalog and signature. Download the actual release separately and run the same verification against that fresh directory. For immutable releases use `gh release verify` and `gh release verify-asset` as additional checks. Only then promote the assembled static site. Read back its actual commands, compare their pins to the verified release and repeat installation on native machines. No GitHub Actions are needed.

If a release fails verification, remove the affected command or restore the previous qualified site. Do not overwrite an existing signed version or downgrade a user's data store. A local update switches only reviewed registrations. Keep earlier executables while in use or referenced. An unmanaged server or edited managed section is a conflict, not an invitation to reset a profile.
