#!/usr/bin/env bash
# Puts the kernel into .kernel: the public revision named in Cargo.toml plus the changes in
# kernel/patches. Run it once after cloning, and again after either of them changed.
set -euo pipefail
cd "$(dirname "$0")/.."

die() { echo "kernel/setup.sh: $*" >&2; exit 1; }

pin=$(sed -nE 's/^occt-[a-z0-9]+ = \{ git = "([^"]+)", rev = "([0-9a-f]{40})" \}$/\1 \2/p' Cargo.toml | sort -u)
[ "$(grep -c . <<<"$pin")" = 1 ] || die "Cargo.toml must name one address and one full revision for all occt- crates"
read -r url rev <<<"$pin"
want=$(cat kernel/expected-tree)

if [ -e .kernel ]; then
    made=$(cat .kernel/.git/made-by-setup 2>/dev/null) || die ".kernel was not made by this script; move it away first"
    [ -z "$(git -C .kernel status --porcelain)" ] && [ "$(git -C .kernel rev-parse HEAD)" = "$made" ] ||
        die ".kernel holds work of its own; move it away first"
    if [ "$(git -C .kernel rev-parse 'HEAD^{tree}')" = "$want" ]; then echo "The kernel is ready."; exit; fi
fi

# Made beside the old one, so that a broken download changes nothing.
rm -rf .kernel.new
git init -q .kernel.new
k() {
    git -C .kernel.new -c user.name=setup -c user.email=setup@localhost -c commit.gpgsign=false \
        -c core.autocrlf=false -c core.hooksPath=/dev/null -c gc.auto=0 -c advice.detachedHead=false "$@"
}
k config core.fileMode false
# Stays valid for later calls of git in there: on Windows it would change the line ends.
k config core.autocrlf false
k remote add origin "$url"
# Only the sources: the reference results of the kernel's own tests are 770 MB.
k sparse-checkout set crates docs
echo "Fetching ${rev:0:7} from $url"
k fetch -q --depth 1 --filter=blob:none origin "$rev"
k checkout -q "$rev"
k am -q --keep-cr "$PWD"/kernel/patches/*.patch
got=$(k rev-parse 'HEAD^{tree}')
[ "$got" = "$want" ] || die "the result has the tree $got, kernel/expected-tree says $want"
k rev-parse HEAD > .kernel.new/.git/made-by-setup

rm -rf .kernel
mv .kernel.new .kernel
echo "The kernel is ready."
