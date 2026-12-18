#!/usr/bin/env bash
set -euo pipefail

# Deterministic .deb and .rpm packager for Zetik static musl daemons via nfpm.
#
# Discovers daemon manifests strictly under packaging/<tier>/*/nfpm.yaml so
# Community (AGPL-3.0-only) and Enterprise packaging definitions remain isolated
# by construction (ADR-0019), and emits reproducible .deb/.rpm artifacts plus
# SHA256SUMS.
#
# Usage:
#   scripts/package-deb-rpm.sh --tier <community|enterprise> --arch <x86_64|aarch64> [OPTIONS]
#
# Options:
#   --tier <community|enterprise>  License tier to package (required)
#   --arch <x86_64|aarch64>        Target CPU architecture (required)
#   --version <semver>             Release version string (default: Cargo.toml workspace version)
#   --daemons <d1,d2,...>          Optional comma-separated subset of daemons within --tier
#   --bin-dir <path>               Directory containing built static musl binaries
#                                  (default: target/<arch>-unknown-linux-musl/release)
#   --output <path>                Output directory (default: dist/packages/<tier>)
#   -h, --help                     Show this help message

REPO_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-1767225600}"

usage() {
  sed -n '3,22p' "$0" | sed 's/^# \{0,1\}//'
}

die() {
  echo "ERROR: $*" >&2
  exit 2
}

workspace_version() {
  awk -F'"' '/^\[workspace\.package\]/{in_pkg=1; next} /^\[/{in_pkg=0} in_pkg && /^version[[:space:]]*=/{print $2; exit}' "${REPO_ROOT}/Cargo.toml"
}

epoch_to_rfc3339() {
  local epoch="$1"
  date -u -d "@${epoch}" +"%Y-%m-%dT%H:%M:%SZ"
}

TIER=""
ARCH=""
VERSION=""
DAEMONS_RAW=""
BIN_DIR=""
OUTPUT_DIR=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --tier)
      [ "$#" -ge 2 ] || die "--tier requires a value"
      TIER="$2"
      shift 2
      ;;
    --arch)
      [ "$#" -ge 2 ] || die "--arch requires a value"
      ARCH="$2"
      shift 2
      ;;
    --version)
      [ "$#" -ge 2 ] || die "--version requires a value"
      VERSION="$2"
      shift 2
      ;;
    --daemons)
      [ "$#" -ge 2 ] || die "--daemons requires a value"
      DAEMONS_RAW="$2"
      shift 2
      ;;
    --bin-dir)
      [ "$#" -ge 2 ] || die "--bin-dir requires a value"
      BIN_DIR="$2"
      shift 2
      ;;
    --output)
      [ "$#" -ge 2 ] || die "--output requires a value"
      OUTPUT_DIR="$2"
      shift 2
      ;;
    -h | --help)
      usage
      exit 0
      ;;
    *)
      die "unknown argument: $1"
      ;;
  esac
done

case "$TIER" in
  community | enterprise) ;;
  *)
    die "--tier must be 'community' or 'enterprise' (got '${TIER}')"
    ;;
esac

case "$ARCH" in
  x86_64)
    NFPM_ARCH="amd64"
    DEB_ARCH="amd64"
    RPM_ARCH="x86_64"
    ;;
  aarch64)
    NFPM_ARCH="arm64"
    DEB_ARCH="arm64"
    RPM_ARCH="aarch64"
    ;;
  *)
    die "--arch must be 'x86_64' or 'aarch64' (got '${ARCH}')"
    ;;
esac

if [ -z "$VERSION" ]; then
  VERSION="$(workspace_version)"
fi
if [ -z "$VERSION" ]; then
  die "unable to determine release version; pass --version <semver>"
fi
if [[ ! "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$ ]]; then
  die "invalid semver version '${VERSION}'"
fi

TIER_DIR="${REPO_ROOT}/packaging/${TIER}"
[ -d "$TIER_DIR" ] || die "packaging directory not found for tier '${TIER}': ${TIER_DIR}"

mapfile -t ALLOWED_DAEMONS < <(
  find "$TIER_DIR" -mindepth 2 -maxdepth 2 -name nfpm.yaml -printf '%h\n' \
    | xargs -r -n1 basename \
    | LC_ALL=C sort
)
if [ "${#ALLOWED_DAEMONS[@]}" -eq 0 ]; then
  die "no nfpm.yaml manifests found under ${TIER_DIR}"
fi

SELECTED_DAEMONS=()
if [ -n "$DAEMONS_RAW" ]; then
  IFS=',' read -r -a requested <<< "$DAEMONS_RAW"
  for daemon in "${requested[@]}"; do
    daemon="${daemon//[[:space:]]/}"
    [ -n "$daemon" ] || continue
    allowed=false
    for candidate in "${ALLOWED_DAEMONS[@]}"; do
      if [ "$daemon" = "$candidate" ]; then
        allowed=true
        break
      fi
    done
    if [ "$allowed" != true ]; then
      die "daemon '${daemon}' is not permitted in tier '${TIER}' (allowed: ${ALLOWED_DAEMONS[*]})"
    fi
    SELECTED_DAEMONS+=("$daemon")
  done
else
  SELECTED_DAEMONS=("${ALLOWED_DAEMONS[@]}")
fi

if [ "${#SELECTED_DAEMONS[@]}" -eq 0 ]; then
  die "no daemons selected for packaging"
fi

TARGET="${ARCH}-unknown-linux-musl"
if [ -z "$BIN_DIR" ]; then
  BIN_DIR="${REPO_ROOT}/target/${TARGET}/release"
fi
if [ -z "$OUTPUT_DIR" ]; then
  OUTPUT_DIR="${REPO_ROOT}/dist/packages/${TIER}"
fi

command -v sha256sum >/dev/null 2>&1 || die "sha256sum is required"
command -v python3 >/dev/null 2>&1 || die "python3 is required"
NFPM_BIN="$("${REPO_ROOT}/scripts/ensure-nfpm.sh")"
NFPM_MTIME="$(epoch_to_rfc3339 "$SOURCE_DATE_EPOCH")"

STAGE_ROOT="$(mktemp -d)"
cleanup() {
  rm -rf "$STAGE_ROOT"
}
trap cleanup EXIT

mkdir -p "$OUTPUT_DIR"

render_maintainer_scripts() {
  local daemon="$1"
  local stage_dir="$2"
  local service_name="${daemon}.service"
  local script_src script_name

  for script_name in preinstall.sh postinstall.sh preremove.sh postremove.sh; do
    script_src="${REPO_ROOT}/packaging/scripts/${script_name}"
    [ -f "$script_src" ] || die "missing maintainer script template: ${script_src}"
    sed "s|@@SERVICE_NAME@@|${service_name}|g" "$script_src" > "${stage_dir}/${script_name}"
    chmod 0755 "${stage_dir}/${script_name}"
  done
}

PACKAGED_FILES=()
for daemon in "${SELECTED_DAEMONS[@]}"; do
  manifest_dir="${TIER_DIR}/${daemon}"
  manifest_path="${manifest_dir}/nfpm.yaml"
  src_bin="${BIN_DIR}/${daemon}"
  [ -f "$manifest_path" ] || die "manifest not found: ${manifest_path}"
  [ -f "$src_bin" ] || die "binary not found: ${src_bin}"

  stage_dir="${STAGE_ROOT}/${daemon}"
  mkdir -p "$stage_dir"
  render_maintainer_scripts "$daemon" "$stage_dir"

  rendered_manifest="${stage_dir}/nfpm.yaml"
  python3 - "$manifest_path" "$rendered_manifest" \
    "$REPO_ROOT" "$manifest_dir" "$stage_dir" "$src_bin" "$VERSION" "$NFPM_ARCH" "$NFPM_MTIME" <<'PY'
import pathlib, sys

src, dst, repo_root, manifest_dir, stage_dir, bin_path, version, nfpm_arch, nfpm_mtime = sys.argv[1:]
text = pathlib.Path(src).read_text(encoding="utf-8")
for key, value in (
    ("${REPO_ROOT}", repo_root),
    ("${MANIFEST_DIR}", manifest_dir),
    ("${STAGE_DIR}", stage_dir),
    ("${BIN_PATH}", bin_path),
    ("${VERSION}", version),
    ("${NFPM_ARCH}", nfpm_arch),
    ("${NFPM_MTIME}", nfpm_mtime),
):
    text = text.replace(key, value)
pathlib.Path(dst).write_text(text, encoding="utf-8")
PY

  deb_name="${daemon}_${VERSION}_${DEB_ARCH}.deb"
  rpm_name="${daemon}-${VERSION}-1.${RPM_ARCH}.rpm"
  deb_out="${OUTPUT_DIR}/${deb_name}"
  rpm_out="${OUTPUT_DIR}/${rpm_name}"

  SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" \
    "$NFPM_BIN" package --config "$rendered_manifest" --packager deb --target "$deb_out" >/dev/null

  SOURCE_DATE_EPOCH="$SOURCE_DATE_EPOCH" \
    "$NFPM_BIN" package --config "$rendered_manifest" --packager rpm --target "$rpm_out" >/dev/null

  PACKAGED_FILES+=("$deb_name" "$rpm_name")
done

mapfile -t SORTED_FILES < <(printf '%s\n' "${PACKAGED_FILES[@]}" | LC_ALL=C sort)
(
  cd "$OUTPUT_DIR"
  sha256sum "${SORTED_FILES[@]}" > SHA256SUMS
)

echo "Packaged ${#SORTED_FILES[@]} deterministic ${TIER} .deb/.rpm artifact(s) (${ARCH}) into ${OUTPUT_DIR}"
