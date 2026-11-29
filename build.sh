#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"

if [[ "${1:-}" != "--reuse-wasm" ]]; then
  cargo build --manifest-path lattice/Cargo.toml --release --locked --lib --target wasm32-unknown-unknown
fi
npm --prefix lattice/gui run check
npm --prefix lattice/gui run bundle
mkdir -p dist/reference
cp lattice/gui/dist/index.html dist/index.html
cp docs/reference.css dist/reference/reference.css
pandoc --from=gfm --to=html5 --no-highlight --template=docs/template.html --toc --toc-depth=2 \
  --metadata pagetitle="Virel 参考" --variable virel=true lattice/docs/Virel-Reference.md \
  -o dist/reference/index.html
pandoc --from=gfm --to=html5 --no-highlight --template=docs/template.html --toc --toc-depth=2 \
  --metadata pagetitle="Virel quick guide" --variable english=true lattice/docs/Virel-Guide-en.md \
  -o dist/reference/en.html
{
  printf '# HTTP API\n\nHTTP API 随原生工作簿宿主启动。此站点的工作簿在浏览器内存中运行。\n\n'
  awk '/^## 启动带接口的工作簿$/{p=1} /^## 命令行$/{exit} p' lattice/README.md
} | pandoc --from=gfm --to=html5 --no-highlight --template=docs/template.html \
  --metadata pagetitle="HTTP API" --variable http=true -o dist/reference/http.html
