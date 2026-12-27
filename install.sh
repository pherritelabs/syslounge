#!/bin/sh
# Installer for SysLounge (Linux x86_64 and aarch64).
# Everything runs inside main() called on the last line so a cut-off download
# does nothing.
set -eu

REPO="pherritelabs/syslounge"

die() {
    printf '%s\n' "$*" >&2
    exit 1
}

usage() {
    cat <<'EOF'
Usage: install.sh [--version <v>] [--uninstall]

Options:
  --version <v>   Install a specific release tag (for example v0.1.0)
  --uninstall     Remove syslounge from the install folder
  -h, --help      Show this help
EOF
}

fetch() {
    url="$1"
    dest="$2"
    command -v curl >/dev/null 2>&1 || die "curl is required to download SysLounge."
    curl -fsSL --proto '=https' --tlsv1.2 -o "$dest" "$url" \
        || die "Could not download $url."
}

latest_version() {
    command -v curl >/dev/null 2>&1 || die "curl is required to look up the latest release."
    tag=$(
        curl -fsSL --proto '=https' --tlsv1.2 \
            "https://api.github.com/repos/$REPO/releases/latest" \
        | sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
        | head -n 1
    )
    [ -n "$tag" ] || die "Could not determine the latest release version."
    printf '%s' "$tag"
}

sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        die "sha256sum or shasum is required to verify the download."
    fi
}

check_archive_paths() {
    archive_path="$1"
    entries=$(tar -tzf "$archive_path") || die "The archive is damaged or incomplete."
    printf '%s\n' "$entries" | while IFS= read -r entry; do
        case "$entry" in
            /*|..|../*|*/..|*/../*)
                die "Refusing to unpack unsafe path in archive: $entry"
                ;;
        esac
    done
}

main() {
    version=""
    uninstall=0

    while [ $# -gt 0 ]; do
        case "$1" in
            --version)
                [ $# -ge 2 ] || die "--version requires a value."
                version="$2"
                shift 2
                ;;
            --uninstall)
                uninstall=1
                shift
                ;;
            -h|--help)
                usage
                return 0
                ;;
            *)
                die "Unknown option: $1"
                ;;
        esac
    done

    bin_dir="${PREFIX:-${HOME:?HOME is not set}/.local}/bin"

    if [ "$uninstall" -eq 1 ]; then
        if [ -e "$bin_dir/syslounge" ] || [ -L "$bin_dir/syslounge" ]; then
            rm -f "$bin_dir/syslounge"
            printf 'Removed %s/syslounge.\n' "$bin_dir"
            unit="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/syslounge.service"
            if [ -e "$unit" ]; then
                printf 'It still starts at login. To stop that:\n'
                printf '  systemctl --user disable --now syslounge.service && rm %s\n' "$unit"
            fi
        else
            printf 'SysLounge is not installed in %s.\n' "$bin_dir"
        fi
        return 0
    fi

    os=$(uname -s)
    [ "$os" = "Linux" ] || die "SysLounge only supports Linux on x86_64 and aarch64 (found $os)."

    raw_arch=$(uname -m)
    case "$raw_arch" in
        x86_64) arch="x86_64" ;;
        aarch64|arm64) arch="aarch64" ;;
        *) die "SysLounge only supports Linux on x86_64 and aarch64 (found $raw_arch)." ;;
    esac

    if [ -z "$version" ]; then
        if [ -n "${SYSLOUNGE_FROM:-}" ]; then
            die "Pass --version when using SYSLOUNGE_FROM."
        fi
        version=$(latest_version)
    fi
    case "$version" in
        v*) ;;
        *) version="v$version" ;;
    esac

    archive="syslounge-${version}-linux-${arch}.tar.gz"
    tmp=$(mktemp -d)
    trap 'rm -rf "$tmp"' EXIT INT TERM

    if [ -n "${SYSLOUNGE_FROM:-}" ]; then
        [ -f "$SYSLOUNGE_FROM/$archive" ] || die "Missing $archive in $SYSLOUNGE_FROM."
        [ -f "$SYSLOUNGE_FROM/SHA256SUMS" ] || die "Missing SHA256SUMS in $SYSLOUNGE_FROM."
        cp "$SYSLOUNGE_FROM/$archive" "$tmp/$archive"
        cp "$SYSLOUNGE_FROM/SHA256SUMS" "$tmp/SHA256SUMS"
    else
        base="https://github.com/$REPO/releases/download/$version"
        fetch "$base/$archive" "$tmp/$archive"
        fetch "$base/SHA256SUMS" "$tmp/SHA256SUMS"
    fi

    expected=$(awk -v f="$archive" '$2 == f || $2 == ("*" f) { print $1; exit }' "$tmp/SHA256SUMS")
    [ -n "$expected" ] || die "No checksum found for $archive in SHA256SUMS."
    actual=$(sha256_file "$tmp/$archive")
    [ "$expected" = "$actual" ] || die "Checksum mismatch for $archive."

    check_archive_paths "$tmp/$archive"

    mkdir -p "$tmp/unpack"
    tar -xzf "$tmp/$archive" -C "$tmp/unpack" || die "Could not unpack $archive."
    [ -f "$tmp/unpack/syslounge" ] && [ ! -L "$tmp/unpack/syslounge" ] \
        || die "The archive does not contain the syslounge binary."

    mkdir -p "$bin_dir"
    cp "$tmp/unpack/syslounge" "$bin_dir/syslounge.tmp.$$"
    chmod 0755 "$bin_dir/syslounge.tmp.$$"
    mv "$bin_dir/syslounge.tmp.$$" "$bin_dir/syslounge"

    printf 'Installed SysLounge %s to %s/syslounge.\n' "$version" "$bin_dir"
    printf 'To remove it: rm %s/syslounge (or run install.sh --uninstall).\n' "$bin_dir"
    case ":${PATH:-}:" in
        *":$bin_dir:"*)
            printf 'Start it with: syslounge\n'
            ;;
        *)
            printf '\nStart it now with: %s/syslounge\n' "$bin_dir"
            printf 'Your terminal does not look in that folder yet (it is not in your PATH).\n'
            printf 'To start it with just "syslounge", log out of your PC and in again.\n'
            printf 'If that does not help, add this line to ~/.profile and log in again:\n'
            printf '  export PATH="%s:$PATH"\n' "$bin_dir"
            ;;
    esac
}

main "$@"
