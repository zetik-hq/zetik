#!/usr/bin/env bash
# Sourced by the scripts that bundle prebuilt binaries: checks their architecture.

# is_elf_for <x86_64|aarch64> <file>: succeeds for a 64-bit ELF file of that architecture.
is_elf_for() {
  local machine
  # The little-endian e_machine: EM_X86_64 (0x3e), EM_AARCH64 (0xb7).
  case "$1" in
    x86_64) machine="3e00" ;;
    aarch64) machine="b700" ;;
    *) return 1 ;;
  esac
  # The ELF magic, then the 64-bit class byte.
  [ "$(od -An -tx1 -N5 "$2" | tr -d ' \n')" = "7f454c4602" ] &&
    [ "$(od -An -tx1 -j18 -N2 "$2" | tr -d ' \n')" = "${machine}" ]
}
