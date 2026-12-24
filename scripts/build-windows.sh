#!/bin/bash
# Builds NUBI.exe from Linux (needs mingw-w64, cmake, clang). On Windows, `cargo build --release` is enough.
set -e
cd "$(dirname "$0")/.."
T=x86_64-pc-windows-gnu
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc-posix
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc-posix CXX_x86_64_pc_windows_gnu=x86_64-w64-mingw32-g++-posix AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
export CFLAGS_x86_64_pc_windows_gnu="-include $PWD/build/mingw_compat.h"
# one single exe: the C++ runtime goes inside, whatever way a crate asks for it
OUT=${CARGO_TARGET_DIR:-$PWD/target}; mkdir -p $OUT/static
for l in stdc++ winpthread; do cp "$(x86_64-w64-mingw32-g++-posix -print-file-name=lib$l.a)" $OUT/static/lib$l.dll.a; done
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS="-L native=$OUT/static -C target-feature=+crt-static -C link-args=-static -C link-args=-Wl,--start-group,-ladvapi32,-lws2_32,-lbcrypt,-lntdll,-luserenv,--end-group"
export GGML_NATIVE=OFF GGML_AVX=ON GGML_AVX2=ON GGML_FMA=ON GGML_F16C=ON
[ -n "$BUILD_STD" ] && EXTRA="-Zbuild-std=std,panic_abort,panic_unwind" && export RUSTC_BOOTSTRAP=1
build() { cargo build --release --target $T $EXTRA "$@"; }
LOG=$(mktemp)
if ! build "$@" 2>"$LOG"; then
  # ggml names its libraries without "lib" on Windows, and MinGW's linker wants it
  FOUND=
  # (cargo has changed the layout of its build folder before, so only the part after "out" is taken for granted)
  while read -r f; do
    o=${f%/out/*}/out; mkdir -p "$o/lib"
    cp "$f" "$o/lib$(basename "$f")"; cp "$f" "$o/lib/lib$(basename "$f")"; FOUND=1
  done < <(find "$OUT/$T/release" -path '*/out/*' -name 'ggml*.a')
  [ -n "$FOUND" ] || { tail -60 "$LOG"; exit 1; }
  build "$@"
fi
ls -la $OUT/$T/release/*.exe
