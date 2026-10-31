#!/bin/bash
# The program of examples/remote: a server (native) and the browser (wasm) that call each other through a WebSocket.
# usage: remote.sh [name [test]]   (name: remote, area2...; the test is the name by default)   Needs the same as run.sh (WASM_BINDGEN, node with playwright...).
D=$(cd $(dirname $0)/.. && pwd); R=$D/..
T=${CARGO_TARGET_DIR_WASM:-$R/target-wasm}; N=${CARGO_TARGET_DIR_NATIVE:-$R/target}
NAME=${1:-remote}; TEST=${2:-$NAME}
W=${OUT:-$T/browser}/$NAME; PORT=${PORT:-$((8900 + RANDOM % 500))}
WB=${WASM_BINDGEN:-wasm-bindgen}
(cd $R && CARGO_TARGET_DIR=$T cargo build --target wasm32-unknown-unknown -p axiom --example ${NAME}_browser 2>&1 | grep -E "^error" -A6)
(cd $R && CARGO_TARGET_DIR=$N cargo build -p axiom --example ${NAME}_server 2>&1 | grep -E "^error" -A6)
rm -rf $W; mkdir -p $W/static
$WB --target web --out-dir $W/static $T/wasm32-unknown-unknown/debug/examples/${NAME}_browser.wasm || exit 1
cat > $W/static/index.html <<EOP
<!DOCTYPE html><html><head><meta charset="utf-8"><title>remote</title></head><body>
<script type="module">import init from '/file/${NAME}_browser.js'; await init('/file/${NAME}_browser_bg.wasm');</script></body></html>
EOP
(cd $W && sleep 60 | $N/debug/examples/${NAME}_server --start 127.0.0.1:$PORT > server.log 2>&1) &
sleep 2
source ~/.ghc-wasm/env 2>/dev/null
export PLAYWRIGHT_BROWSERS_PATH=${PLAYWRIGHT_BROWSERS_PATH:-/root/pw-browsers} NODE_PATH=${NODE_PATH:-$HOME/.ghc-wasm/nodejs/lib/node_modules}
timeout 60 node $D/browser/check.cjs http://127.0.0.1:$PORT/ $TEST
rc=$?
if [ $rc = 0 ] && [ $NAME = remote ] && ! grep -q "SERVER: request received" $W/server.log; then echo "BROWSER FAIL the server did not run its part"; rc=1; fi
pkill -f "${NAME}_server --start 127.0.0.1:$PORT"
exit $rc
