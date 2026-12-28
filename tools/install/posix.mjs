// URLs, hashes, sizes and minimum versions come from a verified catalog only.
// POSIX sh reads the wrapper from argv, not stdin. No downloaded text is evaluated.
import { releaseBase, requireCatalog } from './release.mjs';

const match = {
  'linux-x64': 'Linux-x86_64|Linux-amd64',
  'linux-arm64': 'Linux-aarch64|Linux-arm64',
  'macos-x64': 'Darwin-x86_64',
  'macos-arm64': 'Darwin-arm64',
};
export function renderPosix(catalog) {
  const assets = requireCatalog(catalog).targets.filter(t=>Object.hasOwn(match,t.target));
  if (!assets.length) return null;
  const cases = assets.map(t => {
    const [major,minor]=t.minSystem.split('.');
    return `${match[t.target]}) f=${t.name}; n=${t.bytes}; h=${t.sha256}; a=${major}; b=${minor}; team=${t.signer} ;;`;
  }).join(' ');
  const lines = [
    'set -eu', 'umask 077',
    'fail() { echo "HexMem: $*" >&2; exit 1; }',
    '[ -t 0 ] && [ -t 1 ] || fail "Open an interactive terminal first"',
    'os=$(uname -s)', 'cpu=$(uname -m)',
    'if [ "$os" = Darwin ] && [ "$(sysctl -in sysctl.proc_translated 2>/dev/null || :)" = 1 ]; then cpu=arm64; fi',
    `case "$os-$cpu" in ${cases} *) fail "No verified download for $os $cpu" ;; esac`,
    'if [ "$os" = Darwin ]; then v=$(sw_vers -productVersion); else v=$(getconf GNU_LIBC_VERSION) || fail "GNU libc required"; case "$v" in "glibc "*) v=${v#* } ;; *) fail "GNU libc required" ;; esac; fi',
    'x=${v%%.*}', 'y=${v#*.}', 'y=${y%%.*}',
    '[ "$x" -gt "$a" ] || { [ "$x" -eq "$a" ] && [ "$y" -ge "$b" ]; } || fail "Need macOS or glibc $a.$b or newer for $os"',
    'case "$HOME" in /*) ;; *) fail "Absolute home directory required" ;; esac',
    'd=$(mktemp -d "$HOME/.hexmem-setup.XXXXXXXX") || fail "No private staging directory"',
    'p=$d/hexmem', 'clean() { rc=$?; trap - 0; rm -f "$p" && rmdir "$d" || echo "Check staging directory $d" >&2; exit "$rc"; }',
    'trap clean 0', 'trap "exit 130" INT HUP TERM',
    `echo "Downloading $f"`,
    `status=$(curl -q -fsSL --proto =https --proto-redir =https --max-redirs 5 --connect-timeout 15 --max-time 300 --max-filesize "$n" -w "%{http_code}" -o "$p" "${releaseBase(catalog)}/$f") || fail "Download failed"`,
    '[ "$status" = 200 ] && [ "$(wc -c < "$p")" -eq "$n" ] || fail "Incomplete download"',
    'if command -v sha256sum >/dev/null; then digest=$(sha256sum < "$p"); elif command -v shasum >/dev/null; then digest=$(shasum -a 256 < "$p"); else fail "SHA-256 verifier required"; fi',
    '[ "${digest%% *}" = "$h" ] || fail "Checksum mismatch"',
    'chmod 700 "$p"',
    'if [ "$os" = Darwin ]; then /usr/bin/codesign --verify --strict -R="anchor apple generic and certificate leaf[subject.OU] = \\"$team\\"" "$p" || fail "Publisher check failed"; /usr/sbin/spctl --assess --type execute "$p" || fail "Apple trust check failed"; fi',
    '[ -x "$p" ] || fail "Home cannot execute files; use the verified manual download"',
    '"$p" setup',
  ];
  const program=lines.join('; ');
  if (/[\r\n']/.test(program) || Buffer.byteLength(program)>4000) throw new Error('unsafe or oversized shell command');
  return `sh -c '${program}'`;
}
