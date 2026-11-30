#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."

export PATH="$HOME/.cargo/bin:$PATH"
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
if [ -n "${MINGW_ROOT:-}" ]; then
  export PATH="$MINGW_ROOT/usr/bin:$PATH"
fi

export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
export RANLIB_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ranlib
export CFLAGS_x86_64_pc_windows_gnu="-fno-stack-protector -O2"

rustup target add x86_64-pc-windows-gnu >/dev/null 2>&1 || true
cargo build --release --target x86_64-pc-windows-gnu

OUT=target/x86_64-pc-windows-gnu/release/tunnel-panel.exe
ls -lh "$OUT"
