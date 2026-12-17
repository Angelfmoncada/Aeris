# Aeris development environment for bash and zsh (macOS, Linux and Git Bash on Windows).
#
# Source it (running it would not change your shell):
#     . scripts/dev-env.sh
#
# Keeps virtual environments, Cargo output and node_modules outside the repository, under <base>:
#     UV_LINK_MODE=copy
#     UV_PROJECT_ENVIRONMENT=<base>/engine-venv
#     CARGO_TARGET_DIR=<base>/target
#     PATH gets <cargo home>/bin once, when it exists
#     desktop/node_modules -> <base>/desktop-node_modules (Windows junction only; an existing real
#     folder or a link that points elsewhere is never touched)
# <base> is $AERIS_DEV_HOME when set, otherwise ~/Library/Caches/Aeris-dev (macOS),
# %LOCALAPPDATA%/Aeris-dev (Git Bash on Windows) or ${XDG_CACHE_HOME:-~/.cache}/Aeris-dev (Linux).
# Sourcing it again changes nothing. Set AERIS_DEV_QUIET=1 to hide the summary.

_aeris_dev_env() {
    local src root os base cargo_bin cargo_state link_state
    src=""
    if [ -n "${BASH_VERSION:-}" ]; then
        src="${BASH_SOURCE[0]}"
    elif [ -n "${ZSH_VERSION:-}" ]; then
        eval 'src="${(%):-%x}"'
    fi
    if [ -n "$src" ]; then
        root="$(cd "$(dirname "$src")/.." && pwd)"
    else
        root="$(pwd)"
    fi

    case "$(uname -s)" in
        Darwin) os=macos ;;
        MINGW* | MSYS* | CYGWIN*) os=windows ;;
        *) os=linux ;;
    esac

    if [ -n "${AERIS_DEV_HOME:-}" ]; then
        base="$AERIS_DEV_HOME"
    elif [ "$os" = macos ]; then
        base="$HOME/Library/Caches/Aeris-dev"
    elif [ "$os" = windows ]; then
        base="${LOCALAPPDATA:-$USERPROFILE/AppData/Local}/Aeris-dev"
    else
        base="${XDG_CACHE_HOME:-$HOME/.cache}/Aeris-dev"
    fi
    if [ "$os" = windows ]; then
        base="$(cygpath -m "$base")" # C:/Users/... understood by uv, cargo and MSYS tools
    fi
    mkdir -p "$base" || return 1

    export UV_LINK_MODE=copy
    export UV_PROJECT_ENVIRONMENT="$base/engine-venv"
    export CARGO_TARGET_DIR="$base/target"

    cargo_bin="${CARGO_HOME:-$HOME/.cargo}/bin"
    if [ "$os" = windows ]; then
        cargo_bin="$(cygpath -u "$cargo_bin")"
    fi
    cargo_state="not found (install Rust with rustup)"
    if [ -d "$cargo_bin" ]; then
        case ":$PATH:" in
            *":$cargo_bin:"*) cargo_state="already on PATH" ;;
            *)
                export PATH="$cargo_bin:$PATH"
                cargo_state="added to PATH"
                ;;
        esac
    fi

    link_state="not needed on this platform"
    if [ "$os" = windows ]; then
        link_state="$(_aeris_node_modules_link "$root/desktop" "$base/desktop-node_modules")"
    fi

    if [ "${AERIS_DEV_QUIET:-}" != "1" ]; then
        echo "Aeris dev environment"
        echo "  UV_LINK_MODE           = $UV_LINK_MODE"
        echo "  UV_PROJECT_ENVIRONMENT = $UV_PROJECT_ENVIRONMENT"
        echo "  CARGO_TARGET_DIR       = $CARGO_TARGET_DIR"
        echo "  cargo bin              = $cargo_bin ($cargo_state)"
        echo "  desktop/node_modules   = $link_state"
    fi
}

# Windows only: desktop/node_modules as a junction to $2. Prints the resulting state.
_aeris_node_modules_link() {
    local desktop target link current
    desktop="$1"
    target="$2"
    if [ ! -d "$desktop" ]; then
        echo "skipped (no desktop folder)"
        return 0
    fi
    link="$desktop/node_modules"
    if [ -L "$link" ]; then
        current="$(readlink "$link")"
        if [ "$(cygpath -m "$current" | tr '[:upper:]' '[:lower:]')" = "$(cygpath -m "$target" | tr '[:upper:]' '[:lower:]')" ]; then
            mkdir -p "$target"
            echo "junction ok -> $target"
        else
            echo "warning: $link links to $current, not $target: left unchanged" >&2
            echo "left unchanged (links elsewhere)"
        fi
        return 0
    fi
    if [ -e "$link" ]; then
        echo "warning: $link is a real folder inside the repository: left unchanged." \
            "To keep it out of OneDrive, delete it and source this script again." >&2
        echo "left unchanged (real folder)"
        return 0
    fi
    mkdir -p "$target" || return 1
    if AERIS_LINK="$(cygpath -w "$link")" AERIS_TARGET="$(cygpath -w "$target")" \
        powershell.exe -NoProfile -NonInteractive -Command \
        'New-Item -ItemType Junction -Path $env:AERIS_LINK -Target $env:AERIS_TARGET | Out-Null'; then
        echo "junction created -> $target"
    else
        echo "warning: could not create the junction $link -> $target" >&2
        echo "failed (see warning)"
    fi
}

if [ -n "${BASH_VERSION:-}" ] && [ "${BASH_SOURCE[0]}" = "$0" ]; then
    echo "dev-env.sh must be sourced: . scripts/dev-env.sh" >&2
fi
_aeris_dev_env
unset -f _aeris_dev_env _aeris_node_modules_link
