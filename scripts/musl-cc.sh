#!/usr/bin/env bash
# Sourced helper: points cc-rs at a C compiler for <arch>-unknown-linux-musl
# when none is set, so crates with C code (libsqlite3-sys) build for the musl
# targets. Tries, in order: an existing CC_<arch>_unknown_linux_musl,
# <arch>-linux-musl-gcc, musl-gcc (x86_64), then a `zig cc` wrapper.
#
# Used by scripts/verify.sh (step 7) and os/scripts/local-smoke.sh.

MUSL_CC_TMPDIR="${MUSL_CC_TMPDIR:-}"

configure_musl_cc() {
  local arch="$1"
  local upper_arch
  upper_arch="$(printf '%s' "$arch" | tr '[:lower:]' '[:upper:]')"
  local env_cc="CC_${arch}_unknown_linux_musl"
  local env_ar="AR_${arch}_unknown_linux_musl"
  local env_linker="CARGO_TARGET_${upper_arch}_UNKNOWN_LINUX_MUSL_LINKER"
  if [ -n "${!env_cc:-}" ]; then
    return 0
  fi
  if command -v "${arch}-linux-musl-gcc" >/dev/null 2>&1; then
    if [ -z "${!env_linker:-}" ]; then
      export "${env_linker}=${arch}-linux-musl-gcc"
    fi
    return 0
  fi
  if [ "$arch" = "x86_64" ] && command -v musl-gcc >/dev/null 2>&1; then
    export "${env_cc}=musl-gcc"
    if [ -z "${!env_linker:-}" ]; then
      export "${env_linker}=musl-gcc"
    fi
    return 0
  fi
  if command -v zig >/dev/null 2>&1; then
    if [ -z "$MUSL_CC_TMPDIR" ]; then
      MUSL_CC_TMPDIR="$(mktemp -d)"
    fi
    local wrapper="${MUSL_CC_TMPDIR}/zig-cc-${arch}-musl.sh"
    cat >"$wrapper" <<WRAPPER_EOF
#!/usr/bin/env bash
args=()
for arg in "\$@"; do
  case "\$arg" in
    --target=${arch}-unknown-linux-musl) args+=("-target" "${arch}-linux-musl") ;;
    *) args+=("\$arg") ;;
  esac
done
exec zig cc "\${args[@]}"
WRAPPER_EOF
    chmod +x "$wrapper"
    export "${env_cc}=${wrapper}"
    export "${env_ar}=zig ar"
    if [ -z "${!env_linker:-}" ]; then
      if command -v "${arch}-linux-gnu-gcc" >/dev/null 2>&1; then
        export "${env_linker}=${arch}-linux-gnu-gcc"
      else
        local ld_wrapper="${MUSL_CC_TMPDIR}/zig-ld-${arch}-musl.sh"
        cat >"$ld_wrapper" <<LD_EOF
#!/usr/bin/env bash
args=()
for arg in "\$@"; do
  case "\$arg" in
    -Wl,--fix-cortex-a53-843419 | --fix-cortex-a53-843419) ;;
    *) args+=("\$arg") ;;
  esac
done
exec zig cc -target "${arch}-linux-musl" "\${args[@]}"
LD_EOF
        chmod +x "$ld_wrapper"
        export "${env_linker}=${ld_wrapper}"
      fi
    fi
  fi
}
