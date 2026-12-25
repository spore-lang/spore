#!/usr/bin/env bash
# Deterministic Spore contract, proof, test, build, and interpreter cross-check helper.
# Usage:
#   spore_check.sh <target.sp|project-dir> [--format] [--interpret] [--build <out-bin>] [--skip-test] [--require-test]
# Exit codes:
#   0 = PASS
#   1 = FAIL (type/proof/test/build/interpret mismatch or invalid invocation)
#   2 = UNAVAILABLE (spore CLI not found)

set -euo pipefail

die() {
  echo "spore_check.sh: $*" >&2
  exit 1
}

abs_dir() {
  (cd "$1" && pwd)
}

find_spore_bin() {
  if [ -n "${SPORE_BIN:-}" ] && [ -x "$SPORE_BIN" ]; then
    printf '%s\n' "$SPORE_BIN"
    return 0
  fi
  if command -v spore >/dev/null 2>&1; then
    command -v spore
    return 0
  fi
  local cargo_home="${CARGO_HOME:-$HOME/.cargo}"
  local cand
  for cand in \
    "$HOME/.local/bin/spore" \
    "$cargo_home/bin/spore"
  do
    if [ -n "$cand" ] && [ -x "$cand" ]; then
      printf '%s\n' "$cand"
      return 0
    fi
  done
  return 1
}

main() {
  local target="" do_format=0 do_interpret=0 skip_test=0 require_test=0 build_out=""
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --format) do_format=1; shift ;;
      --interpret) do_interpret=1; shift ;;
      --skip-test) skip_test=1; shift ;;
      --require-test) require_test=1; shift ;;
      --build) [ "$#" -ge 2 ] || die "--build requires <out-bin>"; build_out="$2"; shift 2 ;;
      -h|--help)
        sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
        exit 0
        ;;
      -*) die "unknown option: $1" ;;
      *)
        [ -z "$target" ] || die "unexpected extra argument: $1"
        target="$1"; shift
        ;;
    esac
  done

  [ -n "$target" ] || die "usage: spore_check.sh <target.sp|project-dir> [--format] [--interpret] [--build <out-bin>] [--skip-test] [--require-test]"
  [ -e "$target" ] || die "spore target not found: $target"

  local spore_bin=""
  if ! spore_bin="$(find_spore_bin)"; then
    echo "CHECK spore UNAVAILABLE (spore CLI not found; set SPORE_BIN or install spore from https://github.com/spore-lang/spore/releases)" >&2
    exit 2
  fi

  local log_dir
  if git rev-parse --git-dir >/dev/null 2>&1; then
    log_dir="$(abs_dir "$(git rev-parse --git-dir)")/spore-verify-logs"
  else
    log_dir="/tmp/spore-verify-logs"
  fi
  mkdir -p "$log_dir"

  local is_dir=0 target_abs sp_files=()
  if [ -d "$target" ]; then
    is_dir=1
    target_abs="$(abs_dir "$target")"
    [ -f "$target_abs/spore.toml" ] || die "spore project dir missing spore.toml: $target_abs"
    local sf
    for sf in "$target_abs"/src/*.sp; do
      if [ -f "$sf" ]; then
        sp_files+=("$sf")
      fi
    done
  else
    target_abs="$(abs_dir "$(dirname "$target")")/$(basename "$target")"
    sp_files+=("$target_abs")
  fi

  local ver ts rc=0
  ver="$("$spore_bin" --version 2>/dev/null | head -n 1 || echo unknown)"
  echo "SPORE bin=$spore_bin version=\"$ver\" target=$target_abs"
  ts="$(date +%Y%m%d-%H%M%S)"

  # 1. Optional format check
  if [ "$do_format" -eq 1 ] && [ "${#sp_files[@]}" -gt 0 ]; then
    local fmt_log="$log_dir/${ts}-spore-fmt-$$.log"
    set +e
    "$spore_bin" format --check "${sp_files[@]}" >"$fmt_log" 2>&1
    local fmt_rc=$?
    set -e
    printf 'CHECK spore-format exit=%d log=%s\n' "$fmt_rc" "$fmt_log"
    if [ "$fmt_rc" -ne 0 ]; then tail -n 60 "$fmt_log"; rc=1; fi
  fi

  # 2. Type, purity, termination & proof check
  local chk_log="$log_dir/${ts}-spore-check-$$.log"
  set +e
  "$spore_bin" check --json "$target_abs" >"$chk_log" 2>&1
  local chk_rc=$?
  set -e
  printf 'CHECK spore-check exit=%d log=%s\n' "$chk_rc" "$chk_log"
  if [ "$chk_rc" -ne 0 ]; then
    tail -n 60 "$chk_log"
    if grep -Eiq 'missing or corrupt package' "$chk_log"; then
      echo "HINT: ensure SPORE_HOME and HOME match the environment where 'spore fetch --locked' ran" >&2
    fi
    exit 1
  fi

  # 3. Pure `fn test_*() -> Bool` tests
  if [ "$skip_test" -eq 0 ]; then
    local has_tests=0
    if [ "${#sp_files[@]}" -gt 0 ] && grep -Eq '^[[:space:]]*(pub[[:space:]]+)?fn[[:space:]]+test_[A-Za-z0-9_]*[[:space:]]*\([[:space:]]*\)' "${sp_files[@]}"; then
      has_tests=1
    fi
    if [ "$has_tests" -eq 0 ]; then
      if [ "$require_test" -eq 1 ]; then
        echo "CHECK spore-test FAIL (no 'fn test_*() -> Bool' found and --require-test set)" >&2
        rc=1
      else
        echo "CHECK spore-test skipped (no 'fn test_*() -> Bool' defined)"
      fi
    else
      local tst_log="$log_dir/${ts}-spore-test-$$.log"
      set +e
      "$spore_bin" test "$target_abs" >"$tst_log" 2>&1
      local tst_rc=$?
      set -e
      printf 'CHECK spore-test exit=%d log=%s\n' "$tst_rc" "$tst_log"
      if [ "$tst_rc" -ne 0 ]; then tail -n 60 "$tst_log"; rc=1; fi
    fi
  fi

  # 4. Optional native build
  if [ -n "$build_out" ]; then
    local bld_log="$log_dir/${ts}-spore-build-$$.log"
    set +e
    "$spore_bin" build "$target_abs" -o "$build_out" >"$bld_log" 2>&1
    local bld_rc=$?
    set -e
    printf 'CHECK spore-build exit=%d out=%s log=%s\n' "$bld_rc" "$build_out" "$bld_log"
    if [ "$bld_rc" -ne 0 ]; then tail -n 60 "$bld_log"; rc=1; fi
  fi

  # 5. Optional native vs interpreter cross-check (standalone file with zero-arg fn main() or static main)
  if [ "$do_interpret" -eq 1 ]; then
    if [ "$is_dir" -eq 1 ]; then
      echo "CHECK spore-interpret skipped for project dir (pass args explicitly via differential script)"
    elif ! grep -Eq '^[[:space:]]*(pub[[:space:]]+)?(fn[[:space:]]+main[[:space:]]*\([[:space:]]*\)|static[[:space:]]+main([[:space:]]*([:=#]|$)))' "$target_abs"; then
      echo "CHECK spore-interpret skipped (no zero-arg 'fn main()' or 'static main' in standalone file)"
    else
      local nat_out="$log_dir/${ts}-spore-native-$$.out"
      local nat_err="$log_dir/${ts}-spore-native-$$.err"
      local int_out="$log_dir/${ts}-spore-interp-$$.out"
      local int_err="$log_dir/${ts}-spore-interp-$$.err"
      set +e
      (unset SPORE_NATIVE_CACHE_REPORT; "$spore_bin" run "$target_abs") >"$nat_out" 2>"$nat_err"
      local nat_rc=$?
      (unset SPORE_NATIVE_CACHE_REPORT; "$spore_bin" run --interpret "$target_abs") >"$int_out" 2>"$int_err"
      local int_rc=$?
      set -e
      if [ "$nat_rc" -ne 0 ] || [ "$int_rc" -ne 0 ]; then
        printf 'CHECK spore-interpret FAIL native_rc=%d interp_rc=%d nat_out=%s nat_err=%s int_out=%s int_err=%s\n' \
          "$nat_rc" "$int_rc" "$nat_out" "$nat_err" "$int_out" "$int_err" >&2
        if [ -s "$nat_err" ]; then
          echo "--- native stderr ---" >&2
          tail -n 40 "$nat_err" >&2
        elif [ "$nat_rc" -ne 0 ] && [ -s "$nat_out" ]; then
          echo "--- native stdout ---" >&2
          tail -n 40 "$nat_out" >&2
        fi
        if [ -s "$int_err" ]; then
          echo "--- interp stderr ---" >&2
          tail -n 40 "$int_err" >&2
        elif [ "$int_rc" -ne 0 ] && [ -s "$int_out" ]; then
          echo "--- interp stdout ---" >&2
          tail -n 40 "$int_out" >&2
        fi
        rc=1
      elif ! cmp -s "$nat_out" "$int_out"; then
        printf 'CHECK spore-interpret FAIL (stdout mismatch) nat_out=%s int_out=%s\n' "$nat_out" "$int_out" >&2
        diff -u "$nat_out" "$int_out" | head -n 40 >&2 || true
        rc=1
      else
        printf 'CHECK spore-interpret exit=0 run_rc=0 log=%s\n' "$nat_out"
      fi
    fi
  fi

  exit "$rc"
}

main "$@"
