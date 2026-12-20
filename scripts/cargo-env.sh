#!/usr/bin/env bash

canopy_cargo_env() {
    local root target key path
    root=$(realpath -e -- "$1") || return 1
    target=$root/target
    case ${2:-host} in
        host) ;;
        android) target=$target/android ;;
        *) echo "Unknown Cargo build: $2" >&2; return 2 ;;
    esac
    if [[ $(realpath -m -- "$target") != "$target" ]]; then
        echo "Refusing a symlinked Cargo target: $target" >&2
        return 1
    fi
    for key in CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR CARGO_BUILD_BUILD_DIR; do
        path=${!key:-}
        [[ -n $path ]] || continue
        [[ $path = /* ]] || path=$root/$path
        if [[ $(realpath -m -- "$path") != "$target" ]]; then
            echo "Unset $key. This build requires $target, got $path" >&2
            return 1
        fi
    done
    export CARGO_TARGET_DIR="$target" CARGO_BUILD_BUILD_DIR="$target"
    export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-6}
}
