#!/bin/zsh -l
set -eu
cd -- "${0:A:h}"
if [[ ! -x ./dist/sessora ]]; then
  print 'Sessora 尚未构建。请先运行 ./scripts/build.sh，再双击打开。'
  exit 1
fi
exec ./dist/sessora ui --open "$@"
