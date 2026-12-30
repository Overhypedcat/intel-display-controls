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
CARGO_TARGET_DIR="$PWD/target" rpmbuild -bb --define "_topdir $work" --define "_buildhost localhost" packaging/intel-display-controls.spec
# Stop if the package would tell who built it.
packed=$(mktemp -d "$work/packed.XXXX")
(cd "$packed" && rpm2cpio "$work"/RPMS/x86_64/*.rpm | cpio -idm --quiet)
if grep -raqF -e "$HOME" "$packed"; then
    echo "The package contains paths of this computer ($HOME)." >&2
    exit 1
fi
rm -f dist/*.rpm
cp "$work"/RPMS/x86_64/*.rpm dist/
ls dist/*.rpm
