#!/usr/bin/env bash
set -euo pipefail

die() {
    echo "::error::$*" >&2
    exit 1
}

[[ $(git rev-parse --is-shallow-repository) == false ]] || die "Build numbers require the full Git history"
[[ $(git rev-parse HEAD) == "$GITHUB_SHA" ]] || die "The checkout does not match the workflow commit"
build=$(git rev-list --count HEAD)
tag=android-nightly-$build
asset=canopy-$tag.apk
repo=repos/$GITHUB_REPOSITORY
tools=$ANDROID_HOME/build-tools/36.1.0
pin=0755efbf19f0064f2aeb2af6cb020b889958cd08aedc37a2de051e444364dfc6

verify_apk() {
    local certs package base
    certs=$("$tools/apksigner" verify --print-certs "$1")
    [[ $(sed -n 's/.*certificate SHA-256 digest: //p' <<<"$certs") == "$pin" ]] ||
        die "Unexpected Android signer"
    base=$(sed -n "s/^ *versionName '\([^']*\)'$/\1/p" android/app/build.gradle)
    package=$("$tools/aapt2" dump badging "$1" | sed -n '1p')
    [[ $package == "package: name='dev.binoui.canopy' versionCode='$build' versionName='$base.$build'"* ]] ||
        die "Unexpected APK identity: $package"
}

check_tip() {
    local tip
    tip=$(gh api "$repo/git/ref/heads/main" --jq .object.sha)
    if [[ $tip != "$GITHUB_SHA" ]]; then
        echo "::notice::Skipping superseded Android build $build"
        exit 0
    fi
}

check_tag() {
    local target
    target=$(gh api "$repo/git/matching-refs/tags/$tag" |
        jq -r --arg ref "refs/tags/$tag" '.[] | select(.ref == $ref) | .object.sha')
    [[ $target == "$GITHUB_SHA" || ( -z $target && $1 == optional ) ]] ||
        die "$tag is missing or points to a different commit"
}

if [[ $1 == publish ]]; then
    [[ $GITHUB_REPOSITORY == Binoui/canopy && $GITHUB_REF == refs/heads/main ]] || die "Only main can publish Android builds"
    check_tip
    check_tag optional
    verify_apk dist/canopy.apk
    mv dist/canopy.apk "dist/$asset"
else
    [[ $1 == promote ]] || die "Expected publish or promote"
fi

if release=$(gh release view "$tag" --json isDraft,isPrerelease,name,targetCommitish,assets 2>&1); then
    jq -e --arg tag "$tag" --arg sha "$GITHUB_SHA" --arg asset "$asset" '
        .isPrerelease and .name == $tag and .targetCommitish == $sha and
        all(.assets[]; .name == $asset)' <<<"$release" >/dev/null || die "Unexpected release metadata for $tag"
    if [[ $(jq .isDraft <<<"$release") == false ]]; then
        check_tag required
        jq -e '.assets | length == 1 and .[0].state == "uploaded"' <<<"$release" >/dev/null ||
            die "$tag has no usable APK"
        if [[ $1 == promote ]]; then
            gh release download "$tag" --pattern "$asset" --output "dist/canopy-$VERSION-android.apk"
            verify_apk "dist/canopy-$VERSION-android.apk"
        else
            echo "$tag is already published"
        fi
        exit 0
    fi
    [[ $1 == publish ]] || die "$tag is still a draft"
    gh release upload "$tag" "dist/$asset" --clobber
else
    [[ $release == "release not found" ]] || { echo "$release" >&2; exit 1; }
    [[ $1 == publish ]] || die "Missing prerelease $tag"
    gh release create "$tag" --draft --prerelease --latest=false --target "$GITHUB_SHA" \
        --title "$tag" --notes "Android build $build from $GITHUB_SHA." "dist/$asset"
fi
check_tag optional
check_tip
gh release edit "$tag" --draft=false --prerelease --latest=false --target "$GITHUB_SHA"
