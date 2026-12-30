#!/bin/bash
# Builds the installable package from the committed and uncommitted files of
# this folder and puts it into dist/.
set -euo pipefail
cd "$(dirname "$0")/.."
version=$(sed -n 's/^Version: *//p' packaging/intel-display-controls.spec)
name=intel-display-controls-$version
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$work/SOURCES" dist
git ls-files -z --cached --others --exclude-standard |
    tar --null --files-from=- --transform "s,^,$name/," -czf "$work/SOURCES/$name.tar.gz"
# The same build folder every time, so only what changed is built again.
CARGO_TARGET_DIR="$PWD/target" rpmbuild -bb --define "_topdir $work" packaging/intel-display-controls.spec
rm -f dist/*.rpm
cp "$work"/RPMS/x86_64/*.rpm dist/
ls dist/*.rpm
