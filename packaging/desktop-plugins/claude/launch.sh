#!/bin/sh
set -e

server_dir=${0%/*}
server="$server_dir/quanta-mcp"
# Claude Desktop can drop the execute bit when extracting an extension.
if [ ! -x "$server" ]; then
  /bin/chmod u+x "$server"
fi

export QUANTA_MODEL_PACKS_DIR="$server_dir/../model-packs"
export QUANTA_ONNXRUNTIME_LIBRARY="$server_dir/../runtime/$1"
exec "$server"
