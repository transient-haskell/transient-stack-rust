#!/bin/bash
# An example of Axiom in a real browser. usage: run.sh <example> [test]   (the test is the name of the example by default)
# It builds the example for wasm, makes the glue with wasm-bindgen, serves it and drives Chromium (playwright) over it.
# Needs: the wasm32 target, wasm-bindgen-cli (WASM_BINDGEN), node with playwright (NODE_PATH) and the browsers (PLAYWRIGHT_BROWSERS_PATH).
EX=${1:?example}; TEST=${2:-${EX%_page}}
D=$(cd $(dirname $0)/.. && pwd); R=$D/..
T=${CARGO_TARGET_DIR_WASM:-$R/target-wasm}; OUT=${OUT:-$T/browser}/$EX; PORT=${PORT:-$((8900 + RANDOM % 500))}
WB=${WASM_BINDGEN:-wasm-bindgen}
(cd $R && CARGO_TARGET_DIR=$T cargo build --target wasm32-unknown-unknown -p axiom --example $EX 2>&1 | grep -E "^(error|warning: unused)" -A6) 
rm -rf $OUT; mkdir -p $OUT
$WB --target web --out-dir $OUT $T/wasm32-unknown-unknown/debug/examples/$EX.wasm || exit 1
cat > $OUT/index.html <<EOP
<!DOCTYPE html><html><head><meta charset="utf-8"><title>$EX</title></head><body>
<script type="module">import init from './$EX.js'; await init();</script></body></html>
EOP
python3 -m http.server $PORT --bind 127.0.0.1 --directory $OUT > $OUT/server.log 2>&1 < /dev/null &
SERVER=$!
sleep 1
source ~/.ghc-wasm/env 2>/dev/null
export PLAYWRIGHT_BROWSERS_PATH=${PLAYWRIGHT_BROWSERS_PATH:-/root/pw-browsers} NODE_PATH=${NODE_PATH:-$HOME/.ghc-wasm/nodejs/lib/node_modules}
timeout 60 node $D/browser/check.cjs http://127.0.0.1:$PORT/ $TEST
rc=$?
kill $SERVER 2>/dev/null
exit $rc
